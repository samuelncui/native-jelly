use super::super::*;
use super::*;
use crate::ui::fixture::FixtureMeasure;
use crate::ui::focus::{FocusEngine, Outcome};
use nj_machine::machine::{FocusRead, Host, InputOwner, PressRead, Tick};
use crate::ui::screen::ScreenArg;
include!("query_tests.rs");

#[derive(Clone)]
struct Arg;
impl LogicalState for Arg {
    fn write(&self, _: &mut Canon) {}
    fn probe(&self, _: &mut String) {}
}
impl ScreenArg for Arg {
    fn chrome(&self) -> nj_machine::machine::Chrome {
        nj_machine::machine::Chrome::None
    }
    fn id(&self) -> nj_machine::machine::ScreenId {
        nj_machine::machine::ScreenId(1)
    }
    fn title(&self) -> Option<&str> {
        None
    }
    fn same_instance(&self, _: &Self) -> bool {
        true
    }
}
struct HostFixture;
#[derive(Clone, Copy)]
struct Views<'a> {
    listing: crate::stores::browse::ListingView<'a>,
    directory: crate::stores::browse::DirectoryView<'a>,
    hubs: crate::stores::browse::HubsView<'a>,
}
impl Host for HostFixture {
    type Arg = Arg;
    type Fx = AppFx;
    type Msg = AppMsg;
    type Elem = u32;
    type Views<'a> = Views<'a>;
    type Init = Arg;
    type Memory = PageMemory;
}
impl LibraryLike for HostFixture {
    fn listing<'a>(cx: &Cx<'a, Self>) -> crate::stores::browse::ListingView<'a> {
        cx.views.listing
    }
    fn directory<'a>(cx: &Cx<'a, Self>) -> crate::stores::browse::DirectoryView<'a> {
        cx.views.directory
    }
    fn section_hubs<'a>(cx: &Cx<'a, Self>) -> crate::stores::browse::HubsView<'a> {
        cx.views.hubs
    }
}
const ENTRY: EntryId = EntryId(81);
const OWNER: InputOwner = InputOwner::Entry(ENTRY);

struct Fixture {
    listing: crate::stores::browse::ListingSnapshot,
    directory: crate::stores::browse::DirectorySnapshot,
    hubs: crate::stores::browse::HubsSnapshot,
    measure: FixtureMeasure,
}
impl Fixture {
    fn new() -> Self {
        let sid = crate::catalog::ServerId::from_raw(0);
        let listing = crate::stores::browse::ListingSnapshot::fixture(
            sid,
            (0..36)
                .map(|i| {
                    Some(crate::catalog_fetch::PmsMovie {
                        sid,
                        rk: format!("{}", i + 1),
                        title: format!("s{i:04x}"),
                        ..Default::default()
                    })
                })
                .collect(),);
        let directory = crate::stores::browse::DirectorySnapshot::fixture(
            1,
            0,
            vec![crate::stores::browse::SectionView {
                sid: Some(sid),
                key: 1,
                kind: SecKind::Movie,
                row: crate::stores::browse::SrcRow {
                    section: 0,
                    title: "Cinema".into(),
                    pinned: true,
                    current: true,
                    ..Default::default()
                },
            }],
        );
        Self {
            listing,
            directory,
            hubs: crate::stores::browse::HubsSnapshot::empty(),
            measure: FixtureMeasure,
        }
    }
    fn cx(&self, focus: Option<FocusKey<u32>>) -> Cx<'_, HostFixture> {
        Cx {
            views: Views {
                listing: self.listing.view(),
                directory: self.directory.view(),
                hubs: self.hubs.view(),
            },
            tick: Tick::default(),
            measure: &self.measure,
            focus: FocusRead {
                current: focus,
                ..Default::default()
            },
            press: PressRead::default(),
            owner: OWNER,
        }
    }
    fn screen(&self) -> LibraryScreen {
        let mut page = LibraryScreen::new(ENTRY, InstanceId(19), SecKind::Movie);
        page.sync(&self.cx(None));
        page
    }
}

