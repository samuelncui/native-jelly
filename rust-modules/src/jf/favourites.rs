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
/// episodes newest first, people by name (case-insensitive) when the whole list arrived. `None`: the
/// read of that kind failed, which says nothing about what is in it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Favourites {
    pub movies: Option<Vec<BaseItemDto>>,
    pub shows: Option<Vec<BaseItemDto>>,
    pub episodes: Option<Vec<BaseItemDto>>,
    pub people: Option<Vec<Person>>,
}

/// Read `sid`'s signed-in user's favourites: four requests at once, each failing on its own. `None`
/// when the sign-in changed.
pub(crate) fn list(sid: ServerId) -> Option<Favourites> {
    let session = SignedIn::capture(sid).ok()?;
    let read = |path: String| -> Option<QueryResult<BaseItemDto>> {
        let body = session.send(Method::Get, &path, None).ok()?;
        crate::http::compression::parse(&body).ok()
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
    if !session.is_current() { return None; }
    Some(Favourites {
        movies: movies.map(|page| page.items),
        shows: shows.map(|page| page.items),
        episodes: episodes.map(|page| page.items),
        people: persons.map(people),
    })
}

/// The favourite people, in the UI language's collation once the whole list arrived; a page cut
/// at [`LIMIT`] keeps the server's order, since sorting it would not show the first of them.
fn people(page: QueryResult<BaseItemDto>) -> Vec<Person> {
    let whole = page.items.len() as i64 >= page.total_record_count;
    let mut out: Vec<Person> = page.items.iter().map(person).collect();
    if whole {
        nj_platform::i18n::sort_by_name(&mut out, |p| &p.name);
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
    let item: BaseItemDto = crate::http::compression::parse(&body).ok()?;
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

    /// The four kinds are four requests, and each fails on its own.
    #[test]
    #[cfg(feature = "devtriggers")]
    fn a_kind_whose_request_fails_takes_no_other_with_it() {
        fn answer(path: &str) -> String {
            if path.contains("IncludeItemTypes=Series") { return "not json".into(); }
            r#"{"Items":[{"Id":"00000000000000000000000000000001","Name":"Alpha"}],"TotalRecordCount":1}"#.into()
        }
        let _guard = nj_base::testlock::serial();
        assert!(nj_net::net::global_init());
        let server = crate::catalog::rendezvous_test_support::Rendezvous::start(&[], answer);
        let client = crate::catalog::client_for(server.sid).unwrap();
        // A read is made by the kept sign-in, and only for the current server.
        let _signed_in = crate::jf::preferences::LiveSignInForTest::new(&client.origin().server_url(), "user-rendezvous");
        let kept = crate::jf::store::current().unwrap();
        crate::jf::store::set_live(Some(crate::jf::store::Stored { token: client.current_token(), ..kept }));
        let before = crate::catalog::current_server();
        assert!(crate::catalog::set_current(server.sid));
        let read = list(server.sid);
        crate::catalog::set_current(before);
        let read = read.expect("signed in");
        assert_eq!([read.movies, read.shows, read.episodes].map(|kind| kind.map(|items| items.len())), [Some(1), None, Some(1)]);
        assert_eq!(read.people.map(|people| people.len()), Some(1));
    }
}
