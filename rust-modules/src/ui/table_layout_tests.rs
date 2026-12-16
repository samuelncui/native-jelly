//! The cached layout ([`Layout`]) answers exactly what the per-question walk it replaced answered,
//! and a long table costs what is on screen.
//!
//! The reference implementations below are the walk-every-row queries as they stood before the
//! cache, kept here (and only here) as the oracle.
use super::*;
use nj_machine::machine::Measure;

/// A tiny deterministic generator, so a failure names a seed that reproduces it.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n.max(1)
    }
    fn f(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * (self.next() as f32 / (u32::MAX >> 1) as f32).min(1.0)
    }
}

/// A random table: sections with and without headers (some empty), plain, two-line, separator and
/// note rows (with assorted wrapped line counts), with or without a title band and tall rows.
fn random_table(seed: u64) -> TableView {
    let mut g = Lcg(seed);
    let mut sections = Vec::new();
    for s in 0..1 + g.below(5) {
        let header = if g.below(3) == 0 { String::new() } else { format!("Section {s}") };
        let mut sec = Section::new(header);
        for r in 0..g.below(30) {
            let row = match g.below(8) {
                0 => Row::separator(),
                1 => {
                    let note = Row::note(format!("note {s}.{r}"));
                    note.note_lines.set(1 + g.below(4) as u8);
                    note
                }
                2 | 3 => Row::new(format!("row {s}.{r}")).detail("detail"),
                _ => Row::new(format!("row {s}.{r}")),
            };
            sec = sec.row(row);
        }
        sections.push(sec);
    }
    let mut t = TableView::new();
    t.tall_rows(g.below(2) == 0);
    t.set_sections(sections, 0, false);
    if g.below(3) == 0 {
        t.set_title(Some("Title".into()));
    }
    let max = (t.content_h() - 300.0).max(0.0);
    t.scroll.jump(g.f(0.0, max));
    t
}

fn ref_rows(t: &TableView) -> Vec<&Row> {
    t.sections.iter().flat_map(|s| s.rows.iter()).collect()
}
fn ref_row_top(t: &TableView, target: i32) -> f32 {
    let mut out = 0.0;
    t.walk_uncached(|y, gi, _| if gi == target { out = y });
    out
}
fn ref_row_height(t: &TableView, target: i32) -> f32 {
    usize::try_from(target)
        .ok()
        .and_then(|i| ref_rows(t).get(i).map(|r| r.height_in(t.tall_row_h())))
        .unwrap_or(ROW_H)
}
fn ref_content_h(t: &TableView) -> f32 {
    let mut h = 0.0;
    t.walk_uncached(|y, gi, _| if gi >= 0 { h = y });
    h + ref_row_height(t, t.n_rows() - 1)
}
fn ref_section_of_row(t: &TableView, gi: i32) -> usize {
    let mut n = 0i32;
    for (si, sec) in t.sections.iter().enumerate() {
        n += sec.rows.len() as i32;
        if gi < n {
            return si;
        }
    }
    0
}
fn ref_row_frame(t: &TableView, frame: Rect, i: i32) -> Option<Rect> {
    let rows = ref_rows(t);
    let mut out = None;
    t.walk_uncached(|cy, gi, _| {
        if gi == i && gi >= 0 && !rows[gi as usize].sep {
            out = Some(t.row_band(frame, cy, rows[gi as usize].height_in(t.tall_row_h())));
        }
    });
    out
}
fn ref_hit_row(t: &TableView, frame: Rect, mx: f32, my: f32) -> Option<i32> {
    if !frame.contains(mx, my) {
        return None;
    }
    let rows = ref_rows(t);
    let top0 = frame.y + TOP_PAD;
    let mut hit = None;
    t.walk_uncached(|cy, gi, _| {
        if gi < 0 || rows[gi as usize].sep {
            return;
        }
        let sy = top0 + cy - t.scroll.pos;
        if my >= sy && my <= sy + rows[gi as usize].height_in(t.tall_row_h()) {
            hit = Some(gi);
        }
    });
    hit
}
fn ref_visible_row_frames(t: &TableView, frame: Rect) -> Vec<(usize, Rect)> {
    let rows = ref_rows(t);
    let mut out = Vec::new();
    t.walk_uncached(|cy, gi, _| {
        if gi < 0 || rows[gi as usize].sep {
            return;
        }
        let rect = t.row_band(frame, cy, rows[gi as usize].height_in(t.tall_row_h()));
        if rect.y + rect.h > frame.y && rect.y < frame.y + frame.h {
            out.push((gi as usize, rect));
        }
    });
    out
}
/// Would [`TableView::draw`] put ink down for this walk event? Its own per-event culls, verbatim.
fn draw_reaches(t: &TableView, frame: Rect, cy: f32, gi: i32) -> bool {
    let sy = frame.y + TOP_PAD + cy - t.scroll.pos;
    let (vis_top, vis_bot) = (frame.y, frame.y + frame.h);
    match gi {
        WALK_DIVIDER => {
            let y = sy - DIV_H * 0.5;
            y + 2.0 > vis_top && y < vis_bot
        }
        WALK_TITLE | -1 => sy + HDR_H > vis_top && sy < vis_bot,
        _ => {
            let h = ref_rows(t)[gi as usize].height_in(t.tall_row_h());
            !(sy + h < vis_top || sy > vis_bot)
        }
    }
}