#[test]
fn fresh_bookmarks_follow_stable_items_then_slots_and_keep_the_returned_card_visible() {
    let _guard = nj_base::testlock::serial();
    for scenario in 0..4 {
        let mut fixture = Fixture::new();
        let original = fixture.screen();
        let slot = if scenario == 2 { 35 } else { 17 };
        let mut items: Vec<_> = (0..36)
            .map(|i| fixture.listing.view().item(i).cloned())
            .collect();
        let expected = match scenario {
            0 | 3 => {
                items.swap(0, 17);
                if scenario == 0 {
                    0
                } else {
                    17
                }
            }
            1 => {
                items.remove(17);
                17
            }
            _ => {
                items.pop();
                34
            }
        };
        fixture.listing = crate::stores::browse::ListingSnapshot::fixture(
            crate::catalog::ServerId::from_raw(0),
            items,)
        .with_cursor(crate::stores::browse::Cursor {
            at: crate::stores::browse::CursorAt::ItemKey {
                sid: crate::catalog::ServerId::from_raw(if scenario == 3 { 1 } else { 0 }),
                rk: if scenario == 2 { "36" } else { "18" }.into(),
                slot,
            },
            scroll: original.target_layout.row_reveal(slot / COLS),
        });
        let mut page = fixture.screen();
        let mut engine = FocusEngine::new();
        let mut output = Vec::new();
        let mut present = nj_machine::present::Present::new();
        assert!(page.seed_cursor(
            &fixture.cx(None),
            &mut Effects::new(
                &mut output,
                MachineId::Instance(InstanceId(19)),
                &mut present
            )
        ));
        for effect in output {
            if let Fx::Remember { group, elem } = effect.fx {
                engine.remember_projected(ENTRY, group, elem);
            }
        }
        let outcome = engine.enter(
            OWNER,
            &page,
            FocusTarget::ContainerGroup(page.pair.groups_config().detail),
            None,
            &fixture.cx(None),
        );
        let Outcome::Moved { from, to, by } = outcome else {
            panic!("bookmark must seed a real engine item")
        };
        page.step(
            &ScreenEvent::FocusMoved { from, to, by },
            &fixture.cx(Some(to)),
            &mut Effects::new(
                &mut Vec::new(),
                MachineId::Instance(InstanceId(19)),
                &mut present,
            ),
        );
        assert_eq!(
            engine.current(OWNER),
            Some(page.key(page.pair.detail.elems[expected])),
            "scenario {scenario}"
        );
        let placed = page
            .place(&to.elem, &fixture.cx(Some(to)), At::SpringTarget)
            .unwrap();
        assert!(
            placed.clip.contains(placed.rect.cx(), placed.rect.cy()),
            "scenario {scenario}: restored stable item must be visible: {placed:?}"
        );
    }
}

#[test]
fn leaving_with_a_foreign_frame_snapshot_cannot_bookmark_that_section() {
    let _guard = nj_base::testlock::serial();
    let mut fixture = Fixture::new();
    let mut page = fixture.screen();
    let mut engine = FocusEngine::new();
    let grid = page.key(page.pair.detail.elems[5]);
    engine.set(
        OWNER,
        grid,
        Some(page.pair.groups_config().detail),
        By::Restore,
    );
    let original = fixture.listing.clone();
    for (sid, epoch, section) in [(0, 2, 1), (0, 1, 2), (7, 1, 1)] {
        fixture.listing = if sid == 0 {
            original.clone().with_section(epoch, section)
        } else {
            crate::stores::browse::ListingSnapshot::fixture(
                crate::catalog::ServerId::from_raw(sid),
                vec![None; 36],)
            .with_section(epoch, section)
        };
        let mut cx = fixture.cx(Some(grid));
        cx.focus = engine.read(OWNER);
        let mut output = Vec::new();
        let mut present = nj_machine::present::Present::new();
        page.step(
            &ScreenEvent::WillLeave(nj_machine::machine::Leave::ForGood),
            &cx,
            &mut Effects::new(
                &mut output,
                MachineId::Instance(InstanceId(19)),
                &mut present,
            ),
        );
        assert!(
            output.is_empty(),
            "no old screen index may be interpreted against foreign store facts"
        );
    }
}

