//! The A-Z strip's geometry and paint, shared by the grid's rail ([`super::rail`]) and a long
//! value list's strip ([`super::menu`]). Each owner keeps its letters, its scroll spring and its
//! focus; this is what one column of letters in a fixed band looks like.
use std::ffi::CString;

use super::layout::{RAIL_CAP_PAD, RAIL_PITCH, RAIL_TRACK_W};
use crate::ui::screen::DrawFrame;
use crate::ui::{Rect, theme};

/// The band `n` letters take inside `bounds` (their centres' x and the top the first cap pad hangs
/// from): as many whole letters as fit, never more than there are.
pub(super) fn band(cx: f32, top: f32, bottom: f32, n: usize) -> Rect {
    let visible = ((bottom - top - RAIL_CAP_PAD) / RAIL_PITCH).floor().max(1.0);
    Rect::new(cx - RAIL_TRACK_W * 0.5, top, RAIL_TRACK_W, visible.min(n as f32) * RAIL_PITCH)
}

pub(super) fn max_scroll(band: Rect, n: usize) -> f32 {
    (n as f32 * RAIL_PITCH - band.h).max(0.0)
}

/// Where the column scrolls to keep letter `drive` and a neighbour each side in the band.
pub(super) fn scroll_target(band: Rect, n: usize, scroll: f32, drive: usize) -> f32 {
    let drive = drive.min(n.saturating_sub(1)) as f32;
    crate::ui::card_row::reveal(scroll, (drive + 2.0) * RAIL_PITCH - band.h,
        (drive - 1.0) * RAIL_PITCH, max_scroll(band, n))
}

pub(super) fn slot(band: Rect, scroll: f32, index: usize) -> Rect {
    Rect::new(band.x, band.y + index as f32 * RAIL_PITCH - scroll, RAIL_TRACK_W, RAIL_PITCH)
}

/// A letter leaving the band fades before the band clips it.
pub(super) fn letter_alpha(band: Rect, n: usize, scroll: f32, index: usize) -> f32 {
    let rel = slot(band, scroll, index).cy() - band.y;
    let mut alpha = 1.0f32;
    if scroll > 0.5 { alpha = alpha.min(rel / RAIL_PITCH); }
    if scroll < max_scroll(band, n) - 0.5 { alpha = alpha.min((band.h - rel) / RAIL_PITCH); }
    alpha.clamp(0.0, 1.0)
}

/// The track and its letters: `focused` wears the accent disc, `current` (where the list stands)
/// the primary ink.
pub(super) fn draw<H: nj_machine::machine::Host>(
    f: &mut DrawFrame<'_, '_, H>, p: crate::ui::Painter, band: Rect, scroll: f32,
    labels: &[CString], focused: Option<usize>, current: Option<usize>,
) {
    let track = Rect::new(band.x, band.y - RAIL_CAP_PAD, band.w, band.h + 2.0 * RAIL_CAP_PAD);
    p.rect_sheened(track, RAIL_TRACK_W * 0.5, theme::scrim_black(0.30), theme::scrim_black(0.40));
    let _clip = (max_scroll(band, labels.len()) > 0.5).then(|| f.clip(p, band));
    for (index, label) in labels.iter().enumerate() {
        let alpha = letter_alpha(band, labels.len(), scroll, index);
        if alpha <= 0.0 { continue; }
        let q = p.alpha(alpha);
        let slot = slot(band, scroll, index);
        let ink = if focused == Some(index) {
            let disc = Rect::new(slot.cx() - 19.0, slot.cy() - 19.0, 38.0, 38.0);
            q.rect(disc, 19.0, crate::ui::ACCENT, crate::ui::ACCENT, 0.0);
            crate::ui::ACCENT_INK
        } else if current == Some(index) { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY };
        crate::ui::label::Label::new(label.as_ptr(), theme::size::CAPTION, ink).bold()
            .h(crate::ui::label::HAlign::Center).draw(q, slot);
    }
}
