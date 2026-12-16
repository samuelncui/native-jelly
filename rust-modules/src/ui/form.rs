//! **Declarative forms** — a menu or settings page described as one ordered list of rows, each
//! carrying its own identity, activation kind and action, and a [`FormTable`] that owns the
//! [`TableView`] and the row bindings together.
//!
//! WHY. Every action menu used to build its `Vec<Section>` and a PARALLEL `Vec<Action>` by hand and
//! resolve a press by indexing the second with the table's selection. The two vectors drifted (a
//! row added to one and not the other), and the raw table index doubled as the row's identity, so
//! reordering a page moved its focus keys, its remembered seats and its recorded fingerprints.
//! Here a row is declared ONCE — id, key, kind, action and presentation on one line — so moving a
//! line reorders the page and nothing else, and [`FormTable::set`] replaces the sections AND the
//! bindings in a single call so a lookup can never read a previous rebuild's bindings.
//!
//! Identity has two faces. The `Id` is the page's own enum (or a server's machine id) and is what
//! selection is restored by across rebuilds; the [`RowKey`] is the hand-assigned stable focus key
//! a page hands to the focus layer (never an enum discriminant, layout or hash). The `< ceiling`
//! bound on keys is checked here against a parameter because ui/ cannot name
//! `screens::registry::BAND` (the layer rule in ui/CLAUDE.md); `Dest` ([`RowKind::Nav`]) is likewise
//! a generic, so `SettingsPage` never enters ui/. Lookups are linear scans over the bindings —
//! picker lists reach past a hundred rows and a scan of that is cheaper than a hash; the
//! operation-count test in `form_tests.rs` pins the bound.
//!
//! Three more things a declared row carries for pages that drill in: a [`RowKind::Nav`] row gets the drill-in chevron when it is
//! built; a [`RowKind::Choice`] row declared with [`FormSection::choice`] derives its checkmark from
//! a current-value predicate instead of a hand-set flag; and an item can be
//! [`FormSection::disabled`] — drawn dim, still focusable (the viewer can land on it and read why),
//! and never activated by [`FormTable::activate`], so OK and RIGHT cannot act on it and no caller
//! carries its own guard. A table is (re)installed by one of FOUR operations — [`FormTable::set`]
//! (Settings' snap), [`FormTable::open`], [`FormTable::refresh`], [`FormTable::restore`] — because
//! "the page changed", "the same page's data changed" and "a page came back" want different scroll
//! and pill behaviour. Design record: `docs/player-submenus.md`.
//!
//! Rendering is byte-identical to a hand-built `Vec<Section>`: [`Form`] produces exactly that list
//! and hands it to the existing [`TableView`] path. Design record: `docs/settings-form.md`.

use crate::ui::lazy::RowSource;
use crate::ui::table::{Row, Section, TableView};

/// The largest form whose ids [`FormTable`]'s debug check compares pairwise.
#[cfg(debug_assertions)]
const ID_CHECK_MAX: usize = 1024;

/// A row's stable focus key. Hand-assigned per page, never derived from layout — see the module doc.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowKey(pub u32);

/// A table's row-key map, as the focus layer reads it: `TablePart` translates between the focus
/// key an element carries (a [`RowKey`]'s number) and the row index the [`TableView`] draws.
/// [`FormTable`] implements it; a table with no form has no map and keeps index elements.
pub trait RowKeys {
    fn key_at(&self, index: usize) -> Option<RowKey>;
    fn index_of_key(&self, key: RowKey) -> Option<usize>;
    /// The key the focus engine must be moved to because a rebuild landed the page on a different
    /// row than the one the engine's last key names; `None` when they agree. The page's identity
    /// landing wins over the engine's key until the engine's next `FocusMoved` (see
    /// [`FormTable::note_engine_key`]).
    fn reseat(&self) -> Option<RowKey>;
}

/// A page's row id type names its keys once, so call sites do not repeat them.
pub trait FormId {
    fn key(&self) -> RowKey;
}

/// What activating an item does. Presentation (chevron, knob, checkmark) stays on the [`Row`].
#[derive(Clone, Debug, PartialEq)]
pub enum RowKind<Dest> {
    /// Drill-down: activation pushes `Dest` (the caller's stack executes it).
    Nav(Dest),
    Toggle,
    Choice,
    Button,
}

