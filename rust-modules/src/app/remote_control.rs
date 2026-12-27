//! **Another Jellyfin client controls this television**: the loop's half. Each frame it says what
//! should be connected (`stores::remote_control` does the rest) and turns what arrived into the
//! requests the player page makes of its own keys, so that a command and a key take one way from
//! there (`playback::player_requests`).
use super::*;
use crate::screens::registry::PlayerReq;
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
pub(super) fn step(app: &mut App, now: u32) -> Vec<PlayerReq> {
    let wanted = wanted(app);
    app.remote_control.tick(now, wanted).into_iter().filter_map(|command| carry_out(app, command, now)).collect()
}

pub(super) fn carry_out(app: &mut App, command: crate::jf::remote_control::Command, now: u32) -> Option<PlayerReq> {
    let Some(player) = super::bridge::player_mut(&mut app.pages) else {
        log(&format!("remote control: {command:?}, but nothing is playing"));
        return None;
    };
    log(&format!("remote control: {command:?}"));
    // Whoever holds the other device is there, as somebody who presses a key is.
    app.last_input = now;
    let request = player.remote_command(&app.player.session, app.bridge.metadata_view(), command, now);
    if matches!(request, Some(PlayerReq::CommitTrack(_))) {
        // A track picked in the menu closes it, and an open menu would go on showing the last pick.
        super::bridge::dismiss_player_overlays(&mut app.pages);
    }
    request
}
