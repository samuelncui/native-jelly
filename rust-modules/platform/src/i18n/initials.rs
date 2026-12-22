//! The index letter a name is filed under, and the order that keeps one letter's names together:
//! what an A-Z strip beside a whole list needs.
//!
//! A Latin name goes under its first letter, accents aside. A Chinese name goes under its pinyin
//! initial, whatever the interface language: the television's ICU collator for `zh@collation=pinyin`
//! places the first character among [`PINYIN`]'s boundary characters. Everything else, and Chinese
//! where no such collator opens, goes under `#`, which sorts first. A character with several
//! readings files under the collator's one.
use std::cmp::Ordering;

use super::collate::Collation;

/// For each initial that begins a Chinese syllable, its earliest common character in pinyin order
/// (same-syllable characters run by stroke count, so it is not the letter's best-known one). A
/// rare character sorting before it files one letter back.
const PINYIN: [(char, &str); 23] = [
    ('A', "阿"), ('B', "八"), ('C', "嚓"), ('D', "搭"), ('E', "婀"), ('F', "发"), ('G', "旮"),
    ('H', "哈"), ('J', "讥"), ('K', "咔"), ('L', "垃"), ('M', "妈"), ('N', "拿"), ('O', "喔"),
    ('P', "趴"), ('Q', "七"), ('R', "然"), ('S', "仨"), ('T', "他"), ('W', "挖"), ('X', "夕"),
    ('Y', "丫"), ('Z', "匝"),
];

/// The letter of everything that fits none.
pub const OTHER: char = '#';

pub struct Initials {
    pinyin: Option<Collation>,
}

impl Default for Initials {
    fn default() -> Self {
        Self::new()
    }
}

impl Initials {
    pub fn new() -> Self {
        let collator = Collation::new("zh@collation=pinyin");
        // An ICU without the Chinese data opens the root collator instead, which orders Han by
        // radical: its boundaries would file names under wrong letters.
        let tailored = collator.is_system()
            && PINYIN.windows(2).all(|w| collator.compare(w[0].1, w[1].1) == Ordering::Less);
        Self { pinyin: tailored.then_some(collator) }
    }

    /// As on a television where no ICU opens.
    #[cfg(any(test, feature = "test-support"))]
    pub fn without_icu() -> Self {
        Self { pinyin: None }
    }

    /// Whether Chinese names get letters.
    pub fn has_pinyin(&self) -> bool {
        self.pinyin.is_some()
    }

    /// `#` or `A`..`Z`.
    pub fn of(&self, name: &str) -> char {
        let Some(first) = name.trim_start().chars().next() else { return OTHER };
        if is_han(first) {
            let Some(collator) = &self.pinyin else { return OTHER };
            let mut buffer = [0; 4];
            let first = first.encode_utf8(&mut buffer);
            let below = PINYIN.partition_point(|(_, bound)| collator.compare(bound, first) != Ordering::Greater);
            return below.checked_sub(1).map_or(OTHER, |i| PINYIN[i].0);
        }
        latin(first).unwrap_or(OTHER)
    }

    /// Order a whole list by letter, then by name, and answer each letter present with the index
    /// of its first item. Within a letter, names in other scripts come first in the interface
    /// language's order, then the Chinese names, in pinyin order under every interface language.
    pub fn order<T>(&self, items: &mut Vec<T>, name: impl Fn(&T) -> &str) -> Vec<(char, usize)> {
        let ui = super::current();
        let han = |item: &T| name(item).trim_start().chars().next().is_some_and(is_han);
        let mut lettered: Vec<(char, bool, T)> = items.drain(..)
            .map(|item| (self.of(name(&item)), han(&item), item)).collect();
        lettered.sort_by(|a, b| {
            (a.0, a.1).cmp(&(b.0, b.1)).then_with(|| match &self.pinyin {
                Some(collator) if a.1 => collator.compare(name(&a.2), name(&b.2)),
                _ => ui.collate(name(&a.2), name(&b.2)),
            })
        });
        let mut runs: Vec<(char, usize)> = Vec::new();
        for (letter, _, item) in lettered {
            if runs.last().is_none_or(|run| run.0 != letter) {
                runs.push((letter, items.len()));
            }
            items.push(item);
        }
        runs
    }
}

