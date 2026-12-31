//! The Lucide icon set (<https://lucide.dev>, ISC; some icons derive from Feather, MIT), vendored
//! unmodified from one release under `vendor/` (`vendor/SOURCE.txt`, `vendor/LICENSE`), for
//! Insert › Icons and the engine's `icon.add` (`docs/formats/icons.md`).
//!
//! `build.rs` packs the SVGs and their names, tags, categories and aliases into one deflated
//! catalogue; [`icons`] inflates it once, on first use. [`search`] matches words of the icons'
//! names, tags and categories in English, and their French equivalents from BIcraft's own word
//! list (`src/fr.txt`); [`Icon::styled`] gives an icon's SVG in a colour, a stroke width and a
//! pixel size.
//!
//! Role: find png (locale)
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod outline;

use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

/// The Lucide release the icons come from (`vendor/SOURCE.txt`).
pub const RELEASE: &str = "1.87.0";

/// The deflated catalogue `build.rs` writes; in the browser, once its server has given it
/// (`bicraft_parts::ICONS`).
pub fn packed() -> Option<&'static [u8]> {
    bicraft_parts::embedded!(
        bicraft_parts::ICONS,
        include_bytes!(concat!(env!("OUT_DIR"), "/lucide.bin"))
    )
}
/// BIcraft's French search words.
static FR: &str = include_str!("fr.txt");
/// Largest inflated catalogue read (the release's is under 1 MB).
const MAX_INFLATED: u64 = 16 << 20;

/// One icon of the set.
#[derive(Debug, Clone)]
pub struct Icon {
    /// Lucide's name (`house`, `chart-column`).
    pub name: String,
    /// Lucide's categories (`buildings`, `charts`).
    pub categories: Vec<String>,
    /// Lucide's tags (`home`, `living`).
    pub tags: Vec<String>,
    /// Former names Lucide still answers to (`home` for `house`).
    pub aliases: Vec<String>,
    /// Marked deprecated by Lucide: found by name, left out of searches.
    pub deprecated: bool,
    /// Byte range of the SVG in the catalogue.
    svg: (usize, usize),
    /// Folded search words: English, then French.
    words: Vec<String>,
}

struct Catalogue {
    icons: Vec<Icon>,
    by_name: HashMap<String, usize>,
    svgs: Vec<u8>,
}

fn catalogue() -> Option<&'static Catalogue> {
    static C: OnceLock<Option<Catalogue>> = OnceLock::new();
    let packed = packed()?;
    C.get_or_init(|| load(packed)).as_ref()
}

/// Inflates and reads the catalogue: an index of one line per icon,
/// `name \t categories \t tags \t aliases \t deprecated(0|1) \t svg length` (lists comma
/// separated), an empty line, then the SVGs one after the other in index order.
fn load(packed: &[u8]) -> Option<Catalogue> {
    let mut raw = Vec::new();
    flate2::read::DeflateDecoder::new(packed)
        .take(MAX_INFLATED)
        .read_to_end(&mut raw)
        .ok()?;
    let split = raw.windows(2).position(|w| w == b"\n\n")?;
    let index = std::str::from_utf8(raw.get(..split)?).ok()?;
    let svgs = raw.get(split + 2..)?.to_vec();
    let fr = french();
    let mut icons = Vec::new();
    let mut by_name = HashMap::new();
    let mut at = 0usize;
    for line in index.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [name, cats, tags, aliases, dep, len] = f.as_slice() else {
            return None;
        };
        let len: usize = len.parse().ok()?;
        let end = at.checked_add(len)?;
        if end > svgs.len() {
            return None;
        }
        let list = |s: &str| -> Vec<String> {
            s.split(',')
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect()
        };
        let mut icon = Icon {
            name: (*name).to_string(),
            categories: list(cats),
            tags: list(tags),
            aliases: list(aliases),
            deprecated: *dep == "1",
            svg: (at, end),
            words: Vec::new(),
        };
        icon.words = words_of(&icon, &fr);
        by_name.insert(icon.name.clone(), icons.len());
        for a in &icon.aliases {
            by_name.entry(a.clone()).or_insert(icons.len());
        }
        icons.push(icon);
        at = end;
    }
    Some(Catalogue { icons, by_name, svgs })
}

