//! Uniform portrait-grid geometry, caption motion and focus motion, shared by the grids of the
//! application.
//!
//! [`GridBands`] is the collapsing caption band every grid row uses (lifted from the Library's
//! All grid, which still owns its own rail-aware layout and reads the bands through
//! [`GridBand`]): only the focused row reserves `card_row::UNDER_LABEL_H` under its posters, and
//! rows below it move down by what that row grows. [`CardPops`] is the focus pop of the cards of
//! every wall. The free functions are the six-column grid of a page without an alphabet rail (the
//! Collection page and the playlists) — row pitch, band-aware cell placement, culling window and reveal arithmetic, so draw, focus placement, scrolling and
//! paging all describe the same cells. [`neighbour`], [`settled`] and [`growth_before`] are
//! column-count agnostic, and the Library's rail-aware layout uses them too.

use crate::ui::card_row::{self, RowStyle, LABEL_BAND_COLLAPSED, UNDER_LABEL_H};
use crate::ui::consts::{CARD_H, CARD_W, MARGIN_X, MARGIN_Y, SCR_H, SCR_W, UNDER_LABEL_AIR};
use crate::ui::{Rect, Spring};

pub(crate) const COLS: usize = 6;
pub(crate) const GAP: f32 = (SCR_W - 2.0 * MARGIN_X - COLS as f32 * CARD_W) / (COLS as f32 - 1.0);
pub(crate) const STYLE: RowStyle = RowStyle { gap: GAP, ..RowStyle::HOME };
/// A COLLAPSED row's pitch; a row whose band is open adds its share of `card_row::BAND_OPEN`.
pub(crate) const ROW_PITCH: f32 = CARD_H + LABEL_BAND_COLLAPSED + UNDER_LABEL_AIR;

/// Only the focused and closing bands are represented, independent of catalog size.
/// Sixteen spans more row moves than a complete spring at normal remote repeat speed.
pub(crate) const MAX_GRID_BANDS: usize = 16;
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GridBand {
    pub row: usize,
    pub expansion: f32,
}
impl GridBand {
    pub const CLOSED: Self = Self { row: usize::MAX, expansion: 0.0 };
}

/// Sparse caption motion: the focused row and rows still closing behind it. A catalog with
/// ten thousand rows costs exactly as much as a short one; no per-frame allocation or row walk.
pub(crate) struct GridBands {
    focus: Option<usize>,
    slots: [(Option<usize>, Spring); MAX_GRID_BANDS],
}

impl GridBands {
    pub(crate) fn new() -> Self {
        Self { focus: None, slots: [(None, Spring::at(0.0)); MAX_GRID_BANDS] }
    }

    pub(crate) fn focus(&mut self, row: Option<usize>, animate: bool) {
        if self.focus == row { return; }
        self.focus = row;
        if !animate {
            self.slots = [(None, Spring::at(0.0)); MAX_GRID_BANDS];
            if let Some(row) = row { self.slots[0] = (Some(row), Spring::at(1.0)); }
            return;
        }
        let Some(row) = row else { return };
        if self.slots.iter().any(|(r, _)| *r == Some(row)) { return; }
        // A stream faster than remote repeat can fill the bounded pool. Retire the smallest
        // closing band, never the focused row; normal input leaves several spare slots.
        let at = self.slots.iter().position(|(r, _)| r.is_none()).unwrap_or_else(|| {
            self.slots.iter().enumerate().min_by(|(_, a), (_, b)| a.1.pos.total_cmp(&b.1.pos))
                .map_or(0, |(at, _)| at)
        });
        self.slots[at] = (Some(row), Spring::at(0.0));
    }

    pub(crate) fn tick(&mut self, k: f32, dt: f32) {
        for (row, spring) in &mut self.slots {
            let Some(r) = *row else { continue };
            let target = f32::from(self.focus == Some(r));
            spring.step(target, k, dt);
            if target == 0.0 && spring.pos.abs() < 1.0e-5 && spring.vel.abs() < 1.0e-4 { *row = None; }
        }
    }