/// What [`FormTable::activate`] asks the caller to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Activation<A, Dest> {
    Push(Dest),
    Action(A),
}

/// A focusable row's non-visual half, kept parallel to the table by [`FormTable`] alone.
#[derive(Clone, Debug)]
pub struct Binding<Id, A, Dest> {
    pub id: Id,
    pub key: RowKey,
    pub kind: RowKind<Dest>,
    pub action: A,
    /// Set by [`FormSection::disabled`]: [`FormTable::activate`] answers `None`.
    pub disabled: bool,
}

/// A section's on-demand rows: the source the table builds them from, and each row's binding,
/// held here because selection, activation and focus keys read every row's identity (cheap
/// values: an id, a key, an action), not its presentation. A binding [`Form::map`] demotes is
/// `None`: the row is still drawn, never focusable.
struct Tail<Id, A, Dest> {
    rows: std::rc::Rc<dyn RowSource>,
    bindings: Vec<Option<Binding<Id, A, Dest>>>,
}

enum Slot<Id, A, Dest> {
    Item(Binding<Id, A, Dest>, Row),
    /// A separator or note: takes a layout index, has no id/key/action, never focusable.
    Inert(Row),
}

/// One table section: its header (and accessory/dim, carried on a row-less [`Section`]) plus slots.
pub struct FormSection<Id, A, Dest> {
    head: Section,
    visible: bool,
    slots: Vec<Slot<Id, A, Dest>>,
    /// Rows after the slots, built on demand ([`Self::rows`]), with their bindings.
    tail: Option<Tail<Id, A, Dest>>,
    /// The last declaration was an `_if` that held nothing back: a trailing [`Self::disabled`]
    /// then refers to an item that does not exist and must not fall onto the one before it.
    skipped: bool,
}
impl<Id, A, Dest> FormSection<Id, A, Dest> {
    pub fn new(header: impl Into<String>) -> Self {
        Self::from_head(Section::new(header))
    }
    /// A section whose header, accessory and dim are configured on `head` (its rows are ignored).
    pub fn from_head(mut head: Section) -> Self {
        head.rows.clear();
        head.tail = None;
        Self {
            head,
            visible: true,
            slots: Vec::new(),
            tail: None,
            skipped: false,
        }
    }
    /// The one place a slot is appended, so `skipped` cannot outlive the declaration it describes.
    fn push(&mut self, slot: Slot<Id, A, Dest>) {
        self.skipped = false;
        self.slots.push(slot);
    }
    /// `false` drops the whole section (header included) from the built table.
    pub fn visible(mut self, v: bool) -> Self {
        self.visible = v;
        self
    }
    /// A focusable row with an explicit key (dynamic rows: per-page base + position).
    pub fn item_keyed(
        mut self,
        id: Id,
        key: RowKey,
        kind: RowKind<Dest>,
        action: A,
        row: Row,
    ) -> Self {
        // a drill-in row always reads as one: the chevron comes from the kind, never a second call
        // (an explicit trailing icon the caller chose stays)
        let row = match (&kind, row.ticon) {
            (RowKind::Nav(_), None) => row.chevron(true),
            _ => row,
        };
        self.push(Slot::Item(
            Binding {
                id,
                key,
                kind,
                action,
                disabled: false,
            },
            row,
        ));
        self
    }
    /// Mark the item just declared DISABLED when `cond` holds: drawn dim ([`Row::dim`]), still
    /// focusable, and never activated ([`FormTable::activate`] answers `None` for OK and RIGHT
    /// alike). A no-op when the last slot is not an item, and when the last declaration was an
    /// [`Self::item_if`] / [`Self::item_keyed_if`] that was skipped: `.item_if(false, …)
    /// .disabled(true)` ("dim it during this state") must not dim the row BEFORE the one that was
    /// never declared.
    pub fn disabled(mut self, cond: bool) -> Self {
        if let Some(Slot::Item(b, row)) = self.slots.last_mut().filter(|_| cond && !self.skipped) {
            b.disabled = true;
            row.dim = true;
        }
        self
    }
    pub fn item_keyed_if(
        mut self,
        cond: bool,
        id: Id,
        key: RowKey,
        kind: RowKind<Dest>,
        action: A,
        row: Row,
    ) -> Self {
        if cond {
            self.item_keyed(id, key, kind, action, row)
        } else {
            self.skipped = true;
            self
        }
    }
    /// The grouping hairline: consumes a layout index, never focusable, never bound.
    pub fn separator(mut self) -> Self {
        self.push(Slot::Inert(Row::separator()));
        self
    }
    /// A one-line informational note: consumes a layout index, never focusable, never bound.
    pub fn note(mut self, text: impl Into<String>) -> Self {
        self.push(Slot::Inert(Row::note(text)));
        self
    }
    /// **Rows built on demand**, after every row declared so far: the table lays them out from
    /// their count (each is a plain row) and builds only those drawn ([`crate::ui::lazy`]);
    /// `bindings` gives each row's binding, one per row, in order. The section's last declaration:
    /// a section has at most one such run, at its end.
    pub fn rows(mut self, rows: impl RowSource + 'static, bindings: Vec<Binding<Id, A, Dest>>) -> Self {
        assert_eq!(rows.len(), bindings.len(), "form: one binding per on-demand row");
        assert!(self.tail.is_none(), "form: a section has one run of on-demand rows");
        self.skipped = false;
        self.tail = Some(Tail { rows: std::rc::Rc::new(rows), bindings: bindings.into_iter().map(Some).collect() });
        self
    }
    /// Every binding in layout order: the slots', then the tail's.
    fn bindings(&self) -> impl Iterator<Item = Option<&Binding<Id, A, Dest>>> {
        let slots = self.slots.iter().map(|slot| match slot {
            Slot::Item(b, _) => Some(b),
            Slot::Inert(_) => None,
        });
        slots.chain(self.tail.iter().flat_map(|t| t.bindings.iter().map(Option::as_ref)))
    }
}
impl<Id: FormId, A, Dest> FormSection<Id, A, Dest> {
    /// A focusable row; its key comes from [`FormId::key`].
    pub fn item(self, id: Id, kind: RowKind<Dest>, action: A, row: Row) -> Self {
        let key = id.key();
        self.item_keyed(id, key, kind, action, row)
    }
    /// A [`RowKind::Choice`] row whose checkmark is derived, not hand-set: it is checked when
    /// `is_current(&id)` holds, so a picker declares its rows once and passes the page's current
    /// value as a predicate at build.
    pub fn choice(self, id: Id, action: A, row: Row, is_current: impl Fn(&Id) -> bool) -> Self {
        let row = row.checked(is_current(&id));
        self.item(id, RowKind::Choice, action, row)
    }
    /// [`Self::item`] when `cond` holds, else nothing.
    pub fn item_if(mut self, cond: bool, id: Id, kind: RowKind<Dest>, action: A, row: Row) -> Self {
        if cond {
            self.item(id, kind, action, row)
        } else {
            self.skipped = true;
            self
        }
    }
}

