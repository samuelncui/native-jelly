//! **Hold to accelerate** — the one model every held direction moves by: list and menu focus, the
//! poster walls and shelves, the player's and the trailer's scrubbers, and the subtitle
//! Timing capsule. Each caller supplies only what ONE STEP is (a row, a poster, a Skip interval of
//! scrub travel, a subtitle-offset increment); how many steps a hold has earned is decided here.
//!
//! The model is a function of ONE input, how long the key has been held (counted from its press
//! by the loop, `app::input::KeyHold`, a frame at a time). It never counts repeat events: remotes
//! repeat at different rates and after different delays, and a model that advanced once per
//! repeat would move at whatever rate the remote happened to send. A hold of a given length is
//! OWED a number of steps ([`owed`]); each frame the loop takes whatever is owed and not yet taken
//! ([`Pacer::due`]). The multiplier raises how OFTEN a step comes, never its size: a list never
//! skips a row, and only above the frame rate does one frame carry several steps. A wall or a shelf
//! also holds back the steps its scroll has not caught up with ([`GridPending`]), and a shelf's scroll
//! keeps up with the rate in force ([`shelf_pace`]).
//!
//! **A number below that has a source names it**, written beside it. The base rate and the
//! longest frame a hold counts are Litefin's (a Jellyfin client for webOS, the one reference
//! client with a hold acceleration; MoazSalem/litefin). The pending-move cap is AndroidX
//! Leanback's. The first-repeat time is Android's own key-repeat timeout. The acceleration tiers
//! are a linear ramp.
//!
//! Host-testable: no clock and no preference inside; every time and the on/off switch are arguments.
//! The one thing kept here is the pace of the shelf being walked ([`shelf_pace`]).

/// The base rate, steps per second at 1×: one step per 125 ms. Source: Litefin
/// `src/ui/FocusManager.js:41` (`development` at 010987e1), `KEY_DEBOUNCE_MS = 125`, "Caps held key
/// repeat rate to ~8 moves per second"; `_handleKey` admits one same-direction move per 125 ms.
pub(crate) const BASE_STEPS_PER_S: u32 = 8;

/// The acceleration tiers: from each hold time (ms, counted from the press) the base rate is
/// multiplied by the paired factor; before the first, by 1: 2 / 4 / 6 / 8 / 10 s → 2 / 4 / 6 / 8 /
/// 10×. A release resets the hold; only a genuine hold counts.
pub(crate) const TIERS: [(u32, u32); 5] = [(2000, 2), (4000, 4), (6000, 6), (8000, 8), (10_000, 10)];

/// No repeat step is owed before this hold time; the press itself is the first step. Source:
/// Android's key-repeat timeout, `ViewConfiguration.DEFAULT_KEY_REPEAT_TIMEOUT_MS =
/// DEFAULT_LONG_PRESS_TIMEOUT` = 400 ms (AOSP `frameworks/base` `ViewConfiguration.java`), the
/// delay after which Android starts repeating a held key. The loop steps on its own clock, not on
/// the remote's repeats (`app::input::KeyHold`).
pub(crate) const FIRST_REPEAT_MS: u32 = 400;

/// A held direction on a hidden player transport (Instant D-pad seeking) turns from a single jump
/// into a drag once it is a hold: at the first repeated step, the same source as
/// [`FIRST_REPEAT_MS`] (Android's key-repeat timeout).
pub(crate) const DRAG_AFTER_MS: u32 = FIRST_REPEAT_MS;

/// The longest gap between two repeats of one held key this app accepts once the remote has shown
/// it repeats; a longer silence is a lost key-up, and the loop ends the hold on it
/// (`app::input::KeyHold`).
pub(crate) const MAX_REPEAT_GAP_MS: u32 = 400;

/// The most one frame adds to a hold's length. Source: Litefin
/// `src/player/osd/OSDController.js:31` at 874cbfdc, `SEEK_HOLD_MAX_TICK_MS = 200`: a stalled frame must not jump the hold up a tier, or
/// release the steps of the whole stall at once. With it, one frame earns at most
/// 10 × 8 steps/s × 0.2 s = 16 steps.
pub(crate) const MAX_TICK_MS: u32 = 200;

/// The most steps a wall or a shelf keeps waiting for its scroll. Source: AndroidX Leanback
/// `leanback-grid` `GridLayoutManager.java`, `DEFAULT_MAX_PENDING_MOVES = 10` — the D-pad moves a
/// grid keeps queued (clamped to ±10) while its smooth scroll has not caught up; more are dropped.
pub(crate) const GRID_MAX_PENDING: u32 = 10;

/// How far a shelf's scroll trails a hold, in cards ([`shelf_scroll_rate`]). Close enough that
/// the next card shows by the time its step is due, and no closer: a scroll that arrives long before the
/// next step stops at every card.
const SHELF_LAG_CARDS: f32 = 2.0 / 3.0;

