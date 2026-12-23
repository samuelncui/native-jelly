//! The collection shelf of a Jellyfin item, read through the whole page fetch from a loopback
//! server: which collection it shows, what it does when the server cannot say, and that no title
//! is on the page twice.

use super::test_support::*;
use super::*;
use crate::catalog::rendezvous_test_support::Rendezvous;

/// The GUID of the item written as one hex digit.
fn guid(c: char) -> String {
    c.to_string().repeat(32)
}

fn key(c: char) -> String {
    crate::jf::ids::rating_key(&guid(c))
}

fn item(c: char, kind: &str) -> String {
    format!(r#"{{"Id":"{}","Name":"title {c}","Type":"{kind}","UserData":{{"Played":false}}}}"#, guid(c))
}

fn list(rows: &[String], total: usize) -> String {
    format!(r#"{{"Items":[{}],"TotalRecordCount":{total}}}"#, rows.join(","))
}

fn films(of: &str) -> String {
    list(&of.chars().map(|c| item(c, "Movie")).collect::<Vec<_>>(), of.len())
}

/// Collections as `(guid digit, SortName)`.
fn boxes(of: &[(char, &str)]) -> String {
    let rows: Vec<String> = of.iter()
        .map(|(c, sort)| format!(r#"{{"Id":"{}","Name":"set {c}","SortName":"{sort}","Type":"BoxSet","ChildCount":9}}"#, guid(*c)))
        .collect();
    list(&rows, of.len())
}

/// The item page of film `1`, whose similar titles are `2` and `7`.
fn page(path: &str) -> String {
    if path.starts_with(&format!("/Items/{}?", guid('1'))) {
        return item('1', "Movie");
    }
    if path.contains("/Similar") {
        return films("27");
    }
    list(&[], 0)
}

fn members_of(path: &str, c: char) -> bool {
    path.starts_with("/Items?") && path.contains(&format!("ParentId={}", guid(c)))
}

/// A server of its own in an empty registry: the registry is the whole suite's and holds sixteen.
fn serve(pairs: &'static [(&'static str, &'static str)], answer: fn(&str) -> String) -> Rendezvous {
    assert!(nj_net::net::global_init());
    crate::catalog::reset_servers_for_test();
    Rendezvous::start(pairs, answer)
}

fn fetch(answer: fn(&str) -> String) -> (Detail, Rendezvous) {
    let server = serve(&[], answer);
    let d = fetch_full(server.sid, &key('1'), None, &|_| {}).expect("the item loads");
    (d, server)
}

fn keys(rows: &[Related]) -> Vec<String> {
    rows.iter().map(|m| m.rk.clone()).collect()
}

fn asked(server: &Rendezvous, what: impl Fn(&str) -> bool) -> usize {
    server.seen().iter().filter(|p| what(p)).count()
}

fn member_reads(server: &Rendezvous) -> usize {
    asked(server, |p| p.starts_with("/Items?") && p.contains("ParentId="))
}

#[test]
fn a_member_gets_its_collection_by_key_with_the_listings_total() {
    let _g = nj_base::testlock::serial();
    fn answer(path: &str) -> String {
        if path.contains("/Collections") { return boxes(&[('a', "set a")]); }
        if members_of(path, 'a') { return list(&["1", "2", "3"].map(|c| item(c.chars().next().unwrap(), "Movie")), 30); }
        page(path)
    }
    let (d, server) = fetch(answer);
    let shelf = d.collection.as_ref().expect("a shelf");
    assert_eq!((shelf.title.as_str(), shelf.count), ("set a", 30), "the total, not the collection's own ChildCount");
    assert_eq!(keys(&shelf.members), ["1", "2", "3"].map(|c| key(c.chars().next().unwrap())), "the listing's order, the item included");
    let link = shelf.link(d.sid);
    assert_eq!((link.sid, link.rk, link.name.as_str()), (server.sid, key('a'), "set a"));
    assert_eq!(keys(&d.related), [key('7')], "a member is not also a similar title");
    assert_eq!((asked(&server, |p| p.contains("/Collections")), member_reads(&server)), (1, 1));

    // Its members are ordinary tiles: a watched mark set from the page reaches them.
    let sid = d.sid;
    set_current_for_test(test_state(), Some(d));
    assert!(set_watched_local(test_state(), sid, &key('3'), true));
    let members = &current(test_state()).unwrap().collection.as_ref().unwrap().members;
    assert!(members[2].watched && !members[1].watched);
    clear(test_state(), test_adapter());
}

#[test]
fn a_series_in_a_mixed_collection_gets_the_shelf_too() {
    let _g = nj_base::testlock::serial();
    fn answer(path: &str) -> String {
        if path.starts_with(&format!("/Items/{}?", guid('1'))) { return item('1', "Series"); }
        if path.contains("/Collections") { return boxes(&[('a', "set a")]); }
        if members_of(path, 'a') { return list(&[item('1', "Series"), item('5', "Movie"), item('6', "Episode")], 3); }
        page(path)
    }
    let (d, _server) = fetch(answer);
    assert!(d.is_show);
    assert_eq!(keys(&d.collection.expect("a shelf").members), ['1', '5', '6'].map(key));
}

#[test]
fn an_item_in_no_collection_costs_one_request_and_shows_no_shelf() {
    let _g = nj_base::testlock::serial();
    let (d, server) = fetch(page);
    assert!(d.collection.is_none());
    assert_eq!(keys(&d.related), ['2', '7'].map(key));
    assert_eq!((asked(&server, |p| p.contains("/Collections")), member_reads(&server)), (1, 0));
}

/// Several collections: the first by name that has another title, whatever order they arrive in.
#[test]
fn of_several_collections_the_first_by_name_with_company_is_shown() {
    let _g = nj_base::testlock::serial();
    fn answer(path: &str) -> String {
        if path.contains("/Collections") { return boxes(&[('a', "gamma"), ('b', "beta"), ('c', "alpha")]); }
        if members_of(path, 'a') { return films("15"); }
        if members_of(path, 'b') { return films("14"); }
        if members_of(path, 'c') { return films("1"); }
        page(path)
    }
    let (d, server) = fetch(answer);
    let shelf = d.collection.expect("a shelf");
    assert_eq!((shelf.rk, shelf.count), (key('b'), 2));
    assert_eq!(member_reads(&server), 2, "gamma is not read once beta has answered");
}

#[test]
fn a_title_alone_in_many_collections_stops_at_the_bound() {
    let _g = nj_base::testlock::serial();
    fn answer(path: &str) -> String {
        if path.contains("/Collections") { return boxes(&[('a', "a"), ('b', "b"), ('c', "c"), ('d', "d"), ('e', "e")]); }
        if path.starts_with("/Items?") && path.contains("ParentId=") { return films("1"); }
        page(path)
    }
    let (d, server) = fetch(answer);
    assert!(d.collection.is_none(), "the page's own poster alone is no shelf");
    assert_eq!(member_reads(&server), COLLECTIONS_READ);
}

/// An older server has no such route (404), and a read can fail: the rest of the page is whole and
/// nothing is asked again.
#[test]
fn a_missing_route_or_a_failed_read_leaves_the_page_without_a_shelf() {
    let _g = nj_base::testlock::serial();
    fn older(path: &str) -> String {
        if path.contains("/Collections") { String::new() } else { page(path) }
    }
    fn unreadable(path: &str) -> String {
        if path.contains("/Collections") { "not json".into() } else { page(path) }
    }
    fn no_members(path: &str) -> String {
        if path.contains("/Collections") { return boxes(&[('a', "a"), ('b', "b")]); }
        if path.starts_with("/Items?") && path.contains("ParentId=") { return "not json".into(); }
        page(path)
    }
    for (answer, reads) in [(older as fn(&str) -> String, 0), (unreadable, 0), (no_members, 1)] {
        let (d, server) = fetch(answer);
        assert!(d.collection.is_none());
        assert_eq!(keys(&d.related), ['2', '7'].map(key));
        assert_eq!((asked(&server, |p| p.contains("/Collections")), member_reads(&server)), (1, reads));
    }
}

/// Similar titles failing does not take the shelf with them.
#[test]
fn the_shelf_survives_a_refused_similar_list() {
    let _g = nj_base::testlock::serial();
    fn answer(path: &str) -> String {
        if path.contains("/Collections") { return boxes(&[('a', "a")]); }
        if members_of(path, 'a') { return films("12"); }
        if path.contains("/Similar") { return "not json".into(); }
        page(path)
    }
    let (d, _server) = fetch(answer);
    assert!(d.related.is_empty());
    assert_eq!(d.collection.expect("a shelf").members.len(), 2);
}

/// The collection is on the wire while the similar titles are. When it answers after them it lands
/// on the shown page, and the similar titles still leave its members out.
#[test]
fn a_late_collection_lands_on_the_page_and_similar_titles_leave_its_members_out() {
    let _g = nj_base::testlock::serial();
    fn answer(path: &str) -> String {
        if path.contains("/Collections") {
            std::thread::sleep(std::time::Duration::from_millis(150));
            return boxes(&[('a', "a")]);
        }
        if members_of(path, 'a') { return films("12"); }
        page(path)
    }
    let server = serve(&[("/Collections", "/Similar")], answer);
    let adapter = std::sync::Arc::new(MetadataAdapter::default());
    let mut state = MetadataState::default();
    request_detail(&state, &adapter, server.sid, &key('1'), None);
    assert!(!pump_detail(&mut state, &adapter) && state.current.is_none());
    adapter.run_held_detail_fetches_for_test();
    assert!(pump_detail(&mut state, &adapter));
    let d = state.current.as_ref().expect("the page");
    assert_eq!(d.collection.as_ref().expect("the shelf").members.len(), 2);
    assert_eq!(keys(&d.related), [key('7')]);
    assert!(!pump_detail(&mut state, &adapter), "nothing follows");
    assert_eq!(server.missed(), Vec::<String>::new());
}

/// The shelf does not wait for the similar titles either: those are held here until it has landed.
#[test]
fn the_shelf_lands_while_similar_titles_are_still_out() {
    let _g = nj_base::testlock::serial();
    fn answer(path: &str) -> String {
        if path.contains("/Collections") { return boxes(&[('a', "a")]); }
        if members_of(path, 'a') { return films("12"); }
        page(path)
    }
    let server = serve(&[("/Similar", "/shelf-landed")], answer);
    let d = fetch_full(server.sid, &key('1'), None, &|d| {
        if d.collection.is_some() {
            let jf = crate::catalog::client_for(server.sid).and_then(|c| c.jf()).expect("a Jellyfin client");
            let _: Option<serde_json::Value> = jf.get("/shelf-landed");
        }
    }).expect("the item loads");
    assert_eq!(server.missed(), Vec::<String>::new(), "the shelf waited: {:?}", server.seen());
    assert_eq!(keys(&d.related), [key('7')]);
}

/// A refresh that cannot read the collection keeps the shelf it had, and its members stay out of the
/// similar titles, which did answer.
#[test]
fn a_kept_shelf_still_keeps_its_members_out_of_the_similar_titles() {
    let _g = nj_base::testlock::serial();
    static REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    fn answer(path: &str) -> String {
        if path.contains("/Collections") {
            return if REFUSED.load(std::sync::atomic::Ordering::SeqCst) { "not json".into() } else { boxes(&[('a', "a")]) };
        }
        if members_of(path, 'a') { return films("12"); }
        page(path)
    }
    let server = serve(&[], answer);
    let (mut state, adapter) = (MetadataState::default(), std::sync::Arc::new(MetadataAdapter::default()));
    for refused in [false, true] {
        REFUSED.store(refused, std::sync::atomic::Ordering::SeqCst);
        request_detail(&state, &adapter, server.sid, &key('1'), None);
        adapter.run_held_detail_fetches_for_test();
        assert!(pump_detail(&mut state, &adapter));
        let d = state.current.as_ref().expect("the page");
        assert_eq!(d.collection.as_ref().expect("the shelf").members.len(), 2, "refused: {refused}");
        assert_eq!(keys(&d.related), [key('7')], "refused: {refused}");
    }
}

/// The suite shares sixteen registry slots: reading many pages here must not use them up.
#[test]
fn reading_many_pages_leaves_the_server_registry_room() {
    let _g = nj_base::testlock::serial();
    for _ in 0..=crate::catalog::MAX_SERVERS {
        fetch(page);
    }
}

/// `metadata::record` refuses a reply that does not re-serialize as it was recorded.
#[test]
fn a_shelf_recorded_before_it_had_a_key_round_trips() {
    let old = serde_json::json!({"title": "set a", "section": 1, "tag": 812, "members": [], "count": 2});
    let shelf: CollectionShelf = serde_json::from_value(old.clone()).expect("reads");
    assert_eq!(serde_json::to_value(shelf).expect("writes"), old);
}
