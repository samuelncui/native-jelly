//! **The in-app screensaver** (Settings, System, *Screensaver*), for televisions whose own does not
//! cover a foreground native app: there a page left open would stay lit for as long as the television is
//! on. webOS 4.10 is one; webOS 11 has one that does (`app::boot::construct` has the measurements). This
//! one does not ask which: where both exist, the shorter wait comes first, and the television's is drawn on
//! top without the app being told.
//!
//! After the chosen wait without a key or pointer event the frame is black with the app's name on it,
//! dim, for [`STAY_MS`] in each of [`CELLS`] places in turn. It shows nothing of the library, so it is
//! the same on the sign-in page and "Who's watching?" as anywhere else, and it asks the server for
//! nothing. It never starts while a video plays; a paused one counts as an idle page.
//!
//! The page underneath is not told: it is only not drawn, so its focus, scroll position and paused
//! picture are what they were. The event that ends the screensaver goes no further
//! ([`Screensaver::takes`]).

use super::*;
use crate::player::PlaybackState;

/// How long the name stays in one place, its two fades included.
const STAY_MS: u32 = 15_000;
const FADE_MS: u32 = 600;
/// The places are the cells of this grid over the safe frame.
const COLS: u32 = 4;
const ROWS: u32 = 5;
const CELLS: u32 = COLS * ROWS;
/// Cells moved per stay: coprime with [`CELLS`], so every cell is lit for the same time, and never
/// onto a neighbour in the same row or column.
const STRIDE: u32 = 7;

/// What one frame shows: the name's centre and its opacity.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Look { x: f32, y: f32, alpha: f32 }

/// The screensaver `shown_ms` after it started. A function of time alone, so nothing integrates and
/// the screensaver asks for a frame only when this moves.
fn look(shown_ms: u32) -> Look {
    use crate::ui::consts::{MARGIN_X, SCR_H, SCR_W};
    let cell = (shown_ms / STAY_MS).wrapping_mul(STRIDE) % CELLS;
    let (w, h) = ((SCR_W - 2.0 * MARGIN_X) / COLS as f32, (SCR_H - 2.0 * MARGIN_X) / ROWS as f32);
    let at = shown_ms % STAY_MS;
    let edge = at.min(STAY_MS - at).min(FADE_MS);
    Look {
        x: MARGIN_X + w * ((cell % COLS) as f32 + 0.5),
        y: MARGIN_X + h * ((cell / COLS) as f32 + 0.5),
        alpha: edge as f32 / FADE_MS as f32,
    }
}

/// The longest silence inside one gesture that began by ending the screensaver: a held key repeats and
/// a moving pointer reports well within it.
const GESTURE_GAP_MS: u32 = crate::ui::hold::FIRST_REPEAT_MS + crate::ui::hold::MAX_REPEAT_GAP_MS;

pub(super) struct Screensaver {
    /// Time without input or video, counted frame by frame: a difference of two stamps would start
    /// over when the 32-bit millisecond clock wraps.
    idle_ms: u32,
    /// The previous frame's clock and the input stamp it saw.
    last_tick: Option<(u32, u32)>,
    shown_at: Option<u32>,
    drawn: Option<Look>,
    /// What ended the screensaver, and when it was last heard from: the rest of that gesture is not
    /// aimed at the page either.
    waking: Option<(Waking, u32)>,
    /// dev: `/tmp/nativejelly-screensaver=<seconds>` replaces the setting's wait.
    test_wait_ms: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Waking {
    /// Until it comes up, its `(sym, wcode)` pair.
    Key((u32, u32)),
    /// Until it rests; `since` is when it ended the screensaver.
    Pointer { since: u32 },
}

impl Screensaver {
    pub(super) fn new() -> Self {
        let test_wait_ms = nj_base::devtrig::read("screensaver").and_then(|s| s.trim().parse::<u32>().ok()).map(|s| s * 1000);
        Self { idle_ms: 0, last_tick: None, shown_at: None, drawn: None, waking: None, test_wait_ms }
    }

