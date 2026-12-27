//! What plays, for the transport and the Info card: one description for each playback, whichever way it
//! was started. The store writes it when the player is asked for an item ([`ask_for`]), and when that item
//! lands ([`sync_now_playing`]).
use super::{retire_playing_item, Detail, Episode, MetadataState};

/// A compact descriptor of the item currently *playing*, for the in-player Info card. Unlike
/// `current()` (which stays on the detail page's show/movie), this always describes the playing
/// **leaf**: an episode carries the show title + SxEy + episode name + its still; a movie carries the
/// movie title + landscape art. Written in two places only: when the player is asked for a leaf
/// ([`ask_for`]), and when that leaf lands ([`sync_now_playing`]).
#[derive(Clone, Debug)]
pub(crate) struct NowPlaying {
    /// Whether the "Go to X" target (`detail_rk`) is a show rather than a movie, and whether the
    /// info card should title itself from `ep_title` rather than `title`. True for a real episode
    /// AND for a show's trailer/extra — a show trailer still labels "Go to Show" and titles itself
    /// from the extra's own name. **Not** "does this leaf carry a real episode address" — see
    /// [`Self::is_real_episode`] for that, which is a strictly narrower question.
    pub(crate) is_episode: bool,
    /// True only for a genuine episode leaf, where `season`/`index` are a real address. False for
    /// a movie AND for every extra (a trailer's `season`/`index` are placeholder zeros, never a
    /// real address) — including a show's trailer, where [`Self::is_episode`] is true but this is
    /// not. Gates the player HUD's `S# · E#` kicker line: filtering on `is_episode` there rendered
    /// `S0 · E0` under a show trailer, since a show trailer has no episode address to print.
    pub(crate) is_real_episode: bool,
    pub(crate) title: String, // big title: show title (episode) or movie title
    pub(crate) ep_title: String, // episode name (episode only)
    pub(crate) season: i64,
    pub(crate) index: i64,
    pub(crate) summary: String,
    pub(crate) year: i64,
    pub(crate) dur_ms: i64,
    pub(crate) rating: String,
    pub(crate) thumb: String, // 16:9 still (episode) / landscape art (movie)
    pub(crate) detail_rk: String, // "Go to Show"/"Go to Movie" target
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
            is_episode: true,
            is_real_episode: true,
            title: d.show_title.clone(),
            ep_title: d.title.clone(),
            season: d.season,
            index: d.index,
            summary: d.summary.clone(),
            year: d.year,
            dur_ms: d.dur_ms,
            rating: d.rating.clone(),
            thumb: d.thumb.clone(),
            detail_rk: d.show_rk.clone(),
        }),
        "movie" => Some(NowPlaying {
            is_episode: false,
            is_real_episode: false,
            title: d.title.clone(),
            ep_title: String::new(),
            season: 0,
            index: 0,
            summary: d.summary.clone(),
            year: d.year,
            dur_ms: d.dur_ms,
            rating: d.rating.clone(),
            thumb: if !d.art.is_empty() {
                d.art.clone()
            } else {
                d.thumb.clone()
            },
            detail_rk: d.rk.clone(),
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

impl NowPlaying {
    /// An episode, from the page of its show.
    fn episode_of(d: &Detail, ep: &Episode) -> Self {
        Self {
            is_episode: true,
            is_real_episode: true,
            title: d.title.clone(),
            ep_title: ep.title.clone(),
            season: ep.season,
            index: ep.index,
            summary: ep.summary.clone(),
            year: ep.aired.get(..4).and_then(|year| year.parse().ok()).unwrap_or(0),
            dur_ms: ep.dur_ms,
            rating: ep.rating.clone(),
            thumb: ep.thumb.clone(),
            detail_rk: d.rk.clone(),
        }
    }
}

/// Info-card descriptor for an extra of `d`: parent identity (Go to Movie/Show, art, summary) with the
/// extra's own duration and title. `None` when `d` has no such extra.
fn trailer_of(d: &Detail, sid: crate::catalog::ServerId, extra_rk: &str) -> Option<NowPlaying> {
    let extra = d.extras.iter().find(|e| same_leaf((d.sid, &e.rk), (sid, extra_rk)))?;
    Some(NowPlaying {
        is_episode: d.is_show,
        // An extra is never a real episode leaf, whatever kind its parent is — `season`/`index`
        // below are placeholder zeros, not an address, so the HUD kicker must not read them.
        is_real_episode: false,
        title: d.title.clone(),
        ep_title: extra.hud_title(&d.title).to_string(),
        season: 0,
        index: 0,
        summary: d.summary.clone(),
        year: d.year,
        dur_ms: extra.dur_ms,
        rating: d.rating.clone(),
        thumb: if !d.art.is_empty() {
            d.art.clone()
        } else {
            d.thumb.clone()
        },
        detail_rk: d.rk.clone(),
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
        assert_eq!(state.now.as_ref().map(|n| (n.title.as_str(), n.ep_title.as_str())), Some(("asked", "Trailer")));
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
        assert!(!np.is_episode);
        assert!(!np.is_real_episode, "an extra is never a real episode leaf");
        assert_eq!(np.title, "Movie");
        assert_eq!(np.ep_title, "Official Trailer");
        assert_eq!(np.dur_ms, 120_000);
        assert_eq!(np.detail_rk, "movie");
        assert_eq!(np.thumb, "/art");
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
        assert!(show.is_episode, "a show parent labels Go to Show");
        assert!(
            !show.is_real_episode,
            "a show trailer is not an episode — the HUD must not print an S0 · E0 kicker for it \
             (`is_episode` alone said the opposite of what the player HUD needed here)"
        );
        assert_eq!(show.title, "Show");
        assert_eq!(show.ep_title, "Show");
        assert_eq!(show.dur_ms, 90_000);
        assert_eq!(show.detail_rk, "show");
        set_current_for_test(&mut state, None);
    }
}