/// English word → its French words, folded.
fn french() -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for line in FR.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((en, fr)) = line.split_once('=') {
            let list = out.entry(fold(en.trim())).or_default();
            for w in fr.split(',') {
                let w = fold(w.trim());
                if !w.is_empty() {
                    list.push(w);
                }
            }
        }
    }
    out
}

/// An icon's search words: its name's, tags', categories' and aliases' words, then the French
/// words of each.
fn words_of(icon: &Icon, fr: &HashMap<String, Vec<String>>) -> Vec<String> {
    let mut en: Vec<String> = Vec::new();
    let mut add = |s: &str| {
        for w in s.split([' ', '-', '/']).map(fold).filter(|w| !w.is_empty()) {
            if !en.contains(&w) {
                en.push(w);
            }
        }
    };
    add(&icon.name);
    icon.tags.iter().for_each(|t| add(t));
    icon.categories.iter().for_each(|c| add(c));
    icon.aliases.iter().for_each(|a| add(a));
    let mut out = en.clone();
    for w in &en {
        for f in fr.get(w).into_iter().flatten() {
            // a French entry of several words ("salle de bain") is searchable by each word
            for part in f.split([' ', '-', '\'']).filter(|p| p.len() > 1) {
                if !out.iter().any(|x| x == part) {
                    out.push(part.to_string());
                }
            }
        }
    }
    out
}

/// Lower case without diacritics (French accents and ligatures), for matching.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' => out.push('a'),
            'ñ' => out.push('n'),
            'ß' => out.push_str("ss"),
            'ç' => out.push('c'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'î' | 'ï' | 'í' => out.push('i'),
            'ô' | 'ö' | 'ó' | 'õ' => out.push('o'),
            'ù' | 'û' | 'ü' | 'ú' => out.push('u'),
            'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            '’' => out.push('\''),
            c => out.push(c),
        }
    }
    out
}

/// Every icon, in name order (empty if the catalogue cannot be read).
pub fn icons() -> &'static [Icon] {
    catalogue().map_or(&[], |c| c.icons.as_slice())
}

/// The icon of that name or former name (case-insensitive).
pub fn get(name: &str) -> Option<&'static Icon> {
    let c = catalogue()?;
    let i = c.by_name.get(&name.trim().to_ascii_lowercase())?;
    c.icons.get(*i)
}