    pub(super) fn shown(&self) -> bool {
        self.shown_at.is_some()
    }

    /// One iteration, before the present decision. `wait_ms` is `None` while the setting is off.
    /// True when the picture changed and a frame is owed.
    fn tick(&mut self, now: u32, last_input: u32, held: bool, wait_ms: Option<u32>) -> bool {
        self.idle_ms = match self.last_tick {
            _ if held => 0,
            Some((at, input)) if input == last_input => self.idle_ms.saturating_add(now.wrapping_sub(at)),
            _ => 0,
        };
        self.last_tick = Some((now, last_input));
        let wanted = !held && self.test_wait_ms.or(wait_ms).is_some_and(|wait| self.idle_ms >= wait);
        if wanted != self.shown() {
            self.shown_at = wanted.then_some(now);
            log(if wanted { "screensaver: shown" } else { "screensaver: ended" });
        }
        let look = self.shown_at.map(|at| look(now.wrapping_sub(at)));
        let changed = look != self.drawn;
        self.drawn = look;
        changed
    }

    /// Whether the screensaver keeps this input event from the page. A press, a pointer move or a wheel
    /// tick ends it and stops here; so does the rest of that gesture.
    fn takes(&mut self, event: Input, now: u32) -> bool {
        if let Some((waking, at)) = self.waking {
            let same = now.wrapping_sub(at) <= GESTURE_GAP_MS;
            match (waking, event) {
                (Waking::Key(k), Input::Key { key, down: false, .. }) if k == key => { self.waking = None; return true; }
                (Waking::Key(k), Input::Key { key, repeat: true, .. }) if k == key && same => {
                    self.waking = Some((waking, now));
                    return true;
                }
                (Waking::Pointer { .. }, Input::Move) if same => { self.waking = Some((waking, now)); return true; }
                // Pressing the button shakes the remote, so the click that was meant to end the
                // screensaver comes just after a move did. Too early to be aimed at the page.
                (Waking::Pointer { since }, Input::Click) if now.wrapping_sub(since) <= GESTURE_GAP_MS => return true,
                (Waking::Pointer { .. }, Input::Release) => return true,
                // …and a key's press shakes it too: that moves nothing, and the key is still down.
                (Waking::Key(_), Input::Move) if same => return true,
                (_, Input::Key { key: (_, WCODE_POINTER_HIDDEN), .. }) => {}
                // A press of anything else, or a pointer that moves again after a rest, is a new gesture.
                (_, Input::Key { down: true, .. }) | (Waking::Pointer { .. }, Input::Move | Input::Click) => self.waking = None,
                _ => {}
            }
        }
        if !self.shown() {
            return false;
        }
        let waking = match event {
            // The remote reporting that its pointer hid itself: nobody touched anything.
            Input::Key { key: (_, WCODE_POINTER_HIDDEN), .. } => return true,
            // The end of something that began before the screensaver did; the loop still clears it.
            Input::Key { down: false, .. } | Input::Release => return false,
            Input::Key { key, .. } => Some((Waking::Key(key), now)),
            Input::Move | Input::Click => Some((Waking::Pointer { since: now }, now)),
            Input::Text => None,
        };
        self.waking = waking;
        self.shown_at = None;
        log("screensaver: ended by input");
        true
    }
}

/// An input event as the screensaver sees it. A key is its `(sym, wcode)` pair.
#[derive(Clone, Copy)]
enum Input {
    Key { key: (u32, u32), down: bool, repeat: bool },
    /// Pointer motion or a wheel tick.
    Move,
    Click,
    Release,
    Text,
}

fn classify_event(ev: &[u8], et: u32) -> Option<Input> {
    Some(match et {
        SDL_KEYDOWN | SDL_KEYUP => {
            let (state, wcode, sym) = decode_key(ev);
            Input::Key { key: (sym, wcode), down: state & 0xff == 1, repeat: state & 0x100 != 0 }
        }
        SDL_MOUSEMOTION | SDL_MOUSEWHEEL => Input::Move,
        SDL_MOUSEBUTTONDOWN => Input::Click,
        SDL_MOUSEBUTTONUP => Input::Release,
        SDL_TEXTINPUT | SDL_TEXTEDITING => Input::Text,
        _ => return None,
    })
}

/// The ingest seam: whether the polled event in `app.ev` ended (or belongs to the end of) the
/// screensaver and must reach nothing else.
pub(super) fn takes_event(app: &mut App, et: u32) -> bool {
    let now = clock::now();
    if !classify_event(&app.ev, et).is_some_and(|event| app.screensaver.takes(event, now)) {
        return false;
    }
    if !app.screensaver.shown() {
        app.last_input = now;
        if et == SDL_MOUSEMOTION {
            // Where the pointer has got to is where its next, own movement starts.
            app.ptr.prev_mx = -1.0;
            app.ptr.prev_my = -1.0;
            app.ptr.last_motion = now;
            app.ptr.cur_hidden = false;
        }
        nj_machine::idle::invalidate();
    }
    true
}

/// A video is on screen or on its way there: anything but a stopped, failed or paused session.
fn video_running(ps: &crate::route::PlaybackSession) -> bool {
    !matches!(crate::player::state(ps), PlaybackState::Idle | PlaybackState::Error)
        && !crate::player::lifecycle::viewer_paused()
}

/// The loop's step, before the present decision.
pub(super) fn tick(app: &mut App, now: u32) {
    let held = video_running(&app.player.session)
        || app.hold.holding()
        // A recording replays frame for frame whatever the wait is set to.
        || app.boot_initial.is_some() || !matches!(app.rec, super::recorder::Recplay::Off);
    let wait_ms = crate::catalog::session::peek().screensaver.wait_ms();
    if app.screensaver.tick(now, app.last_input, held, wait_ms) {
        nj_machine::idle::invalidate();
    }
}

/// The whole frame while shown, instead of the page's. Opaque, so a paused picture on the video plane
/// under this surface is covered too.
pub(super) unsafe fn draw(app: &App) {
    glClearColor(0.0, 0.0, 0.0, 1.0);
    glClear(GL_COLOR_BUFFER_BIT);
    let Some(look) = app.screensaver.drawn else { return };
    let Ok(name) = std::ffi::CString::new(crate::catalog::identity::PRODUCT) else { return };
    let size = crate::ui::theme::size::DISPLAY;
    let y = nj_gfx::text::text_vcenter_y(size, 1, look.y);
    crate::ui::Painter::root().alpha(look.alpha)
        .text(name.as_ptr(), look.x, y, size, crate::ui::theme::TEXT_TERTIARY, 1, 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: u32 = 300_000;
    const OK: (u32, u32) = (13, 0);

    fn saver() -> Screensaver {
        Screensaver { idle_ms: 0, last_tick: None, shown_at: None, drawn: None, waking: None, test_wait_ms: None }
    }
    /// One shown since `at`, after a whole wait.
    fn shown_at(at: u32) -> Screensaver {
        let mut s = saver();
        s.tick(at.wrapping_sub(WAIT), 0, false, Some(WAIT));
        s.tick(at, 0, false, Some(WAIT));
        assert!(s.shown());
        s
    }
    fn key(key: (u32, u32), down: bool, repeat: bool) -> Input {
        Input::Key { key, down, repeat }
    }

    #[test]
    fn it_starts_after_the_wait_and_not_a_moment_before() {
        let mut s = saver();
        s.tick(1_000, 1_000, false, Some(WAIT));
        assert!(!s.tick(1_000 + WAIT - 1, 1_000, false, Some(WAIT)));
        assert!(!s.shown());
        assert!(s.tick(1_000 + WAIT, 1_000, false, Some(WAIT)));
        assert!(s.shown());
    }

    #[test]
    fn off_never_starts_it_and_a_shorter_wait_applies_at_once() {
        let mut s = saver();
        s.tick(0, 0, false, None);
        s.tick(WAIT * 10, 0, false, None);
        assert!(!s.shown());
        s.tick(WAIT * 10, 0, false, Some(60_000));
        assert!(s.shown());
        s.tick(WAIT * 10 + 16, 0, false, None);
        assert!(!s.shown());
    }

    /// Two hours of film without a key, then the end of it: the page it returns to gets a whole wait.
    #[test]
    fn a_video_holds_it_off_and_the_wait_starts_when_the_video_stops() {
        let mut s = saver();
        let end = 7_200_000;
        for now in (0..=end).step_by(1_000) {
            s.tick(now, 0, true, Some(WAIT));
            assert!(!s.shown());
        }
        s.tick(end + WAIT - 1, 0, false, Some(WAIT));
        assert!(!s.shown());
        s.tick(end + WAIT, 0, false, Some(WAIT));
        assert!(s.shown());
        s.tick(end + WAIT + 16, 0, true, Some(WAIT));
        assert!(!s.shown(), "a video that starts by itself ends it");
    }

    /// The 32-bit clock wraps every 49.7 days; a television left alone that long keeps its screensaver,
    /// and one switched on that long still gets it.
    #[test]
    fn the_millisecond_clock_wraps_without_ending_or_delaying_it() {
        let mut s = saver();
        let start = u32::MAX - 1_000;
        s.tick(start, start, false, Some(WAIT));
        s.tick(start.wrapping_add(WAIT - 1), start, false, Some(WAIT));
        assert!(!s.shown());
        let mut now = start.wrapping_add(WAIT);
        s.tick(now, start, false, Some(WAIT));
        for hour in 0..24 * 60 {
            assert!(s.shown(), "hour {hour}");
            now = now.wrapping_add(3_600_000);
            s.tick(now, start, false, Some(WAIT));
        }
        s.tick(now, now, false, Some(WAIT));
        assert!(!s.shown(), "an input");
        s.tick(now.wrapping_add(WAIT), now, false, Some(WAIT));
        assert!(s.shown(), "and a whole wait after it, at any uptime");
    }

    #[test]
    fn the_key_that_ends_it_goes_nowhere_and_the_next_press_does() {
        let mut s = shown_at(WAIT);
        assert!(s.takes(key(OK, true, false), WAIT));
        assert!(!s.shown());
        for i in 1..=50 {
            assert!(s.takes(key(OK, true, true), WAIT + i * 100), "its repeats, however long it is held");
        }
        assert!(s.takes(key(OK, false, false), WAIT + 5_050), "its key-up");
        assert!(!s.takes(key(OK, true, false), WAIT + 5_100), "the next press is the page's");
        assert!(!s.takes(key(OK, false, false), WAIT + 5_200));
    }

    /// Pressing a key shakes the remote: the movement neither reaches the page nor lets the held key
    /// through, and nor does the pointer hiding again.
    #[test]
    fn a_pointer_event_during_the_ending_press_does_not_free_the_held_key() {
        let mut s = shown_at(WAIT);
        assert!(s.takes(key(OK, true, false), WAIT));
        assert!(s.takes(Input::Move, WAIT + 20));
        s.takes(key((0, WCODE_POINTER_HIDDEN), true, false), WAIT + 40);
        for i in 5..20 {
            assert!(s.takes(key(OK, true, true), WAIT + i * 100));
            assert!(s.takes(Input::Move, WAIT + i * 100 + 50));
        }
        assert!(s.takes(key(OK, false, false), WAIT + 2_000));
        assert!(!s.takes(Input::Move, WAIT + 2_016), "the pointer is the page's again");
    }

    /// The driver may lose the key-up, and may then stamp the next press as a repeat.
    #[test]
    fn a_lost_key_up_costs_no_later_press() {
        for repeat in [false, true] {
            let mut s = shown_at(WAIT);
            assert!(s.takes(key(OK, true, false), WAIT));
            assert!(!s.takes(key(OK, true, repeat), WAIT + 2_000), "a press of the same key");
            assert!(!s.takes(key(OK, true, true), WAIT + 2_100), "and its own repeats");
            assert!(!s.takes(key(OK, false, false), WAIT + 2_200));
        }
        let mut s = shown_at(WAIT);
        assert!(s.takes(key(OK, true, false), WAIT));
        assert!(!s.takes(key((27, 0), true, false), WAIT + 100), "or of another one");
        assert!(!s.takes(key(OK, false, false), WAIT + 200));
    }

    /// Picking the remote up is one long movement: all of it is spent, and the next one moves the pointer.
    #[test]
    fn a_pointer_movement_is_spent_until_the_pointer_rests() {
        let mut s = shown_at(WAIT);
        for i in 0..100 {
            assert!(s.takes(Input::Move, WAIT + i * 16));
        }
        assert!(!s.shown());
        assert!(!s.takes(Input::Move, WAIT + 1_600 + GESTURE_GAP_MS + 1));
        assert!(!s.takes(Input::Move, WAIT + 1_600 + GESTURE_GAP_MS + 17));

        let mut s = shown_at(WAIT);
        assert!(s.takes(Input::Move, WAIT));
        assert!(!s.takes(key(OK, true, false), WAIT + 16), "a key is a press of its own");
        let mut s = shown_at(WAIT);
        assert!(s.takes(Input::Click, WAIT));
        assert!(s.takes(Input::Release, WAIT + 100), "the click's own release");
        assert!(!s.takes(Input::Click, WAIT + GESTURE_GAP_MS + 1), "a later click is the page's");
        assert!(!s.takes(Input::Release, WAIT + GESTURE_GAP_MS + 100));

        let mut s = shown_at(WAIT);
        assert!(s.takes(Input::Move, WAIT));
        assert!(s.takes(Input::Click, WAIT + 30), "the button that shook the pointer");
        assert!(s.takes(Input::Release, WAIT + 90));
        let mut s = shown_at(WAIT);
        for i in 0..100 {
            assert!(s.takes(Input::Move, WAIT + i * 16));
        }
        assert!(!s.takes(Input::Click, WAIT + 1_600), "aimed at something since");
    }

    #[test]
    fn the_pointer_hiding_and_an_old_release_do_not_end_it() {
        let mut s = shown_at(WAIT);
        assert!(s.takes(key((0, WCODE_POINTER_HIDDEN), true, false), WAIT));
        assert!(!s.takes(key(OK, false, false), WAIT));
        assert!(!s.takes(Input::Release, WAIT));
        assert!(s.shown());
    }

    /// The burn-in rule: no place is lit for longer than one stay, all are lit equally, and two places
    /// in a row do not overlap.
    #[test]
    fn the_name_never_stays_and_visits_every_place_equally() {
        let at = |i: u32| { let l = look(i * STAY_MS + STAY_MS / 2); assert_eq!(l.alpha, 1.0); (l.x as i32, l.y as i32) };
        let visited: std::collections::BTreeSet<_> = (0..CELLS).map(at).collect();
        assert_eq!(visited.len() as u32, CELLS);
        for i in 0..CELLS {
            let (a, b) = (at(i), at(i + 1));
            assert!(a.0 != b.0 && a.1 != b.1, "{a:?} -> {b:?}");
            assert_eq!(look(i * STAY_MS).alpha, 0.0, "it moves while it is dark");
        }
    }

    /// The animation's two halves: it asks for frames while fading and for none while it stands.
    #[test]
    fn it_asks_for_frames_only_while_the_name_fades() {
        let mut s = shown_at(WAIT);
        let owed = (1..=STAY_MS / 16).filter(|i| s.tick(WAIT + i * 16, 0, false, Some(WAIT))).count() as u32;
        assert!((2 * FADE_MS / 16 - 2..=2 * FADE_MS / 16 + 2).contains(&owed), "{owed} frames in one stay");
    }
}