    pub(crate) fn geometry(&self) -> [GridBand; MAX_GRID_BANDS] {
        self.slots.map(|(row, spring)| row.map_or(GridBand::CLOSED,
            |row| GridBand { row, expansion: spring.pos }))
    }

    pub(crate) fn write(&self, c: &mut nj_machine::machine::Canon) {
        c.option(self.focus, |c, row| { c.u32(row as u32); });
        c.seq(self.slots.iter().filter(|(row, _)| row.is_some()).count());
        for (row, spring) in &self.slots {
            if let Some(row) = row { c.u32(*row as u32).f32(spring.pos).f32(spring.vel); }
        }
    }
}

/// A card that lost focus and is still shrinking back to rest.
struct Released {
    elem: u32,
    index: usize,
    spring: Spring,
}

/// **The focus pop of a wall's cards**: the focused card grows, and every card it left shrinks on a
/// spring of its own until it rests, so a held key leaves a trail that lets go card by card. A card
/// focused again on the way down grows from the size it has. This is Leanback's focus highlight
/// (`FocusHighlightHelper.FocusAnimator`: one animator per card, started from its current level, with
/// an `immediate` switch for a card that comes up already in its state).
///
/// Only a move by the user is animated, and the page says so with [`lift`](Self::lift). Any other
/// focus (a page that comes back, a list that changed under it) is taken over at full size by
/// [`tick`](Self::tick), so a page returns as it was left.
///
/// A card is known by its element key, so its motion follows it when the list is published again;
/// `index` is where it was last, resolved once per publication and never by a search during draw.
pub(crate) struct CardPops {
    focus: Option<(u32, usize)>,
    spring: Spring,
    released: Vec<Released>,
}

impl CardPops {
    pub(crate) const fn new() -> Self {
        Self { focus: None, spring: Spring::at(1.0), released: Vec::new() }
    }

    /// The user moved focus to the card `elem` at `index`: it grows from the size it has.
    pub(crate) fn lift(&mut self, elem: u32, index: usize) {
        if self.focus.is_some_and(|(old, _)| old == elem) { return; }
        self.release();
        let spring = self.released.iter().position(|card| card.elem == elem)
            .map_or(Spring::at(1.0), |at| self.released.remove(at).spring);
        self.focus = Some((elem, index));
        self.spring = spring;
    }

    fn release(&mut self) {
        let Some((elem, index)) = self.focus else { return };
        self.released.retain(|card| card.elem != elem);
        if self.spring.pos != 1.0 || self.spring.vel != 0.0 {
            self.released.push(Released { elem, index, spring: self.spring });
        }
    }

    /// The list may have changed: `elem_at` answers which card is at a place, and `index_of` where a
    /// card is; the second is asked only for a card that moved. A card that left takes its motion with
    /// it, so what replaced it starts at rest.
    pub(crate) fn follow(&mut self, elem_at: impl Fn(usize) -> Option<u32>, index_of: impl Fn(u32) -> Option<usize>) {
        let locate = |elem, index| if elem_at(index) == Some(elem) { Some(index) } else { index_of(elem) };
        self.released.retain_mut(|card| match locate(card.elem, card.index) {
            Some(index) => { card.index = index; true }
            None => false,
        });
        self.focus = self.focus.and_then(|(elem, index)| locate(elem, index).map(|index| (elem, index)));
    }

    /// One frame. `focused` is the key and place of the card that holds focus.
    pub(crate) fn tick(&mut self, focused: Option<(u32, usize)>, sty: &RowStyle, dt: f32) {
        let target = if focused.is_some() { sty.focus_scale } else { 1.0 };
        if focused != self.focus {
            self.release();
            if let Some((elem, _)) = focused { self.released.retain(|card| card.elem != elem); }
            self.focus = focused;
            self.spring = Spring::at(target);
        }
        self.spring.step(target, sty.k_scale, dt);
        self.released.retain_mut(|card| {
            card.spring.step(1.0, sty.k_scale, dt);
            !card.spring.land(1.0, dt)
        });
    }

