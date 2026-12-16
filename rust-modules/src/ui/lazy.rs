//! **Lists built on demand.** A table section can take its rows from a [`RowSource`] instead of a
//! built `Vec<Row>`: the source states how many rows there are, each a plain row of one known
//! height, and builds row `i` only when it is asked for. The table lays out, scrolls, hit-tests,
//! moves focus and registers pointer stops from the count alone, and
//! builds only the rows its draw reaches (the window, cached while it stays on screen). A list of
//! thousands — a server's tag or language list — then costs on a frame what a list of ten does.
//!
//! The shape is the one the established list components share: React Native's `FlatList`
//! (`getItemCount`, `renderItem`, `getItemLayout`), Flutter's `ListView.builder` with an
//! `itemExtent`, Compose's `LazyColumn`. Knowing every row's height without building it is
//! what makes focus easy here: the focus engine places a row it has never drawn (`row_frame`), so a
//! D-pad step past the viewport edge, or five rows in one frame from a held key, needs no row built.
//!
//! Whether a page's rows need re-reading at all is decided by [`crate::ui::form::FormTable::sync`]
//! against a version the page names (scalars, generations, and shared lists by [`Identity`]).

use crate::ui::table::Row;

/// The rows of a table section, built on demand. Every such row is a PLAIN row — one label line
/// (with its check, badges, read-out and accessory), no detail sub-line, no separator, no note —
/// so its height is the plain row height without building it (Flutter's `itemExtent`). A row of
/// another shape stays a built row of its section.
pub trait RowSource {
    fn len(&self) -> usize;
    /// Row `i`, built. Called for the rows a draw reaches, once while they stay in the window, and
    /// by whatever must read every row (the panel width, measured once per version, and the text
    /// fit tests, which so check exactly the rows the table would build). Must be a plain row
    /// ([`is_plain`]; checked in debug builds as each row is built, and by the fit report).
    fn row(&self, i: usize) -> Row;
}

/// Is `row` a plain row, the only shape a [`RowSource`] builds?
pub fn is_plain(row: &Row) -> bool {
    !row.sep && row.detail.is_empty()
}

/// A shared collection compared by IDENTITY ([`std::sync::Arc::ptr_eq`]) in a version: its owner
/// replaces the `Arc` whenever the contents change, so the same `Arc` means the same rows. Holding
/// the clone keeps the allocation alive, so its address cannot be reused while it is compared.
/// `None` equals only `None`. A new `Arc` with equal contents compares unequal, so it re-reads once:
/// that is intended, and far cheaper than comparing the contents on every frame.
#[derive(Clone, Debug)]
pub struct Identity<T>(pub Option<std::sync::Arc<T>>);
impl<T> PartialEq for Identity<T> {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}
