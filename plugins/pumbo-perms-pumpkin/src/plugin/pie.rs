//! Registering the `pumboperms` placeholders with PumpkinPIE, and answering
//! its requests ([`crate::pie`]).

use std::sync::Mutex;

use crate::pie::{self, Next, PieState, Request};

use super::{api, import, state};

/// Outside the state, so registering never finds it busy. A `static`:
/// thread-locals do not outlive a call.
static PIE: Mutex<Option<PieState>> = Mutex::new(None);

/// Runs `f` on what PumboPerms knows about PumpkinPIE; `None` when it is taken.
fn with_pie<R>(f: impl FnOnce(&mut PieState) -> R) -> Option<R> {
    PIE.try_lock().ok().map(|mut p| f(p.get_or_insert_with(PieState::default)))
}

/// From the periodic task, before anything else: a ping when one is due and
/// the registration after an answer in protocol 0. At most two messages, and
/// none from loading, unloading or an answer to PumpkinPIE.
pub async fn tick(now: u64) {
    if !with_pie(|p| p.due(now)).unwrap_or(false) {
        return;
    }
    let pong = pie::heard(import::send(pie::PROVIDER, &pie::ping()).await.as_deref());
    if step(now, pong) == Next::Register {
        let reply = pie::heard(import::send(pie::PROVIDER, &pie::register()).await.as_deref());
        step(now, reply);
    }
}

fn step(now: u64, heard: pie::Heard) -> Next {
    let Some((next, line)) = with_pie(|p| p.step(now, heard)) else { return Next::Wait };
    match line {
        Some((true, line)) => api::warn(&line),
        Some((false, line)) => api::info(&line),
        None => {}
    }
    next
}

/// The answer to PumpkinPIE's `on_request`, from memory. While the proxy
/// rules, the values come from PumboBridge, which is the one other plugin
/// this asks; never PumpkinPIE, whose handler is waiting for this answer.
pub async fn answer(req: &Request, now: u64) -> Vec<u8> {
    if state::passive() {
        // PumboBridge is asked about the player first, with the state released.
        let viewer = req.wanted().and(req.viewer.as_deref());
        let online = viewer.and_then(|v| state::with(|rt| rt.online_named(v)).flatten());
        let info = match online {
            Some((uuid, _)) => super::player_info(&uuid).await,
            None => None,
        };
        return state::Rt::pie_passive_reply(req, |_| info);
    }
    state::Rt::pie_reply(req, now)
}
