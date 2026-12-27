//! A panic that is caught on purpose: a parser of somebody else's data gave up, and its caller goes
//! on without the result. The panic hook runs before the unwinding and cannot see the `catch_unwind`,
//! so the catch says so here, and the hook does not record such a panic as a crash.
//!
//! A `catch_unwind` that only keeps a fault of our own from taking the app down is not one of these:
//! that panic is to be reported.
use std::cell::Cell;
use std::panic::{catch_unwind, UnwindSafe};

thread_local! {
    static EXPECTED: Cell<bool> = const { Cell::new(false) };
}

/// [`catch_unwind`] for a panic that is an expected outcome of `f`.
pub fn catch_expected<T>(f: impl FnOnce() -> T + UnwindSafe) -> std::thread::Result<T> {
    let outer = EXPECTED.replace(true);
    let outcome = catch_unwind(f);
    EXPECTED.set(outer);
    outcome
}

/// Whether a panic on this thread now would be caught by [`catch_expected`].
pub fn expected() -> bool {
    EXPECTED.get()
}
