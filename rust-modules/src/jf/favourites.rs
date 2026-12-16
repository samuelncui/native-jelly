//! The signed-in user's Jellyfin favourites: the server's own `UserData.IsFavorite`, which every
//! client of that user shares.
//!
//! [`list`] reads what the Favourites tab shows — the favourite movies, shows, episodes and people,
//! each its own request asked beside the others — [`is_favourite`] reads one item's mark, and
//! [`set`] writes it (`POST`/`DELETE /UserFavoriteItems/{id}`). The detail page, the person page
//! and the Live TV channels all mark through [`set`].
use super::api::{Q, LIST_FIELDS};
use super::models::{BaseItemDto, QueryResult};
use super::signed_in::SignedIn;
use crate::catalog::ServerId;
use crate::http::Method;

/// At most this many of each kind: the tab is a set of shelves, not a library.
pub(crate) const LIMIT: i64 = 50;

/// A favourite person, as the person page opens one: the identity Search builds for a person hit
/// (`search::project_jf`), so the page reached from either is the same page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Person {
    pub name: String,
    /// The page's key: the interned decimal id, else the guid.
    pub key: String,
    /// The normalized item guid.
    pub guid: String,
    pub thumb: String,
}

/// What the Favourites tab shows, each kind in its own order: movies and shows by sort name,
/// episodes newest first, people by name (case-insensitive) when the whole list arrived.
#[derive(Clone, Debug, Default)]
pub(crate) struct Favourites {
    pub movies: Vec<BaseItemDto>,
    pub shows: Vec<BaseItemDto>,
    pub episodes: Vec<BaseItemDto>,
    pub people: Vec<Person>,
}

impl Favourites {
    pub(crate) fn is_empty(&self) -> bool {
        self.movies.is_empty() && self.shows.is_empty() && self.episodes.is_empty() && self.people.is_empty()
    }
}

/// Read `sid`'s signed-in user's favourites: four requests at once. `None` when the sign-in
/// changed or any of them failed; the caller keeps what it had.
pub(crate) fn list(sid: ServerId) -> Option<Favourites> {
    let session = SignedIn::capture(sid).ok()?;
    let read = |path: String| -> Option<QueryResult<BaseItemDto>> {
        let body = session.send(Method::Get, &path, None).ok()?;
        serde_json::from_slice(&body).ok()
    };
    let items = |kind: &str, sort: &str, order: &str| {
        Q::new("/Items").s("userId", &session.user).b("Recursive", true).s("Filters", "IsFavorite")
            .s("IncludeItemTypes", kind).s("SortBy", sort).s("SortOrder", order).i("Limit", LIMIT)
            .s("Fields", LIST_FIELDS).i("ImageTypeLimit", 1)
            .s("EnableImageTypes", "Primary,Backdrop,Logo,Thumb").build()
    };
    let paths = [
        items("Movie", "SortName", "Ascending"),
        items("Series", "SortName", "Ascending"),
        items("Episode", "DateCreated", "Descending"),
    ];
    // The server ignores SortBy here and answers in code-point order (`people`).
    let persons = Q::new("/Persons").s("userId", &session.user).b("isFavorite", true).i("Limit", LIMIT)
        .i("ImageTypeLimit", 1).s("EnableImageTypes", "Primary").build();
    let read = &read;
    let [movies, shows, episodes, persons] = std::thread::scope(|s| {
        let asks = paths.map(|path| nj_base::task::beside(s, "favourites", move || read(path)));
        let persons = read(persons);
        let [movies, shows, episodes] = asks.map(nj_base::task::Beside::finish);
        [movies, shows, episodes, persons]
    });
    Some(Favourites {
        movies: movies?.items,
        shows: shows?.items,
        episodes: episodes?.items,
        people: people(persons?),
    })
}

