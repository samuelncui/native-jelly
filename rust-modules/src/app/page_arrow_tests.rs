//! The arrow keys and the bar at the top, on every page of the app. A page whose route wears the bar has
//! it on every frame, also on the one that brings the page back; any other page never has a pill of it.

use super::*;
use super::test_support::{detail_arg, every_route, tick};
use crate::catalog::ServerId;
use crate::screens::home::STRIP_ACCOUNT_ELEM;
use crate::screens::registry::HomeTab;
use crate::ui::containers::tabs::STRIP;
use crate::ui::containers::transition::PageDip;
use crate::ui::dispatch::STRIP_BASE;
use nj_machine::machine::Key;

/// Every page there is: the list that the heartbeat's words come from, and the choice of a playlist
/// for a title, which has no word of its own.
fn pages() -> Vec<AppArg> {
    let item = Some("70001".to_owned());
    every_route().into_iter().chain([AppArg::Playlists { sid: ServerId::UNSET, item }]).collect()
}

/// How many of its own elements [`App::walk`] visits on `page` at least, once it has been read. A new route
/// does not compile without an answer here; when it is a page it also belongs into `every_route`.
fn own_places(page: &AppArg) -> usize {
    match page {
        // One: the picker without a user, the player without a film, the tab that could not be read.
        AppArg::Profiles | AppArg::Player | AppArg::Home | AppArg::Search | AppArg::LiveTv { .. }
        | AppArg::Favourites { .. } => 1,
        AppArg::Login | AppArg::Playlists { .. } | AppArg::Content(ContentArg::Detail { .. }) => 2,
        AppArg::Onboard | AppArg::Library | AppArg::Content(ContentArg::Person { .. } | ContentArg::Collection(_)) => 3,
        AppArg::LibraryMenu(_) | AppArg::AccountMenu | AppArg::ItemMenu(_) | AppArg::PlayerOverlay(_)
        | AppArg::AltSources(_) | AppArg::Versions(_) | AppArg::TrackChoice(_) | AppArg::TracksPanel(_)
        | AppArg::AboutPanel | AppArg::PersonBio | AppArg::CollectionAbout | AppArg::Settings(_)
        | AppArg::FirstRunConsent(_) => unreachable!("a surface over a page, not a page"),
    }
}

/// Reads a title's, a person's or a collection's page.
fn land(page: &AppArg, rig: &mut Bridge) {
    let titles = || (0..9).map(|i| crate::catalog_fetch::PmsMovie {
        rk: format!("7000{i}"), title: format!("Film {i}"), ..Default::default() }).collect();
    match page {
        AppArg::Content(ContentArg::Collection(_)) =>
            rig.stores.collection.install_for_test(titles(), crate::collection::CollectionStatus::Ready),
        AppArg::Content(ContentArg::Person { .. }) => rig.stores.person.install_for_test(titles(), vec![]),
        AppArg::Content(ContentArg::Detail { sid, rk }) =>
            crate::metadata::set_current_for_test(rig.stores.metadata.state_mut(), Some(crate::metadata::Detail {
                sid: *sid, rk: rk.clone(), title: "Film".into(), ..Default::default() })),
        _ => {}
    }
}

