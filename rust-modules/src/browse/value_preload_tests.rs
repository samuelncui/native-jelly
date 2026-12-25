//! When the filter menus' value lists are asked for, how often, and where a late one lands.
#[cfg(all(test, feature = "devtriggers"))]
mod tests {
    use super::super::*;
    use crate::catalog::rendezvous_test_support::Rendezvous;
    use crate::stores::browse::{LibraryWork, SectionAddress};
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    const LIBRARIES: [&str; 2] = ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"];

    const PRELOAD: LibraryWork = LibraryWork::PreloadValues { refresh: true };

    /// Each library has one genre and one tag, named after its id's first letter.
    fn answer(path: &str) -> String {
        let letter = if path.contains(LIBRARIES[0]) { "A" } else { "B" };
        if path.starts_with("/Items/Filters2?") {
            return format!(r#"{{"Genres":[{{"Name":"Genre {letter}","Id":"{}"}}]}}"#, "1".repeat(32));
        }
        if path.starts_with("/Items/Filters?") {
            return format!(r#"{{"Tags":["Tag {letter}"]}}"#);
        }
        "{}".into()
    }

    static DOWN: AtomicBool = AtomicBool::new(false);
    fn answer_unless_down(path: &str) -> String {
        if DOWN.load(Ordering::SeqCst) { "not json".into() } else { answer(path) }
    }

    /// Two libraries of one server, neither with a listing still to fetch.
    fn table(server: &Rendezvous) -> BrowseState {
        let mut state = BrowseState::default();
        seed_registered_table_for_owner_test(&mut state, [server.sid, server.sid]);
        for source in &mut state.sources {
            source.sections_done = true;
            source.counts_done = true;
        }
        for (i, id) in LIBRARIES.into_iter().enumerate() {
            state.sections[i].key = crate::jf::ids::intern(id);
            state.states[i].total = 0;
        }
        state
    }

    fn send(state: &mut BrowseState, adapter: &Arc<BrowseAdapter>, work: LibraryWork) {
        let at = state.cur();
        let target = SectionAddress {
            epoch: state.table_epoch(), sid: state.section_sid(at).unwrap(), section: state.sections[at].key,
        };
        assert!(state.addressed_with_adapter(adapter, target, work));
    }

    /// Wait for every value list on its way, without asking for anything.
    fn land(state: &mut BrowseState, adapter: &Arc<BrowseAdapter>) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while FilterDim::ALL.iter().any(|&dim| adapter.values_fetching[dim].load(Ordering::SeqCst)) {
            assert!(Instant::now() < deadline, "a value list never landed");
            let _ = state.pump_owned(adapter);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn asked(server: &Rendezvous) -> usize {
        server.seen().iter().filter(|path| path.starts_with("/Items/Filters")).count()
    }

    fn titles(state: &BrowseState, at: usize) -> [Vec<&str>; 2] {
        FilterDim::ALL.map(|dim| state.states[at].dims[dim].values.iter().map(|v| v.title.as_str()).collect())
    }

    #[test]
    fn a_preload_asks_once_and_a_menu_opened_meanwhile_waits_for_the_same_answer() {
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], answer);
        let mut state = table(&server);
        let adapter = Arc::new(BrowseAdapter::default());
        state.set_cur(0);
        for _ in 0..3 {
            send(&mut state, &adapter, PRELOAD);
            for dim in FilterDim::ALL {
                send(&mut state, &adapter, LibraryWork::Values(dim));
            }
        }
        land(&mut state, &adapter);
        assert_eq!(titles(&state, 0), [["Genre A"], ["Tag A"]]);
        send(&mut state, &adapter, PRELOAD);
        send(&mut state, &adapter, LibraryWork::Values(FilterDim::Genre));
        land(&mut state, &adapter);
        assert_eq!(asked(&server), 2, "one request per list: {:?}", server.seen());
    }

    /// The reader moves on while the lists are out: they land in the library they were asked for,
    /// and the new one fetches its own.
    #[test]
    fn a_late_list_lands_in_the_library_it_was_asked_for() {
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], answer);
        let mut state = table(&server);
        let adapter = Arc::new(BrowseAdapter::default());
        state.set_cur(0);
        send(&mut state, &adapter, PRELOAD);
        state.set_cur(1);
        send(&mut state, &adapter, PRELOAD);
        assert!(FilterDim::ALL.iter().all(|&dim| state.states[1].dims[dim].fetch == SecFetch::Loading));
        land(&mut state, &adapter);
        assert_eq!(titles(&state, 0), [["Genre A"], ["Tag A"]]);
        assert_eq!(titles(&state, 1), [Vec::<&str>::new(), Vec::new()]);
        send(&mut state, &adapter, PRELOAD);
        land(&mut state, &adapter);
        assert_eq!(titles(&state, 1), [["Genre B"], ["Tag B"]]);
        assert_eq!(asked(&server), 4);
    }

    /// A failed list is not an empty one: nothing asks for it again until a menu does, which then
    /// waits out the cooldown between attempts.
    #[test]
    fn a_failed_preload_is_asked_again_by_the_menu_alone() {
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], answer_unless_down);
        let mut state = table(&server);
        let adapter = Arc::new(BrowseAdapter::default());
        state.set_cur(0);
        DOWN.store(true, Ordering::SeqCst);
        send(&mut state, &adapter, PRELOAD);
        land(&mut state, &adapter);
        let failed = asked(&server);
        assert_eq!(state.listing_snapshot().view().values_fetch(FilterDim::Genre), SecFetch::Failed);
        DOWN.store(false, Ordering::SeqCst);

        send(&mut state, &adapter, LibraryWork::Values(FilterDim::Genre));
        assert!(!adapter.values_fetching[FilterDim::Genre].load(Ordering::SeqCst), "failed a moment ago");
        assert!(state.pump_needs_work(&adapter), "the cooldown keeps counting");
        while state.states[0].dims[FilterDim::Genre].retry.waiting() {
            let _ = state.pump_owned(&adapter);
        }
        send(&mut state, &adapter, PRELOAD);
        assert_eq!(asked(&server), failed, "a preload is not repeated");
        send(&mut state, &adapter, LibraryWork::Values(FilterDim::Genre));
        land(&mut state, &adapter);
        assert_eq!(titles(&state, 0), [vec!["Genre A"], vec![]]);
        assert_eq!(state.states[0].dims[FilterDim::Tag].fetch, SecFetch::Failed, "only what the menu shows");
    }

    /// The library changed on the server: the lists in hand stand until the page fetches them again,
    /// which an open menu does not do under its reader. A failed one keeps the old list.
    #[test]
    fn a_library_change_fetches_the_lists_again_and_keeps_the_old_ones_until_then() {
        static CHANGED: AtomicBool = AtomicBool::new(false);
        fn changing(path: &str) -> String {
            if CHANGED.load(Ordering::SeqCst) && path.starts_with("/Items/Filters?") {
                return r#"{"Tags":["Newer"]}"#.into();
            }
            if CHANGED.load(Ordering::SeqCst) && path.starts_with("/Items/Filters2?") {
                return "not json".into();
            }
            answer(path)
        }
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], changing);
        let mut state = table(&server);
        let adapter = Arc::new(BrowseAdapter::default());
        state.set_cur(0);
        send(&mut state, &adapter, PRELOAD);
        land(&mut state, &adapter);
        assert!(state.set_picks(FilterDim::Tag, &["Tag A"]));
        state.states[0].total = 0;

        CHANGED.store(true, Ordering::SeqCst);
        state.listings_changed(server.sid, true);
        assert!(state.listing_snapshot().view().values_stale(FilterDim::Tag));
        send(&mut state, &adapter, LibraryWork::Values(FilterDim::Tag));
        send(&mut state, &adapter, LibraryWork::PreloadValues { refresh: false });
        assert!(!adapter.values_fetching[FilterDim::Tag].load(Ordering::SeqCst));
        assert_eq!(titles(&state, 0), [["Genre A"], ["Tag A"]]);

        send(&mut state, &adapter, PRELOAD);
        land(&mut state, &adapter);
        assert_eq!(titles(&state, 0), [["Genre A"], ["Newer"]]);
        assert_eq!(state.states[0].dims[FilterDim::Genre].fetch, SecFetch::Ready);
        let section = &state.states[0];
        assert!(section.values_stale(FilterDim::Genre) && section.dims[FilterDim::Genre].retry.waiting(), "it is tried again later");
        assert!(!section.values_stale(FilterDim::Tag));
        assert!(state.set_picks(FilterDim::Tag, &["Tag A", "Newer"]), "a chosen tag that left the list can stay chosen");
    }

    /// A library without tags has an empty list, which is an answer: after a change it is asked for
    /// once more, not for ever. A change while a request is out asks again after it.
    #[test]
    fn each_library_change_asks_once_more_even_for_an_empty_list() {
        fn empty(path: &str) -> String {
            if path.starts_with("/Items/Filters?") { r#"{"Tags":[]}"#.into() } else { answer(path) }
        }
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], empty);
        let mut state = table(&server);
        let adapter = Arc::new(BrowseAdapter::default());
        state.set_cur(0);
        let settle = |state: &mut BrowseState| for _ in 0..4 {
            send(state, &adapter, PRELOAD);
            land(state, &adapter);
        };
        settle(&mut state);
        assert_eq!(asked(&server), 2);
        state.listings_changed(server.sid, true);
        settle(&mut state);
        assert_eq!(asked(&server), 4);
        state.listings_changed(server.sid, true);
        send(&mut state, &adapter, PRELOAD);
        state.listings_changed(server.sid, true);
        settle(&mut state);
        assert_eq!(asked(&server), 8, "the answer on its way may be from before the second change");

        // The type was changed and changed back while the answer was on its way: it is taken, and it is
        // from before the change.
        state.listings_changed(server.sid, true);
        send(&mut state, &adapter, PRELOAD);
        state.listings_changed(server.sid, true);
        assert!(state.set_library_type(LibraryType::Collections) && state.set_library_type(LibraryType::Primary));
        settle(&mut state);
        assert_eq!(asked(&server), 12);
        assert!(FilterDim::ALL.iter().all(|&dim| !state.states[0].values_stale(dim)));

        // An answer for a sign-in that was renewed meanwhile is dropped, and the change is not forgotten.
        state.listings_changed(server.sid, true);
        send(&mut state, &adapter, PRELOAD);
        let deadline = Instant::now() + Duration::from_secs(20);
        for dim in FilterDim::ALL {
            while adapter.values_result[dim].lock().unwrap().is_none() {
                assert!(Instant::now() < deadline, "no answer arrived");
                std::thread::sleep(Duration::from_millis(1));
            }
            let mut mail = adapter.values_result[dim].lock().unwrap();
            let answer = mail.as_mut().unwrap();
            answer.token_gen = answer.token_gen.wrapping_sub(1);
        }
        land(&mut state, &adapter);
        assert!(FilterDim::ALL.iter().all(|&dim| state.states[0].values_stale(dim)), "dropped, so still to be asked for");
        settle(&mut state);
        assert_eq!(asked(&server), 16);
        assert!(FilterDim::ALL.iter().all(|&dim| !state.states[0].values_stale(dim)));
    }
}