/// The favourite people, in case-insensitive name order once the whole list arrived; a page cut
/// at [`LIMIT`] keeps the server's order, since sorting it would not show the first of them.
/// Lowercased code points are what UI-language collation falls back to without the system ICU;
/// once that collation is on main this becomes `i18n::sort_by_name`.
fn people(page: QueryResult<BaseItemDto>) -> Vec<Person> {
    let whole = page.items.len() as i64 >= page.total_record_count;
    let mut out: Vec<Person> = page.items.iter().map(person).collect();
    if whole {
        out.sort_by_cached_key(|p| p.name.to_lowercase());
    }
    out
}

fn person(p: &BaseItemDto) -> Person {
    let id = super::ids::intern(&p.id);
    let guid = super::ids::normalize(&p.id);
    Person {
        name: p.name.clone(),
        key: if id != 0 { id.to_string() } else { guid.clone() },
        guid,
        thumb: super::images::person_thumb(p),
    }
}

/// The server's id for `id`: a row's decimal key resolves through the interning table, an item id
/// (with or without dashes) is normalized. `None` for anything else.
fn item_guid(id: &str) -> Option<String> {
    super::ids::guid_of_key(id).or_else(|| {
        let guid = super::ids::normalize(id);
        (guid.len() == 32).then_some(guid)
    })
}

/// Whether item `id` (a row key or an item id) is a favourite of `sid`'s signed-in user: `GET
/// /Items/{id}`'s `UserData.IsFavorite`. `None` when it cannot be read.
pub(crate) fn is_favourite(sid: ServerId, id: &str) -> Option<bool> {
    let guid = item_guid(id)?;
    let session = SignedIn::capture(sid).ok()?;
    let path = Q::new(format!("/Items/{guid}")).s("userId", &session.user).build();
    let body = session.send(Method::Get, &path, None).ok()?;
    let item: BaseItemDto = serde_json::from_slice(&body).ok()?;
    Some(item.user_data.is_some_and(|data| data.is_favorite))
}

/// Mark item `id` (a row key or an item id) a favourite of `sid`'s signed-in user (`on`), or
/// unmark it: `POST`/`DELETE /UserFavoriteItems/{id}`. Whether the server took it.
pub(crate) fn set(sid: ServerId, id: &str, on: bool) -> bool {
    let Some(guid) = item_guid(id) else { return false };
    let Ok(session) = SignedIn::capture(sid) else { return false };
    let path = Q::new(format!("/UserFavoriteItems/{guid}")).s("userId", &session.user).build();
    session.send(if on { Method::Post } else { Method::Delete }, &path, None).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(id: &str, name: &str) -> BaseItemDto {
        BaseItemDto { id: id.into(), name: name.into(), ..Default::default() }
    }

    /// The server lists people in code-point order whatever it is asked: a whole list is put in
    /// name order, a cut one keeps the server's, and each carries the identity Search gives it.
    #[test]
    fn people_are_sorted_by_name_only_when_the_whole_list_arrived() {
        let items = vec![
            named("00000000000000000000000000000002", "zed"),
            named("00000000000000000000000000000001", "Ada"),
        ];
        let whole = people(QueryResult { items: items.clone(), total_record_count: 2, start_index: 0 });
        assert_eq!(whole.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Ada", "zed"]);
        let cut = people(QueryResult { items, total_record_count: 80, start_index: 0 });
        assert_eq!(cut.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["zed", "Ada"]);
        let p = &whole[0];
        assert_eq!(p.guid, "00000000000000000000000000000001");
        assert_eq!(p.key, crate::jf::ids::intern("00000000000000000000000000000001").to_string());
    }

    #[test]
    fn an_item_is_named_by_its_guid_whichever_form_the_caller_holds() {
        let guid = "0123456789abcdef0123456789abcdef";
        assert_eq!(item_guid("01234567-89AB-CDEF-0123-456789ABCDEF").as_deref(), Some(guid));
        let key = crate::jf::ids::intern(guid).to_string();
        assert_eq!(item_guid(&key).as_deref(), Some(guid));
        assert_eq!(item_guid("").as_deref(), None);
        assert_eq!(item_guid("not an id").as_deref(), None);
    }
}
