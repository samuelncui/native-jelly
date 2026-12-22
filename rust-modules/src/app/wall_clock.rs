//! What the corner clock ([`crate::ui::wall_clock`]) reads: the television's time while the
//! setting is on.

#[derive(Default)]
pub(crate) struct WallClockSource {
    session_watch: crate::catalog::session::VisibleSessionWatch,
    on: bool,
}

impl WallClockSource {
    /// Seconds since 1970 for the clock to read, or `None` to show none.
    pub(crate) fn read(&mut self) -> Option<i64> {
        if self.session_watch.changed() {
            self.on = !crate::catalog::session::peek().hide_clock;
        }
        if !self.on {
            return None;
        }
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
        i64::try_from(since.as_secs()).ok()
    }
}