fn bits(r: Option<Rect>) -> Option<[u32; 4]> {
    r.map(|r| [r.x.to_bits(), r.y.to_bits(), r.w.to_bits(), r.h.to_bits()])
}

/// **Every cached query answers bit for bit what the walk answered**, over random tables, frames,
/// scrolls and pointer positions — and the draw's window holds every event the draw would ink.
#[test]
fn the_cached_layout_answers_what_the_walk_answered() {
    let _serial = nj_base::testlock::serial();
    for seed in 0..400u64 {
        let t = random_table(seed);
        let mut g = Lcg(seed ^ 0x9e37_79b9);
        let frame = Rect::new(g.f(0.0, 200.0), g.f(0.0, 200.0), g.f(300.0, 900.0), g.f(120.0, 900.0));
        let n = t.n_rows();
        assert_eq!(t.content_h().to_bits(), ref_content_h(&t).to_bits(), "seed {seed}: content_h");
        assert_eq!(t.measured_height().to_bits(), {
            if n == 0 { 120.0f32 } else { ref_content_h(&t) + TOP_PAD + BOT_PAD }
        }.to_bits(), "seed {seed}: measured_height");
        for i in -4..n + 2 {
            assert_eq!(t.row_top(i).to_bits(), ref_row_top(&t, i).to_bits(), "seed {seed}: row_top({i})");
            assert_eq!(t.row_height(i).to_bits(), ref_row_height(&t, i).to_bits(), "seed {seed}: row_height({i})");
            assert_eq!(t.section_of_row(i), ref_section_of_row(&t, i), "seed {seed}: section_of_row({i})");
            assert_eq!(bits(t.row_frame(frame, i)), bits(ref_row_frame(&t, frame, i)), "seed {seed}: row_frame({i})");
            if (0..n).contains(&i) {
                assert!(std::ptr::eq(&*t.rows_at(i), ref_rows(&t)[i as usize]), "seed {seed}: rows_at({i})");
            }
        }
        let mut got = Vec::new();
        t.visible_row_frames(frame, |i, r| got.push((i, bits(Some(r)))));
        let want: Vec<_> = ref_visible_row_frames(&t, frame).into_iter().map(|(i, r)| (i, bits(Some(r)))).collect();
        assert_eq!(got, want, "seed {seed}: visible_row_frames");
        // pointer positions: random, plus every row boundary (two bands share it) and its neighbours
        let mut ys: Vec<f32> = (0..40).map(|_| g.f(frame.y - 20.0, frame.y + frame.h + 20.0)).collect();
        for i in 0..n {
            let sy = frame.y + TOP_PAD + ref_row_top(&t, i) - t.scroll.pos;
            ys.extend([sy, sy - 0.5, sy + 0.5, sy + ref_row_height(&t, i)]);
        }
        for my in ys {
            let mx = frame.x + frame.w * 0.5;
            assert_eq!(t.hit_row(frame, mx, my), ref_hit_row(&t, frame, mx, my), "seed {seed}: hit_row(y = {my})");
        }
        let window = t.window(frame);
        let mut index = 0;
        t.walk_uncached(|cy, gi, _| {
            if draw_reaches(&t, frame, cy, gi) {
                assert!(window.contains(&index), "seed {seed}: event {index} (gi {gi}) draws but is outside {window:?}");
            }
            index += 1;
        });
    }
}

