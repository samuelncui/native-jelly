//! One value-chip model supplies both focus geometry and paint runs.
use std::ffi::{CStr, CString};
use super::*;
use crate::ui::value_chip::ValueChip;

pub(super) struct Chip {
    pub name: &'static CStr,
    pub value: CString,
    pub note: Option<CString>,
}
impl Chip {
    pub fn width(&self, measure: &dyn nj_machine::machine::Measure) -> f32 {
        ValueChip::width(measure, self.name, &self.value, self.note.as_deref())
    }
}

impl LibraryScreen {
    /// Every library lists more than one type ([`crate::browse::LibraryType::offered`]), so TYPE
    /// always leads; FILTER goes while the listed type takes no filters (collections).
    pub(super) fn toolbar_elems(&self) -> &'static [u32] {
        if self.listed.filters() { &[TYPE, SORT, FILTER] } else { &[TYPE, SORT] }
    }

    pub(super) fn view_section<H: LibraryLike>(&self, cx: &Cx<'_, H>) -> Option<usize> {
        let directory = H::directory(cx);
        self.pending.section().filter(|target| Some(target.epoch) == directory.epoch())
            .map(|target| target.index).or_else(|| match self.wanted_kind {
                Some(kind) => directory.preferred(kind), None => directory.current(),
            })
            .filter(|index| *index < directory.sections().len())
    }

    pub(super) fn library_label<H: LibraryLike>(&self, section: usize, cx: &Cx<'_, H>) -> CString {
        let directory = H::directory(cx);
        let value = if let Some(section) = directory.sections().get(section) {
            let owner = section.sid.and_then(|sid| directory.sources().iter().find(|(id, _)| *id == sid))
                .map(|(_, source)| source.handle.as_str()).unwrap_or("");
            if owner.is_empty() { section.row.title.clone() } else { format!("{} {owner}", section.row.title) }
        } else {
            let total = self.view_section(cx).map(|section| directory.favorite_sections_for(section).count()).unwrap_or(0);
            format!("+{}", total.saturating_sub(self.libraries.len().saturating_sub(1)))
        };
        CString::new(value).unwrap_or_default()
    }

    pub(super) fn library_lays<H: LibraryLike>(&self, cx: &Cx<'_, H>) -> Vec<crate::ui::widgets::StripLay> {
        crate::ui::widgets::strip_layout_measured(
            self.libraries.iter().map(|(_, section)| self.library_label(*section, cx).to_string_lossy().into_owned()),
            MARGIN_X + crate::ui::widgets::STRIP_PAD, crate::ui::theme::size::BODY,
            crate::ui::widgets::STRIP_GAP_WIDE, cx.measure)
    }

    pub(super) fn toolbar_chip<H: LibraryLike>(&self, elem: u32, cx: &Cx<'_, H>) -> Chip {
        let listing = H::listing(cx);
        let queued = self.pending.grid().filter(|(target, _)| target.matches(listing)).map(|(_, action)| action);
        let (name, value) = if elem == TYPE {
            let kind = match queued {
                Some(GridAction::LibraryType(kind)) => *kind,
                _ => listing.library_type(),
            };
            let assorted = listing.id().and_then(|id| H::directory(cx).sections().iter()
                .find(|section| section.sid == Some(id.sid) && section.key == id.section))
                .is_some_and(|section| section.row.assorted);
            (nj_platform::i18n::msg::browse_library_type_c(), kind.menu_title(self.kind, assorted).to_owned())
        } else if elem == SORT {
            let sort = match queued {
                Some(GridAction::Sort { key, .. }) => listing.sorts().iter().find(|sort| &sort.key == key),
                _ => listing.sorts().get(listing.sort_index()),
            };
            (nj_platform::i18n::msg::browse_library_sort_c(), sort.map_or(nj_platform::i18n::msg::browse_library_title(), |sort| sort.title.as_str()).to_owned())
        } else {
            // Each value filter reads as queued, else as applied.
            let [genre, tag] = crate::browse::FilterDim::ALL.map(|dim| match queued.and_then(GridAction::pick) {
                Some((queued, id)) if queued == dim => id.and_then(|id| listing.values(dim).iter().find(|entry| entry.id == id)),
                _ => listing.chosen(dim),
            }.map(|entry| entry.title.as_str()));
            let unwatched = match queued {
                Some(GridAction::Unwatched { desired }) => *desired,
                _ => listing.unwatched(),
            };
            (nj_platform::i18n::msg::browse_library_filter_c(), filter_value(genre, tag, unwatched))
        };
        Chip { name, value: CString::new(format!(" · {value}")).unwrap_or_default(), note: None }
    }

    pub(super) fn toolbar_chip_rect<H: LibraryLike>(&self, elem: u32, cx: &Cx<'_, H>, at: At) -> Rect {
        let x = MARGIN_X + self.toolbar_elems().iter().take_while(|&&key| key != elem)
            .map(|&key| self.toolbar_chip(key, cx).width(cx.measure) + 16.0).sum::<f32>();
        let (layout, scroll) = match at {
            At::Drawn => (&self.layout, self.scroll.pos),
            At::SpringTarget => (&self.target_layout, self.scroll_target),
        };
        Rect::new(x, layout.toolbar_y(scroll), self.toolbar_chip(elem, cx).width(cx.measure), layout::CHIP_H)
    }
}

/// The Filter pill's value: the applied genre, tag and Unwatched, in that order, or "All".
fn filter_value(genre: Option<&str>, tag: Option<&str>, unwatched: bool) -> String {
    let values = match (genre, tag) {
        (Some(genre), Some(tag)) => Some(nj_platform::i18n::msg::browse_library_genre_tag(genre, tag)),
        (value, None) | (None, value) => value.map(str::to_owned),
    };
    match (values, unwatched) {
        (None, false) => nj_platform::i18n::msg::browse_library_all().into(),
        (None, true) => nj_platform::i18n::msg::browse_library_unwatched().into(),
        (Some(values), false) => values,
        (Some(values), true) => nj_platform::i18n::msg::browse_library_genre_unwatched(&values),
    }
}

#[cfg(test)]
mod filter_value_tests {
    use super::filter_value;

    #[test]
    fn the_filter_pill_reads_genre_then_tag_then_unwatched() {
        assert_eq!(filter_value(None, None, false), "All");
        assert_eq!(filter_value(None, None, true), "Unwatched");
        assert_eq!(filter_value(Some("Drama"), None, false), "Drama");
        assert_eq!(filter_value(Some("Drama"), None, true), "Drama · Unwatched");
        assert_eq!(filter_value(None, Some("4K"), false), "4K");
        assert_eq!(filter_value(None, Some("4K"), true), "4K · Unwatched");
        assert_eq!(filter_value(Some("Drama"), Some("4K"), false), "Drama · 4K");
        assert_eq!(filter_value(Some("Drama"), Some("4K"), true), "Drama · 4K · Unwatched");
    }
}
