//! **Another Jellyfin client controls this television**: the loop's half. Each frame it says what
//! should be connected; `stores::remote_control` does the rest.
use super::*;
use crate::stores::remote_control::Target;

/// What should be connected now: the sign-in in use, while the viewer allows it and the app is on
/// screen.
pub(super) fn wanted(app: &App) -> Option<Target> {
    // A controlled replay's every input is on its tape, and a command is not.
    if app.boot_initial.is_some() || app.pages.nav.suspended || !crate::catalog::session::peek().remote_control {
        return None;
    }
    Target::current()
}

/// One frame.
pub(super) fn step(app: &mut App, now: u32) {
    let wanted = wanted(app);
    // Nothing here carries a command out yet.
    let _ = app.remote_control.tick(now, wanted);
}