thread_local! {
    /// See [`shelf_pace`]. Written once a frame by the loop, before the screens run theirs.
    static SHELF_PACE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The steps per second at which a held direction is walking a shelf sideways this frame; 0 when none
/// is, which includes a press not yet held for [`FIRST_REPEAT_MS`].
pub(crate) fn shelf_pace() -> u32 {
    SHELF_PACE.get()
}

pub(crate) fn set_shelf_pace(steps_per_s: u32) {
    SHELF_PACE.set(steps_per_s);
}

/// The rate (per second, the square root of the spring's stiffness) at which a shelf's scroll follows
/// a hold of `pace` steps a second. A critically damped spring of rate `w` trails a target that moves
/// at `v` by `2v / w`, so this one trails by [`SHELF_LAG_CARDS`] at every pace and card width.
pub(crate) fn shelf_scroll_rate(pace: u32) -> f32 {
    2.0 * pace as f32 / SHELF_LAG_CARDS
}

/// The multiplier in force at `held_ms`: 1 with acceleration off, otherwise from [`TIERS`].
pub(crate) fn multiplier(accelerate: bool, held_ms: u32) -> u32 {
    if !accelerate {
        return 1;
    }
    TIERS.iter().take_while(|(from, _)| held_ms >= *from).last().map_or(1, |(_, m)| *m)
}

/// Steps per second at `held_ms`.
pub(crate) fn steps_per_s(accelerate: bool, held_ms: u32) -> u32 {
    BASE_STEPS_PER_S * multiplier(accelerate, held_ms)
}

/// How many REPEAT steps a hold of `held_ms` is owed in total (the press's own step is not
/// counted): none before [`FIRST_REPEAT_MS`], one at it, then one more per `1 / rate` of hold,
/// tier by tier.
pub(crate) fn owed(accelerate: bool, held_ms: u32) -> u32 {
    if held_ms < FIRST_REPEAT_MS {
        return 0;
    }
    // Step-milliseconds: the integral of the rate (steps per second) over the hold, in ms.
    let mut area: u64 = 0;
    let mut from = FIRST_REPEAT_MS;
    let bounds = TIERS.iter().map(|(t, _)| *t).filter(|&t| t > FIRST_REPEAT_MS && t < held_ms);
    for to in bounds.chain(std::iter::once(held_ms)) {
        area += u64::from(steps_per_s(accelerate, from)) * u64::from(to - from);
        from = to;
    }
    1 + (area / 1000) as u32
}

/// One held key's progress through [`owed`]: how many repeat steps it has already taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pacer {
    taken: u32,
}

impl Pacer {
    pub(crate) const IDLE: Pacer = Pacer { taken: 0 };

    /// A fresh press starts a new hold with nothing taken.
    pub(crate) fn press(&mut self) {
        self.taken = 0;
    }

    /// The steps the hold has earned by `held_ms` and not yet taken; 0 when the next is not due.
    pub(crate) fn due(&mut self, accelerate: bool, held_ms: u32) -> u32 {
        let owed = owed(accelerate, held_ms);
        let steps = owed.saturating_sub(self.taken);
        self.taken = self.taken.max(owed);
        steps
    }
}

/// A wall's or a shelf's steps waiting for its scroll (Leanback's pending moves): earned steps are
/// added up to [`GRID_MAX_PENDING`], the rest dropped, and one is spent each frame the grid is
/// ready for it (`ui::focus::card_step_ready`). A released key drops what is still waiting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GridPending {
    pending: u32,
}

impl GridPending {
    pub(crate) const IDLE: GridPending = GridPending { pending: 0 };

    pub(crate) fn add(&mut self, earned: u32) {
        self.pending = (self.pending + earned).min(GRID_MAX_PENDING);
    }

    /// One step, if one is waiting and the grid is `ready` for it.
    pub(crate) fn take(&mut self, ready: bool) -> bool {
        let go = ready && self.pending > 0;
        self.pending -= u32::from(go);
        go
    }