#[test]
fn live_engine_memory_wins_over_a_stale_store_bookmark_and_saves_from_toolbar() {
    let _guard = nj_base::testlock::serial();
    let mut fixture = Fixture::new();
    fixture.listing = fixture.listing.clone().with_cursor(crate::stores::browse::Cursor {
        at: crate::stores::browse::CursorAt::SlotIndex(17),
        scroll: 900.0,
    });
    let mut page = fixture.screen();
    let mut engine = FocusEngine::new();
    let grid = page.key(page.pair.detail.elems[5]);
    engine.set(
        OWNER,
        grid,
        Some(page.pair.groups_config().detail),
        By::Restore,
    );
    engine.set(OWNER, page.key(SORT), Some(page.toolbar_group()), By::Restore);
    let mut cx = fixture.cx(engine.current(OWNER));
    cx.focus = engine.read(OWNER);
    let mut output = Vec::new();
    let mut present = nj_machine::present::Present::new();
    assert!(page.seed_cursor(
        &cx,
        &mut Effects::new(
            &mut output,
            MachineId::Instance(InstanceId(19)),
            &mut present
        )
    ));
    assert!(
        output.is_empty(),
        "a stale store bookmark cannot overwrite engine group memory"
    );
    page.save_cursor(
        &cx,
        &mut Effects::new(
            &mut output,
            MachineId::Instance(InstanceId(19)),
            &mut present,
        ),
    );
    assert!(output.iter().any(|effect| matches!(&effect.fx,
        Fx::App(AppFx::Store(_, crate::stores::StoreCmd::Browse(BrowseCmd::Addressed {
            work: LibraryWork::SaveCursor { cursor: crate::stores::browse::Cursor {
                at: crate::stores::browse::CursorAt::ItemKey { rk, slot: 5, .. }, ..
            }, .. }, ..
        }))) if rk == "6")));
}

#[test]
fn a_late_listing_keeps_its_bookmark_seed_pending_until_the_card_is_placeable() {
    let _guard = nj_base::testlock::serial();
    for fetch in [SecFetch::Loading, SecFetch::Failed] {
        let mut fixture = Fixture::new();
        let saved = crate::stores::browse::Cursor {
            at: crate::stores::browse::CursorAt::ItemKey {
                sid: crate::catalog::ServerId::from_raw(0),
                rk: "18".into(),
                slot: 17,
            },
            scroll: 900.0,
        };
        let loaded = fixture.listing.clone().with_cursor(saved.clone());
        fixture.listing = crate::stores::browse::ListingSnapshot::fixture(
            crate::catalog::ServerId::from_raw(0),
            Vec::new(),)
        .with_cursor(saved)
        .with_fetch(fetch, -1);
        // Two favorite rows make the document's first block available before its grid arrives.
        let mut sections = fixture.directory.view().sections().to_vec();
        sections.push(crate::stores::browse::SectionView {
            sid: Some(crate::catalog::ServerId::from_raw(1)),
            key: 2,
            kind: SecKind::Movie,
            row: crate::stores::browse::SrcRow {
                section: 1,
                title: "Shared".into(),
                pinned: true,
                ..Default::default()
            },
        });
        fixture.directory = crate::stores::browse::DirectorySnapshot::fixture(1, 0, sections);
        let mut page = fixture.screen();
        let mut output = Vec::new();
        let mut present = nj_machine::present::Present::new();
        page.step(
            &ScreenEvent::Tick(Tick::default()),
            &fixture.cx(None),
            &mut Effects::new(
                &mut output,
                MachineId::Instance(InstanceId(19)),
                &mut present,
            ),
        );
        assert!(
            page.initial,
            "a visible source row must not consume an unplaceable grid bookmark"
        );
        fixture.listing = loaded;
        output.clear();
        page.step(
            &ScreenEvent::Tick(Tick::default()),
            &fixture.cx(None),
            &mut Effects::new(
                &mut output,
                MachineId::Instance(InstanceId(19)),
                &mut present,
            ),
        );
        assert!(!page.initial);
        assert!(output.iter().any(|effect| matches!(effect.fx, Fx::Remember { elem, .. } if elem == page.pair.detail.elems[17])));
    }
}

