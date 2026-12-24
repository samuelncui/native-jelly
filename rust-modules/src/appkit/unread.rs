//! What the pages share when their content could not be read. The look is `ui::widgets::StatusOverlay`'s.
use crate::catalog::ServerId;
use crate::ui::icons::Icon;
use std::ffi::CStr;

/// The glyph of every page, or part of one, that its server did not fill.
pub(crate) const GLYPH: Icon = Icon::ServerBadgeMinus;

/// The line under a failed page's verdict: what to check when `sid` did not answer at all. A server
/// that answered with an error is there, so there is nothing of this kind to say about it.
pub(crate) fn check(sid: ServerId) -> Option<&'static CStr> {
    crate::catalog::client_for(sid)
        .is_some_and(|client| client.silent())
        .then(nj_platform::i18n::msg::browse_home_failed_check_c)
}
