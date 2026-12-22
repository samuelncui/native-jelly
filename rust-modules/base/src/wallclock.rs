//! The time of day, and the one place the app reads it.
//!
//! The draw and app layers keep the wall clock out of their state (`ci/check-deps.sh`, the `wall`
//! rule: a logical tick replays, a wall second does not). A time of day on screen — "Ends at
//! 21:45" on the playbar — is a fact about the world rather than about the app's state, so it is
//! read here, from below that rule, and a screenshot can hold it still ([`pin`]) the way
//! `stillclock` holds the free-running animators.

use std::sync::atomic::{AtomicI64, Ordering};

/// 0: not pinned. Otherwise the instant [`unix_s`] answers, whatever the real time is.
static PINNED: AtomicI64 = AtomicI64::new(0);

/// Seconds since the Unix epoch, or the pinned instant; 0 if the set's clock reads before 1970.
pub fn unix_s() -> i64 {
    let pinned = PINNED.load(Ordering::Relaxed);
    if pinned != 0 {
        return pinned;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Whether [`unix_s`] is held at one instant — the zone is then the viewer's no more than the time
/// is, and a caller drawing a time of day reads it as UTC so a capture matches on every machine.
pub fn is_pinned() -> bool {
    PINNED.load(Ordering::Relaxed) != 0
}

/// Hold [`unix_s`] at `unix_s` (0 releases it).
pub fn pin(unix_s: i64) {
    PINNED.store(unix_s, Ordering::Relaxed);
}

/// How far the TV's local time runs ahead of UTC at `unix_s`, in seconds — the zone the set is
/// configured for (on webOS `/etc/localtime` links to the zone file the Settings app writes), with
/// its summer time. 0 when the C library cannot say.
pub fn local_offset_s(unix_s: i64) -> i64 {
    let t = unix_s as libc::time_t;
    // SAFETY: `localtime_r` writes only into the `tm` it is handed; both outlive the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() { return 0; }
    i64::from(tm.tm_gmtoff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinned_clock_stands_still_and_releases() {
        let _g = crate::testlock::serial();
        assert!(!is_pinned());
        assert!(unix_s() > 1_700_000_000, "the real clock reads this century");
        pin(1_767_297_600);
        assert!(is_pinned());
        assert_eq!((unix_s(), unix_s()), (1_767_297_600, 1_767_297_600));
        pin(0);
        assert!(!is_pinned() && unix_s() > 1_767_297_600 - 1);
    }
}
