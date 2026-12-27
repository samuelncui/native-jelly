//! What plays, for the transport and the Info card: one description for each playback, whichever way it
//! was started. The store writes it when the player is asked for an item ([`ask_for`]), and when that item
//! lands ([`sync_now_playing`]).
use super::{retire_playing_item, Detail, Episode, MetadataState};

/// What kind of thing plays, with what only that kind has. A reader asks for the kind it means, so an extra
/// can no longer pass for an episode with a made-up season.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum What {
    /// A film, or another video that stands by itself.
    #[default]
    Film,
    /// [`NowPlaying::title`] is its show.
    Episode { name: String, season: i64, index: i64 },
    /// A trailer or another extra. [`NowPlaying::title`] is the film or show it belongs to.
    Extra { name: String, of_show: bool },
}

/// The item that is *playing*, for the in-player Info card and the transport. Unlike `current()` (which stays
/// on the detail page's show/movie), this always describes the playing **leaf**. Written in two places only:
/// when the player is asked for a leaf ([`ask_for`]), and when that leaf lands ([`sync_now_playing`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NowPlaying {
    pub(crate) what: What,
    /// The big title: the film's, or the show's of an episode.
    pub(crate) title: String,
    pub(crate) summary: String,
    pub(crate) year: i64,
    /// As the library states it. How long it really plays is `player::Length`.
    pub(crate) dur_ms: i64,
    pub(crate) rating: String,
    /// 16:9: the still of an episode, the landscape art of a film.
    pub(crate) thumb: String,
    /// The title page that "Go to Show"/"Go to Movie" opens, where there is one.
    pub(crate) page: Option<String>,
}
#[cfg(test)]
pub(super) fn set_now_playing(state: &mut MetadataState, np: Option<NowPlaying>) {
    state.now = np;
}
/// The player was asked for `(sid, rk)`. Every play request comes through here
/// ([`crate::route::request_play`]), so whatever was playing before is described no longer, whichever
/// way the new one was started. An open title that has the item describes it at once; otherwise the
/// player shows the request's own title until the item lands ([`sync_now_playing`]).
pub(super) fn ask_for(state: &mut MetadataState, sid: crate::catalog::ServerId, rk: String) {
    state.now = describe(state, sid, &rk);
    state.asked = Some((sid, rk));
    retire_playing_item(state);
}

/// Describe the leaf `(sid, rk)` from the titles that are open: its own page, the show it is an episode
/// of, or the title it is an extra of.
fn describe(state: &MetadataState, sid: crate::catalog::ServerId, rk: &str) -> Option<NowPlaying> {
    let open = state.pages.iter().rev().filter_map(|page| page.detail.as_ref());
    open.filter(|d| d.describes(sid, rk)).find_map(|d| {
        if d.rk == rk {
            return as_playing(d);
        }
        let episode = d.listed_episodes().find(|ep| ep.rk == rk).map(|ep| NowPlaying::episode_of(d, ep));
        episode.or_else(|| trailer_of(d, sid, rk))
    })
}

/// [`same_item`](crate::catalog::same_item) for what the player was asked for: a row that was read
/// before a server was registered names none, and its request goes to the server in use.
fn same_leaf(a: (crate::catalog::ServerId, &str), b: (crate::catalog::ServerId, &str)) -> bool {
    a.1 == b.1 && (a.0 == b.0 || !a.0.is_set() || !b.0.is_set())
}

impl Detail {
    /// The episodes this title can start: the open season's, and its Next Up, which can be in another.
    fn listed_episodes(&self) -> impl Iterator<Item = &Episode> {
        self.episodes.iter().chain(&self.on_deck)
    }

    /// Is `(sid, rk)` this item, or an episode or an extra of it?
    pub(super) fn describes(&self, sid: crate::catalog::ServerId, rk: &str) -> bool {
        std::iter::once(&self.rk)
            .chain(self.listed_episodes().map(|ep| &ep.rk))
            .chain(self.extras.iter().map(|extra| &extra.rk))
            .any(|own| same_leaf((self.sid, own), (sid, rk)))
    }
}

/// An item as what plays; `None` for a show, a season, and an extra, which its title describes.
fn as_playing(d: &Detail) -> Option<NowPlaying> {
    match d.kind.as_str() {
        "episode" => Some(NowPlaying {
            what: What::Episode { name: d.title.clone(), season: d.season, index: d.index },
            title: d.show_title.clone(),
            summary: d.summary.clone(),
            year: d.year,
            dur_ms: d.dur_ms,
            rating: d.rating.clone(),
            thumb: d.thumb.clone(),
            page: page(&d.show_rk),
        }),
        "movie" => Some(NowPlaying {
            what: What::Film,
            title: d.title.clone(),
            summary: d.summary.clone(),
            year: d.year,
            dur_ms: d.dur_ms,
            rating: d.rating.clone(),
            thumb: if !d.art.is_empty() {
                d.art.clone()
            } else {
                d.thumb.clone()
            },
            page: page(&d.rk),
        }),
        _ => None, // show / season → not a playing leaf
    }
}

/// `(sid, rk)` has landed: describe it, if it is what the player was asked for.
pub(super) fn sync_now_playing(state: &mut MetadataState, sid: crate::catalog::ServerId, rk: &str) {
    if state.asked.as_ref().is_some_and(|(server, leaf)| same_leaf((*server, leaf), (sid, rk))) {
        state.now = describe(state, sid, rk);
    }
}