    /// **The one scale a card is drawn at**: its rectangle, its corner radius, its shadow and its
    /// label's anchor (`card_row::draw_focused` and `draw_tile` derive the last three from the scale
    /// they are handed, so it has to be the scale the rectangle was made with). `press` is the live
    /// press, 0 for none; it only dips the focused card.
    ///
    /// A focused card this motion has not heard of yet is drawn at full size: that is a focus it
    /// takes over on its next [`tick`](Self::tick), and at rest it would collapse for one frame.
    pub(crate) fn scale(&self, elem: Option<u32>, index: usize, focused: bool, press: f32, sty: &RowStyle) -> f32 {
        if !focused {
            return self.released.iter().find(|card| card.index == index).map_or(1.0, |card| card.spring.pos);
        }
        let pop = if self.focus.is_some_and(|(held, _)| elem == Some(held)) { self.spring.pos } else { sty.focus_scale };
        pop * if press > 0.0 { press } else { 1.0 }
    }

    /// Canonical animation state: a spring mid-flight decides the next frames even when two walls
    /// draw the same rectangles.
    pub(crate) fn write(&self, c: &mut nj_machine::machine::Canon) {
        c.option(self.focus, |c, (elem, index)| { c.u32(elem).u32(index as u32); });
        c.f32(self.spring.pos).f32(self.spring.vel);
        c.seq(self.released.len());
        for card in &self.released {
            c.u32(card.elem).u32(card.index as u32).f32(card.spring.pos).f32(card.spring.vel);
        }
    }

    #[cfg(test)]
    pub(crate) fn releasing(&self) -> usize { self.released.len() }
}

/// The SETTLED bands of a grid whose focus is `row` — every reveal and scroll bound is computed
/// from where the bands are going, never from their live springs (`card_row::settled_top`'s
/// argument).
pub(crate) fn settled(row: Option<usize>) -> [GridBand; 1] {
    [row.map_or(GridBand::CLOSED, |row| GridBand { row, expansion: 1.0 })]
}

pub(crate) fn rows(len: usize) -> usize { len.div_ceil(COLS) }

/// How far every open band above row `row` pushes it down.
pub(crate) fn growth_before(row: usize, bands: &[GridBand]) -> f32 {
    bands.iter().filter(|band| band.row < row)
        .map(|band| card_row::under_band(band.expansion) - LABEL_BAND_COLLAPSED).sum()
}

/// Row `row`'s top in document space (before scroll), with every open band above it counted.
pub(crate) fn row_top(row: usize, top: f32, bands: &[GridBand]) -> f32 {
    top + row as f32 * ROW_PITCH + growth_before(row, bands)
}

pub(crate) fn cell(index: usize, top: f32, scroll: f32, bands: &[GridBand]) -> Rect {
    let col = index % COLS;
    Rect::new(MARGIN_X + col as f32 * (CARD_W + GAP), row_top(index / COLS, top, bands) - scroll,
        CARD_W, CARD_H)
}

pub(crate) fn max_scroll(len: usize, top: f32, bands: &[GridBand]) -> f32 {
    let rows = rows(len);
    (row_top(rows, top, bands) - (SCR_H - MARGIN_Y)).max(0.0)
}

/// The scroll that shows row `row` focused — its posters AND its open caption band above the
/// bottom margin — computed from the settled bands of that focus.
pub(crate) fn reveal_row(current: f32, row: usize, len: usize, top: f32) -> f32 {
    let bands = settled(Some(row));
    let row_top = row_top(row, top, &bands);
    card_row::reveal(current,
        row_top + CARD_H + UNDER_LABEL_H - (SCR_H - MARGIN_Y),
        row_top - MARGIN_Y,
        max_scroll(len, top, &bands))
}

