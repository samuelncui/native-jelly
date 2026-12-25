//! **The sleep timer**: stop playback after a chosen time, or when the video playing ends.
//!
//! The player's More menu sets it ([`crate::appkit::more_menu`]) and the loop acts on it
//! (`app::run::sleep_timer_tick`, `app::playback::finish_playback`). It lives in the playback session,
//! so the next episode or channel inherits it; leaving the player forgets it, and it is never saved.
//! Time runs on `app::clock::uptime_ms`, whatever the transport does: a paused film, an app switch
//! and a television asleep all count.

/// What the viewer picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SleepChoice {
    Off,
    Minutes(u32),
    EndOfEpisode,
}

/// The timed choices, in menu order.
pub(crate) const SLEEP_MINUTES: [u32; 5] = [15, 30, 45, 60, 90];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SleepTimer {
    choice: SleepChoice,
    /// When a timed choice is due, on the caller's clock. Unused by the other two.
    due_ms: u64,
    /// How long a minute lasts: 60 000, less only under the `sleepminute` dev trigger.
    minute_ms: u64,
    /// Whole minutes left, rounded up. Stored so a reader sees a new value once a minute.
    left_min: u32,
}

impl SleepTimer {
    pub(crate) const OFF: Self = Self { choice: SleepChoice::Off, due_ms: 0, minute_ms: 0, left_min: 0 };

    pub(crate) fn start(choice: SleepChoice, now_ms: u64, minute_ms: u64) -> Self {
        let left_min = match choice {
            SleepChoice::Minutes(m) => m,
            SleepChoice::Off | SleepChoice::EndOfEpisode => 0,
        };
        Self { choice, due_ms: now_ms.saturating_add(u64::from(left_min).saturating_mul(minute_ms)), minute_ms, left_min }
    }

    pub(crate) fn choice(&self) -> SleepChoice {
        self.choice
    }

    pub(crate) fn left_min(&self) -> u32 {
        self.left_min
    }

    /// Bring the minutes left up to `now_ms`; `true` once a timed choice is due.
    pub(crate) fn tick(&mut self, now_ms: u64) -> bool {
        if !matches!(self.choice, SleepChoice::Minutes(_)) {
            return false;
        }
        self.left_min = self.due_ms.saturating_sub(now_ms).div_ceil(self.minute_ms) as u32;
        self.left_min == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_timed_choice_is_due_at_its_own_minute_and_not_before() {
        for m in SLEEP_MINUTES {
            let end = 1_000 + u64::from(m) * 60_000;
            let mut t = SleepTimer::start(SleepChoice::Minutes(m), 1_000, 60_000);
            assert_eq!(t.left_min(), m);
            assert!(!t.tick(end - 1), "{m}");
            assert_eq!(t.left_min(), 1);
            assert!(t.tick(end), "{m}");
        }
    }

    /// The read-out changes once a minute, so a menu showing it is rebuilt once a minute.
    #[test]
    fn the_minutes_left_change_once_a_minute() {
        let mut t = SleepTimer::start(SleepChoice::Minutes(15), 0, 60_000);
        let mut changes = 0;
        for ms in (0..120_000).step_by(16) {
            let before = t;
            t.tick(ms);
            changes += u32::from(before != t);
        }
        assert_eq!(changes, 1);
        t.tick(120_000);
        assert_eq!(t.left_min(), 13);
    }

    #[test]
    fn a_clock_far_past_the_end_is_due() {
        assert!(SleepTimer::start(SleepChoice::Minutes(15), 5, 60_000).tick(u64::MAX));
    }

    #[test]
    fn off_and_end_of_episode_are_never_due_by_the_clock() {
        for choice in [SleepChoice::Off, SleepChoice::EndOfEpisode] {
            assert!(!SleepTimer::start(choice, 0, 60_000).tick(u64::MAX));
        }
        assert!(!SleepTimer::OFF.clone().tick(u64::MAX));
    }
}