    pub(crate) fn pending(&self) -> u32 {
        self.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tiers, at and either side of each threshold, and a flat 1× with acceleration off.
    #[test]
    fn the_multiplier_follows_the_tiers_and_is_flat_when_off() {
        let at = |ms| multiplier(true, ms);
        assert_eq!([at(0), at(1999), at(2000), at(3999), at(4000), at(5999), at(6000), at(7999), at(8000), at(9999), at(10_000), at(60_000)],
            [1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 10, 10]);
        for ms in [0, 2000, 4000, 10_000, 60_000] {
            assert_eq!(multiplier(false, ms), 1, "{ms} ms with acceleration off");
            assert_eq!(steps_per_s(false, ms), 8);
        }
        assert_eq!(steps_per_s(true, 12_000), 80);
    }

    /// The owed count, tier by tier: one step at the first repeat time, then the rate.
    #[test]
    fn owed_steps_integrate_the_rate_from_the_first_repeat() {
        let cases = [
            (0, 0), (399, 0), (400, 1), (524, 1), (525, 2), // 8/s: one more every 125 ms
            (2000, 13),   // 1 + 1.6 s × 8 = 13.8
            (4000, 45),   // 13.8 + 2 s × 16 = 45.8
            (6000, 109),  // 45.8 + 2 s × 32 = 109.8
            (8000, 205),  // 109.8 + 2 s × 48 = 205.8
            (10_000, 333), // 205.8 + 2 s × 64 = 333.8
            (11_000, 413), // 333.8 + 1 s × 80 = 413.8
        ];
        for (held, want) in cases {
            assert_eq!(owed(true, held), want, "held {held} ms");
        }
        // Off: 8 steps a second from the first repeat, whatever the hold.
        assert_eq!(owed(false, 400), 1);
        assert_eq!(owed(false, 1400), 9);
        assert_eq!(owed(false, 10_400), 81);
    }

    #[test]
    fn the_derived_values() {
        assert_eq!(DRAG_AFTER_MS, 400);
        // One frame earns at most the top rate over the longest counted frame.
        let top = steps_per_s(true, 60_000) * MAX_TICK_MS / 1000;
        assert_eq!(top, 16);
        let mut pacer = Pacer::IDLE;
        pacer.due(true, 60_000);
        assert_eq!(pacer.due(true, 60_000 + MAX_TICK_MS), top);
    }

    /// Feeds one hold to a pacer at `delay`, then every `period(i)` ms, returning the steps taken
    /// each time and their total.
    fn walk(accelerate: bool, delay: u32, period: &dyn Fn(u32) -> u32, until: u32) -> (Vec<u32>, u32) {
        let mut pacer = Pacer::IDLE;
        pacer.press();
        let (mut held, mut i, mut per, mut total) = (delay, 0, Vec::new(), 0);
        while held <= until {
            let steps = pacer.due(accelerate, held);
            per.push(steps);
            total += steps;
            held += period(i);
            i += 1;
        }
        (per, total)
    }

    /// **The distance depends on the hold time alone**, however irregularly it is sampled: every
    /// 40 ms, every 150 ms, or unevenly between 30 and 140 ms, the total at each checkpoint is what
    /// the hold is owed, short only of what the last gap still owes.
    #[test]
    fn the_distance_depends_on_the_hold_time_alone() {
        let fast = |_: u32| -> u32 { 40 };
        let slow = |_: u32| -> u32 { 150 };
        let uneven = |i: u32| -> u32 { [30, 140, 60, 110, 45][i as usize % 5] };
        for accelerate in [true, false] {
            for until in [500, 900, 1600, 2600, 4000, 6000] {
                let want = owed(accelerate, until);
                let slack = want - owed(accelerate, until - 150);
                for (name, delay, period) in [
                    ("fast", 250, &fast as &dyn Fn(u32) -> u32),
                    ("slow", 500, &slow as &dyn Fn(u32) -> u32),
                    ("uneven", 350, &uneven as &dyn Fn(u32) -> u32),
                ] {
                    let (_, total) = walk(accelerate, delay, period, until);
                    assert!(total <= want && want - total <= slack,
                        "{name} sampling, acceleration {accelerate}, at {until} ms: took {total}, owed {want}");
                }
            }
        }
    }

    /// At the base rate a 16 ms frame carries at most one step; at the top rate a sparse sample
    /// carries several.
    #[test]
    fn steps_per_sample_follow_the_rate() {
        let (frames, _) = walk(true, 400, &|_| 16, 700);
        assert!(frames.iter().all(|&s| s <= 1), "8/s at 60 fps: {frames:?}");
        let (sparse, _) = walk(true, 400, &|_| 200, 11_000);
        assert_eq!(sparse.last(), Some(&16), "80/s over 200 ms: {sparse:?}");
    }

    /// No step before the first repeat time.
    #[test]
    fn nothing_is_owed_before_the_first_repeat_time() {
        let mut pacer = Pacer::IDLE;
        pacer.press();
        for held in (0..400).step_by(20) {
            assert_eq!(pacer.due(true, held), 0, "{held} ms");
        }
        assert_eq!(pacer.due(true, 400), 1);
    }

    /// Earned steps queue up to ten and drain one per ready frame; a frame that is not ready
    /// spends nothing.
    #[test]
    fn a_grid_keeps_at_most_ten_pending_steps() {
        let mut grid = GridPending::IDLE;
        grid.add(3);
        assert!(!grid.take(false));
        assert_eq!(grid.pending(), 3);
        grid.add(20);
        assert_eq!(grid.pending(), GRID_MAX_PENDING, "the surplus is dropped");
        let taken = (0..15).filter(|_| grid.take(true)).count();
        assert_eq!(taken, 10);
        assert!(!grid.take(true));
    }

    /// A new press starts over.
    #[test]
    fn a_new_press_starts_over() {
        let mut pacer = Pacer::IDLE;
        pacer.press();
        assert_eq!(pacer.due(true, 2000), owed(true, 2000));
        pacer.press();
        assert_eq!(pacer.due(true, 300), 0);
        assert_eq!(pacer.due(true, 400), 1);
    }
}
