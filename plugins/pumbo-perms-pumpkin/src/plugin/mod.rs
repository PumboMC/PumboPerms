//! The WebAssembly plugin: loading, registration with Pumpkin, other plugins.

pub mod api;
mod commands;
mod events;
mod import;
mod pie;
mod push;
mod settings;
mod state;

use std::sync::{Arc, Mutex};

use pumbo_common::clock::now_ms;
use pumbo_common::lang::Lang;
use pumbo_common::store::{DbLock, Store, StoreError};
use pumbo_perms_core::command::ACTIONS;
use pumbo_perms_core::config::CoreCfg;
use pumbo_perms_core::engine::Engine;
use pumbo_perms_core::store::PermsStore;

use api::{Command, Context, EventPriority, Permission, PermissionDefault, Plugin, PluginMetadata, Server};

use crate::PLUGIN_NAME;

/// For `ipc`, which gets no server handle. A `static` (thread-locals do not
/// outlive a call) with a shared handle, so a call is awaited with it released.
static SERVER: Mutex<Option<Arc<Server>>> = Mutex::new(None);

fn server() -> Option<Arc<Server>> {
    SERVER.try_lock().ok().and_then(|s| s.clone())
}

fn set_server(server: Option<Server>) {
    if let Ok(mut s) = SERVER.try_lock() {
        *s = server.map(Arc::new);
    }
}

pub struct PumboPerms;

/// Takes `perms.redb.lock`, then opens the database and moves the import
/// ledgers of an older one into it. A second copy of the plugin on the same
/// folder gets an error instead of a second writer on the file.
pub fn open_database(dir: &str, cfg: CoreCfg, lang: Lang, now: u64) -> Result<(DbLock, Engine), String> {
    let path = format!("{dir}/perms.redb");
    let lock = DbLock::acquire(&path, now).map_err(|e| e.to_string())?;
    let opening = now_ms();
    let store = Store::open(&path).and_then(PermsStore::new);
    let mut engine = Engine::new(store, cfg, lang);
    api::info(&format!("PumboPerms: database opened in {} ms", now_ms().saturating_sub(opening)));
    if let Some(line) = engine.migrate_ledgers(std::path::Path::new(&format!("{dir}/imports"))) {
        api::info(&line);
    }
    Ok((lock, engine))
}

