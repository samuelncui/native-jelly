//! The part of a listing's filters the server cannot apply.
//!
//! Jellyfin joins several values of one kind with OR and has no parameter for AND, so a listing
//! that must match every chosen value is read under the filters the server has and thinned here
//! ([`super::Jf::section_page`]).
use super::models::BaseItemDto;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeepField {
    Genre,
    Tag,
}

/// One value an item must carry to stay in the listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keep {
    pub(super) field: KeepField,
    folded: String,
}

impl Keep {
    pub fn new(field: KeepField, name: &str) -> Self {
        Self { field, folded: fold(name) }
    }
}

/// Does `item` carry every value in `keep`?
pub(super) fn carries(item: &BaseItemDto, keep: &[Keep]) -> bool {
    [(KeepField::Genre, &item.genres), (KeepField::Tag, &item.tags)].into_iter().all(|(field, names)| {
        let mut wanted = keep.iter().filter(|k| k.field == field).peekable();
        if wanted.peek().is_none() {
            return true;
        }
        let names: Vec<String> = names.iter().map(|name| fold(name)).collect();
        wanted.all(|k| names.contains(&k.folded))
    })
}

/// A name as Jellyfin 12 compares it (`GetCleanValue`): lower case, with every run of anything but
/// letters and digits as one space. The server also strips accents, which would matter only for a
/// library holding the same name both with and without them. Before 12 it kept punctuation, so
/// there two names that differ only in punctuation count as one here.
fn fold(name: &str) -> String {
    let lower = name.to_lowercase();
    lower.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_name_is_compared_as_the_server_compares_it() {
        let item = BaseItemDto { genres: vec!["Sci-Fi".into()], tags: vec!["Based on: Novel (Book)".into(), "动画".into()],
            ..Default::default() };
        assert!(carries(&item, &[Keep::new(KeepField::Genre, "sci fi")]));
        assert!(carries(&item, &[Keep::new(KeepField::Tag, "based on novel book")]));
        assert!(carries(&item, &[Keep::new(KeepField::Tag, "动画")]));
        assert!(!carries(&item, &[Keep::new(KeepField::Tag, "novel")]), "a whole name, not a part of one");
        assert!(!carries(&item, &[Keep::new(KeepField::Tag, "Sci-Fi")]), "a genre is not a tag");
        assert!(!carries(&item, &[Keep::new(KeepField::Tag, "动画"), Keep::new(KeepField::Tag, "novel")]), "every value");
        assert!(carries(&item, &[]));
    }
}
