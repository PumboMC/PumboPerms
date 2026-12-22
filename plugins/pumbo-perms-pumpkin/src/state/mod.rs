//! The plugin state, reachable from every handler, and the decisions the
//! handlers make on it. Plain Rust: the event handlers in `plugin/` only read
//! the host, call these methods and apply the result, so the logic is tested
//! natively.
//!
//! A handler takes what it needs from the host first, decides inside [`with`]
//! and calls the host only after the state is released. [`with`] takes a plain
//! closure, so the state is never held across an `.await`: while a handler
//! waits for the host, Pumpkin can run another handler of this plugin (a
//! permission check the call caused, a message from another plugin), and that
//! one finds the state free. The state can change during such a wait, so a
//! handler reads it again after every `.await`.
//!
//! The state lives in `static`s, not in `thread_local!`: on wasm32-wasip3 every
//! call into the plugin runs as a task of its own with fresh thread-locals. Its
//! lock is only tried, never waited for (waiting would stop the whole plugin):
//! a call that finds it taken gets `None` and answers as when the plugin is busy.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use pumbo_common::lang::Lang;
use pumbo_common::store::DbLock;
use pumbo_perms_core::engine::Engine;
use pumbo_perms_core::host::{self, Catalog, Op};

use crate::config::Config;

mod import;
mod ipc;
mod players;

pub use import::{Answer, Bridge, BridgeMode, HOLD_MS, PASS_MS, Step, decide_import, export_answer, perms_mode};
pub use ipc::{SenderKind, ipc_reply, passive_reply, passive_uuid, proxy_decision, who_for};

/// What is known about an online player.
#[derive(Debug, Clone)]
pub struct Online {
    pub name: String,
    pub world: String,
    pub op_level: u8,
}

/// Host changes for one online player and what it has once they are applied
/// ([`Rt::applied`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub uuid: String,
    pub ops: Vec<Op>,
    pub wanted: HashMap<String, bool>,
}

pub struct Rt {
    pub dir: String,
    pub cfg: Config,
    pub engine: Engine,
    pub catalog: Catalog,
    pub online: HashMap<String, Online>,
    /// What is set on the host per online player. Pumpkin keeps attachments
    /// after a player leaves, so leaving takes them off and forgets them.
    pub pushed: HashMap<String, HashMap<String, bool>>,
    /// Whether the permission check event is answered (fixed at load).
    pub check_event: bool,
    /// `defaults.op-level` of the nodes registered in Pumpkin at load.
    pub registered_op_level: u8,
    /// When the periodic refresh last ran (ms).
    pub last_refresh: u64,
    /// Permission checks answered from memory (check-event mode).
    pub answered: u64,
    /// Log lines collected inside [`with`], written after it (true: a warning).
    pub logs: Vec<(bool, String)>,
    /// Error lines collected inside [`with`], written after it.
    pub errors: Vec<String>,
    /// The first import pass is done and the bridge released the
    /// attachments: from now on this plugin writes them (spec §5.3).
    pub ready: bool,
    /// A source answered "pending": ask again until this time (ms).
    pub waiting_until: Option<u64>,
    /// Wildcards last left out per player ([`host::hidden`]), logged once.
    pub hidden: HashMap<String, Vec<(String, String)>>,
    /// When the periodic import pass runs next (ms).
    pub next_pass: u64,
    /// Since when the first pass waits for a live export from PumboBridge,
    /// and whether that was logged.
    pub holding: Option<(u64, bool)>,
    /// `perms.redb.lock`: `None` while another instance holds the database
    /// (the engine is broken then). After the engine, so the database closes
    /// before the lock goes.
    pub lock: Option<DbLock>,
    /// When the lock was last refreshed, or the database last tried again (ms).
    pub lock_refreshed: u64,
    pub retried: u64,
    /// The nodes ever set on the host as the database lists them, read once.
    stored: Option<BTreeSet<String>>,
    /// When each online player last got its command list again (ms), and
    /// who waits for the next one ([`RESEND_MS`]).
    resent: HashMap<String, u64>,
    resend_waiting: BTreeSet<String>,
}

/// A player gets its command list again at most this often (20 ticks);
/// changes in between go out together.
pub const RESEND_MS: u64 = 1000;

/// The lock is refreshed at most this often; [`DbLock`] counts one not
/// refreshed for 30 s as stale.
pub const LOCK_REFRESH_MS: u64 = 10_000;
/// A database held by another instance is tried again this often.
pub const LOCK_RETRY_MS: u64 = 10_000;
/// A database that cannot be read is read again this often.
pub const READ_RETRY_MS: u64 = 60_000;

impl Rt {
    pub fn new(dir: String, cfg: Config, engine: Engine, check_event: bool) -> Self {
        Self::with_lock(dir, cfg, engine, check_event, None, 0)
    }