#[test]
fn switch_diagnostic_requests_type_sort_filter_and_rail_actions() {
    let _guard = nj_base::testlock::serial();
    let mut fixture = Fixture::new();
    let mut sections = fixture.directory.view().sections().to_vec();
    sections.push(crate::stores::browse::SectionView {
        sid: Some(crate::catalog::ServerId::from_raw(0)),
        key: 2,
        kind: SecKind::Show,
        row: crate::stores::browse::SrcRow {
            section: 1,
            title: "Series".into(),
            pinned: true,
            ..Default::default()
        },
    });
    fixture.directory = crate::stores::browse::DirectorySnapshot::fixture(1, 0, sections);
    let mut page = fixture.screen();
    let cx = fixture.cx(None);
    let mut output = Vec::new();
    let mut present = nj_machine::present::Present::new();
    page.command(
        LibraryCmd::SwitchStep(0),
        &cx,
        &mut Effects::new(
            &mut output,
            MachineId::Instance(InstanceId(19)),
            &mut present,
        ),
    );
    assert_eq!(page.wanted_kind, Some(SecKind::Show));
    page.command(
        LibraryCmd::SwitchStep(1),
        &cx,
        &mut Effects::new(
            &mut output,
            MachineId::Instance(InstanceId(19)),
            &mut present,
        ),
    );
    for (step, kind) in [(2, LibraryMenuKind::Sort), (7, LibraryMenuKind::Filter)] {
        output.clear();
        page.command(
            LibraryCmd::SwitchStep(step),
            &cx,
            &mut Effects::new(
                &mut output,
                MachineId::Instance(InstanceId(19)),
                &mut present,
            ),
        );
        assert!(output.iter().any(|e| matches!(&e.fx, Fx::App(AppFx::Library(LibraryReq::Menu {kind: actual, ..})) if *actual == kind)));
    }
    // The last entry asks the server for `Z`; the first, `#`, is the head.
    for step in [12, 13] {
        output.clear();
        page.command(
            LibraryCmd::SwitchStep(step),
            &cx,
            &mut Effects::new(
                &mut output,
                MachineId::Instance(InstanceId(19)),
                &mut present,
            ),
        );
        assert!(output.iter().any(|e| match (step, &e.fx) {
            (12, Fx::App(AppFx::Store(_, crate::stores::StoreCmd::Browse(crate::stores::browse::BrowseCmd::Addressed {
                work: crate::stores::browse::LibraryWork::Jump(letter), ..
            })))) => *letter == 'Z',
            (13, Fx::Remember { elem, .. }) => *elem == page.pair.detail.elems[0],
            _ => false,
        }), "step {step}");
    }
}

#[test]
fn rail_keyboard_ok_and_back_return_the_exact_engine_remembered_item() {
    let _guard = nj_base::testlock::serial();
    for key in [Key::Ok, Key::Back] {
        let fixture = Fixture::new();
        let mut page = fixture.screen();
        let mut engine = FocusEngine::new();
        let grid = page.key(page.pair.detail.elems[17]);
        engine.set(
            OWNER,
            grid,
            Some(page.pair.groups_config().detail),
            By::Restore,
        );
        let mut links = Vec::new();
        <LibraryScreen as Screen<HostFixture>>::links(&page, &mut links);
        let Outcome::Moved { from, to, by } =
            engine.move_dir(OWNER, &page, &links, Dir::Right, &fixture.cx(Some(grid)))
        else {
            panic!("enter rail")
        };
        let mut output = Vec::new();
        let mut present = nj_machine::present::Present::new();
        page.step(
            &ScreenEvent::FocusMoved { from, to, by },
            &fixture.cx(Some(to)),
            &mut Effects::new(
                &mut output,
                MachineId::Instance(InstanceId(19)),
                &mut present,
            ),
        );
        assert!(output.iter().all(|e| !matches!(e.fx, Fx::Remember { .. })));
        output.clear();
        let event = ScreenEvent::Input(nj_machine::machine::InputEvent {
            at: Tick::default(),
            source: nj_machine::machine::Source::Script,
            kind: InputKind::Key {
                key,
                sym: 0,
                wcode: 0,
                edge: Edge::Down,
                at_edge: false,
                held_ms: 0,
            },
        });
        assert_eq!(
            page.step(
                &event,
                &fixture.cx(Some(to)),
                &mut Effects::new(
                    &mut output,
                    MachineId::Instance(InstanceId(19)),
                    &mut present
                )
            ),
            Handled::Yes
        );
        let target = output
            .into_iter()
            .find_map(|e| match e.fx {
                Fx::Deliver(_, Delivery::Screen(ScreenEvent::Enter(Enter::Fresh { focus }))) => {
                    Some(focus)
                }
                _ => None,
            })
            .expect("rail keys request an engine seat, not document Home");
        engine.enter(OWNER, &page, target, None, &fixture.cx(Some(to)));
        assert_eq!(engine.current(OWNER), Some(grid));
    }
}