/// A note that re-wraps moves every row under it: `fit_notes` drops the layout, so the next
/// query reads the new heights.
#[test]
fn a_rewrapped_note_moves_the_rows_below_it() {
    let _serial = nj_base::testlock::serial();
    let mut t = TableView::new();
    t.set_sections(vec![Section::new("").row(Row::note("a note")).row(Row::new("below"))], 1, false);
    // lay out with the note at three lines, so a layout that survived the re-wrap would answer a
    // three-line note's height
    t.rows_at(0).note_lines.set(3);
    t.layout.borrow_mut().take();
    let stale = t.row_top(1);
    t.fit_notes(400.0, &crate::ui::fixture::FixtureMeasure);
    let lines = t.rows_at(0).note_lines.get();
    let expected = (f32::from(lines) * NOTE_LEADING + 2.0 * NOTE_PAD).max(ROW_H);
    assert_eq!(t.row_top(1), expected, "the row below follows the note's measured height");
    assert_eq!(t.row_top(1), ref_row_top(&t, 1));
    assert_ne!(t.row_top(1), stale, "the layout from before the re-wrap was dropped");
}

/// **Opening new rows of the same shape reads the new rows.** Content with the same section and
/// row counts but a different split between sections (`[2][1]` then `[1][2]`) must not be read
/// through the previous layout's row map: `opening_row` runs before the selection is settled.
#[test]
fn opening_rows_of_the_same_shape_reads_the_new_rows() {
    let _serial = nj_base::testlock::serial();
    let two_one = || vec![
        Section::new("A").row(Row::new("a0")).row(Row::new("a1")),
        Section::new("B").row(Row::new("b0")),
    ];
    // the new first section opens on a separator and a destructive row: the opening row is the
    // first selectable non-destructive one, the second section's first row
    let one_two = || vec![
        Section::new("A").row(Row::separator()),
        Section::new("B").row(Row::new("Sign out").destructive(true)).row(Row::new("safe")),
    ];
    let mut t = TableView::new();
    t.set_sections(two_one(), 0, false);
    assert_eq!(t.row_top(2), ref_row_top(&t, 2), "lay the old rows out");
    t.open_sections(one_two());
    assert_eq!(t.sel, 2, "opens on the new content's safe row");
    let mut t = TableView::new();
    t.set_sections(two_one(), 0, false);
    let _ = t.row_top(2);
    t.set_sections_or_open(one_two(), None, true);
    assert_eq!(t.sel, 2, "set_sections_or_open(None) opens on the new content's safe row");
}

fn long_table(rows: usize) -> TableView {
    let mut sec = Section::new("Values");
    for i in 0..rows {
        sec = sec.row(Row::new(format!("value {i:05} of a server list")).server_label());
    }
    let mut t = TableView::new();
    t.compact = true;
    t.set_sections(vec![sec], (rows / 2) as i32, false);
    t
}

fn settle(t: &mut TableView, frame: Rect) {
    for _ in 0..600 {
        t.update(1.0 / 60.0, frame.h);
    }
}

fn visits(f: impl FnOnce()) -> usize {
    VISITS.with(|v| v.set(0));
    f();
    VISITS.with(|v| v.get())
}

/// **A ten-thousand-row table costs what is on screen**: the draw, a pointer hit and the stop
/// registration each visit at most the visible rows plus a few around the edges, wherever the
/// list is scrolled.
#[test]
fn a_long_table_visits_only_its_visible_rows() {
    let _serial = nj_base::testlock::serial();
    const ROWS: usize = 10_000;
    let frame = Rect::new(200.0, 160.0, 600.0, 740.0);
    let on_screen = (frame.h / ROW_H).ceil() as usize + 1;
    let budget = on_screen + 4;
    let measure = crate::ui::fixture::FixtureMeasure;
    for at in [0, 37, ROWS / 2, ROWS - 1] {
        let mut t = long_table(ROWS);
        let sections = std::mem::take(&mut t.sections);
        t.set_sections(sections, at as i32, false);
        settle(&mut t, frame);
        let drawn = visits(|| t.draw(Painter::root(), frame, &measure));
        assert!(drawn <= budget, "row {at}: the draw visited {drawn} rows, budget {budget}");
        let hit = visits(|| {
            t.hit_row(frame, frame.x + 10.0, frame.y + frame.h * 0.5);
        });
        assert!(hit <= budget, "row {at}: a hit test visited {hit} rows, budget {budget}");
        let mut stops = 0;
        let registered = visits(|| t.visible_row_frames(frame, |_, _| stops += 1));
        assert!(registered <= budget, "row {at}: stop registration visited {registered} rows, budget {budget}");
        assert!((on_screen - 2..=on_screen).contains(&stops), "row {at}: {stops} stops for ~{on_screen} visible rows");
        let sel = t.row_frame(frame, t.sel).expect("the selected row has a frame");
        assert!(sel.y >= frame.y && sel.y + sel.h <= frame.y + frame.h, "row {at}: the selection rests on screen");
    }
}

