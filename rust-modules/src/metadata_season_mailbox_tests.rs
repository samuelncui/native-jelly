//! The season mailbox: landing races and cross-server guards on the season fetch pipeline.

use super::*;
#[allow(unused_imports)]
use super::test_support::*;

/// The whole season mailbox in one serial test — same shape and same reason as the detail one
/// above: the statics are global, so splitting this into parallel `#[test]`s would have them
/// racing each other rather than the code.
///
/// The FIRST block is the audit finding: `fetch_episodes` returned an empty Vec for BOTH "this
/// season has no episodes" and "the `/children` GET failed", and `pump_season` installed it
/// either way — so one transient PMS failure blanked a populated episode row, with no spinner
/// and no error, onto a tab that could then never be asked again. The blocks after it cover the
/// supersede / monotone / wrong-item guards this change rewrites; on their own they would pass
/// before and after, which is why they live inside the failing test rather than beside it.
#[test]
fn a_season_landing_only_installs_while_it_is_still_the_one_being_awaited() {
    let _serial = nj_base::testlock::serial();

    // A FAILED /children GET. It must not be mistaken for a season with no episodes.
    install_show("show-1", 0, &["s1e1", "s1e2"]);
    let (gen, prev) = begin_switch(1);
    assert_eq!(
        selected_tab(),
        1,
        "the tab flips optimistically while the fetch is in flight"
    );
    assert!(
        season_out(),
        "a season that was asked for reads as in flight"
    );
    land_season(test_adapter(), gen, SRV_A, "show-1".to_string(), 1, prev, None);
    assert!(!pump_season(test_state(), test_adapter()), "a failed fetch is not a new episode list");
    assert_eq!(
        listed_eps(),
        ["s1e1", "s1e2"],
        "the populated row survives the failure"
    );
    assert_eq!(
        selected_tab(),
        0,
        "the failed tab is released, so focusing it again refetches"
    );
    assert!(
        !season_out(),
        "the episode row must still come out of its loading state"
    );

    // A season that GENUINELY has no episodes is a SUCCESS: the row clears. This is why the
    // discriminant is an Option and not an `is_empty()` check — a "keep the old list whenever
    // the new one is empty" fix passes the block above and leaves THIS one showing the
    // previous season's episodes under the new season's tab.
    let (gen, prev) = begin_switch(1);
    land_season(test_adapter(), gen, SRV_A, "show-1".to_string(), 1, prev, Some(Vec::new()));
    assert!(
        pump_season(test_state(), test_adapter()),
        "an empty season is a successful fetch — the row did change"
    );
    assert!(
        listed_eps().is_empty(),
        "and the previous season's episodes are gone"
    );
    assert_eq!(
        selected_tab(),
        1,
        "the tab stays on the season that answered"
    );

    // the ordinary success path
    let (gen, prev) = begin_switch(0);
    land_season(test_adapter(), 
        gen,
        SRV_A,
        "show-1".to_string(),
        0,
        prev,
        Some(vec![episode("s1e1")]),
    );
    assert!(pump_season(test_state(), test_adapter()));
    assert_eq!(listed_eps(), ["s1e1"]);
    assert_eq!(selected_tab(), 0);

    // SUPERSEDED: a blocking `load_season_now`, or a new item's `request_detail`, bumps the
    // generation — the fetch that was in flight for the old tab is dropped, not applied.
    let (old, prev) = begin_switch(1);
    begin_detail_for_test(test_state(), test_adapter(), SRV_A, "show-1");
    land_season(test_adapter(), 
        old,
        SRV_A,
        "show-1".to_string(),
        1,
        prev,
        Some(vec![episode("s2e1")]),
    );
    assert!(
        !pump_season(test_state(), test_adapter()),
        "a landing from a superseded generation is discarded"
    );
    assert_eq!(
        listed_eps(),
        ["s1e1"],
        "and it must not touch the episode row"
    );

    // MONOTONE mailbox: with a newer result sitting unconsumed, an older fetch finally
    // returning must not overwrite it. Losing the newest season that way also lost its
    // SEASON_DONE catch-up, which wedged the loading spinner on.
    let (old, prev) = begin_switch(1);
    let (new, _) = begin_switch(1);
    land_season(test_adapter(), 
        new,
        SRV_A,
        "show-1".to_string(),
        1,
        prev,
        Some(vec![episode("fresh")]),
    );
    land_season(test_adapter(), 
        old,
        SRV_A,
        "show-1".to_string(),
        1,
        prev,
        Some(vec![episode("stale")]),
    );
    assert!(pump_season(test_state(), test_adapter()), "the newest season lands");
    assert_eq!(
        listed_eps(),
        ["fresh"],
        "the late older landing was refused"
    );

    // ANOTHER TITLE's page on top: the season lands on the page that asked for it.
    let (gen, prev) = begin_switch(1);
    install_show("show-2", 0, &["other-e1"]);
    land_season(test_adapter(), gen, SRV_A, "show-1".to_string(), 1, prev, Some(vec![episode("s2e1")]));
    assert!(pump_season(test_state(), test_adapter()));
    assert_eq!(listed_eps(), ["other-e1"], "the page on top is left alone");
    let covered = test_state().page(SRV_A, "show-1").unwrap();
    assert_eq!((covered.season, covered.detail.as_ref().unwrap().episodes[0].rk.as_str()), (0, "s2e1"));

    clear(test_state(), test_adapter());
}