/// The key of a title page, or `None` where the item names none.
fn page(rk: &str) -> Option<String> {
    (!rk.is_empty()).then(|| rk.to_owned())
}

impl NowPlaying {
    /// An episode, from the page of its show.
    fn episode_of(d: &Detail, ep: &Episode) -> Self {
        Self {
            what: What::Episode { name: ep.title.clone(), season: ep.season, index: ep.index },
            title: d.title.clone(),
            summary: ep.summary.clone(),
            year: ep.aired.get(..4).and_then(|year| year.parse().ok()).unwrap_or(0),
            dur_ms: ep.dur_ms,
            rating: ep.rating.clone(),
            thumb: ep.thumb.clone(),
            page: page(&d.rk),
        }
    }
}

/// Info-card descriptor for an extra of `d`: parent identity (Go to Movie/Show, art, summary) with the
/// extra's own duration and title. `None` when `d` has no such extra.
fn trailer_of(d: &Detail, sid: crate::catalog::ServerId, extra_rk: &str) -> Option<NowPlaying> {
    let extra = d.extras.iter().find(|e| same_leaf((d.sid, &e.rk), (sid, extra_rk)))?;
    Some(NowPlaying {
        what: What::Extra { name: extra.hud_title(&d.title).to_string(), of_show: d.is_show },
        title: d.title.clone(),
        summary: d.summary.clone(),
        year: d.year,
        dur_ms: extra.dur_ms,
        rating: d.rating.clone(),
        thumb: if !d.art.is_empty() {
            d.art.clone()
        } else {
            d.thumb.clone()
        },
        page: page(&d.rk),
    })
}

#[cfg(test)]
mod tests {
    use super::super::{current, set_current_for_test, Extra};
    use super::*;

    /// A title's page whose read was still out when something else was started, and the item that was
    /// started: only the second one's landing says what plays.
    #[test]
    fn a_landing_describes_the_playback_only_when_it_is_what_plays() {
        let _g = nj_base::testlock::serial();
        let sid = crate::catalog::ServerId::UNSET;
        let film = |rk: &str| Detail { rk: rk.into(), kind: "movie".into(), title: rk.into(), ..Default::default() };
        let mut state = MetadataState::default();
        ask_for(&mut state, sid, "asked".into());
        for (landed, described) in [("another", None), ("asked", Some("asked"))] {
            set_current_for_test(&mut state, Some(film(landed)));
            sync_now_playing(&mut state, sid, landed);
            assert_eq!(state.now.as_ref().map(|n| n.title.as_str()), described);
        }
        // An extra that is read for itself has less to say than the page of its title.
        let extra = Extra { rk: "extra".into(), title: "Trailer".into(), dur_ms: 1, part: "/p".into(), ..Default::default() };
        set_current_for_test(&mut state, Some(Detail { extras: vec![extra], ..film("asked") }));
        state.bring_forward(sid, "extra").detail = Some(Detail { kind: "clip".into(), ..film("extra") });
        ask_for(&mut state, sid, "extra".into());
        sync_now_playing(&mut state, sid, "extra");
        let now = state.now.as_ref().unwrap();
        assert_eq!((now.title.as_str(), &now.what), ("asked", &What::Extra { name: "Trailer".into(), of_show: false }));
        set_current_for_test(&mut state, None);
    }

    #[test]
    fn a_playing_trailer_keeps_the_parent_and_the_extra_duration() {
        let _g = nj_base::testlock::serial();
        let mut state = MetadataState::default();
        set_current_for_test(&mut state, Some(Detail {
            sid: crate::catalog::ServerId::UNSET,
            rk: "movie".into(),
            kind: "movie".into(),
            title: "Movie".into(),
            summary: "Blurb".into(),
            year: 2024,
            art: "/art".into(),
            extras: vec![Extra {
                rk: "9".into(),
                title: "Official Trailer".into(),
                dur_ms: 120_000,
                bitrate: 2500,
                part: "/p".into(),
                ..Default::default()
            }],
            ..Default::default()
        }));
        let np = trailer_of(current(&state).unwrap(), crate::catalog::ServerId::UNSET, "9").unwrap();
        assert_eq!(np, NowPlaying {
            what: What::Extra { name: "Official Trailer".into(), of_show: false },
            title: "Movie".into(),
            summary: "Blurb".into(),
            year: 2024,
            dur_ms: 120_000,
            rating: String::new(),
            thumb: "/art".into(),
            page: Some("movie".into()),
        });
        assert!(trailer_of(current(&state).unwrap(), crate::catalog::ServerId::UNSET, "other").is_none());
        set_current_for_test(&mut state, Some(Detail {
            sid: crate::catalog::ServerId::UNSET,
            rk: "show".into(),
            kind: "show".into(),
            is_show: true,
            title: "Show".into(),
            extras: vec![Extra {
                rk: "9".into(),
                title: String::new(),
                dur_ms: 90_000,
                part: "/p".into(),
                ..Default::default()
            }],
            ..Default::default()
        }));
        let show = trailer_of(current(&state).unwrap(), crate::catalog::ServerId::UNSET, "9").unwrap();
        assert_eq!(show, NowPlaying {
            what: What::Extra { name: "Show".into(), of_show: true },
            title: "Show".into(),
            dur_ms: 90_000,
            page: Some("show".into()),
            ..Default::default()
        });
        set_current_for_test(&mut state, None);
    }
}