/// An ordered list of sections, built by a PURE function of plain inputs.
pub struct Form<Id, A, Dest> {
    sections: Vec<FormSection<Id, A, Dest>>,
}
impl<Id, A, Dest> Default for Form<Id, A, Dest> {
    fn default() -> Self {
        Self::new()
    }
}
impl<Id, A, Dest> Form<Id, A, Dest> {
    pub fn new() -> Self {
        Self {
            sections: Vec::new(),
        }
    }
    pub fn section(mut self, s: FormSection<Id, A, Dest>) -> Self {
        self.sections.push(s);
        self
    }
    /// Does the built form hold a focusable row `id` (in a visible section)? What a rebuild asks
    /// before it names a row to land on, so the landing never depends on a stale position.
    pub fn contains(&self, id: &Id) -> bool
    where
        Id: PartialEq,
    {
        self.sections
            .iter()
            .filter(|s| s.visible)
            .flat_map(|s| s.bindings())
            .any(|b| b.is_some_and(|b| &b.id == id))
    }
    /// The form's slots in layout order (visible sections only): `Some(binding)` for a focusable
    /// row, `None` for a separator or note. A READ of what was declared — for a caller that must
    /// stamp the layout (a change-detection key) without keeping a second list of it.
    pub fn slots(&self) -> Vec<Option<&Binding<Id, A, Dest>>> {
        self.sections.iter().filter(|s| s.visible).flat_map(|s| s.bindings()).collect()
    }
    /// Re-type every focusable row: `f` gets each binding and answers its replacement, or `None` to
    /// demote the row to an inert slot — still DRAWN exactly as declared, but never focusable.
    /// Sections, headers, accessories and every row's presentation pass through untouched, so a
    /// shared builder (`appkit::source_list::form`) serves a surface that has its own row identities.
    pub fn map<Id2, A2>(self, mut f: impl FnMut(Binding<Id, A, Dest>) -> Option<Binding<Id2, A2, Dest>>) -> Form<Id2, A2, Dest> {
        Form {
            sections: self
                .sections
                .into_iter()
                .map(|fs| FormSection {
                    head: fs.head,
                    visible: fs.visible,
                    skipped: fs.skipped,
                    slots: fs
                        .slots
                        .into_iter()
                        .map(|slot| match slot {
                            Slot::Item(b, row) => match f(b) {
                                Some(b2) => Slot::Item(b2, row),
                                None => Slot::Inert(row),
                            },
                            Slot::Inert(row) => Slot::Inert(row),
                        })
                        .collect(),
                    // a binding mapped to None leaves its row drawn but never focusable, as a slot's
                    tail: fs.tail.map(|t| Tail {
                        rows: t.rows,
                        bindings: t.bindings.into_iter().map(|b| b.and_then(&mut f)).collect(),
                    }),
                })
                .collect(),
        }
    }
    /// Exactly the `Vec<Section>` a hand builder would make, and the bindings indexed by GLOBAL
    /// row index (`None` at inert slots).
    fn build(self) -> (Vec<Section>, Vec<Option<Binding<Id, A, Dest>>>) {
        let mut sections = Vec::new();
        let mut bindings = Vec::new();
        for fs in self.sections.into_iter().filter(|s| s.visible) {
            let mut sec = fs.head;
            for slot in fs.slots {
                match slot {
                    Slot::Item(b, row) => {
                        sec.rows.push(row);
                        bindings.push(Some(b));
                    }
                    Slot::Inert(row) => {
                        sec.rows.push(row);
                        bindings.push(None);
                    }
                }
            }
            if let Some(tail) = fs.tail {
                sec.tail = Some(tail.rows);
                bindings.extend(tail.bindings);
            }
            sections.push(sec);
        }
        (sections, bindings)
    }
}

