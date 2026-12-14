//! Setting the decided permissions on players (Pumpkin attachments).

use pumbo_common::clock::now_ms;
use pumbo_perms_core::host::Op;

use super::api::{self, Player, Server};
use super::state::{self, Plan};

/// Applies the changes to one player; returns whether one can change its
/// command list. Pumpkin's command requirements always use namespaced nodes
/// (`minecraft:command.give`, `<plugin>:<node>`), so changes to other nodes
/// never need a new list.
pub fn apply(player: &Player, ops: &[Op]) -> bool {
    let mut commands = false;
    for op in ops {
        match op {
            Op::Set(node, value) => {
                commands |= node.contains(':');
                player.set_permission(node, *value);
            }
            Op::Unset(node) => {
                commands |= node.contains(':');
                player.unset_permission(node);
            }
        }
    }
    commands
}

/// Sends the command list again (setting the operator level to the same
/// value makes Pumpkin send it), so Tab completion matches the permissions.
pub async fn resend(player: &Player) {
    player.set_permission_level(player.get_permission_level()).await;
}

/// Applies plans to the players still online (`me`: the player of the
/// event, which the server may not list), then records them in the state.
/// With `resend`, a player whose command list changed gets it again, at most
/// once a second (`state::RESEND_MS`). Nothing is awaited before the plans
/// are recorded; the command lists are awaited after.
pub async fn apply_plans(server: &Server, me: Option<&Player>, plans: Vec<Plan>, resend: bool) {
    if plans.is_empty() {
        return;
    }
    let mut done = Vec::new();
    let mut touched = Vec::new();
    for plan in plans {
        let found = on_player(server, me, &plan.uuid, async |player| apply(player, &plan.ops)).await;
        let Some(commands) = found else { continue };
        if commands && resend {
            touched.push(plan.uuid.clone());
        }
        done.push(plan);
    }
    let now = now_ms();
    let due = state::with(|rt| {
        rt.applied(done);
        rt.resends(touched, now)
    });
    resend_to(server, me, due.unwrap_or_default()).await;
}

/// Command lists that waited for their turn.
pub async fn resend_due(server: &Server) {
    let now = now_ms();
    let due = state::with(|rt| rt.due_resends(now)).unwrap_or_default();
    resend_to(server, None, due).await;
}

async fn resend_to(server: &Server, me: Option<&Player>, uuids: Vec<String>) {
    for uuid in uuids {
        on_player(server, me, &uuid, resend).await;
    }
}

/// Runs `f` on the online player `uuid`; `None` when they are not online.
async fn on_player<R>(
    server: &Server,
    me: Option<&Player>,
    uuid: &str,
    f: impl AsyncFnOnce(&Player) -> R,
) -> Option<R> {
    if let Some(p) = me.filter(|p| api::uuid_string(&p.get_id()) == uuid) {
        return Some(f(p).await);
    }
    let p = api::parse_uuid(uuid).and_then(|id| server.get_player_by_uuid(id))?;
    Some(f(&p).await)
}
