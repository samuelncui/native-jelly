//! **"Are you still watching?"**: when automatic playback has gone on for long enough with nobody
//! at the remote, the player asks before it starts the next episode.
//!
//! The rule is the one the official clients use ([`StillWatching`]): so many episodes, or so many
//! minutes, since the last key press or pointer movement. Input is read from the one stamp the
//! loop keeps for all of it (`App::last_input`), so no key arm has to report anything here. The
//! minutes are minutes of playback: a pause ends with a key, and time in the background ends with
//! the app being brought back, which `app::run` stamps as input too, so neither is ever counted.
//!
//! This module owns the count and the state of the question. `app::run` consults [`Unattended::hold`]
//! at the two places an episode starts by itself, and `PlayerScreen` draws the question on its
//! decision card and turns the answer into a request.
use crate::catalog::session::StillWatching;

/// How long the question waits before playback ends, as in the Android TV client. Any input
/// starts the wait again.
pub(crate) const ANSWER_MS: u32 = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Question {
    #[default]
    None,
    /// The next episode is held back; the player has not put the card up yet.
    Due,
    Asked { deadline: u32 },
    /// Answered, and the request that answer makes has not been carried out yet. Still holds the
    /// next episode back, so the end of the stream cannot start it over a "stop".
    Answered,
}

/// One player page's run of automatic playback. A new page starts from zero.
#[derive(Debug, Default)]
pub(crate) struct Unattended {
    /// Episodes that started by themselves since `input`.
    auto_started: u32,
    /// The input stamp `auto_started` counts from.
    input: u32,
    question: Question,
    /// The app is in the background, where nobody can answer: the wait stands still.
    away: bool,
}

impl Unattended {
    /// An episode is about to start by itself: does the question come first? Called again on every
    /// frame while the question is open, and says so each time.
    pub(crate) fn hold(&mut self, setting: StillWatching, last_input: u32, now: u32) -> bool {
        if self.asking() {
            return true;
        }
        let (episodes, idle) = self.since_input(last_input, now);
        if self.input != last_input {
            self.input = last_input;
            self.auto_started = 0;
        }
        let due = setting.limit().is_some_and(|(count, minutes)| episodes >= count || idle >= minutes * 60_000);
        if due {
            self.question = Question::Due;
        } else {
            self.auto_started += 1;
        }
        due
    }

    /// The episodes, and the milliseconds, since the last input. The episode it fell in is the first.
    pub(crate) fn since_input(&self, last_input: u32, now: u32) -> (u32, u32) {
        let episodes = if self.input == last_input { self.auto_started + 1 } else { 1 };
        // An input stamped later in this same frame is ahead of `now`.
        let idle = Some(now.wrapping_sub(last_input)).filter(|&ms| ms < 0x8000_0000).unwrap_or(0);
        (episodes, idle)
    }

    /// Is the next episode being held back for the question?
    pub(crate) fn asking(&self) -> bool {
        self.question != Question::None
    }

    /// The card has to go up now: true once per question, and the wait for an answer starts.
    pub(crate) fn open(&mut self, now: u32) -> bool {
        let due = self.question == Question::Due;
        if due {
            self.question = Question::Asked { deadline: now.wrapping_add(ANSWER_MS) };
        }
        due
    }

    /// Somebody pressed a key or moved the pointer over the open question.
    pub(crate) fn touched(&mut self, now: u32) {
        if let Question::Asked { deadline } = &mut self.question {
            *deadline = now.wrapping_add(ANSWER_MS);
        }
    }

    /// Has the wait run out without an answer?
    pub(crate) fn unanswered(&self, now: u32) -> bool {
        !self.away && matches!(self.question, Question::Asked { deadline } if now.wrapping_sub(deadline) < 0x8000_0000)
    }

    /// The app goes to the background. Called from the lifecycle event itself, because the next
    /// frame may not come before the app is back.
    pub(crate) fn suspend(&mut self) {
        self.away = true;
    }