/// The CJK ideograph blocks (and the ideographic zero).
fn is_han(c: char) -> bool {
    matches!(c, '\u{3007}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

/// A Latin letter's base letter: ASCII, the fullwidth forms, and the accented letters of Latin-1
/// and Latin Extended-A (and Romanian's comma-below pair).
fn latin(c: char) -> Option<char> {
    let c = match c {
        '\u{FF21}'..='\u{FF3A}' => char::from(b'A' + (u32::from(c) - 0xFF21) as u8),
        '\u{FF41}'..='\u{FF5A}' => char::from(b'A' + (u32::from(c) - 0xFF41) as u8),
        _ => c.to_uppercase().next().unwrap_or(c),
    };
    Some(match c {
        'A'..='Z' => c,
        'À'..='Æ' | 'Ā' | 'Ă' | 'Ą' => 'A',
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => 'C',
        'Ð' | 'Ď' | 'Đ' => 'D',
        'È'..='Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => 'E',
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => 'G',
        'Ĥ' | 'Ħ' => 'H',
        'Ì'..='Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => 'I',
        'Ĵ' => 'J',
        'Ķ' => 'K',
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' => 'L',
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' => 'N',
        'Ò'..='Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' | 'Œ' => 'O',
        'Ŕ' | 'Ŗ' | 'Ř' => 'R',
        'Ś' | 'Ŝ' | 'Ş' | 'Š' | 'Ș' => 'S',
        'Ţ' | 'Ť' | 'Ŧ' | 'Ț' => 'T',
        'Ù'..='Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => 'U',
        'Ŵ' => 'W',
        'Ý' | 'Ŷ' | 'Ÿ' => 'Y',
        'Ź' | 'Ż' | 'Ž' => 'Z',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_names_file_under_their_letter_accents_aside_and_the_rest_under_hash() {
        for initials in [Initials::new(), Initials::without_icu()] {
            for (name, letter) in [("Drama", 'D'), ("anime", 'A'), ("Élite", 'E'), ("ürün", 'U'),
                ("Łódź", 'L'), ("  Western", 'W'), ("4K", '#'), ("(Cult)", '#'), ("Драма", '#'),
                ("アニメ", '#'), ("", '#')] {
                assert_eq!(initials.of(name), letter, "{name}");
            }
        }
    }

    #[test]
    fn chinese_names_file_under_their_pinyin_initial_where_icu_has_it() {
        let initials = Initials::new();
        if !initials.has_pinyin() {
            eprintln!("no pinyin collator on this host; pinyin letters are not checked");
            return;
        }
        for (name, letter) in [("阿凡达", 'A'), ("悬疑", 'X'), ("动作", 'D'), ("剧情", 'J'),
            ("喜剧", 'X'), ("恐怖", 'K'), ("爱情", 'A'), ("战争", 'Z'), ("纪录片", 'J'),
            ("动画", 'D'), ("科幻", 'K'), ("奇幻", 'Q'), ("冒险", 'M'), ("匝", 'Z'), ("阿", 'A'),
            // characters that sort early within their letter: same syllable, fewer strokes
            ("八点档", 'B'), ("俄罗斯", 'E'), ("咖啡", 'K'), ("七", 'Q'), ("他", 'T'), ("西部", 'X'),
            ("吸血鬼", 'X'), ("丫", 'Y')] {
            assert_eq!(initials.of(name), letter, "{name}");
        }
    }

    #[test]
    fn without_icu_chinese_files_under_hash() {
        let initials = Initials::without_icu();
        assert_eq!(initials.of("动作"), '#');
    }

    #[test]
    fn order_groups_each_letter_and_reports_where_it_starts() {
        let initials = Initials::new();
        let mut names = vec!["Drama", "4K", "动作", "action", "Documentary", "爱情"];
        let runs = initials.order(&mut names, |n| n);
        let letters: Vec<char> = names.iter().map(|n| initials.of(n)).collect();
        assert!(letters.windows(2).all(|w| w[0] <= w[1]), "{names:?}");
        for &(letter, start) in &runs {
            assert_eq!(letters.iter().position(|&l| l == letter), Some(start));
        }
        // without pinyin the two Chinese names join `4K` under `#`
        assert_eq!(runs.iter().map(|r| r.0).collect::<Vec<_>>(), ['#', 'A', 'D']);
    }

    /// The size of one real library's tag list; `--nocapture` prints what ordering it costs.
    #[test]
    fn a_list_of_5500_names_orders_completely() {
        let initials = Initials::new();
        let han = ['阿', '动', '剧', '科', '喜', '战', '悬', '爱', '恐', '奇', '冒', '纪'];
        let mut names: Vec<String> = (0..5500usize)
            .map(|i| if i % 2 == 0 { format!("{}类 {i}", han[i % 12]) } else { format!("{}tag {i}", char::from(b'a' + (i % 26) as u8)) })
            .collect();
        let started = std::time::Instant::now();
        let runs = initials.order(&mut names, |n| n);
        eprintln!("ordered {} names (pinyin: {}) in {:?}", names.len(), initials.has_pinyin(), started.elapsed());
        assert_eq!(names.len(), 5500);
        assert!(runs.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1));
    }
}