/// The icons whose words start with every word of `query` (English or French, accents
/// optional), best first: the exact name, names starting with the query, names holding every
/// word, then tags and categories; deprecated icons left out. An empty query lists them all.
pub fn search(query: &str) -> Vec<&'static Icon> {
    let terms: Vec<String> = query
        .split([' ', '-', ',', '/'])
        .map(fold)
        .filter(|t| !t.is_empty())
        .take(16)
        .collect();
    let joined = terms.join("-");
    let mut hits: Vec<(u8, &'static Icon)> = icons()
        .iter()
        .filter(|i| !i.deprecated)
        .filter_map(|i| {
            if terms.is_empty() {
                return Some((3, i));
            }
            let all = terms
                .iter()
                .all(|t| i.words.iter().any(|w| w.starts_with(t.as_str())));
            if !all {
                return None;
            }
            let name_words: Vec<&str> = i.name.split('-').collect();
            let rank = if i.name == joined || i.aliases.contains(&joined) {
                0
            } else if i.name.starts_with(&joined) {
                1
            } else if terms
                .iter()
                .all(|t| name_words.iter().any(|w| w.starts_with(t.as_str())))
            {
                2
            } else {
                3
            };
            Some((rank, i))
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    hits.into_iter().map(|h| h.1).collect()
}

/// The words of data's values with their icons (`src/values.txt`).
static VALUES: &str = include_str!("values.txt");

/// Whether `c` is of a script that writes no space between its words.
fn unspaced(c: char) -> bool {
    matches!(u32::from(c), 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF)
}

/// The icon BIcraft proposes for a value called `name`, by its words in English, French, German, Spanish,
/// Japanese, Portuguese or Chinese: the name as a whole first, then the longest of its words that is known;
/// `None` for one that says nothing.
pub fn propose(name: &str) -> Option<&'static Icon> {
    static WORDS: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    let words = WORDS.get_or_init(|| {
        let mut out = HashMap::new();
        for (icon, list) in VALUES
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
        {
            for w in list
                .split(['|', ','])
                .map(|w| fold(w.trim()))
                .filter(|w| !w.is_empty())
            {
                out.entry(w).or_insert(icon.trim());
            }
        }
        out
    });
    let whole = fold(name.trim());
    let of = |w: &str| words.get(w).and_then(|i| get(i));
    if let Some(i) = of(&whole) {
        return Some(i);
    }
    // the name of an icon itself, in one word
    if whole.chars().count() > 3
        && let Some(i) = get(&whole).filter(|i| !i.deprecated && i.name == whole)
    {
        return Some(i);
    }
    let parts: Vec<&str> = whole
        .split(|c: char| !(c.is_alphanumeric() || c == '&' || c == '\'' || c == '-'))
        .filter(|w| !w.is_empty())
        .take(12)
        .collect();
    let mut best: Option<(usize, &'static Icon)> = None;
    let mut keep = |w: &str| {
        let n = w.chars().count();
        if best.is_none_or(|(b, _)| n > b)
            && let Some(i) = of(w)
        {
            best = Some((n, i));
        }
    };
    for from in 0..parts.len() {
        for to in from + 1..=parts.len().min(from + 3) {
            keep(&parts.get(from..to).unwrap_or_default().join(" "));
        }
    }
    // (a run of characters has no words to split at)
    let run: Vec<char> = whole.chars().filter(|c| unspaced(*c)).take(40).collect();
    for from in 0..run.len() {
        for to in from + 1..=run.len().min(from + 8) {
            keep(&run.get(from..to).unwrap_or_default().iter().collect::<String>());
        }
    }
    best.map(|(_, i)| i)
}

impl Icon {
    /// The SVG as Lucide ships it (stroke `currentColor`, 24 × 24, stroke width 2).
    pub fn svg(&self) -> Option<&'static str> {
        let c = catalogue()?;
        std::str::from_utf8(c.svgs.get(self.svg.0..self.svg.1)?).ok()
    }

    /// Its drawing as one path of absolute `M`, `L`, `C` and `Z` on the 24-unit grid, to be stroked 2 wide
    /// with round ends and joins: what a visual carries of an icon beside a value.
    pub fn outline(&self) -> Option<String> {
        outline::of(self.svg()?)
    }

    /// The SVG drawn in `color` (`#RRGGBB`, written as given), with stroke width `stroke` (in the
    /// 24-unit grid) and, when `px` is given, that width and height in pixels; a comment naming
    /// the icon and its licence goes inside the root element. `None` when the icon's SVG does not
    /// have the shape Lucide's has (a root `<svg …>` tag).
    pub fn styled(&self, color: &str, stroke: f64, px: Option<(u32, u32)>) -> Option<String> {
        let svg = self.svg()?;
        let start = svg.find("<svg")?;
        let end = start + svg.get(start..)?.find('>')?;
        let mut root = svg.get(start..end)?.to_string();
        let set = |root: &mut String, attr: &str, value: &str| {
            let key = format!("{attr}=\"");
            // the attribute itself, not the end of another one (`stroke-width` in `width`)
            let at = root.match_indices(&key).map(|(i, _)| i).find(|i| {
                root.get(i.saturating_sub(1)..*i)
                    .is_some_and(|c| c.chars().all(char::is_whitespace))
            });
            match at {
                Some(i) => {
                    let from = i + key.len();
                    if let Some(len) = root.get(from..).and_then(|r| r.find('"')) {
                        root.replace_range(from..from + len, value);
                    }
                }
                None => root.push_str(&format!(" {attr}=\"{value}\"")),
            }
        };
        set(&mut root, "stroke-width", &trim_number(stroke));
        if let Some((w, h)) = px {
            set(&mut root, "width", &w.to_string());
            set(&mut root, "height", &h.to_string());
        }
        let body = svg.get(end..)?.replacen(
            '>',
            &format!(
                ">\n  <!-- Lucide icon \"{}\" (https://lucide.dev), ISC licence -->",
                self.name
            ),
            1,
        );
        let out = format!("{}{root}{body}", svg.get(..start)?);
        Some(out.replace("currentColor", color))
    }
}

/// `2`, `1.5`: a number without trailing zeros.
fn trim_number(x: f64) -> String {
    let s = format!("{:.2}", x);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalogue_reads_every_vendored_icon() {
        let n = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/icons"))
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "svg"))
            .count();
        assert_eq!(icons().len(), n);
        let house = get("house").unwrap();
        let file =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/icons/house.svg")).unwrap();
        assert_eq!(house.svg().unwrap(), file, "the SVG comes out unchanged");
        assert_eq!(get("HOME").unwrap().name, "house", "an alias finds its icon");
    }

    #[test]
    fn search_in_english_and_french() {
        let names = |q: &str| search(q).iter().map(|i| i.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("house").first().map(String::as_str), Some("house"));
        assert!(names("maison").contains(&"house".to_string()));
        assert!(names("fleche droite").contains(&"arrow-right".to_string()));
        assert!(names("flèche droite").contains(&"arrow-right".to_string()));
        assert!(names("graphique").iter().any(|n| n.starts_with("chart-")));
        assert!(names("zzzz-nothing").is_empty());
        assert!(search("").len() > 1000);
    }

    /// Every icon of the set has a drawing, inside its grid, of the four letters both drawers read.
    #[test]
    fn every_icon_has_its_outline() {
        let mut longest = 0;
        for i in icons() {
            let d = i.outline().unwrap_or_else(|| panic!("{}", i.name));
            assert!(d.starts_with("M "), "{}: {d}", i.name);
            for w in d.split(' ') {
                match w.parse::<f64>() {
                    Ok(n) => assert!((-1.0..=25.0).contains(&n), "{}: {n}", i.name),
                    Err(_) => assert!(["M", "L", "C", "Z"].contains(&w), "{}: {w}", i.name),
                }
            }
            longest = longest.max(d.len());
        }
        assert!(longest < 6000, "{longest}");
    }

    /// A value has its icon by its words, in each language, alone or among others; a word that says nothing has
    /// none.
    #[test]
    fn an_icon_is_proposed_in_seven_languages() {
        let of = |s: &str| propose(s).map(|i| i.name.as_str());
        for wind in [
            "Wind",
            "Éolien",
            "éolienne",
            "Windkraft",
            "Eólica",
            "風力",
            "eólico",
            "风电",
            "Offshore wind",
        ] {
            assert_eq!(of(wind), Some("wind"), "{wind}");
        }
        for (name, icon) in [
            ("Road Bikes", "person-cycling"),
            ("Vêtements d'hiver", "shirt"),
            ("Vente en ligne", "shopping-cart"),
            ("飛行機の予約", "plane"),
            ("Bücher", "book-open"),
            ("Saúde", "heart-pulse"),
        ] {
            assert_eq!(of(name), Some(icon), "{name}");
        }
        for nothing in ["", "Contoso", "A-102", "2024", "Xyz", "North"] {
            assert_eq!(of(nothing), None, "{nothing}");
        }
        for l in VALUES.lines().filter(|l| !l.starts_with('#')) {
            let (icon, words) = l.split_once('=').unwrap();
            assert!(get(icon.trim()).is_some_and(|i| i.outline().is_some()), "{l}");
            assert_eq!(words.split('|').count(), 7, "{l}");
        }
    }

    #[test]
    fn styled_sets_colour_stroke_and_size() {
        let s = get("house")
            .unwrap()
            .styled("#118DFF", 1.5, Some((64, 48)))
            .unwrap();
        assert!(!s.contains("currentColor"));
        assert!(s.contains("stroke=\"#118DFF\""));
        assert!(s.contains("stroke-width=\"1.5\""));
        assert!(s.contains("width=\"64\"") && s.contains("height=\"48\""));
        assert!(s.contains("Lucide icon \"house\""));
        // the paths are kept
        assert!(s.contains("M15 21v-8"));
    }
}
