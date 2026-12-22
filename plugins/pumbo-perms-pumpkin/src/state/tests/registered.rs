//! The nodes other plugins register in Pumpkin.

use super::*;

const REGIONS: [&str; 3] = ["regions:use", "regions:bypass", "regions:region.claim"];

fn listed(nodes: &[&str]) -> Vec<String> {
    nodes.iter().map(|n| n.to_string()).collect()
}

/// Steve online with `*` through `vip`, after the first pass.
fn with_everything() -> Rt {
    let mut rt = rt();
    rt.ready = true;
    give(&mut rt, "vip", "*", None);
    join(&mut rt, U, 0);
    rt
}

#[test]
fn nodes_of_a_plugin_loaded_later_reach_online_players() {
    let mut rt = with_everything();
    assert!(!rt.pushed[U].contains_key("regions:*"));
    assert!(rt.register(listed(&REGIONS)));
    let plans = rt.plan_all(0);
    let ops = ops(&mut rt, plans, U);
    for node in REGIONS.iter().chain(&["regions:*"]) {
        assert!(ops.contains(&Op::Set(node.to_string(), true)), "{node} not in {ops:?}");
    }
    assert!(!rt.register(listed(&REGIONS)), "the same list changes nothing");
    assert!(rt.plan_all(0).is_empty());
}

#[test]
fn nodes_of_an_unloaded_plugin_go_from_players_and_the_database() {
    let mut rt = with_everything();
    rt.register(listed(&REGIONS));
    let plans = rt.plan_all(0);
    rt.applied(plans);
    assert!(rt.engine.store().unwrap().host_nodes().unwrap().contains("regions:bypass"));
    // Its other nodes went with an update of the plugin, then the plugin itself.
    assert!(rt.register(listed(&["regions:use"])));
    let plans = rt.plan_all(0);
    assert_eq!(ops(&mut rt, plans, U), [Op::Unset("regions:bypass".into()), Op::Unset("regions:region.claim".into())]);
    assert!(rt.register(Vec::new()));
    let plans = rt.plan_all(0);
    assert_eq!(ops(&mut rt, plans, U), [Op::Unset("regions:*".into()), Op::Unset("regions:use".into())]);
    assert!(!rt.engine.store().unwrap().host_nodes().unwrap().iter().any(|n| n.starts_with("regions:")));
}

#[test]
fn a_node_in_the_data_stays_when_its_plugin_goes() {
    let mut rt = rt();
    rt.ready = true;
    give(&mut rt, "vip", "regions:region.claim", None);
    rt.register(listed(&REGIONS));
    assert!(join(&mut rt, U, 0).contains(&Op::Set("regions:region.claim".into(), true)));
    rt.register(Vec::new());
    assert!(rt.plan_all(0).is_empty());
}

#[test]
fn players_without_a_decision_keep_the_defaults_of_the_plugin() {
    let mut rt = rt();
    rt.ready = true;
    rt.register(listed(&REGIONS));
    for (uuid, op_level) in [(U, 0), ("00000000-0000-0000-0000-000000000002", 4)] {
        let plans = rt.join(uuid, Online { op_level, ..steve() }, 0);
        let set = ops(&mut rt, plans, uuid);
        assert!(!set.iter().any(|op| matches!(op, Op::Set(n, _) if n.starts_with("regions:"))), "{set:?}");
    }
}

#[test]
fn list_read_before_the_first_pass_and_kept_over_a_new_database() {
    let mut rt = rt();
    give(&mut rt, "vip", "*", None);
    join(&mut rt, U, 0);
    // From an earlier run; Steve may still have it on the host.
    rt.engine.store().unwrap().add_host_nodes(vec![&"gone:node".to_string()]).unwrap();
    rt.register(listed(&REGIONS));
    let (first, plans, _) = rt.import_pass(Vec::new(), None, 0);
    let set = ops(&mut rt, plans, U);
    assert!(first && set.contains(&Op::Set("regions:*".into(), true)), "{set:?}");
    assert!(rt.catalog.nodes().contains("regions:bypass"), "the first pass forgets only old nodes");
    // The database is read again: the list is not part of it.
    rt.lock = None;
    rt.engine.close("held".into());
    rt.retry_database(LOCK_RETRY_MS, |_| {
        let path = std::env::temp_dir().join(format!("pumbo-perms-pumpkin-registered-{}.redb", std::process::id()));
        let lock = DbLock::acquire(&path, LOCK_RETRY_MS).map_err(|e| e.to_string())?;
        Ok((lock, Engine::in_memory(Config::default().core(), Lang::load(&crate::BUNDLES, "en", None).0)))
    });
    assert!(rt.lock.is_some() && rt.engine.registered.len() == REGIONS.len());
}