/// A [`TableView`] and its row bindings, replaced together by [`FormTable::set`].
pub struct FormTable<Id, A, Dest> {
    pub table: TableView,
    bindings: Vec<Option<Binding<Id, A, Dest>>>,
    key_ceiling: u32,
    /// The key the focus engine last reported holding. A rebuild can reassign it to another row
    /// (a position-keyed row moves up), so it is compared by identity after [`Self::set`].
    /// `None` while focus is off the table.
    engine_key: Option<RowKey>,
    /// Set by [`Self::set`] when the landed row is not the engine's row; cleared by
    /// [`Self::note_engine_key`].
    reseat: Option<RowKey>,
    /// What the rows were last built from ([`Self::sync`]); a version type of the page's choosing.
    version: Option<Box<dyn std::any::Any>>,
    /// How many times [`Self::sync`] built.
    #[cfg(test)]
    builds: usize,
}
impl<Id: PartialEq + Clone, A: Clone, Dest: Clone> FormTable<Id, A, Dest> {
    /// `key_ceiling`: every [`RowKey`] must be below it (the page's key band; debug-asserted).
    pub const fn new(key_ceiling: u32) -> Self {
        Self {
            table: TableView::new(),
            bindings: Vec::new(),
            key_ceiling,
            engine_key: None,
            reseat: None,
            version: None,
            #[cfg(test)]
            builds: 0,
        }
    }

