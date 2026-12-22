//! How a listing's value filters are shared out between the server and this client.
//!
//! The server joins several values of one dimension with OR and different dimensions with AND.
//! Matching ANY value of each dimension is therefore all the server's work. Matching ALL of them is
//! not: each dimension sends the server the values with the fewest titles, as many as its parameters
//! can hold with AND between them, and the listing's read keeps the items that carry the rest
//! (`Jf::section_page`). The fewest titles, because the answer is never longer than the smallest.
use super::{Dims, FilterDim, FilterEntry};
use crate::jf::{Keep, KeepField};
use std::sync::Arc;

/// The most values that can be chosen in one library, over both dimensions: they all go into one
/// address, and Jellyfin refuses a request line over 8 KB.
pub(crate) const MAX_PICKS: usize = 100;

/// The chosen values per dimension.
pub(super) type Picks = Dims<Vec<Arc<FilterEntry>>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    /// Terms for the server (`with_listing_filters`).
    pub(super) server: Vec<(String, String)>,
    /// What an item must still carry once it is here.
    pub(super) keep: Vec<Keep>,
}

/// How many values of `dim` the server can apply with AND between them: a genre can be named by id
/// and by name in one request, and a tag only by name.
fn slots(dim: FilterDim) -> usize {
    match dim {
        FilterDim::Genre => 2,
        FilterDim::Tag => 1,
    }
}

/// The dimensions whose values must be compared by size before [`plan`] can choose among them.
pub(super) fn wants_sizes(picks: &Picks, all: bool) -> impl Iterator<Item = FilterDim> + '_ {
    FilterDim::ALL.into_iter().filter(move |&dim| all && picks[dim].len() > slots(dim))
}

/// Share `picks` out. `size` is how many titles a value has; it decides which values the server
/// gets, never what the listing holds.
pub(super) fn plan(picks: &Picks, all: bool, size: impl Fn(FilterDim, &FilterEntry) -> i64) -> Plan {
    let mut plan = Plan::default();
    for dim in FilterDim::ALL {
        let mut values: Vec<&FilterEntry> = picks[dim].iter().map(|entry| &**entry).collect();
        let term = dim.term();
        if !all {
            plan.server.extend(values.iter().map(|entry| (term.into(), entry.id.clone())));
            continue;
        }
        values.sort_by_key(|entry| size(dim, entry));
        // The server splits a name on `|`, so a name holding one goes by id.
        let by_name = (dim == FilterDim::Genre && values.len() > 1)
            .then(|| (0..2).rev().find(|&at| !values[at].title.contains('|'))).flatten();
        if let Some(at) = by_name {
            plan.server.push(("genreName".into(), values.remove(at).title.clone()));
        }
        let mut values = values.into_iter();
        plan.server.extend(values.next().map(|entry| (term.into(), entry.id.clone())));
        let field = match dim {
            FilterDim::Genre => KeepField::Genre,
            FilterDim::Tag => KeepField::Tag,
        };
        plan.keep.extend(values.map(|entry| Keep::new(field, &entry.title)));
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picks(genres: &[&str], tags: &[&str]) -> Picks {
        let entries = |names: &[&str]| names.iter()
            .map(|name| Arc::new(FilterEntry { id: format!("id-{name}"), title: (*name).into() })).collect();
        let mut picks = Picks::default();
        picks[FilterDim::Genre] = entries(genres);
        picks[FilterDim::Tag] = entries(tags);
        picks
    }
    /// A value's size is the number its name ends in.
    fn size(_: FilterDim, entry: &FilterEntry) -> i64 {
        entry.title.rsplit(' ').next().unwrap().parse().unwrap()
    }
    fn terms(plan: &Plan) -> Vec<(&str, &str)> {
        plan.server.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    #[test]
    fn matching_any_value_is_all_the_servers_work() {
        let picks = picks(&["a 9", "b 1", "c 5"], &["x 3", "y 2"]);
        let plan = plan(&picks, false, size);
        assert_eq!(terms(&plan), [("genre", "id-a 9"), ("genre", "id-b 1"), ("genre", "id-c 5"), ("tag", "id-x 3"), ("tag", "id-y 2")]);
        assert!(plan.keep.is_empty());
        assert_eq!(wants_sizes(&picks, false).count(), 0);
    }

    #[test]
    fn matching_all_gives_the_server_the_smallest_and_keeps_the_rest_here() {
        let picks = picks(&["a 9", "b 1", "c 5"], &["x 3", "y 2"]);
        let plan = plan(&picks, true, size);
        assert_eq!(terms(&plan), [("genreName", "c 5"), ("genre", "id-b 1"), ("tag", "id-y 2")]);
        assert_eq!(plan.keep, [Keep::new(KeepField::Genre, "a 9"), Keep::new(KeepField::Tag, "x 3")]);
        assert_eq!(wants_sizes(&picks, true).collect::<Vec<_>>(), FilterDim::ALL);
    }

    #[test]
    fn two_genres_and_a_tag_leave_nothing_to_do_here() {
        let picks = picks(&["a 9", "b 1"], &["x 3"]);
        let plan = plan(&picks, true, |_, _| 0);
        assert!(plan.keep.is_empty());
        assert_eq!(wants_sizes(&picks, true).count(), 0);
    }

    #[test]
    fn a_genre_whose_name_holds_a_bar_is_sent_by_id() {
        let one = plan(&picks(&["a 1", "b|c 2"], &[]), true, size);
        assert_eq!(terms(&one), [("genreName", "a 1"), ("genre", "id-b|c 2")]);
        let both = plan(&picks(&["a|b 1", "c|d 2"], &[]), true, size);
        assert_eq!(terms(&both), [("genre", "id-a|b 1")]);
        assert_eq!(both.keep, [Keep::new(KeepField::Genre, "c|d 2")]);
    }
}
