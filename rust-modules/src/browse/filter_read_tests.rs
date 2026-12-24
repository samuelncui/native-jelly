//! Listings that must match every chosen value, read through a server that answers `Tags=` as
//! Jellyfin does: any of the names, a page at a time.
#[cfg(all(test, feature = "devtriggers"))]
mod tests {
    use super::super::*;
    use crate::catalog::rendezvous_test_support::Rendezvous;
    use std::time::{Duration, Instant};

    const TITLES: usize = 6000;

    /// Title `n`'s tags: `half` 3000, `third` 2000 (1000 of them also `half`), `odd` never with
    /// `half`, `few` 60 (all `half`).
    fn tags(n: usize) -> Vec<&'static str> {
        [("half", n % 2 == 0), ("third", n % 3 == 0), ("odd", n % 2 == 1), ("few", n % 100 == 0)]
            .into_iter().filter(|(_, has)| *has).map(|(tag, _)| tag).collect()
    }

    fn param<'a>(path: &'a str, key: &str) -> Option<&'a str> {
        path.split_once('?')?.1.split('&').find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
    }

    fn jellyfin(path: &str) -> String {
        if !path.starts_with("/Items?") {
            return "{}".into();
        }
        if let Some(ids) = param(path, "Ids") {
            // In the server's own order, which is not the order asked for.
            let mut ids: Vec<&str> = ids.split("%2C").collect();
            ids.reverse();
            let items: Vec<String> = ids.iter().map(|id| {
                let n = usize::from_str_radix(id, 16).unwrap();
                format!(r#"{{"Id":"{id}","Name":"{n}","Type":"Movie"}}"#)
            }).collect();
            return format!(r#"{{"Items":[{}],"TotalRecordCount":{}}}"#, items.join(","), items.len());
        }
        let wanted: Vec<&str> = param(path, "Tags").map_or(Vec::new(), |t| t.split("%7C").collect());
        let number = |key| param(path, key).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        let hits: Vec<usize> = (0..TITLES)
            .filter(|&n| wanted.is_empty() || tags(n).iter().any(|t| wanted.contains(t))).collect();
        // `Tags` is answered only when the request asks for the field.
        let with_tags = param(path, "Fields").is_some_and(|f| f.contains("Tags"));
        let items: Vec<String> = hits.iter().skip(number("StartIndex")).take(number("Limit")).map(|&n| {
            let tags = if with_tags { format!(r#","Tags":{:?}"#, tags(n)) } else { String::new() };
            format!(r#"{{"Id":"{n:032x}","Name":"{n}","Type":"Movie"{tags}}}"#)
        }).collect();
        let total = if param(path, "EnableTotalRecordCount") == Some("false") { 0 } else { hits.len() };
        format!(r#"{{"Items":[{}],"TotalRecordCount":{total}}}"#, items.join(","))
    }

    fn library(server: &Rendezvous, chosen: &[&str], all: bool) -> BrowseState {
        let mut state = BrowseState::default();
        seed_registered_table_for_owner_test(&mut state, [server.sid, server.sid]);
        for source in &mut state.sources {
            source.sections_done = true;
            source.counts_done = true;
        }
        state.set_cur(0);
        state.sections[0].key = crate::jf::ids::intern("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let entry = |id: &str| FilterEntry { id: id.into(), title: id.into() };
        state.states[0].land_values(FilterDim::Tag, ["half", "third", "odd", "few"].map(entry).to_vec(), Vec::new());
        state.states[0].match_all = all;
        assert!(state.set_picks(FilterDim::Tag, chosen));
        state.want(0, 1);
        state
    }

    fn pump_until(state: &mut BrowseState, adapter: &Arc<BrowseAdapter>, done: impl Fn(&BrowseState) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(state) {
            assert!(Instant::now() < deadline, "the page never landed");
            let _ = state.pump_owned(adapter);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn idle(adapter: &BrowseAdapter) -> bool {
        !adapter.fetching.load(Ordering::SeqCst)
    }

    fn wants_page(state: &BrowseState) -> bool {
        state.states[0].next_fetch(state.want).is_some()
    }

    /// The listing's titles by number; every one of `0..total` must be loaded.
    fn titles(state: &BrowseState) -> Vec<usize> {
        let st = &state.states[0];
        (0..st.total as usize).map(|i| st.items.get(i).expect("loaded").title.parse().unwrap()).collect()
    }

    fn listing_requests(server: &Rendezvous) -> Vec<String> {
        server.seen().into_iter().filter(|p| param(p, "Limit").is_some_and(|limit| limit != "0")).collect()
    }

    #[test]
    fn matching_all_reads_the_smallest_value_and_grows_as_the_grid_asks() {
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], jellyfin);
        let mut state = library(&server, &["half", "third"], true);
        let adapter = Arc::new(BrowseAdapter::default());
        pump_until(&mut state, &adapter, |s| s.states[0].total >= 0);

        // 60 titles gave 30; the next two batches, 120 and 240, are asked for together.
        let asked: Vec<_> = listing_requests(&server);
        let mut ranges: Vec<_> = asked.iter().map(|p| (param(p, "StartIndex").unwrap(), param(p, "Limit").unwrap())).collect();
        ranges.sort();
        assert_eq!(ranges, [("0", "60"), ("180", "240"), ("60", "120")]);
        assert!(asked.iter().all(|p| param(p, "Tags") == Some("third")), "the smaller one filters: {asked:?}");
        assert!(asked.iter().all(|p| param(p, "Fields") == Some("Tags")), "only what is matched: {asked:?}");
        // One page is shown, read in full by id; the next starts at the 61st match, title 360.
        let shown: Vec<_> = server.seen().into_iter().filter(|p| p.contains("Ids=")).collect();
        assert_eq!(shown.len(), 1);
        assert!(shown[0].contains("Overview") && !shown[0].contains("Tags"), "{shown:?}");
        assert_eq!((state.states[0].total, state.states[0].next), (60, Some(120)));
        assert_eq!(titles(&state), (0..60).map(|n| n * 6).collect::<Vec<_>>());

        assert!(state.listing_snapshot().view().more(), "the page can say that the listing goes on");

        // Nothing more until the grid nears the end of what is known.
        assert!(!wants_page(&state));
        let _ = state.pump_owned(&adapter);
        assert!(idle(&adapter));
        state.want(50, 62);
        assert!(wants_page(&state));
        pump_until(&mut state, &adapter, |s| s.states[0].total > 60);
        assert_eq!(titles(&state), (0..120).map(|n| n * 6).collect::<Vec<_>>(), "no title twice, none skipped");

        while state.states[0].next.is_some() {
            let known = state.states[0].total;
            state.want(known as usize - 1, known as usize + 6);
            pump_until(&mut state, &adapter, |s| s.states[0].total > known || s.states[0].next.is_none());
        }
        assert_eq!(titles(&state), (0..1000).map(|n| n * 6).collect::<Vec<_>>());
        assert!(!wants_page(&state), "the length is known: nothing left to ask");
        assert!(!state.listing_snapshot().view().more());
        // The two values were counted once.
        assert_eq!(server.seen().iter().filter(|p| param(p, "Limit") == Some("0")).count(), 2);
    }

    #[test]
    fn values_that_never_meet_end_in_an_empty_listing() {
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], jellyfin);
        let mut state = library(&server, &["half", "odd"], true);
        let adapter = Arc::new(BrowseAdapter::default());
        pump_until(&mut state, &adapter, |s| s.states[0].total >= 0);
        assert_eq!((state.states[0].total, state.states[0].next, state.states[0].fetch), (0, None, SecFetch::Ready));
        // 60, 120, 240, 480, 960, 960 and the last 180 of 3000.
        assert_eq!(listing_requests(&server).len(), 7);
        assert!(!wants_page(&state));
        assert!(!state.listing_snapshot().view().rail_available(), "the server's letters are places in its own listing");
    }

    #[test]
    fn matching_any_is_one_plain_page_of_the_union() {
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], jellyfin);
        let mut state = library(&server, &["few", "third"], false);
        let adapter = Arc::new(BrowseAdapter::default());
        pump_until(&mut state, &adapter, |s| s.states[0].total >= 0);
        assert_eq!((state.states[0].total, state.states[0].next), (2040, None));
        let asked = server.seen().into_iter().filter(|p| p.starts_with("/Items?")).collect::<Vec<_>>();
        assert_eq!(asked.len(), 1, "no count, no second batch: {asked:?}");
        assert_eq!(param(&asked[0], "Tags"), Some("few%7Cthird"));
        assert!(!asked[0].contains(",Tags"), "the tags are not needed here");
        // The whole length is known, so any page can be asked for directly.
        state.want(1980, 2000);
        assert_eq!(state.states[0].next_fetch(state.want), Some((1980, 1980)));
    }

    /// A new filter stops the old read between batches, and the stop is not a failed fetch.
    #[test]
    fn a_changed_filter_stops_the_read_and_starts_the_new_one() {
        fn slow(path: &str) -> String {
            std::thread::sleep(Duration::from_millis(40));
            jellyfin(path)
        }
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = Rendezvous::start(&[], slow);
        let mut state = library(&server, &["half", "odd"], true);
        let adapter = Arc::new(BrowseAdapter::default());
        let deadline = Instant::now() + Duration::from_secs(20);
        let _ = state.pump_owned(&adapter);
        while listing_requests(&server).is_empty() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(state.set_picks(FilterDim::Tag, &["few"]));
        adapter.query.store(state.query_gen(), Ordering::SeqCst); // as the store's command does
        pump_until(&mut state, &adapter, |s| s.states[0].total >= 0);
        assert_eq!(state.states[0].total, 60);
        assert_eq!((state.states[0].fetch, state.retry), (SecFetch::Ready, Retry::READY));
        let old = listing_requests(&server).iter().filter(|p| param(p, "Tags") != Some("few")).count();
        assert!(old <= 3, "at most the wave that was out: {old}");
    }

    #[test]
    fn choices_are_bounded_and_known_to_the_menu() {
        let _guard = nj_base::testlock::serial();
        let mut state = BrowseState::default();
        seed_two_source_table_for_owner_test(&mut state);
        state.set_cur(0);
        let ids: Vec<String> = (0..=filters::MAX_PICKS).map(|n| n.to_string()).collect();
        let list = |ids: &[String]| ids.iter().map(|id| FilterEntry { id: id.clone(), title: id.clone() }).collect::<Vec<_>>();
        state.states[0].land_values(FilterDim::Tag, list(&ids), Vec::new());
        state.states[0].land_values(FilterDim::Genre, list(&ids[..1]), Vec::new());
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        assert!(!state.set_picks(FilterDim::Tag, &ids), "one too many");
        assert!(state.set_picks(FilterDim::Tag, &ids[1..]));
        assert!(!state.set_picks(FilterDim::Genre, &["0"]), "the limit is the library's, not the list's");
        assert!(!state.set_picks(FilterDim::Tag, &["1", "unknown"]));
        assert_eq!(state.states[0].dims[FilterDim::Tag].chosen.len(), filters::MAX_PICKS, "a refusal changes nothing");
    }

    /// Only a change that lists differently asks again: the same values in another order do not,
    /// nor does the match mode while no filter holds several values.
    #[test]
    fn a_choice_that_lists_the_same_is_not_asked_again() {
        let _guard = nj_base::testlock::serial();
        let mut state = BrowseState::default();
        seed_two_source_table_for_owner_test(&mut state);
        state.set_cur(0);
        let entry = |id: &str| FilterEntry { id: id.into(), title: id.into() };
        state.states[0].land_values(FilterDim::Tag, vec![entry("a"), entry("b")], Vec::new());
        assert!(state.set_picks(FilterDim::Tag, &["a"]));
        let gen = state.query_gen();
        assert!(state.set_match_all(true));
        assert_eq!(state.query_gen(), gen, "one value matches the same either way");
        assert!(state.listing_snapshot().view().match_all());
        assert!(state.set_picks(FilterDim::Tag, &["a", "b"]));
        let gen = state.query_gen();
        assert!(state.set_picks(FilterDim::Tag, &["b", "a"]));
        assert_eq!(state.query_gen(), gen);
        assert!(state.set_match_all(false));
        assert_ne!(state.query_gen(), gen);
        assert!(state.set_match_all(true));
        assert!(state.clear_filters());
        assert!(state.listing_snapshot().view().match_all(), "the mode is a preference, not a filter");
    }
}