/// The measure is not consulted for rows off screen either: drawing a long table measures about
/// as many runs as drawing a short one.
#[test]
fn a_long_table_draw_measures_only_visible_rows() {
    let _serial = nj_base::testlock::serial();
    struct Counting(std::cell::Cell<usize>);
    impl Measure for Counting {
        fn width(&self, text: &std::ffi::CStr, size: i32, bold: bool) -> f32 {
            self.0.set(self.0.get() + 1);
            crate::ui::fixture::FixtureMeasure.width(text, size, bold)
        }
        fn cap_h(&self, size: i32) -> f32 {
            crate::ui::fixture::FixtureMeasure.cap_h(size)
        }
        fn line_h(&self, size: i32) -> f32 {
            crate::ui::fixture::FixtureMeasure.line_h(size)
        }
    }
    let frame = Rect::new(200.0, 160.0, 600.0, 740.0);
    let count = |rows: usize| {
        let mut t = long_table(rows);
        settle(&mut t, frame);
        let m = Counting(std::cell::Cell::new(0));
        t.draw(Painter::root(), frame, &m);
        m.0.get()
    };
    let short = count(40);
    let long = count(10_000);
    assert!(long <= short + 8, "drawing 10000 rows measured {long} runs, 40 rows {short}");
}

/// The cached panel width is the width measured afresh, across mutations (new sections, a title,
/// a row edited in place, the size class), for each measure a table may live under.
#[test]
fn the_cached_width_is_the_measured_width() {
    let _serial = nj_base::testlock::serial();
    let fixture = crate::ui::fixture::FixtureMeasure;
    let shipped = nj_base::fontcov::advances::ShippedMeasure;
    for m in [&fixture as &dyn Measure, &shipped] {
        let mut t = long_table(50);
        let same = |t: &TableView, what: &str| {
            assert_eq!(t.measured_width(m).to_bits(), t.measure_width(m).to_bits(), "{what}");
            assert_eq!(t.measured_width(m).to_bits(), t.measure_width(m).to_bits(), "{what}, cached");
        };
        same(&t, "first");
        t.set_title(Some("A much longer drill-in page title than any row".into()));
        same(&t, "a title");
        if let Some(row) = t.row_mut(3) {
            row.label = "a row edited in place to be the widest row of them all by far".into();
        }
        same(&t, "an edited row");
        t.compact = false;
        same(&t, "the size class");
        t.set_sections(vec![Section::new("").row(Row::new("short"))], 0, false);
        same(&t, "new sections");
    }
}

/// Plain rows, served on demand, counting what it builds.
struct Served {
    labels: Vec<String>,
    built: std::rc::Rc<std::cell::Cell<usize>>,
}
impl RowSource for Served {
    fn len(&self) -> usize {
        self.labels.len()
    }
    fn row(&self, i: usize) -> Row {
        self.built.set(self.built.get() + 1);
        Row::new(self.labels[i].clone()).server_label()
    }
}