impl Plugin for PumboPerms {
    fn new() -> Self {
        PumboPerms
    }

    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            name: PLUGIN_NAME.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            authors: vec!["Patryk Skoczylas".into()],
            description: "Permissions, groups and ranks (/pp)".into(),
            dependencies: vec![],
            permissions: vec![api::permissions::FS_READ_DATA.into(), api::permissions::FS_WRITE_DATA.into()],
        }
    }

    async fn on_load(&self, context: Context) -> Result<(), String> {
        pumbo_common::panic::install(api::error);
        let dir = context.get_data_folder();
        let _ = std::fs::create_dir_all(format!("{dir}/exports"));
        // Before any registration: an error here leaves nothing behind (R44).
        let (cfg, mut warnings) = settings::load_config_at_start(&dir).inspect_err(|e| {
            api::error(&format!("PumboPerms: config: {e}"));
        })?;
        let (lang, more) = settings::load_lang(&dir, &cfg.language);
        warnings.extend(more);
        let (aliases, more) = cfg.aliases();
        warnings.extend(more);
        for w in &warnings {
            if w.fatal {
                api::error(&format!("PumboPerms: config: {w}"));
            } else {
                api::warn(&format!("PumboPerms: config: {w}"));
            }
        }
        let now = now_ms();
        let (lock, mut engine) = match open_database(&dir, cfg.core(), lang.clone(), now) {
            Ok((lock, engine)) => (Some(lock), engine),
            // Started without the database; the periodic task tries again.
            Err(why) => (None, Engine::new(Err(StoreError::new(why)), cfg.core(), lang)),
        };
        let root = crate::config::root(&aliases);
        engine.root = root.clone();
        let tree = crate::suggest::tree(&pumbo_perms_core::command::tree_lines(&engine));
        if let Some(why) = &engine.broken {
            api::error(&format!("PumboPerms: the database is not available, changes are refused: {why}"));
        }
        let check_event = cfg.provider.check_event;
        let op_level = cfg.defaults.op_level;
        let summary = format!(
            "PumboPerms {} loaded ({}): {} groups, {} users, {} tracks",
            env!("CARGO_PKG_VERSION"),
            api::api_label(),
            engine.perms.groups().count(),
            engine.user_count(),
            engine.perms.tracks().count()
        );
        state::install(state::Rt::with_lock(dir, cfg, engine, check_event, lock, now));
        state::flush_logs();
        set_server(Some(context.get_server()));

        // Nodes in Pumpkin's registry: operators of the configured level keep
        // them by Pumpkin's own rules too (a reload may find them registered).
        let default =
            if op_level == 0 { PermissionDefault::Deny } else { PermissionDefault::Op(api::level_from(op_level)) };
        let mut nodes: Vec<(String, String)> = ACTIONS
            .iter()
            .map(|a| (format!("{PLUGIN_NAME}:{a}"), format!("PumboPerms: {root} {}", a.replace('.', " "))))
            .collect();
        let command_node = pumbo_perms_core::host::command_node();
        nodes.push((command_node.clone(), format!("PumboPerms: see {root} (any PumboPerms permission)")));
        for (node, description) in nodes {
            let _ = context.register_permission(&Permission { node, description, default, children: vec![] });
        }

        // Commands first: registering a command while players are online makes
        // Pumpkin check permissions, which must not reach this plugin's check
        // handler during its own load.
        // Each name is a whole command: Pumpkin 0.2.0 suggests nothing right
        // after an alias, which it registers as a redirect.
        let pumpkin = context.get_server().get_sys_info().pumpkin_version;
        let why = crate::suggest::no_tab_completion(&pumpkin);
        if let Some(why) = why {
            api::warn(&format!("PumboPerms: no tab completion on Pumpkin {pumpkin}, {why}"));
        }
        let suggest = why.is_none();
        for name in std::iter::once(PLUGIN_NAME.to_string()).chain(aliases) {
            let mut command = Command::new(&[name], "PumboPerms: permissions, groups and ranks");
            for node in &tree {
                command = command.then(commands::node(node, &mut Vec::new(), suggest));
            }
            context.register_command(command.execute(commands::Pp { path: Vec::new() }), command_node.clone()).await;
        }

        context.register_event_handler::<api::PlayerJoinEvent, _>(events::Join, EventPriority::Lowest, false);
        context.register_event_handler::<api::PlayerLeaveEvent, _>(events::Leave, EventPriority::Lowest, false);
        context.register_event_handler::<api::PlayerChangeWorldEvent, _>(
            events::ChangeWorld,
            EventPriority::Lowest,
            false,
        );
        // `provider.refresh-seconds` is read at every run, so a reload changes it.
        api::scheduler::schedule_repeating_task(20, 20, events::tick);
        // The first run imports other sources and takes over the attachments
        // (not in on_load: other plugins answer only after their load). Every
        // second, the pass itself decides when it is due.
        api::scheduler::schedule_repeating_task(1, 20, import::tick);

        // Players already online (a reload of the plugin): the first import
        // pass checks the whole catalog on them, so attachments an earlier
        // run left go (R32).
        let server = context.get_server();
        for player in server.get_all_players() {
            events::track(&server, &player).await;
        }

        context.register_event_handler::<api::PlayerCommandPreprocessEvent, _>(
            events::AliasGuard { check_event },
            EventPriority::Highest,
            true,
        );
        if check_event {
            context.register_event_handler::<api::PlayerPermissionCheckEvent, _>(
                events::Check,
                EventPriority::Highest,
                true,
            );
            api::warn(
                "PumboPerms: provider.check-event is on. Pumpkin 0.2.0 can hang with it (plugin hot reload with players online, many permission checks at once); use it only for testing. Command lists are not resent after changes in this mode.",
            );
        }
        api::info(&summary);
        Ok(())
    }

    async fn on_unload(&self, context: Context) -> Result<(), String> {
        // Take back what was set (unset does not call back into plugins);
        // command lists are not resent here.
        let pushed = state::with(|rt| std::mem::take(&mut rt.pushed)).unwrap_or_default();
        let server = context.get_server();
        for (uuid, nodes) in pushed {
            if let Some(player) = api::parse_uuid(&uuid).and_then(|id| server.get_player_by_uuid(id)) {
                for node in nodes.keys() {
                    player.unset_permission(node);
                }
            }
        }
        // Closing the database lets a new instance open it (plugin reload).
        state::uninstall();
        set_server(None);
        Ok(())
    }

    async fn handle_ipc_message(&self, _sender: String, message: Vec<u8>) -> Result<Vec<u8>, String> {
        let now = now_ms();
        // PumpkinPIE asks from inside its own handler: the answer comes from
        // memory, before anything here calls the host.
        if let Some(req) = crate::pie::request(&message) {
            return Ok(pie::answer(&req, now).await);
        }
        // Every entry looks at expired nodes: the periodic task may be frozen.
        if let Some(server) = server() {
            let result = state::with(|rt| (rt.due_expiry(now), rt.resend()));
            state::flush_logs();
            if let Some((plans, resend)) = result {
                push::apply_plans(&server, None, plans, resend).await;
            }
        }
        if state::passive() {
            // From what the proxy decided, without the state, so `hello` from
            // PumboBridge never finds it busy. The bridge is asked first.
            let info = match state::passive_uuid(&message) {
                Some(uuid) => from_bridge(&uuid).await,
                None => None,
            };
            let has = |_: &str, node: &str| state::proxy_decision(info.as_deref()?, node);
            return Ok(state::passive_reply(&message, has, |_| bridge_data(info.as_deref()?)));
        }
        state::with(|rt| state::ipc_reply(&message, Some(&mut rt.engine), now))
            .unwrap_or_else(|| state::ipc_reply(&message, None, now))
    }
}

/// PumboBridge's `player-info` answer for a player.
async fn from_bridge(uuid: &str) -> Option<Vec<u8>> {
    let msg = serde_json::json!({"op": "player-info", "uuid": uuid}).to_string();
    import::send(import::BRIDGE, msg.as_bytes()).await
}

/// What PumboBridge carries from the proxy for a player (`perm-set.info`),
/// from its `player-info` answer.
fn bridge_data(player_info: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(player_info).ok()?;
    Some(v.get("data")?.as_str()?.to_string())
}

/// [`bridge_data`] for a player, asked now.
async fn player_info(uuid: &str) -> Option<String> {
    bridge_data(&from_bridge(uuid).await?)
}

pumpkin_plugin_api::register_plugin!(PumboPerms);
