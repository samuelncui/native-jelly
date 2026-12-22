//! **The time of day in the top-right corner** (Settings → Show clock): when its reading changes
//! and how it is drawn. The loop hands [`update`] the current time every iteration; the pages that
//! wear a clock draw it with [`draw`] — the tab-bar pages, a detail page's header and the player's
//! transport.

use std::cell::RefCell;
use std::ffi::CString;

use crate::ui::{theme, Painter, Rect};
use nj_machine::machine::Measure;

#[derive(Default)]
struct Face {
    /// The minute since 1970 that `text` reads; `None` while no clock shows.
    minute: Option<i64>,
    text: Option<CString>,
}

thread_local! {
    static FACE: RefCell<Face> = RefCell::default();
}

/// Set the reading from `unix_s`, `None` when no clock should show (the setting is off, or a
/// recorded run). `true` when what is on screen
/// changed, which is at most once a minute, on the minute.
pub(crate) fn update(unix_s: Option<i64>) -> bool {
    let minute = unix_s.map(|s| s.div_euclid(60));
    FACE.with_borrow_mut(|face| {
        if face.minute == minute {
            return false;
        }
        face.minute = minute;
        face.text = minute.and_then(|minute| {
            let at = minute * 60;
            CString::new(crate::ui::fmt::time_of_day(at, crate::ui::fmt::local_offset_s(at))).ok()
        });
        true
    })
}

/// The reading in a capsule whose right edge is the page's right margin, on the top bar's line and
/// at the profile chip's height, so the two ends of the bar match. Its face is the bar's flat one:
/// a third glass surface out here would widen the blurred region to the whole screen.
pub(crate) fn draw(p: Painter, measure: &dyn Measure) {
    FACE.with_borrow(|face| {
        let Some(text) = &face.text else { return };
        let size = theme::size::BODY;
        let pad = crate::ui::widgets::TAB_TRACK_PAD;
        let h = crate::ui::widgets::CHIP_D + 2.0 * pad;
        let w = crate::ui::widgets::CLOCK_W;
        let r = Rect::new(crate::ui::consts::SCR_W - crate::ui::consts::MARGIN_X - w,
            crate::ui::widgets::TOP_BAR_Y - pad, w, h);
        p.rect_sheened(r, h * 0.5, theme::TAB_TRACK_TOP, theme::TAB_TRACK_BOT);
        let y = nj_gfx::text::text_vcenter_y(size, 1, r.cy());
        let x = r.cx() - measure.width(text, size, true) * 0.5;
        p.text(text.as_ptr(), x, y, size, theme::TEXT_PRIMARY, 0, 1);
    });
}

/// Whether the corner holds a clock now, for what has to make room for it.
pub(crate) fn shown() -> bool {
    FACE.with_borrow(|face| face.text.is_some())
}

#[cfg(test)]
pub(crate) fn reading() -> Option<String> {
    FACE.with_borrow(|face| face.text.as_ref().map(|t| t.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A whole minute since 1970.
    const MINUTE_START_S: i64 = 1_800_000_000;

    /// A still screen is repainted once for a minute of loop iterations: the reading changes on
    /// the minute and at no other time.
    #[test]
    fn a_minute_of_idle_iterations_changes_the_reading_once_on_the_minute() {
        let start = MINUTE_START_S * 1000 + 20_000;
        update(None);
        assert!(update(Some(start / 1000)), "the clock appearing is a change");
        let step = i64::from(nj_machine::idle::IDLE_POLL_MS);
        let changes: Vec<i64> = (1..=60_000 / step)
            .map(|i| (start + i * step) / 1000)
            .filter(|&s| update(Some(s)))
            .collect();
        assert_eq!(changes, [MINUTE_START_S + 60]);
    }

    #[test]
    fn no_time_withdraws_the_reading_once() {
        update(Some(MINUTE_START_S));
        assert!(reading().is_some());
        assert!(update(None), "the reading is withdrawn");
        assert_eq!(reading(), None);
        assert!(!update(None), "nothing moved since");
    }
}