/// The scroll that shows row `row` focused on a page whose rows SNAP to a content edge (the
/// Collection page, `Collections.dc.html` C2): the minimal reveal of the row's posters and open
/// caption band, rounded UP to the scroll that puts some row's top exactly at `edge`, so the page
/// never rests with a row cut by the edge. Row 0 reveals the document's head (scroll 0), as the
/// Library's `row_reveal(0)` does; no rounding passes `row` itself, so the focused row always shows.
pub(crate) fn snap_row(current: f32, row: usize, len: usize, top: f32, edge: f32) -> f32 {
    if row == 0 || len == 0 { return 0.0; }
    let bands = settled(Some(row));
    let focused_top = row_top(row, top, &bands);
    let min = card_row::reveal(current, focused_top + CARD_H + UNDER_LABEL_H - (SCR_H - MARGIN_Y),
        focused_top - edge, f32::INFINITY);
    if min <= 0.0 { return 0.0; }
    (0..=row).map(|k| row_top(k, top, &bands) - edge).find(|&at| at >= min - 0.5)
        .unwrap_or(focused_top - edge)
}

/// The D-pad neighbour of card `index` in a `len`-card grid of `cols` columns. Down from above a
/// short last row lands on its last card rather than stopping where no card sits directly below.
pub(crate) fn neighbour(index: usize, len: usize, cols: usize, dir: crate::ui::screen::Dir) -> Option<usize> {
    use crate::ui::screen::Dir;
    let (row, col) = (index / cols, index % cols);
    match dir {
        Dir::Left => col.checked_sub(1).map(|c| row * cols + c),
        Dir::Right => (col + 1 < cols).then_some(index + 1),
        Dir::Up => row.checked_sub(1).map(|r| r * cols + col),
        Dir::Down => ((row + 1) * cols < len).then(|| ((row + 1) * cols + col).min(len - 1)),
    }
    .filter(|&i| i < len)
}

/// The tallest a wall's fade under its header gets.
const HEADER_FADE: f32 = 96.0;

/// How tall the fade under a header is, at the edge `edge` where the wall is cut. `row_top` is where
/// row `n` is drawn now and `rows` how many there are; `style` is their cards'.
///
/// The row the edge runs through carries the fade: it grows as that row slides under the header, and
/// ends above the lifted card of the next one. So nothing fades while a row rests under the header,
/// a focused one a few pixels from it included, and a page at rest looks as it does without the fade
/// unless it rests in the middle of a row.
pub(crate) fn header_fade(edge: f32, rows: std::ops::Range<usize>, style: &RowStyle, row_top: impl Fn(usize) -> f32) -> f32 {
    let lift = style.h * (style.focus_scale - 1.0) * 0.5;
    let Some(under) = rows.clone().rev().find(|&row| row_top(row) <= edge) else { return 0.0 };
    let next = if under + 1 < rows.end { row_top(under + 1) - lift - edge } else { f32::INFINITY };
    (edge - row_top(under)).min(next).clamp(0.0, HEADER_FADE)
}

/// How tall the strip is in which a page's content melts away under its header.
pub(crate) const HEADER_STRIP: f32 = 104.0;

/// How far above its bottom edge a blurred strip has taken over from the sharp content.
const HEADER_ONSET: f32 = 30.0;

/// The ground's share of the picture `up` px above the strip's bottom edge: a third where a row at
/// rest ends, two thirds behind the middle of the header's controls, nearly all from their upper edge
/// up. `fs_header.frag` draws the same curve.
pub(crate) fn header_veil(up: f32) -> f32 {
    let rise = (up / HEADER_STRIP).clamp(0.0, 1.0);
    let veil = rise * (2.0 - rise);
    veil * veil * (3.0 - 2.0 * veil) * (up / HEADER_ONSET).clamp(0.0, 1.0)
}