#[test]
fn rapid_filter_activations_invert_the_pending_desired_value() {
    let _guard = nj_base::testlock::serial();
    let fixture = Fixture::new();
    let mut menu = LibraryMenu::new(
        EntryId(99),
        LibraryMenuArg {
            host: InstanceId(19),
            kind: LibraryMenuKind::Filter,
            target: SectionAddress {
                epoch: 1,
                sid: crate::catalog::ServerId::from_raw(0),
                section: 1,
            },
            anchor: [0; 4],
        },
    );
    let cx = fixture.cx(None);
    menu.redraft(&cx);
    let elem = menu
        .form
        .index_of(&"unwatched".to_string())
        .and_then(|i| menu.form.key_at(i))
        .unwrap()
        .0;
    let mut output = Vec::new();
    let mut present = nj_machine::present::Present::new();
    for _ in 0..2 {
        menu.step(
            &ScreenEvent::Activate(elem),
            &cx,
            &mut Effects::new(
                &mut output,
                MachineId::Instance(InstanceId(99)),
                &mut present,
            ),
        );
        menu.redraft(&cx);
    }
    let desired: Vec<_> = output
        .iter()
        .filter_map(|effect| match &effect.fx {
            Fx::Deliver(
                _,
                Delivery::Screen(ScreenEvent::App(AppMsg::LibraryEdit {
                    edit: QueryEdit::Unwatched(value),
                    ..
                })),
            ) => Some(*value),
            _ => None,
        })
        .collect();
    assert_eq!(desired, vec![true, false]);
    let mut page = fixture.screen();
    for effect in output {
        if let Fx::Deliver(_, Delivery::Screen(ev)) = effect.fx {
            page.step(
                &ev,
                &cx,
                &mut Effects::new(
                    &mut Vec::new(),
                    MachineId::Instance(InstanceId(19)),
                    &mut present,
                ),
            );
        }
    }
    let mut commits = Vec::new();
    page.step(
        &ScreenEvent::WillLeave(nj_machine::machine::Leave::Deeper),
        &cx,
        &mut Effects::new(
            &mut commits,
            MachineId::Instance(InstanceId(19)),
            &mut present,
        ),
    );
    assert!(
        commits.is_empty(),
        "returning to committed filter must not requery"
    );
}

/// **A settled Genre menu drafts nothing on a Tick** (not even its stamp), its genre rows are built
/// on demand, and the genre list is asked for on every Tick — a fetch the store could not start is
/// asked again on the next one. A landing that replaces the genre list re-drafts once (a new list
/// compares by identity, so the same contents in a new list still re-draft: intended), and the
/// focused row keeps its RowKey.
#[test]
fn a_settled_genre_menu_drafts_nothing_until_its_inputs_change() {
    let _guard = nj_base::testlock::serial();
    let mut fixture = Fixture::new();
    let stores = crate::stores::Stores::default();
    stores.browse.borrow_mut().seed_two_source_table_for_test();
    stores.capture_browse(&mut fixture.directory);
    stores.browse_run(BrowseCmd::SetCur(0));
    let sorts = vec![crate::stores::browse::SortEntry {
        desc_key: String::new(),
        key: "titleSort".into(),
        title: "Title".into(),
        default_desc: false,
    }];
    let genres = |n: usize| {
        (0..n)
            .map(|i| crate::stores::browse::GenreEntry { id: format!("g{i}"), title: format!("Genre {i:03}") })
            .collect::<Vec<_>>()
    };
    let land = |fixture: &mut Fixture, list: Vec<crate::stores::browse::GenreEntry>| {
        stores.browse.borrow_mut().seed_query_choices_for_test(sorts.clone(), list);
        fixture.listing = stores.capture_browse(&mut fixture.directory).listing;
    };
    land(&mut fixture, genres(300));
    let id = fixture.listing.view().id().unwrap();
    let entry = EntryId(99);
    let mut menu = LibraryMenu::new(
        entry,
        LibraryMenuArg {
            host: InstanceId(19),
            kind: LibraryMenuKind::Genre,
            target: SectionAddress { epoch: id.epoch, sid: id.sid, section: id.section },
            anchor: [0; 4],
        },
    );
    let mut present = nj_machine::present::Present::new();
    let mut tick = |menu: &mut LibraryMenu, fixture: &Fixture, focus: Option<u32>| -> usize {
        let mut output = Vec::new();
        let cx = fixture.cx(focus.map(|elem| FocusKey { entry, elem }));
        menu.step(
            &ScreenEvent::Tick(Tick { ms: 16, dt_us: 16_000 }),
            &cx,
            &mut Effects::new(&mut output, MachineId::Instance(InstanceId(99)), &mut present),
        );
        output
            .iter()
            .filter(|e| matches!(&e.fx, Fx::App(AppFx::Store(_, crate::stores::StoreCmd::Browse(BrowseCmd::Addressed { work: LibraryWork::Values(crate::browse::FilterDim::Genre), .. })))))
            .count()
    };
    assert_eq!(tick(&mut menu, &fixture, None), 1, "the opened Genre page asks for its list");
    assert_eq!(menu.form.builds(), 1);
    assert_eq!(menu.form.table.n_rows(), 301, "All genres and 300 genres");
    assert!(menu.form.table.sections[0].tail.is_some(), "the genres are built on demand");
    let focused = menu.form.index_of(&"genre:g150".to_string()).and_then(|i| menu.form.key_at(i)).unwrap().0;
    for _ in 0..100 {
        assert_eq!(tick(&mut menu, &fixture, Some(focused)), 1, "every Tick asks again: a refused fetch is retried");
    }
    assert_eq!(menu.form.builds(), 1, "a hundred settled Ticks draft nothing");

    land(&mut fixture, genres(300));
    tick(&mut menu, &fixture, Some(focused));
    assert_eq!(menu.form.builds(), 2, "the same contents in a new list re-draft once");
    tick(&mut menu, &fixture, Some(focused));
    assert_eq!(menu.form.builds(), 2, "and then it settles");
    assert_eq!(menu.form.selected_id().map(String::as_str), Some("genre:g150"), "the focused row survived");
    assert_eq!(menu.form.selected_key(), Some(RowKey(focused)), "under the same RowKey");

    land(&mut fixture, genres(301));
    tick(&mut menu, &fixture, Some(focused));
    assert_eq!(menu.form.builds(), 3, "a changed list re-drafts");
    assert_eq!(menu.form.selected_key(), Some(RowKey(focused)), "the focused row keeps its key");
}