    /// **Re-read the page only when what its rows are built from changed.** `version` names that
    /// (scalars, store generations, a listing id, and shared lists by [`crate::ui::lazy::Identity`]
    /// — never the rows themselves, which a frame would then copy and compare whole). When it equals
    /// the version of the last `sync`, nothing is built and `None` comes back; otherwise `build` runs
    /// and its result comes back for the page to install with whichever operation fits ([`Self::set`],
    /// [`Self::set_or_open`], [`Self::refresh`], …), so identity landing and the destructive-row rule
    /// stay the page's. A page whose rows also change on an event it handles calls [`Self::forget`].
    pub fn sync<V: PartialEq + 'static, F>(&mut self, version: V, build: impl FnOnce() -> F) -> Option<F> {
        if self.version.as_ref().and_then(|v| v.downcast_ref::<V>()) == Some(&version) {
            return None;
        }
        self.version = Some(Box::new(version));
        #[cfg(test)]
        {
            self.builds += 1;
        }
        Some(build())
    }

    /// How many times [`Self::sync`] built (tests pin that an unchanged version builds nothing).
    #[cfg(test)]
    pub(crate) fn builds(&self) -> usize {
        self.builds
    }

    /// Forget the version of the last [`Self::sync`], so the next one builds.
    pub fn forget(&mut self) {
        self.version = None;
    }

    /// Replace the table's sections AND the bindings in one step.
    ///
    /// Selection: `keep` present in the new form keeps its row. A `keep` that vanished lands on the
    /// nearest surviving selectable row in the OLD order (the next one after it, else the previous).
    /// `keep == None` (or nothing survives) opens on [`TableView::opening_row`], so a menu never
    /// starts on a destructive row. The pill snaps and the scroll returns to the top; for a page
    /// that keeps its scroll use [`Self::refresh`], to reinstate a saved one [`Self::restore`].
    pub fn set(&mut self, form: Form<Id, A, Dest>, keep: Option<&Id>) {
        self.install_keeping(form, keep, false, true);
    }

    /// [`Self::set`] for an ACTION MENU rebuilt under an open panel: a `keep` that vanished does
    /// NOT slide onto its neighbour (which could be a destructive row — *Sign out* once *Change
    /// profile* is hidden) but opens afresh on [`TableView::opening_row`], exactly as the first build does.
    pub fn set_or_open(&mut self, form: Form<Id, A, Dest>, keep: Option<&Id>) {
        self.install_keeping(form, keep, false, false);
    }

    /// [`Self::set`] for a rebuild that happens UNDER the cursor and must not move the scroll or
    /// the highlight pill — a toggled switch on a list that has scrolled: the pill and the scroll
    /// keep gliding from where they are instead of snapping (`TableView::set_sections`'s `slide`).
    /// A landing that finds no row to keep still OPENS afresh, snapped.
    pub fn set_sliding(&mut self, form: Form<Id, A, Dest>, keep: Option<&Id>) {
        self.install_keeping(form, keep, true, true);
    }

    /// The shared body of [`Self::set`], [`Self::set_or_open`] and [`Self::set_sliding`]: land on
    /// `keep` by identity (`neighbour`: else its nearest survivor), snapping unless `slide`.
    fn install_keeping(&mut self, form: Form<Id, A, Dest>, keep: Option<&Id>, slide: bool, neighbour: bool) {
        let (sections, bindings) = self.check(form);
        let landing = keep.and_then(|k| self.landing_for(k, &bindings, neighbour));
        self.bindings = bindings;
        match landing {
            Some(i) => self.table.set_sections(sections, i as i32, slide),
            None => self.table.open_sections(sections),
        }
        self.reseat_after_install();
    }

    /// **Open** a page: snap the pill, scroll to the top and focus `initial` when the form has it,
    /// else [`TableView::opening_row`] (never a destructive row). Unlike [`Self::set`] there is no
    /// old order to fall back through: a page's initial focus is an explicit id the caller chose,
    /// and a missing one is simply "no initial".
    pub fn open(&mut self, form: Form<Id, A, Dest>, initial: Option<&Id>) {
        let (sections, bindings) = self.check(form);
        let at = initial.and_then(|id| Self::position_of(&bindings, id));
        self.bindings = bindings;
        match at {
            Some(i) => self.table.set_sections(sections, i as i32, false),
            None => self.table.open_sections(sections),
        }
        self.reseat_after_install();
    }

    /// **Refresh** the page in place: the same page whose data changed (a live poll added a row).
    /// The scroll and the pill are kept, the selection is restored by the id it was on (falling
    /// back through the old order as [`Self::set`] does) and the pill SLIDES to it, so a row
    /// appearing above the viewer moves the highlight rather than teleporting it.
    pub fn refresh(&mut self, form: Form<Id, A, Dest>) {
        self.refresh_with(form, None, None);
    }

    /// [`Self::refresh`] with two explicit ids, for a page whose focus is not always where the
    /// viewer left it. Landing order: `prefer` (an id the page banked while its row was away and
    /// wants back the moment it returns), the id the table was on, `fallback` (the page's own
    /// "sensible row" when the viewer's row is gone, e.g. the checked track), then the old-order
    /// neighbour as in [`Self::set`]. Each step applies only when the new form still has that id.
    pub fn refresh_with(&mut self, form: Form<Id, A, Dest>, prefer: Option<&Id>, fallback: Option<&Id>) {
        let (sections, bindings) = self.check(form);
        let find = |id: &Id| Self::position_of(&bindings, id);
        let keep = self.selected_id().cloned();
        let landing = prefer
            .and_then(find)
            .or_else(|| keep.as_ref().and_then(find))
            .or_else(|| fallback.and_then(find))
            .or_else(|| keep.as_ref().and_then(|k| self.landing_for(k, &bindings, true)));
        self.bindings = bindings;
        self.table.set_sections_or_open(sections, landing.map(|i| i as i32), true);
        self.reseat_after_install();
    }

    /// **Restore** a saved view: the page returning from a drill-in. Selection snaps to `id` (else
    /// [`TableView::opening_row`]) and the scroll is put back at `scroll` (see
    /// [`TableView::scroll_pos`]), so the list comes back exactly as it was left.
    pub fn restore(&mut self, form: Form<Id, A, Dest>, id: Option<&Id>, scroll: f32) {
        let (sections, bindings) = self.check(form);
        let at = id.and_then(|id| Self::position_of(&bindings, id));
        self.bindings = bindings;
        self.table.restore_sections(sections, at.map(|i| i as i32), scroll);
        self.reseat_after_install();
    }

    fn position_of(bindings: &[Option<Binding<Id, A, Dest>>], id: &Id) -> Option<usize> {
        bindings.iter().position(|b| b.as_ref().is_some_and(|b| &b.id == id))
    }

    /// Build the form and, in debug builds, assert its ids and keys are unique and below the ceiling.
    fn check(&self, form: Form<Id, A, Dest>) -> (Vec<Section>, Vec<Option<Binding<Id, A, Dest>>>) {
        let (sections, bindings) = form.build();
        #[cfg(debug_assertions)]
        {
            let items: Vec<&Binding<Id, A, Dest>> = bindings.iter().flatten().collect();
            let mut keys = std::collections::HashSet::with_capacity(items.len());
            for a in &items {
                assert!(
                    a.key.0 < self.key_ceiling,
                    "form: RowKey({}) is not below the key ceiling {}",
                    a.key.0,
                    self.key_ceiling
                );
                assert!(keys.insert(a.key), "form: duplicate RowKey({}) in one set()", a.key.0);
            }
            // Ids are only `PartialEq` (a picker's id is a JSON value), so they are compared pairwise,
            // which a list of thousands (a server's tag list) cannot afford on every install. Such a
            // list's ids are interned to its keys (`screens::library::menu::number`), so the key
            // check above already covers it.
            if items.len() <= ID_CHECK_MAX {
                for (i, a) in items.iter().enumerate() {
                    assert!(items[i + 1..].iter().all(|b| a.id != b.id), "form: duplicate row Id in one set()");
                }
            }
        }
        (sections, bindings)
    }

    /// The landing is by identity; the engine still holds the key it had. If that key no longer
    /// names the landed row (the row moved, or vanished), the landing wins.
    fn reseat_after_install(&mut self) {
        let landed = self.selected_id();
        self.reseat = self.engine_key.and_then(|held| {
            let names = self.index_of_key(held).and_then(|i| self.id_at(i));
            (names != landed).then(|| self.key_at(self.table.sel.max(0) as usize)).flatten()
        });
    }

    /// Record the key the focus engine now holds (`None`: focus is off the table — the band, an
    /// alert). Call it from the page's `FocusMoved` handler; it ends any pending [`Self::reseat`].
    pub fn note_engine_key(&mut self, key: Option<RowKey>) {
        self.engine_key = key.filter(|k| self.index_of_key(*k).is_some());
        self.reseat = None;
    }

    /// The new index `keep` lands on, or `None` when nothing (keep or a neighbour) survives.
    fn landing_for(&self, keep: &Id, new: &[Option<Binding<Id, A, Dest>>], neighbour: bool) -> Option<usize> {
        let find = |id: &Id| Self::position_of(new, id);
        if let Some(i) = find(keep) {
            return Some(i);
        }
        if !neighbour {
            return None;
        }
        let old_at = self.index_of(keep)?;
        let survivor = |j: usize| self.bindings[j].as_ref().and_then(|b| find(&b.id));
        (old_at + 1..self.bindings.len())
            .find_map(survivor)
            .or_else(|| (0..old_at).rev().find_map(survivor))
    }

    pub fn binding_at(&self, index: usize) -> Option<&Binding<Id, A, Dest>> {
        self.bindings.get(index)?.as_ref()
    }
    pub fn id_at(&self, index: usize) -> Option<&Id> {
        self.binding_at(index).map(|b| &b.id)
    }
    pub fn key_at(&self, index: usize) -> Option<RowKey> {
        self.binding_at(index).map(|b| b.key)
    }
    pub fn index_of(&self, id: &Id) -> Option<usize> {
        Self::position_of(&self.bindings, id)
    }
    pub fn index_of_key(&self, key: RowKey) -> Option<usize> {
        self.bindings
            .iter()
            .position(|b| b.as_ref().is_some_and(|b| b.key == key))
    }
    /// The id under the table's current selection.
    pub fn selected_id(&self) -> Option<&Id> {
        usize::try_from(self.table.sel)
            .ok()
            .and_then(|i| self.id_at(i))
    }
    /// The key of the selected row.
    pub fn selected_key(&self) -> Option<RowKey> {
        usize::try_from(self.table.sel).ok().and_then(|i| self.key_at(i))
    }
    /// The key of the row a menu OPENS on ([`TableView::opening_row`]): never a destructive row
    /// while any other is on offer.
    pub fn opening_key(&self) -> Option<RowKey> {
        usize::try_from(self.table.opening_row()).ok().and_then(|i| self.key_at(i))
    }
    /// How many rows can be focused (the items, not the separators and notes).
    pub fn focusable_len(&self) -> usize {
        self.bindings.iter().flatten().count()
    }
    /// The focusable row one step `delta` (-1 / +1) from `from`, or `None` at either end (a menu
    /// never wraps). Separators and notes are stepped over.
    pub fn step_key(&self, from: RowKey, delta: i32) -> Option<RowKey> {
        let at = self.index_of_key(from)?;
        let next = self.table.next_selectable(at as i32, delta)?;
        self.key_at(usize::try_from(next).ok()?)
    }
    /// What activating the row at `index` asks for: `Push(dest)` for a Nav item, else the action.
    /// `None` for an inert slot, an index off the end, or a [`FormSection::disabled`] item.
    pub fn activate(&self, index: usize) -> Option<Activation<A, Dest>> {
        let b = self.binding_at(index).filter(|b| !b.disabled)?;
        Some(match &b.kind {
            RowKind::Nav(d) => Activation::Push(d.clone()),
            _ => Activation::Action(b.action.clone()),
        })
    }
}

impl<Id: PartialEq + Clone, A: Clone, Dest: Clone> RowKeys for FormTable<Id, A, Dest> {
    fn key_at(&self, index: usize) -> Option<RowKey> {
        Self::key_at(self, index)
    }
    fn index_of_key(&self, key: RowKey) -> Option<usize> {
        Self::index_of_key(self, key)
    }
    fn reseat(&self) -> Option<RowKey> {
        self.reseat
    }
}