/// **Let a page's content melt away as it passes under the header.** From the bottom of `strip` up
/// the picture turns into the page's ground (`ground(x, y)`, its colour at a point), which is all
/// there is at the top; with `blur` it also gets softer and softer on the way
/// ([`crate::ui::Painter::header_blur`]). `span` is everywhere the page's strip can be. Draw it after
/// everything that passes under the header, cut at [`header_cut`], and before the header's controls.
pub(crate) fn draw_header_strip(p: crate::ui::Painter, strip: Rect, span: Rect, blur: bool, ground: impl Fn(f32, f32) -> [f32; 3]) {
    let ends = |y: f32| [ground(strip.x, y), ground(strip.x + strip.w, y)];
    let look = nj_gfx::gfx::HeaderLook { onset: HEADER_ONSET, reach: 18.0, ground: ends(strip.y), alpha: 1.0 };
    if blur {
        // On a frame whose blur could not be made, the content still ends at its cut: fade it there.
        if !p.header_blur(strip, span, look) { draw_header_fade(p, header_shown_from(strip), HEADER_ONSET, ground); }
        return;
    }
    // The curve in straight pieces, one quad each.
    const STOPS: [f32; 7] = [HEADER_STRIP, 64.0, 52.0, 38.0, 26.0, 13.0, 0.0];
    let bottom = strip.y + strip.h;
    let edge = |up: f32| ends(bottom - up).map(|[r, g, b]| [r, g, b, header_veil(up)]);
    for (hi, lo) in STOPS.iter().zip(&STOPS[1..]) {
        let ([tl, tr], [bl, br]) = (edge(*hi), edge(*lo));
        p.grad4(Rect::new(strip.x, bottom - hi, strip.w, hi - lo), [tl, tr, br, bl]);
    }
}

/// From where down the sharp content of a blurred `strip` shows through at all.
pub(crate) fn header_shown_from(strip: Rect) -> f32 { strip.y + strip.h - HEADER_ONSET }

/// Where content that melts away in `strip` is cut: a little under the strip's top, where the ground
/// covers it. Little is one pixel of the small picture that glass over the strip and the blur itself
/// are made from: a scissor there rounds outwards, and a line of posters left above the strip would
/// shine in that glass. In the visible picture a blurred strip is all there from
/// [`HEADER_ONSET`] up, and the posters above that would be drawn and covered.
pub(crate) fn header_cut(strip: Rect, blur: bool) -> f32 {
    let source = nj_gfx::gfx::blur_source_pass() || crate::ui::frame::backdrop::discovering();
    if blur && !source { header_shown_from(strip) } else { strip.y + nj_gfx::gfx::BLUR_DIRECT_SCALE as f32 }
}

/// **Fade a wall out under its header**: over the cut at `edge`, `height` tall, lay the page's own
/// ground (`ground(x, y)`, its colour at a point) from opaque down to nothing. A ground is a
/// four-corner gradient, and so is this strip of it, so the two are the same colour at every point,
/// while the ground is dissolving to another item's colours too. Draw it after the wall and before
/// the header's controls: one quad, whatever the wall holds.
pub(crate) fn draw_header_fade(p: crate::ui::Painter, edge: f32, height: f32, ground: impl Fn(f32, f32) -> [f32; 3]) {
    if height <= 0.0 { return; }
    let r = Rect::new(0.0, edge, SCR_W, height);
    let corner = |x: f32, y: f32, a: f32| { let c = ground(x, y); [c[0], c[1], c[2], a] };
    p.grad4(r, [corner(r.x, r.y, 1.0), corner(r.x + r.w, r.y, 1.0),
        corner(r.x + r.w, r.y + r.h, 0.0), corner(r.x, r.y + r.h, 0.0)]);
}

