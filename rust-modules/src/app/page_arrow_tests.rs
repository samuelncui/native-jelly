//! The arrow keys on the pages without the tab bar that are opened from a page with it.

use super::*;
use super::test_support::tick;
use crate::catalog::collections::CollectionRef;
use crate::catalog::ServerId;

fn movies() -> Vec<crate::catalog_fetch::PmsMovie> {
    (0..9).map(|i| crate::catalog_fetch::PmsMovie {
        rk: format!("7000{i}"), title: format!("Film {i}"), ..Default::default() }).collect()
}

/// Opens `page` from the Library, lets `land` install its titles, and walks Down, Right and Up.
fn arrows_walk(page: AppArg, land: impl Fn(&mut Bridge)) {
    use nj_machine::machine::Key;
    let _guard = nj_base::testlock::serial();
    let mut d = Dispatcher::<AppHost>::new();
    let mut rig = Bridge::for_test(|| 0);
    let mut n = 0u32;
    show_page(&mut d, AppArg::Library);
    for _ in 0..4 { frame(&mut d, &mut rig, tick(n), vec![]); n += 1; }
    nav_push(&mut d, page);
    for _ in 0..3 { frame(&mut d, &mut rig, tick(n), vec![]); n += 1; }
    land(&mut rig);
    for _ in 0..30 { frame(&mut d, &mut rig, tick(n), vec![]); n += 1; }
    let landed = d.focus();
    let mut walk = vec![landed.map(|k| k.elem)];
    for key in [Key::Down, Key::Right, Key::Up] {
        let now = tick(n);
        frame(&mut d, &mut rig, now, crate::app::bridge::script_key(key, now)); n += 1;
        for _ in 0..20 { frame(&mut d, &mut rig, tick(n), vec![]); n += 1; }
        walk.push(d.focus().map(|k| k.elem));
    }
    assert!(landed.is_some_and(|key| key.elem < crate::ui::dispatch::STRIP_BASE),
        "the landed page has one of its own elements focused, not a pill of a bar it does not wear: {landed:?}");
    let distinct: std::collections::BTreeSet<_> = walk.iter().collect();
    assert!(distinct.len() >= 3, "the arrows move the focus: {walk:?}");
}

#[test]
fn the_arrows_walk_a_collections_titles() {
    arrows_walk(AppArg::Content(ContentArg::Collection(CollectionRef::by_rk(ServerId::UNSET, "50001", 1, "Saga"))),
        |rig| rig.stores.collection.install_for_test(movies(), crate::collection::CollectionStatus::Ready));
}

#[test]
fn the_arrows_walk_a_persons_titles() {
    arrows_walk(AppArg::Content(ContentArg::Person { sid: ServerId::UNSET, key: "person-9".into(),
        guid: String::new(), name: "Someone".into(), thumb: String::new() }),
        |rig| rig.stores.person.install_for_test(movies(), vec![]));
}
