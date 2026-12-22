//! Players joining, leaving and changing worlds, the periodic refresh, and
//! (in check-event mode) Pumpkin's permission checks.
//!
//! The permission check is answered before anything is awaited, so the answer
//! stands whatever runs while a handler waits for the host.

use std::sync::atomic::{AtomicU64, Ordering};

use pumbo_common::clock::now_ms;
use pumbo_perms_core::command::{self, Who};

use super::api::{
    self, EventHandler, EventRef, NamedColor, Player, PlayerChangeWorldEvent, PlayerCommandPreprocessEvent,
    PlayerJoinEvent, PlayerLeaveEvent, PlayerPermissionCheckEvent, Server, TextComponent,
};
use super::push;
use super::state::{self, Online};

/// Permission checks that found the plugin busy (answered by Pumpkin alone).
static SKIPPED: AtomicU64 = AtomicU64::new(0);

pub fn skipped() -> u64 {
    SKIPPED.load(Ordering::Relaxed)
}

/// Starts tracking a player and sets its permissions.
pub async fn track(server: &Server, player: &Player) {
    let uuid = api::uuid_string(&player.get_id());
    let online = Online {
        name: player.get_name(),
        world: player.get_world().get_name(),
        op_level: api::level_of(player.get_permission_level()),
    };
    let nodes = api::registered_nodes(server);
    let now = now_ms();
    let result = state::with(|rt| {
        let listed = rt.register(nodes);
        let plans = rt.join(&uuid, online, now);
        (if listed { rt.plan_all(now) } else { plans }, rt.resend())
    });
    state::flush_logs();
    if let Some((plans, resend)) = result {
        push::apply_plans(server, Some(player), plans, resend).await;
    }
}

pub struct Join;

impl EventHandler<PlayerJoinEvent> for Join {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerJoinEvent>) {
        let Ok(e) = event.get() else { return };
        track(&server, &e.player).await;
    }
}

pub struct Leave;

impl EventHandler<PlayerLeaveEvent> for Leave {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerLeaveEvent>) {
        let Ok(e) = event.get() else { return };
        let uuid = api::uuid_string(&e.player.get_id());
        let now = now_ms();
        let result = state::with(|rt| (rt.leave(&uuid, now), rt.resend()));
        state::flush_logs();
        if let Some(((ops, plans), resend)) = result {
            // No command list for a player who is leaving.
            push::apply(&e.player, &ops);
            push::apply_plans(&server, None, plans, resend).await;
        }
    }
}

pub struct ChangeWorld;

impl EventHandler<PlayerChangeWorldEvent> for ChangeWorld {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerChangeWorldEvent>) {
        let Ok(e) = event.get() else { return };
        let uuid = api::uuid_string(&e.player.get_id());
        let world = e.new_world.get_name();
        let now = now_ms();
        let cancelled = e.cancelled;
        let result = state::with(|rt| (rt.change_world(&uuid, world, cancelled, now), rt.resend()));
        state::flush_logs();
        if let Some((plans, resend)) = result {
            push::apply_plans(&server, Some(&e.player), plans, resend).await;
        }
    }
}

/// Every `refresh-seconds`: expired nodes, changed operator levels and
/// worlds, and the nodes in Pumpkin's registry. Every second: PumpkinPIE, when a message to it is due.
pub async fn tick(server: Server) {
    super::pie::tick(now_ms()).await;
    if !state::with(|rt| rt.refresh_due(now_ms())).unwrap_or(false) {
        return;
    }
    let players: Vec<(String, u8, String)> = server
        .get_all_players()
        .iter()
        .map(|p| (api::uuid_string(&p.get_id()), api::level_of(p.get_permission_level()), p.get_world().get_name()))
        .collect();
    let nodes = api::registered_nodes(&server);
    let now = now_ms();
    let result = state::with(|rt| {
        let listed = rt.register(nodes);
        let plans = rt.refresh(&players, now);
        (if listed { rt.plan_all(now) } else { plans }, rt.resend())
    });
    state::flush_logs();
    if let Some((plans, resend)) = result {
        push::apply_plans(&server, None, plans, resend).await;
    }
}

/// Answers Pumpkin's permission check from memory, with nothing awaited. Besides
/// reading and writing the event it makes one host call (the player's UUID)
/// and never one that checks permissions, so it cannot start another check;
/// when the state is taken (a nested call) Pumpkin's own answer stays.
pub struct Check;

impl EventHandler<PlayerPermissionCheckEvent> for Check {
    async fn handle(&self, _server: Server, event: EventRef<'_, PlayerPermissionCheckEvent>) {
        if state::passive() {
            // The proxy's PumboPerms rules: PumboBridge's attachments decide.
            return;
        }
        let Ok(mut e) = event.get() else { return };
        let uuid = api::uuid_string(&e.player.get_id());
        let now = now_ms();
        let node = &e.permission;
        let answer = state::with(|rt| {
            rt.answered += 1;
            let (name, world, op) =
                rt.online.get(&uuid).map(|o| (o.name.clone(), o.world.clone(), o.op_level)).unwrap_or_default();
            if *node == pumbo_perms_core::host::command_node() {
                return Some(command::allowed_any(&mut rt.engine, &Who::player(&name, &uuid, op, &world), now));
            }
            let canonical = pumbo_perms_core::node::normalize(node).ok()?;
            rt.engine.decide(&uuid, &canonical, &world, op, now)
        });
        match answer {
            Some(Some(v)) => {
                e.permission_result = v;
                let _ = event.set(e);
            }
            Some(None) => {}
            None => {
                SKIPPED.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// `/tp`, `/xp`, `/banip`, `/pardonip` (also after `execute ... run`) with the
/// permission of their command, which Pumpkin does not check
/// (`pumbo_common::pumpkin::UNGUARDED_ALIASES`). In check-event mode the answer
/// comes from memory: `has-permission` would call back into this plugin.
/// Pumpkin 0.3.0 runs a typed command after `PlayerCommandPreprocessEvent`
/// (its `PlayerCommandSendEvent` is the command list sent to the client).
pub struct AliasGuard {
    pub check_event: bool,
}

impl EventHandler<PlayerCommandPreprocessEvent> for AliasGuard {
    async fn handle(&self, server: Server, event: EventRef<'_, PlayerCommandPreprocessEvent>) {
        let Ok(e) = event.get() else { return };
        // Before Pumpkin checks the command: an expired node is gone even
        // while the periodic task stands (`/tick freeze`). The command list
        // follows at the next change, not from inside this event.
        let now = now_ms();
        if let Some(plans) = state::with(|rt| rt.due_expiry(now)) {
            state::flush_logs();
            push::apply_plans(&server, None, plans, false).await;
        }
        if !e.cancelled
            && let Some(node) = pumbo_common::pumpkin::unguarded_alias(&e.command)
            && !self.allowed(&e.player, node).await
        {
            let _ = event.update(|e| e.cancelled = true);
            let t = TextComponent::translate("command.unknown.command", Vec::new()).color_named(NamedColor::Red);
            e.player.send_system_message(t, false);
        }
    }
}

impl AliasGuard {
    async fn allowed(&self, player: &Player, node: &str) -> bool {
        // Passive: the Check handler stays out, PumboBridge's attachments decide.
        if !self.check_event || state::passive() {
            return player.has_permission(node.to_string()).await;
        }
        let uuid = api::uuid_string(&player.get_id());
        let now = now_ms();
        // Busy (a nested call): refuse, the player can try again.
        state::with(|rt| rt.alias_allowed(&uuid, node, now)).unwrap_or(false)
    }
}