    /// [`Rt::new`] with the database lock taken at `now` (`None`: refused).
    pub fn with_lock(
        dir: String,
        cfg: Config,
        engine: Engine,
        check_event: bool,
        lock: Option<DbLock>,
        now: u64,
    ) -> Self {
        let mut rt = Self {
            dir,
            registered_op_level: cfg.defaults.op_level,
            last_refresh: 0,
            cfg,
            engine,
            catalog: Catalog::pumpkin(),
            online: HashMap::new(),
            pushed: HashMap::new(),
            check_event,
            answered: 0,
            logs: Vec::new(),
            ready: false,
            waiting_until: None,
            hidden: HashMap::new(),
            next_pass: 0,
            holding: None,
            lock,
            lock_refreshed: now,
            retried: now,
            errors: Vec::new(),
            stored: None,
            resent: HashMap::new(),
            resend_waiting: BTreeSet::new(),
        };
        rt.refresh_catalog();
        rt
    }

    /// Keeps the database lock fresh, at most every [`LOCK_REFRESH_MS`]. Every
    /// entry into the plugin calls this, so `/tick freeze` does not let the
    /// lock go stale while players use commands. A lock another instance took
    /// over stops all changes here.
    pub fn refresh_lock(&mut self, now: u64) {
        if now.saturating_sub(self.lock_refreshed) < LOCK_REFRESH_MS {
            return;
        }
        let Some(lock) = &self.lock else { return };
        self.lock_refreshed = now;
        if let Err(e) = lock.refresh(now) {
            self.lock = None;
            self.engine.close(e.to_string());
            self.error(format!("PumboPerms: {e}; changes are refused until it lets the database go"));
        }
    }

    /// From the periodic task: the database again after a failure. Without
    /// the lock (another instance had it) every [`LOCK_RETRY_MS`]: `open`
    /// opens it once the lock is free. A database that could not be read,
    /// every [`READ_RETRY_MS`]. Returns the host changes once it opened.
    pub fn retry_database(
        &mut self,
        now: u64,
        open: impl FnOnce(&Engine) -> Result<(DbLock, Engine), String>,
    ) -> Vec<Plan> {
        if self.engine.broken.is_none() {
            return Vec::new();
        }
        let wait = if self.lock.is_none() { LOCK_RETRY_MS } else { READ_RETRY_MS };
        if now.saturating_sub(self.retried) < wait {
            return Vec::new();
        }
        self.retried = now;
        if self.lock.is_some() && self.engine.store().is_some() {
            if self.engine.retry_open() {
                self.logs.push((false, "PumboPerms: the database can be read again; changes work again".into()));
                return self.plan_all(now);
            }
            let why = self.engine.broken.clone().unwrap_or_default();
            self.error(format!("PumboPerms: the database is not available, changes are refused: {why}"));
            return Vec::new();
        }
        // The file did not open under this lock: open it again, lock and all.
        self.lock = None;
        match open(&self.engine) {
            Ok((lock, engine)) => {
                self.lock = Some(lock);
                self.lock_refreshed = now;
                let registered = std::mem::take(&mut self.engine.registered);
                self.engine = engine;
                self.engine.registered = registered;
                for (uuid, o) in &self.online {
                    // As at a join; a name that is not saved is saved at the next one.
                    let _ = self.engine.seen(uuid, &o.name, false, now);
                }
                self.stored = None;
                if self.engine.broken.is_none() {
                    self.logs.push((false, "PumboPerms: the database is open now".into()));
                }
                self.refresh_catalog();
                self.plan_all(now)
            }
            Err(e) => {
                self.warn(format!("PumboPerms: {e}"));
                Vec::new()
            }
        }
    }

    pub fn error(&mut self, msg: String) {
        self.errors.push(msg);
    }

    pub fn lang(&self) -> &Lang {
        &self.engine.lang
    }

    pub fn warn(&mut self, msg: String) {
        self.logs.push((true, msg));
    }

    /// Whether to resend command lists after a change. Never in check-event
    /// mode: the resend (`set-permission-level`) makes Pumpkin check every
    /// command node from a pumping import, and a check handed back to this
    /// plugin before the host is ready for it hangs the server for good
    /// (Pumpkin 0.2.0 and 0.1.0-dev).
    pub fn resend(&self) -> bool {
        self.cfg.provider.resend_commands && !self.check_event
    }

    /// Rebuilds the list of nodes set on the host and remembers new ones in the
    /// database (so that they can be unset after a restart of the plugin).
    /// Returns whether the list changed.
    pub fn refresh_catalog(&mut self) -> bool {
        let Some(store) = self.engine.store() else {
            return self.catalog.refresh(&self.engine, own_host_nodes());
        };
        if self.stored.is_none() {
            match store.host_nodes() {
                Ok(nodes) => self.stored = Some(nodes),
                Err(e) => self.logs.push((true, format!("PumboPerms: cannot read the node list: {e}"))),
            }
        }
        // Unread list: empty for this refresh only, read again next time.
        let mut once = BTreeSet::new();
        let stored = self.stored.as_mut().unwrap_or(&mut once);
        let changed = self.catalog.refresh(&self.engine, own_host_nodes().into_iter().chain(stored.iter().cloned()));
        let new: Vec<String> = self.catalog.nodes().iter().filter(|n| !stored.contains(*n)).cloned().collect();
        match store.add_host_nodes(&new) {
            Ok(()) => stored.extend(new),
            Err(e) => self.logs.push((true, format!("PumboPerms: cannot save the node list: {e}"))),
        }
        changed
    }