/// The members that can touch the screen at `scroll` — one row wider on each side than the
/// collapsed pitch alone says, so an open band shifting rows down never culls a visible one.
pub(crate) fn visible(len: usize, top: f32, scroll: f32) -> std::ops::Range<usize> {
    if len == 0 { return 0..0; }
    let first = ((scroll - top - CARD_H - UNDER_LABEL_H) / ROW_PITCH).floor().max(0.0) as usize;
    let last = ((scroll + SCR_H - top) / ROW_PITCH).ceil().max(0.0) as usize + 1;
    first.saturating_mul(COLS)..last.saturating_mul(COLS).min(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rolled past the edge a pixel at a time, the fade never jumps, never reaches the next row's
    /// lifted card, and is gone whenever a row rests at or just under the edge.
    #[test]
    fn the_header_fade_follows_the_row_that_leaves() {
        let edge = 200.0;
        let lift = STYLE.h * (STYLE.focus_scale - 1.0) * 0.5;
        let height = |scroll: f32| header_fade(edge, 0..4, &STYLE, |row| edge + 26.0 + row as f32 * ROW_PITCH - scroll);
        let (mut last, mut full) = (height(0.0), false);
        assert_eq!(last, 0.0, "the first row rests under the header");
        for scroll in 0..(3.0 * ROW_PITCH) as usize {
            let now = height(scroll as f32);
            assert!((now - last).abs() <= 1.001, "{last} to {now} at {scroll}");
            for row in 0..4 {
                let top = 26.0 + row as f32 * ROW_PITCH - scroll as f32;
                assert!(top < 0.0 || now <= (top - lift).max(0.0) + 0.001, "row {row} at {top} is veiled by {now}");
            }
            full |= now == HEADER_FADE;
            last = now;
        }
        assert!(full, "a row in mid-passage gets the whole fade");
        assert!(height(ROW_PITCH) <= 26.0 - lift + 0.001, "a row at rest a little below the edge");
        assert_eq!(header_fade(edge, 0..0, &STYLE, |_| 0.0), 0.0);
        assert_eq!(header_fade(edge, 0..1, &STYLE, |_| 0.0), HEADER_FADE, "the last row has none after it");
    }

    /// Rounded out to the pixels of the small picture that glass is made from, the wall stays in the strip.
    #[test]
    fn no_poster_is_left_above_the_header_strip() {
        use crate::ui::frame::backdrop;
        let px = nj_gfx::gfx::BLUR_DIRECT_SCALE as f32;
        let _walk = backdrop::discover(Default::default());
        for y in 0..8 {
            let strip = Rect::new(0.0, y as f32, SCR_W, 104.0);
            for blur in [true, false] {
                let top = header_cut(strip, blur);
                assert!((top / px).floor() * px >= strip.y, "strip at {y}, wall from {top}");
                assert!(header_veil(strip.y + strip.h - top) > 0.99, "and the ground covers its edge");
            }
        }
    }

    #[test]
    fn six_portraits_keep_existing_card_size_and_share_one_pitch() {
        let a = cell(0, 400.0, 0.0, &[]);
        let b = cell(5, 400.0, 0.0, &[]);
        let next = cell(6, 400.0, 0.0, &[]);
        assert_eq!((a.w, a.h), (CARD_W, CARD_H));
        assert!(b.x + b.w <= SCR_W - MARGIN_X + 0.01);
        assert_eq!(next.x, a.x);
        assert!((next.y - a.y - ROW_PITCH).abs() < 0.01);
    }

    /// C2: a row focused below the first scrolls the page so a row's top rests exactly on the
    /// content edge — the row above the focused one, when both fit — and never cuts a row; row 0
    /// shows the head again.
    #[test]
    fn a_snapped_page_rests_a_row_on_the_content_edge() {
        let (top, edge, len) = (520.0, 96.0, 18);
        let at = snap_row(0.0, 1, len, top, edge);
        assert_eq!(cell(0, top, at, &settled(Some(1))).y, edge, "row 0 rests on the edge");
        let focused = cell(6, top, at, &settled(Some(1)));
        assert!(focused.y + CARD_H + UNDER_LABEL_H <= SCR_H - MARGIN_Y, "and the focused row shows whole");
        let at2 = snap_row(at, 2, len, top, edge);
        assert_eq!(cell(6, top, at2, &settled(Some(2))).y, edge, "down again: the next row takes the edge");
        assert_eq!(snap_row(at2, 1, len, top, edge), at2, "up to a row already on screen: no move");
        assert_eq!(snap_row(at2, 0, len, top, edge), 0.0, "row 0 reveals the head");
    }

    /// The focused row's caption band opens and pushes only the rows below it; a revealed
    /// row's posters AND caption clear the bottom margin, the last row's included.
    #[test]
    fn an_open_band_moves_only_the_rows_below_and_the_revealed_caption_fits() {
        let bands = settled(Some(1));
        assert_eq!(cell(6, 400.0, 0.0, &bands).y, cell(6, 400.0, 0.0, &[]).y, "the focused row stays");
        assert!((cell(12, 400.0, 0.0, &bands).y - cell(12, 400.0, 0.0, &[]).y - card_row::BAND_OPEN).abs() < 0.01);
        let len = 40;
        for row in [0, 3, rows(len) - 1] {
            let scroll = reveal_row(0.0, row, len, 400.0);
            let r = cell(row * COLS, 400.0, scroll, &settled(Some(row)));
            assert!(r.y + CARD_H + UNDER_LABEL_H <= SCR_H - MARGIN_Y + 0.01, "row {row} caption clipped");
            assert!(r.y >= MARGIN_Y - 0.01, "row {row} pushed off the top");
        }
    }

    #[test]
    fn all_caption_bands_open_with_shared_motion_and_stop_requesting_frames_at_rest() {
        let mut bands = GridBands::new();
        bands.focus(Some(0), false);
        bands.focus(Some(1), true);
        let k = RowStyle::HOME.k_scroll;
        let (_, moving) = nj_machine::idle::scoped_motion(|| bands.tick(k, 1.0 / 60.0));
        assert!(moving, "caption motion keeps the presenter awake");
        let geometry = bands.geometry();
        let opened = geometry.iter().find(|b| b.row == 1).unwrap().expansion;
        let closing = geometry.iter().find(|b| b.row == 0).unwrap().expansion;
        assert!(opened > 0.0 && opened < 1.0 && closing > 0.0 && closing < 1.0);
        assert!((opened + closing - 1.0).abs() < 0.0001);
        assert_eq!(card_row::band_reveal(opened), 0.0, "caption waits until its space is open");
        for _ in 0..120 { bands.tick(k, 1.0 / 60.0); }
        let (_, moving) = nj_machine::idle::scoped_motion(|| bands.tick(k, 1.0 / 60.0));
        assert!(!moving, "a settled grid lets idle suppression sleep");
        assert_eq!(bands.slots.iter().filter(|(r, _)| r.is_some()).count(), 1);
        assert!(card_row::band_reveal(bands.geometry().iter().find(|b| b.row == 1).unwrap().expansion) > 0.999);
        bands.focus(None, true);
        for _ in 0..120 { bands.tick(k, 1.0 / 60.0); }
        assert!(bands.slots.iter().all(|(r, _)| r.is_none()));
    }

    #[test]
    fn rapid_all_row_moves_keep_animation_bounded_and_preserve_the_focused_band() {
        let mut bands = GridBands::new();
        bands.focus(Some(0), false);
        for row in 1..200 {
            bands.focus(Some(row), true);
            bands.tick(RowStyle::EPISODE.k_scroll, 1.0 / 240.0);
            assert!(bands.slots.iter().any(|(r, _)| *r == Some(row)));
            assert!(bands.slots.iter().filter(|(r, _)| r.is_some()).count() <= MAX_GRID_BANDS);
        }
        for _ in 0..120 { bands.tick(RowStyle::EPISODE.k_scroll, 1.0 / 60.0); }
        assert_eq!(bands.slots.iter().filter(|(r, _)| r.is_some()).count(), 1);
        assert!(bands.geometry().iter().find(|b| b.row == 199).unwrap().expansion > 0.999);
        let before = bands.geometry();
        bands.focus(Some(199), true);
        assert_eq!(bands.geometry(), before, "moving horizontally does not close the same row");
    }
}