/// The value list opened before its values were here: the panel stands where it will stand with
/// them, whether they are few or many, and a list opened with its values hugs them.
#[test]
fn values_landing_in_an_open_menu_do_not_move_its_panel() {
    let _guard = nj_base::testlock::serial();
    for n in [2, 300] {
        let mut fixture = Fixture::new();
        let stores = crate::stores::Stores::default();
        stores.browse.borrow_mut().seed_two_source_table_for_test();
        stores.browse_run(BrowseCmd::SetCur(0));
        fixture.listing = stores.capture_browse(&mut fixture.directory).listing;
        let id = fixture.listing.view().id().unwrap();
        let arg = LibraryMenuArg {
            host: InstanceId(19),
            kind: LibraryMenuKind::Genre,
            target: SectionAddress { epoch: id.epoch, sid: id.sid, section: id.section },
            anchor: [100.0f32, 400.0, 220.0, 60.0].map(f32::to_bits),
        };
        let mut present = nj_machine::present::Present::new();
        let mut frame = |menu: &mut LibraryMenu, fixture: &Fixture| {
            let cx = fixture.cx(None);
            menu.step(
                &ScreenEvent::Tick(Tick { ms: 16, dt_us: 16_000 }),
                &cx,
                &mut Effects::new(&mut Vec::new(), MachineId::Instance(InstanceId(99)), &mut present),
            );
            let rect = menu.frame(cx.measure);
            [rect.x, rect.y, rect.w, rect.h]
        };
        let mut early = LibraryMenu::new(EntryId(99), arg.clone());
        let waiting = frame(&mut early, &fixture);
        assert_eq!(early.form.table.n_rows(), 2, "All genres, and that they are loading");

        let genres = (0..n).map(|i| crate::stores::browse::GenreEntry {
            id: format!("g{i}"), title: format!("Genre {i:03}") }).collect();
        stores.browse.borrow_mut().seed_query_choices_for_test(Vec::new(), genres);
        fixture.listing = stores.capture_browse(&mut fixture.directory).listing;
        assert_eq!(frame(&mut early, &fixture), waiting, "{n} values");
        assert_eq!(early.form.table.n_rows(), n + 1);

        let mut late = LibraryMenu::new(EntryId(98), arg);
        let hugged = frame(&mut late, &fixture);
        assert_eq!(hugged[3] == waiting[3], n == 300, "{n} values: {hugged:?}");
        assert!(hugged[2] < waiting[2], "no letters, no band");
    }
}