/// What a recorder, which checks every answer about the focus, objects to.
#[derive(Default)]
struct Audit(Vec<&'static str>);
impl crate::ui::dispatch::Tap<AppHost> for Audit {
    fn resolution_active(&self) -> bool { true }
    fn resolution_error(&mut self, reason: &'static str) { self.0.push(reason); }
}

/// The app with the Library open and the focus on a film.
struct App {
    d: Dispatcher<AppHost>,
    rig: Bridge,
    n: u32,
    _session: crate::catalog::session::TempSession,
    _serial: nj_base::testlock::Serial,
}

impl App {
    fn on_library() -> Self {
        let _serial = nj_base::testlock::serial();
        let _session = crate::catalog::session::TempSession::new("page-arrows");
        crate::catalog::reset_servers_for_test();
        let sids = ["page-arrows-a", "page-arrows-b"].map(|id|
            crate::catalog::register_for_test(id, "127.0.0.1", 9, "synthetic", "fixture"));
        crate::catalog::set_current(sids[0]);
        let mut app = Self { d: Dispatcher::new(), rig: Bridge::for_test(|| 0), n: 0, _session, _serial };
        app.rig.stores.browse.borrow_mut().seed_registered_table_for_test(sids);
        app.rig.refresh_browse_directory();
        app.rig.browse_run(crate::stores::browse::BrowseCmd::SetCur(0));
        app.rig.stores.browse.borrow_mut().seed_items_for_test(120);
        app.rig.stores.hubs.seed_grid_for_test(3, 4);
        show_page(&mut app.d, AppArg::Library);
        app.frame(None);
        Bridge::library_command(&mut app.d, crate::screens::registry::LibraryCmd::FocusGrid { row: 1, col: 1 });
        app.frames(4);
        assert!(app.d.focus().is_some_and(|key| key.elem < STRIP_BASE), "premise: a film has the focus");
        app
    }

    /// The bar's `elem` is pressed and keeps the focus.
    fn press_in_bar(&mut self, elem: u32) {
        let entry = self.d.nav.top_page().unwrap().id;
        let instance = self.d.nav.instance_of(entry).unwrap();
        self.d.set_focus_in(Some(FocusKey { entry, elem }), Some(STRIP));
        self.d.emit(MachineId::Input, Fx::Deliver(MachineId::Instance(instance),
            Delivery::Screen(ScreenEvent::Activate(elem))));
        self.frame(None);
        assert_eq!(self.d.focus().map(|key| key.elem), Some(elem), "premise: the bar has the focus");
    }

    /// One frame. Whatever page is on top after it has the bar if, and only if, its route wears it, and
    /// the focus is on that page. Answers with what a recorder objects to.
    fn frame(&mut self, key: Option<Key>) -> Vec<&'static str> {
        let now = tick(self.n);
        self.n += 1;
        let mut audit = Audit::default();
        frame_with_tap(&mut self.d, &mut self.rig, now, key.map_or(vec![], |key| script_key(key, now)), &mut audit);
        let top = self.d.nav.top_page().unwrap();
        let wears = Bridge::draws_chrome_for(&top.arg);
        let (page, focus) = (super::super::words::route_word(&top.arg), self.d.focus());
        assert!(focus.is_none_or(|key| key.entry == top.id && (wears || key.elem < STRIP_BASE)),
            "{page}, frame {}: {focus:?} is not on this page", self.n);
        assert_eq!(!self.d.nav.tabs.worn_strip().is_empty(), wears, "{page}, frame {}: the bar", self.n);
        audit.0
    }

    /// Opens `page` over the one on top, through the page change of the app.
    fn open(&mut self, page: AppArg) {
        let before = self.d.nav.top_page().unwrap().id;
        self.d.nav.tabs.stack.transition = Box::new(PageDip::new());
        nav_push(&mut self.d, page);
        self.frames(20);
        assert_ne!(self.d.nav.top_page().unwrap().id, before, "premise: the page is open");
    }

    fn frames(&mut self, count: u32) { for _ in 0..count { self.frame(None); } }

    /// The places the focus is at before and after each of Down, Right, Down and Up.
    fn walk(&mut self) -> Vec<u32> {
        let mut places = vec![self.d.focus().map(|key| key.elem)];
        for key in [Key::Down, Key::Right, Key::Down, Key::Up] {
            self.frame(Some(key));
            self.frames(5);
            places.push(self.d.focus().map(|key| key.elem));
        }
        places.into_iter().map(|elem| elem.expect("something has the focus")).collect()
    }
}

impl Drop for App {
    fn drop(&mut self) { crate::catalog::reset_servers_for_test(); }
}

/// **Every page, opened from a film, from the bar and from a title's page**, which has no bar. On no frame
/// is the focus on a page it does not belong to or in a bar that page does not wear; once the page is read,
/// something on it has the focus before any key is pressed; and the arrows walk the page's own elements.
#[test]
fn the_arrows_walk_every_page_wherever_it_was_opened_from() {
    enum From { Film, Bar, Title }
    for page in pages() {
        let word = super::super::words::route_word(&page);
        for (from, opener) in [("a film", From::Film), ("the bar", From::Bar), ("a title's page", From::Title)] {
            let mut app = App::on_library();
            match opener {
                From::Film => {}
                From::Bar => app.press_in_bar(HomeTab::Search.strip_elem()),
                From::Title => app.open(detail_arg("70009")),
            }
            app.open(page.clone());
            land(&page, &mut app.rig);
            app.frames(5);
            let walk = app.walk();
            let own: std::collections::BTreeSet<_> = walk.iter().filter(|&&elem| elem < STRIP_BASE).collect();
            assert!(own.len() >= own_places(&page), "{word} from {from}: {walk:?}");
        }
    }
}

/// **Every page that wears the bar, left for the player with the focus in the bar**, as when somebody starts
/// a film from another device, and come back to: the focus is where it was from the first frame on, also when the
/// page had to be mounted again. Home still shows its hero then, not the shelves.
#[test]
fn every_page_with_the_bar_comes_back_from_the_player_with_the_focus_still_in_it() {
    for page in pages().into_iter().filter(Bridge::draws_chrome_for) {
        for elem in [STRIP_ACCOUNT_ELEM, HomeTab::Search.strip_elem()] {
            for evict in [false, true] {
                // These two seat their own first element whenever they are mounted.
                if evict && matches!(page, AppArg::Search | AppArg::Playlists { .. }) { continue; }
                let mut app = App::on_library();
                show_page(&mut app.d, page.clone());
                app.frames(10);
                app.press_in_bar(elem);
                let focus = app.d.focus();
                let entry = app.d.nav.top_page().unwrap().id;
                for _ in 0..if evict { crate::ui::containers::stack::CAP + 1 } else { 1 } {
                    nav_push(&mut app.d, AppArg::Player);
                    app.frame(None);
                }
                assert_eq!(app.d.nav.entry(entry).unwrap().inst.is_none(), evict);
                app.frames(2);
                nav_pop_to(&mut app.d, entry);
                for _ in 0..10 {
                    let objections = app.frame(None);
                    let page = super::super::words::route_word(&page);
                    assert_eq!(app.d.focus(), focus, "{page}, evicted={evict}");
                    assert!(objections.is_empty(), "{page}, evicted={evict}: {objections:?}");
                }
                if page == AppArg::Home {
                    assert_eq!(app.rig.with_home(&app.d, |home, _, _| home.snap_target()), Some(0.0), "evicted={evict}");
                }
            }
        }
    }
}