/// Two servers' shows with the same ratingKey, both open: each season lands on its own server's.
#[test]
fn a_season_lands_on_its_own_servers_show() {
    let _serial = nj_base::testlock::serial();
    install_show_on(SRV_A, "42", 0, &["ours-e1"]);
    let (gen, prev) = begin_switch(1);
    install_show_on(SRV_B, "42", 0, &["theirs-e1"]);
    land_season(test_adapter(), gen, SRV_A, "42".to_string(), 1, prev, Some(vec![episode("ours-s2e1")]));
    assert!(pump_season(test_state(), test_adapter()));
    assert_eq!(listed_eps(), ["theirs-e1"]);
    assert_eq!(test_state().page(SRV_A, "42").unwrap().detail.as_ref().unwrap().episodes[0].rk, "ours-s2e1");
    // a page that is gone takes its season's answer with it
    let (gen, prev) = begin_switch(1);
    keep_pages(test_state(), |sid, _| sid == SRV_A, false);
    land_season(test_adapter(), gen, SRV_B, "42".to_string(), 1, prev, Some(vec![episode("late")]));
    assert!(!pump_season(test_state(), test_adapter()));
    clear(test_state(), test_adapter());
}

/// `app/run.rs::menu_play_tick` reaches `load_season_now` from inside the run loop's `FrameScope`,
/// and the fetch is synchronous by design (the chained play of `episodes[0]` needs the list).
/// `http::request_with` rejects any PMS call made inside a frame without `allow_blocking`, and
/// `load_season_now` swallows a panic with `catch_unwind` -- so without the exception the season
/// list silently never installs. The fixture serves one episode; the assertion is that it lands.
#[test]
fn menu_play_season_load_inside_a_frame_still_installs_the_episode_list() {
    use std::io::{Read, Write};
    let _serial = nj_base::testlock::serial();
    // The season fetch is one blocking `http::request_with` GET, i.e. `net`'s easy API and nothing
    // of the media plane, so what this needs from the machine is `net`'s own "libcurl is bound and
    // may be used from several threads" -- not `curlio::available()`, which adds the multi table
    // only the media transport reads (and `curlio` is not the data layer's to name).
    assert!(
        nj_net::net::global_init() && nj_net::net::available() && nj_net::net::threaded_tls_ready()
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port() as i32;
    let server = std::thread::spawn(move || {
        // Bounded wait: the red state (no exception) never dials, and must fail rather than hang.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut conn = loop {
            match listener.accept() {
                Ok((conn, _)) => break conn,
                Err(_) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(2)),
                Err(_) => return,
            }
        };
        conn.set_nonblocking(false).unwrap();
        let mut buf = [0u8; 2048];
        let _ = conn.read(&mut buf);
        let body = r#"{"MediaContainer":{"size":1,"Metadata":[{"ratingKey":"ep-menu","type":"episode","title":"E"}]}}"#;
        let _ = write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        );
    });
    crate::catalog::reset_servers_for_test();
    let sid = crate::catalog::register_for_test("season-live", "127.0.0.1", port, "token", "season-client");
    crate::catalog::client_for(sid).unwrap().set_link(crate::catalog::probe::Location::Local);
    install_show_on(sid, "show-1", 1, &["stale"]);

    let frame = nj_base::task::FrameScope::enter();
    load_season_now(test_state(), 0);
    drop(frame);

    server.join().unwrap();
    crate::catalog::reset_servers_for_test();
    assert_eq!(listed_eps(), ["ep-menu"], "the blocking season fetch must run under its allow_blocking exception");
    assert_eq!(selected_tab(), 0);
}