    /// Pumpkin's registry as read now, with the nodes of every plugin loaded
    /// ([`host::registered`]): keeps the list and rebuilds the catalog. Returns
    /// whether it changed; then every online player needs a new plan.
    pub fn register(&mut self, nodes: Vec<String>) -> bool {
        let nodes = host::registered(nodes, &self.engine.registered);
        if nodes == self.engine.registered {
            return false;
        }
        if nodes.len() == host::MAX_REGISTERED {
            self.warn(format!(
                "PumboPerms: plugins registered more than {} permissions; the rest get no Tab completion and only wildcards of their namespace reach them",
                host::MAX_REGISTERED
            ));
        }
        let gone = !self.engine.registered.is_subset(&nodes);
        self.engine.registered = nodes;
        self.refresh_catalog();
        // The plan takes the values of unloaded plugins off the online players:
        // it knows what each of them has.
        if gone && self.ready && !passive() {
            self.forget_old_nodes();
        }
        true
    }

    /// After the first pass took them off the online players: forgets the
    /// nodes neither the data nor Pumpkin's registry has any more.
    fn forget_old_nodes(&mut self) {
        let mut fresh = Catalog::pumpkin();
        fresh.refresh(&self.engine, own_host_nodes());
        let (Some(store), Some(stored)) = (self.engine.store(), self.stored.as_mut()) else { return };
        let old: Vec<String> = stored.iter().filter(|n| !fresh.nodes().contains(*n)).cloned().collect();
        match store.remove_host_nodes(&old) {
            Ok(()) => {
                for n in &old {
                    stored.remove(n);
                }
                self.catalog = fresh;
            }
            Err(e) => self.logs.push((true, format!("PumboPerms: cannot save the node list: {e}"))),
        }
    }

    /// After a change of the data: the node list again and the host changes
    /// for the online players the change can reach (all of them when the
    /// list changed).
    pub fn after_change(&mut self, now: u64) -> Vec<Plan> {
        let everyone = self.refresh_catalog();
        let online: Vec<String> = self.online.keys().cloned().collect();
        let affected: Vec<&str> = self.engine.take_affected(online.iter().map(String::as_str));
        let uuids: Vec<String> =
            online.iter().filter(|u| everyone || affected.contains(&u.as_str())).cloned().collect();
        uuids.into_iter().filter_map(|u| self.plan_player(&u, now)).collect()
    }
}

/// `pumboperms:*` nodes of every `/pp` action, in host form.
fn own_host_nodes() -> Vec<String> {
    pumbo_perms_core::command::own_nodes().iter().map(|n| pumbo_perms_core::node::host_form(n)).collect()
}

#[cfg(not(test))]
static RT: Mutex<Option<Rt>> = Mutex::new(None);
/// The proxy's PumboPerms rules the network (PumboPerms spec §16): this
/// plugin writes no attachments and PumboBridge does. Outside the state, so
/// that `hello` from the bridge never finds it busy.
#[cfg(not(test))]
static PASSIVE: AtomicBool = AtomicBool::new(false);

// Native tests run in parallel threads: each test gets a state of its own.
#[cfg(test)]
thread_local! {
    static RT: Mutex<Option<Rt>> = const { Mutex::new(None) };
    static PASSIVE: AtomicBool = const { AtomicBool::new(false) };
}

/// Runs `f` on the state and the passive flag (in a test, those of its thread).
fn cells<R>(f: impl FnOnce(&Mutex<Option<Rt>>, &AtomicBool) -> R) -> R {
    #[cfg(not(test))]
    return f(&RT, &PASSIVE);
    #[cfg(test)]
    RT.with(|rt| PASSIVE.with(|passive| f(rt, passive)))
}

pub fn passive() -> bool {
    cells(|_, p| p.load(Ordering::Relaxed))
}

/// Sets the mode; true when it changed.
pub fn set_passive(on: bool) -> bool {
    cells(|_, p| p.swap(on, Ordering::Relaxed)) != on
}

pub fn install(rt: Rt) {
    cells(|c, _| {
        if let Ok(mut g) = c.try_lock() {
            *g = Some(rt);
        }
    });
}

/// Drops the state (closes the database).
pub fn uninstall() {
    cells(|c, _| {
        if let Ok(mut g) = c.try_lock() {
            *g = None;
        }
    });
}

/// Runs `f` on the state; `None` when it is not loaded or taken.
pub fn with<R>(f: impl FnOnce(&mut Rt) -> R) -> Option<R> {
    cells(|c, _| c.try_lock().ok().and_then(|mut g| g.as_mut().map(f)))
}

#[cfg(test)]
mod tests;