#[test]
fn too_long_a_list_is_cut_with_one_warning() {
    let mut rt = rt();
    rt.ready = true;
    let many: Vec<String> = (0..20_000).map(|n| format!("regions:info.n{n}")).collect();
    assert!(rt.register(many.clone()));
    assert!(!rt.register(many));
    assert_eq!(rt.engine.registered.len(), pumbo_perms_core::host::MAX_REGISTERED);
    assert_eq!(rt.logs.iter().filter(|(_, l)| l.contains("8000 permissions")).count(), 1, "{:?}", rt.logs);
}

fn grant(rt: &mut Rt, uuid: &str, node: &str) {
    rt.engine.perms.edit_user(uuid, "", |d| {
        d.set_permission(pumbo_perms_core::model::PermNode {
            node: node.into(),
            value: true,
            context: pumbo_perms_core::context::Contexts::global(),
            expiry: None,
        })
    });
}

/// 100 players online, one in five with `*`, and 8000 registered nodes, the
/// most that are kept: the list read again, and a change of it.
#[test]
#[ignore = "release benchmark"]
fn registered_scale() {
    let mut rt = rt();
    rt.ready = true;
    let online: Vec<String> = (0..100).map(|k| format!("00000000-0000-4000-9000-{k:012}")).collect();
    for (k, uuid) in online.iter().enumerate() {
        grant(&mut rt, uuid, if k % 5 == 0 { "*" } else { "minecraft:command.give" });
        let plans = rt.join(uuid, steve(), 0);
        rt.applied(plans);
    }
    let mut nodes: Vec<String> = (0..7999).map(|n| format!("regions:info.n{n}")).collect();
    let timed = |what: &str, f: &mut dyn FnMut()| {
        let start = std::time::Instant::now();
        f();
        println!("{what}: {:?}", start.elapsed());
        start.elapsed()
    };
    timed("8000 new nodes read", &mut || assert!(rt.register(nodes.clone())));
    let first = timed("and planned for 100 players", &mut || {
        let plans = rt.plan_all(0);
        rt.applied(plans);
    });
    let same = timed("the same list again", &mut || assert!(!rt.register(nodes.clone())));
    nodes.push("regions:info.last".into());
    let one = timed("one more node, 100 players planned", &mut || {
        assert!(rt.register(nodes.clone()));
        assert_eq!(rt.plan_all(0).len(), online.len() / 5);
    });
    let who = pumbo_perms_core::command::Who::console();
    let args = ["user", "P1", "permission", "set", "regions:info.n79"].map(String::from);
    timed("Tab", &mut || assert!(!pumbo_perms_core::command::complete(&mut rt.engine, &who, &args, &[], 0).is_empty()));
    // Staff limits on, and not one of the 8000 may be passed.
    rt.engine.cfg.limits.argument_permissions = true;
    let mod_ = pumbo_perms_core::command::Who::player("P1", &online[1], 0, "world");
    for right in ["set", "set.minecraft:command.give"] {
        grant(&mut rt, &online[1], &format!("pumbo.perms.user.permission.{right}"));
    }
    let args = ["user", "P1", "permission", "set", "regions:"].map(String::from);
    let limited = timed("Tab with staff limits", &mut || {
        assert!(pumbo_perms_core::command::complete(&mut rt.engine, &mod_, &args, &[], 0).is_empty());
    });
    let ms = std::time::Duration::from_millis;
    assert!(limited < ms(50), "{limited:?}");
    assert!(same < ms(20) && first < ms(1000) && one < ms(1000), "{first:?} {same:?} {one:?}");
}