/// The same plain rows, built, and served on demand after `head` built rows, in one section,
/// after a section of built rows of every shape (a two-line row, a separator, a note).
fn built_and_served(n: usize, head: usize, seed: u64) -> (TableView, TableView, std::rc::Rc<std::cell::Cell<usize>>) {
    let mut g = Lcg(seed);
    let labels: Vec<String> = (0..n)
        .map(|i| if g.below(3) == 0 { format!("row {i}") } else { format!("row {i:05} of a server list") })
        .collect();
    let lead = || {
        let note = Row::note("a note");
        note.note_lines.set(2);
        Section::new("Lead").row(Row::new("first")).row(Row::new("two").detail("lines")).row(Row::separator()).row(note)
    };
    let make = |label: &String| Row::new(label.clone()).server_label();
    let mut built = TableView::new();
    let mut sec = Section::new("Values");
    for label in &labels {
        sec = sec.row(make(label));
    }
    built.set_sections(vec![lead(), sec], 0, false);
    let counter = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut served = TableView::new();
    let mut sec = Section::new("Values");
    for label in &labels[..head] {
        sec = sec.row(make(label));
    }
    let sec = sec.tail(Served { labels: labels[head..].to_vec(), built: counter.clone() });
    served.set_sections(vec![lead(), sec], 0, false);
    (built, served, counter)
}
/// **Rows served on demand lay out, scroll, hit-test and draw exactly like the same rows built**,
/// bit for bit, wherever the list is scrolled — and the queries focus and the pointer use build
/// none of them.
#[test]
fn served_rows_answer_what_built_rows_answer() {
    let _serial = nj_base::testlock::serial();
    let frame = Rect::new(200.0, 160.0, 600.0, 740.0);
    let measure = crate::ui::fixture::FixtureMeasure;
    for seed in 0..20u64 {
        let (mut built, mut served, counter) = built_and_served(300, (seed % 4) as usize, seed);
        for sel in [0, 7, 150, 290] {
            for t in [&mut built, &mut served] {
                // the draw re-wraps the lead section's note; re-wrap both before comparing
                t.fit_notes(frame.w, &measure);
                t.sel = t.settle(sel);
                settle(t, frame);
            }
            let before = counter.get();
            let n = built.n_rows();
            assert_eq!(served.n_rows(), n);
            assert_eq!(served.content_h().to_bits(), built.content_h().to_bits(), "seed {seed}");
            assert_eq!(served.scroll_pos().to_bits(), built.scroll_pos().to_bits(), "seed {seed}: the scroll follows the same rows");
            for i in -1..n + 1 {
                assert_eq!(bits(served.row_frame(frame, i)), bits(built.row_frame(frame, i)), "seed {seed}: row_frame({i})");
                assert_eq!(served.next_selectable(i, 1), built.next_selectable(i, 1));
            }
            let (mut a, mut b) = (Vec::new(), Vec::new());
            served.visible_row_frames(frame, |i, r| a.push((i, bits(Some(r)))));
            built.visible_row_frames(frame, |i, r| b.push((i, bits(Some(r)))));
            assert_eq!(a, b, "seed {seed}: visible rows");
            for k in 0..40 {
                let y = frame.y + frame.h * k as f32 / 40.0;
                assert_eq!(served.hit_row(frame, frame.x + 20.0, y), built.hit_row(frame, frame.x + 20.0, y));
            }
            assert_eq!(counter.get(), before, "seed {seed}: placing, stepping and hit-testing build no row");
            // the rows the draw's window reaches: those on screen, separators included, and the
            // edge rows the window keeps for a divider's half gap
            let reached = served.layout().events[served.window(frame)].iter().filter(|e| e.gi >= 0).count();
            assert!(reached <= a.len() + 8, "seed {seed}: the window reaches {reached} rows for {} on screen", a.len());
            served.draw(Painter::root(), frame, &measure);
            assert!(counter.get() - before <= reached, "seed {seed}: the draw built {} rows, its window reaches {reached}", counter.get() - before);
        }
        assert_eq!(served.measured_width(&measure).to_bits(), built.measured_width(&measure).to_bits(), "seed {seed}: width");
    }
}

/// **A 10 000-row source builds the rows a frame draws, once**: settled frames build nothing more,
/// a scroll builds the new window, and the rows kept stay bounded by the window, not the list.
#[test]
fn a_long_source_builds_only_the_rows_drawn_and_keeps_only_the_window() {
    let _serial = nj_base::testlock::serial();
    let frame = Rect::new(200.0, 160.0, 600.0, 740.0);
    let measure = crate::ui::fixture::FixtureMeasure;
    let counter = std::rc::Rc::new(std::cell::Cell::new(0));
    let labels = (0..10_000).map(|i| format!("value {i:05}")).collect();
    let mut t = TableView::new();
    t.set_sections(vec![Section::new("Values").tail(Served { labels, built: counter.clone() })], 5000, false);
    settle(&mut t, frame);
    assert_eq!(counter.get(), 0, "laying out and scrolling to row 5000 builds nothing");
    t.draw(Painter::root(), frame, &measure);
    let first = counter.get();
    assert!((10..=20).contains(&first), "the first frame builds the window: {first}");
    for _ in 0..100 {
        t.draw(Painter::root(), frame, &measure);
    }
    assert_eq!(counter.get(), first, "settled frames build nothing more");
    for step in 0..60 {
        t.move_sel(5);
        t.update(1.0 / 60.0, frame.h);
        t.draw(Painter::root(), frame, &measure);
        assert!(t.built.borrow().len() <= 3 * 16, "step {step}: {} rows kept", t.built.borrow().len());
    }
    assert!(counter.get() < 1000, "300 rows walked built {} rows, not the list", counter.get());
}

/// A source that builds a row of another shape than the plain row the layout assumes is caught by
/// the fit report every table's fit test runs (and by a debug assertion when the draw builds it).
#[test]
#[should_panic(expected = "must be a plain row")]
fn a_source_that_builds_a_two_line_row_fails_the_fit_report() {
    struct Lying;
    impl RowSource for Lying {
        fn len(&self) -> usize { 3 }
        fn row(&self, _: usize) -> Row { Row::new("label").detail("a sub-line makes it two lines") }
    }
    let mut t = TableView::new();
    t.set_sections(vec![Section::new("").tail(Lying)], 0, false);
    let _ = t.fit_report(600.0, &crate::ui::fixture::FixtureMeasure, crate::ui::fit::HEADROOM);
}
