//! Settings > Playback > Title during playback (#100): the item's logo at the top left of the
//! player HUD in place of the text title, at one of four sizes. An item without a logo keeps the text.
use crate::catalog::session::PlayerTitle;
use std::sync::atomic::{AtomicU8, Ordering};

static TITLE: AtomicU8 = AtomicU8::new(0);

pub(crate) fn title() -> PlayerTitle {
    PlayerTitle::from_index(TITLE.load(Ordering::Relaxed))
}

pub(crate) fn restore(title: PlayerTitle) {
    TITLE.store(title.index(), Ordering::Relaxed);
}

/// A pick in Settings: live at once, then written like the caption size.
pub(crate) fn select(title: PlayerTitle, reply: Option<std::sync::mpsc::Sender<bool>>) {
    restore(title);
    nj_machine::idle::invalidate();
    let _ = nj_base::storage_worker::submit_retained(move || {
        let saved = crate::catalog::session::update_with_outcome(|s| Some(s.with_player_title(title)))
            .is_some_and(|write| matches!(write.classify(),
                crate::catalog::session::async_persistence::CompletionOutcome::Durable(_)));
        if !saved {
            nj_base::eventlog::log("player title: durable write failed (live value kept for this session)");
        }
        if let Some(reply) = reply {
            let _ = reply.send(saved);
        }
        nj_machine::idle::invalidate();
    });
}