    /// Back in the foreground: an open question waits its full time again.
    pub(crate) fn resume(&mut self, now: u32) {
        self.away = false;
        self.touched(now);
    }

    pub(crate) fn answered(&mut self) {
        self.question = Question::Answered;
    }

    /// Another episode has started on this page: the question is over, the run goes on.
    pub(crate) fn started(&mut self) {
        self.question = Question::None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u32 = 60_000;

    /// Episodes of `len` minutes back to back with one input at the start: how many play before
    /// the question.
    fn episodes_before_asking(setting: StillWatching, len: u32) -> Option<u32> {
        let mut run = Unattended::default();
        (1..=20).find(|&n| run.hold(setting, 1_000, 1_000 + n * len * MIN))
    }

    #[test]
    fn it_asks_after_the_episodes_or_the_minutes_whichever_comes_first() {
        assert_eq!(episodes_before_asking(StillWatching::Episodes2, 20), Some(2));
        assert_eq!(episodes_before_asking(StillWatching::Episodes3, 20), Some(3));
        assert_eq!(episodes_before_asking(StillWatching::Episodes5, 20), Some(5));
        assert_eq!(episodes_before_asking(StillWatching::Episodes8, 20), Some(8));
        assert_eq!(episodes_before_asking(StillWatching::Episodes3, 50), Some(2), "100 minutes");
        assert_eq!(episodes_before_asking(StillWatching::Episodes8, 60), Some(4), "240 minutes");
        assert_eq!(episodes_before_asking(StillWatching::Off, 120), None);
    }

    /// Any input makes the episode it falls in the first of a new run, by count and by time.
    #[test]
    fn input_starts_the_run_again() {
        let mut run = Unattended::default();
        let three = StillWatching::Episodes3;
        assert!(!run.hold(three, 0, 20 * MIN));
        assert!(!run.hold(three, 0, 40 * MIN));
        // a key during the third episode
        assert!(!run.hold(three, 45 * MIN, 60 * MIN));
        assert!(!run.hold(three, 45 * MIN, 80 * MIN));
        assert!(run.hold(three, 45 * MIN, 100 * MIN));
    }

    /// Input can be stamped after the frame's own clock was read: that is no idle time, not
    /// seven weeks of it.
    #[test]
    fn input_ahead_of_the_frame_clock_is_not_idle_time() {
        assert!(!Unattended::default().hold(StillWatching::Episodes2, 1_005, 1_000));
        // …and the clock's own wrap is ordinary time
        assert!(!Unattended::default().hold(StillWatching::Episodes2, u32::MAX - 10, MIN));
        assert!(Unattended::default().hold(StillWatching::Episodes2, u32::MAX - 10, 61 * MIN));
    }

    #[test]
    fn the_question_holds_the_next_episode_until_another_one_starts() {
        let mut run = Unattended::default();
        let hold = |run: &mut Unattended, now| run.hold(StillWatching::Episodes2, 0, now);
        assert!(!hold(&mut run, MIN));
        assert!(hold(&mut run, 2 * MIN));
        let t = 2 * MIN;
        assert!(run.open(t) && !run.open(t), "the card goes up once");
        assert!(!run.unanswered(t + ANSWER_MS - 1));
        run.touched(t + ANSWER_MS - 1);
        assert!(!run.unanswered(t + ANSWER_MS), "input starts the wait again");
        assert!(run.unanswered(t + 2 * ANSWER_MS - 1));
        run.suspend();
        assert!(!run.unanswered(t + 5 * ANSWER_MS), "nobody can answer in the background");
        run.resume(t + 5 * ANSWER_MS);
        assert!(!run.unanswered(t + 6 * ANSWER_MS - 1) && run.unanswered(t + 6 * ANSWER_MS));
        run.answered();
        assert!(!run.unanswered(t + 7 * ANSWER_MS) && hold(&mut run, t), "answered, and still held");
        run.started();
        assert!(!run.asking());
    }
}
