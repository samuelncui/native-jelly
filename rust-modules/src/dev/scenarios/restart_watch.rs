//! `/tmp/nativejelly-restart`, written while the app runs: restart it in place, exactly as the
//! Language page's *Restart now* does (`tv::home::request_restart`). For verifying the restart on
//! the television without driving the UI. The file is removed when seen, so it fires once and a
//! restarted boot does not find it again.
//!
//! A worker armed at boot polls the file once a second; the request is an atomic the run loop
//! already reads every frame, so the frame thread does no file I/O for it. Absent from shipping
//! builds with the rest of the trigger surface.
use std::time::Duration;

const POLL: Duration = Duration::from_secs(1);

/// Called once from `app::boot`.
pub(crate) fn arm_at_boot() {
    if nj_base::task::spawn("restart-watch", watch).is_none() {
        nj_base::eventlog::log("restart-watch IGNORED — the worker thread could not start");
    }
}

fn watch() {
    loop {
        std::thread::sleep(POLL);
        if nj_base::devtrig::flag("restart") {
            let _ = std::fs::remove_file(nj_base::devtrig::path("restart"));
            nj_base::eventlog::log("restart: requested by /tmp/nativejelly-restart");
            nj_platform::tv::home::request_restart();
            return;
        }
    }
}
