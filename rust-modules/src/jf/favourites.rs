//! The signed-in user's Jellyfin favourites: the server's own `UserData.IsFavorite`, which every
//! client of that user shares. [`set`] writes one item's mark (`POST`/`DELETE
//! /UserFavoriteItems/{id}`); the Live TV channels mark through it.
use super::api::Q;
use super::signed_in::SignedIn;
use crate::catalog::ServerId;
use crate::http::Method;

/// The server's id for `id`: a row's decimal key resolves through the interning table, an item id
/// (with or without dashes) is normalized. `None` for anything else.
fn item_guid(id: &str) -> Option<String> {
    super::ids::guid_of_key(id).or_else(|| {
        let guid = super::ids::normalize(id);
        (guid.len() == 32).then_some(guid)
    })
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
