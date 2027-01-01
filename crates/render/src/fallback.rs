//! Faces for the characters the bundled ones lack (Chinese, Japanese, Korean, Thai, Hindi,
//! Arabic, Hebrew…), found only when a text needs one and shared by the app's report pages
//! ([`crate::FontBook::with_fallback`]) and its own text (`crates/ui/src/fonts.rs`), so both make
//! the same choice.
//!
//! Drawing never waits: [`Fallback::face`] answers from memory, and a character it does not know
//! yet is noted as wanted and drawn as a box. The app takes the wanted characters
//! ([`Fallback::take`]), has them looked for elsewhere (a thread reading the system's fonts with
//! [`search`], a request to the server in the browser), gives the faces back
//! ([`Fallback::provide`]) and draws again, [`Fallback::generation`] having moved.
//!
//! The choice: Chinese characters, kana and their punctuation take the first language that writes
//! with them among the report's, the app's, then simplified Chinese, Japanese, traditional
//! Chinese and Korean ([`families`]); other scripts have their own families; then any upright face
//! with the glyph.
//!
//! Bold text is asked for apart ([`Ask::bold`]): its face is the bold one of the same families where
//! there is one; until it comes, and where there is none, the regular face draws it.
//!
//! Font files are hostile input: larger than 64 MB, unreadable, without an outline for the
//! character, or with an outline that panics the reader, they are skipped.
//!
//! Role: find font

use std::collections::{BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::fonts::{self, FaceEntry, LoadedFace};
use crate::ttf_subset;

/// Bytes of font files held at once.
const MAX_BYTES: usize = 96 << 20;
/// Characters answered (found or not) and remembered.
const MAX_ANSWERS: usize = 65_536;
/// Characters looked for at a time.
pub const MAX_ASKED: usize = 256;
/// Font files whose character map is read in one search, past the families known for a script.
const MAX_PROBED: usize = 600;

/// A face found for characters the bundled ones lack.
#[derive(Clone)]
pub struct FoundFace {
    /// What it is, unique among the faces of a [`Fallback`] (a file and its face, a server's name).
    pub name: String,
    pub data: Arc<Vec<u8>>,
    pub index: u32,
}

impl std::fmt::Debug for FoundFace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({} bytes)", self.name, self.data.len())
    }
}

/// The characters to look for, and the languages that choose their face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub chars: Vec<char>,
    /// Culture names, the most wanted first (`ja-JP`, `fr`).
    pub languages: Vec<String>,
    /// For bold text.
    pub bold: bool,
    /// Which languages were set when it was taken ([`Fallback::set_languages`]).
    round: u64,
}

impl Ask {
    /// An ask of its own, outside a [`Fallback`] (the server's).
    pub fn new(chars: Vec<char>, languages: Vec<String>) -> Ask {
        Ask {
            chars,
            languages,
            bold: false,
            round: 0,
        }
    }

    /// The same for bold text, or for regular text.
    #[must_use]
    pub fn for_bold(mut self, bold: bool) -> Ask {
        self.bold = bold;
        self
    }

    /// The weight looked for.
    fn weight(&self) -> u16 {
        if self.bold { 700 } else { 400 }
    }
}

/// Whether text of `weight` takes the bold faces.
pub fn is_bold(weight: u16) -> bool {
    weight >= 600
}

/// The faces found for an [`Ask`], each with the characters it is for, and others it has.
pub type Answer = Vec<(Arc<FoundFace>, Vec<char>)>;

#[derive(Default)]
struct State {
    languages: Vec<String>,
    round: u64,
    faces: Vec<Arc<FoundFace>>,
    /// The face of each character looked for, regular and bold (`true`); `None`: no face has it.
    answers: HashMap<(bool, char), Option<usize>>,
    /// Regular ones first: they stand in for the bold ones.
    wanted: BTreeSet<(bool, char)>,
    asked: bool,
    generation: u64,
    /// Characters no face was found for since [`Fallback::unresolved`] was read.
    unresolved: BTreeSet<char>,
}

/// The faces found so far, the characters still wanted, and the languages that choose.
#[derive(Default)]
pub struct Fallback {
    state: Mutex<State>,
}

impl std::fmt::Debug for Fallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.lock();
        f.debug_struct("Fallback")
            .field("faces", &s.faces)
            .field("generation", &s.generation)
            .finish_non_exhaustive()
    }
}

impl Fallback {
    pub fn new() -> Arc<Fallback> {
        Arc::new(Fallback::default())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The languages that choose the face of Chinese characters, the most wanted first (the
    /// report's, then the app's). A change looks for them again.
    pub fn set_languages(&self, languages: &[&str]) {
        let mut s = self.lock();
        if s.languages
            .iter()
            .map(String::as_str)
            .eq(languages.iter().copied())
        {
            return;
        }
        let before = language_order(&s.languages);
        s.languages = languages.iter().map(|l| (*l).to_string()).collect();
        if language_order(&s.languages) == before {
            return;
        }
        s.round = s.round.wrapping_add(1);
        s.asked = false;
        let known = s.answers.len();
        s.answers.retain(|(_, c), _| !is_cjk(*c));
        if s.answers.len() == known {
            return;
        }
        // the faces nothing names any more give their memory back
        let used: BTreeSet<usize> = s.answers.values().flatten().copied().collect();
        let mut place = HashMap::new();
        let mut kept = Vec::new();
        for i in used {
            if let Some(f) = s.faces.get(i) {
                place.insert(i, kept.len());
                kept.push(Arc::clone(f));
            }
        }
        s.faces = kept;
        for a in s.answers.values_mut() {
            *a = a.and_then(|i| place.get(&i).copied());
        }
        s.generation = s.generation.wrapping_add(1);
    }

    /// The face for `c` in regular or `bold` text, when one was found; a character not looked for yet
    /// becomes wanted. Without a bold face, or until it comes, the regular one.
    pub fn face(&self, c: char, bold: bool) -> Option<Arc<FoundFace>> {
        let mut s = self.lock();
        let mut regular_too = bold;
        loop {
            let key = (bold && regular_too, c);
            match s.answers.get(&key) {
                Some(Some(i)) => return s.faces.get(*i).cloned(),
                Some(None) => {}
                None => {
                    if s.answers.len() < MAX_ANSWERS && s.wanted.len() < MAX_ANSWERS {
                        s.wanted.insert(key);
                    }
                }
            }
            if !regular_too {
                return None;
            }
            regular_too = false;
        }
    }

    /// The faces found so far for regular or `bold` text, those of Chinese characters first: the
    /// order in which a text that takes the first face with a glyph makes the choice of
    /// [`Fallback::face`]. Those of the other weight come last.
    pub fn faces(&self, bold: bool) -> Vec<Arc<FoundFace>> {
        let s = self.lock();
        // for each face, the best reason to take it
        let mut rank: HashMap<usize, u8> = HashMap::new();
        for ((b, c), face) in &s.answers {
            let Some(i) = face else { continue };
            let r = u8::from(*b != bold) * 2 + u8::from(!is_cjk(*c));
            let best = rank.entry(*i).or_insert(r);
            *best = r.min(*best);
        }
        let mut order: Vec<(u8, usize)> = (0..s.faces.len())
            .map(|i| (rank.get(&i).copied().unwrap_or(u8::MAX), i))
            .collect();
        order.sort_unstable();
        order
            .into_iter()
            .filter_map(|(_, i)| s.faces.get(i).cloned())
            .collect()
    }

    /// Moves each time the faces or the choice change: a text drawn before may draw differently.
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    /// The characters wanted since the last answer (at most [`MAX_ASKED`], of one weight), for the
    /// caller to look for; `None` when there is none, or while an earlier ask has no answer.
    pub fn take(&self) -> Option<Ask> {
        let mut s = self.lock();
        if s.asked || s.wanted.is_empty() {
            return None;
        }
        let bold = s.wanted.first().is_some_and(|(bold, _)| *bold);
        let chars: Vec<char> = s
            .wanted
            .iter()
            .take_while(|(b, _)| *b == bold)
            .map(|(_, c)| *c)
            .take(MAX_ASKED)
            .collect();
        for c in &chars {
            s.wanted.remove(&(bold, *c));
        }
        s.asked = true;
        Some(Ask {
            chars,
            languages: s.languages.clone(),
            bold,
            round: s.round,
        })
    }

    /// Whether characters are being looked for, or wait to be.
    pub fn pending(&self) -> bool {
        let s = self.lock();
        s.asked || !s.wanted.is_empty()
    }

    /// Whether [`Fallback::take`] would give characters to look for.
    pub fn waiting(&self) -> bool {
        let s = self.lock();
        !s.asked && !s.wanted.is_empty()
    }

    /// Takes the answer to `ask`: the characters no face of it is for have none. An answer to
    /// languages that have changed since is dropped (its characters are wanted again when drawn).
    pub fn provide(&self, ask: &Ask, answer: Answer) {
        let mut s = self.lock();
        if s.round != ask.round {
            return;
        }
        s.asked = false;
        let mut left: BTreeSet<char> = ask.chars.iter().copied().collect();
        for (face, chars) in answer {
            let held: usize = s.faces.iter().map(|f| f.data.len()).sum();
            let place = match s.faces.iter().position(|f| f.name == face.name) {
                Some(i) => i,
                None if held.saturating_add(face.data.len()) > MAX_BYTES => continue,
                None => {
                    s.faces.push(face);
                    s.faces.len() - 1
                }
            };
            for c in chars {
                // a face may bring more than was asked (a whole script, from the server)
                let key = (ask.bold, c);
                if left.remove(&c) || (s.answers.len() < MAX_ANSWERS && !s.answers.contains_key(&key)) {
                    s.answers.insert(key, Some(place));
                    s.wanted.remove(&key);
                }
            }
        }
        for c in left {
            s.answers.insert((ask.bold, c), None);
            // (bold text takes the regular face, whose own answer says when there is none)
            if !ask.bold {
                s.unresolved.insert(c);
            }
        }
        s.generation = s.generation.wrapping_add(1);
    }

    /// The characters no face was found for since this was last called.
    pub fn unresolved(&self) -> Vec<char> {
        std::mem::take(&mut self.lock().unresolved).into_iter().collect()
    }
}

/// A language that writes with Chinese characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Cjk {
    Simplified,
    Japanese,
    Traditional,
    Korean,
}

/// The order without a language to choose: more readers first.
const CJK_ORDER: [Cjk; 4] = [Cjk::Simplified, Cjk::Japanese, Cjk::Traditional, Cjk::Korean];

fn cjk_language(culture: &str) -> Option<Cjk> {
    let lower = culture.trim().replace('_', "-").to_lowercase();
    let mut parts = lower.split('-');
    match parts.next()? {
        "ja" => Some(Cjk::Japanese),
        "ko" => Some(Cjk::Korean),
        "zh" => {
            let traditional = parts.any(|p| matches!(p, "hant" | "cht" | "tw" | "hk" | "mo"));
            Some(if traditional {
                Cjk::Traditional
            } else {
                Cjk::Simplified
            })
        }
        _ => None,
    }
}

/// The four languages in the order `languages` asks for.
fn language_order(languages: &[String]) -> Vec<Cjk> {
    let mut out: Vec<Cjk> = Vec::with_capacity(4);
    for l in languages.iter().filter_map(|l| cjk_language(l)).chain(CJK_ORDER) {
        if !out.contains(&l) {
            out.push(l);
        }
    }
    out
}

/// Chinese characters, kana, bopomofo and their punctuation and full-width forms: the characters
/// whose face depends on the language.
fn is_cjk(c: char) -> bool {
    matches!(u32::from(c),
        0x2E80..=0x312F | 0x3190..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F
        | 0xFF00..=0xFFEF | 0x1F200..=0x1F2FF | 0x20000..=0x3FFFF)
}

fn is_hangul(c: char) -> bool {
    matches!(u32::from(c), 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF)
}

const SIMPLIFIED: &[&str] = &[
    "microsoft yahei ui",
    "microsoft yahei",
    "noto sans cjk sc",
    "noto sans sc",
    "source han sans sc",
    "source han sans cn",
    "pingfang sc",
    "hiragino sans gb",
    "wenquanyi micro hei",
    "wenquanyi zen hei",
    "droid sans fallback",
    "simsun",
];
const TRADITIONAL: &[&str] = &[
    "microsoft jhenghei ui",
    "microsoft jhenghei",
    "noto sans cjk tc",
    "noto sans tc",
    "noto sans cjk hk",
    "source han sans tc",
    "source han sans tw",
    "pingfang tc",
    "heiti tc",
    "mingliu",
];
const JAPANESE: &[&str] = &[
    "yu gothic ui",
    "yu gothic",
    "meiryo",
    "noto sans cjk jp",
    "noto sans jp",
    "source han sans",
    "source han sans jp",
    "hiragino sans",
    "hiragino kaku gothic pron",
    "ipaexgothic",
    "ipapgothic",
    "ipagothic",
    "vl gothic",
    "ms gothic",
];
const KOREAN: &[&str] = &[
    "malgun gothic",
    "noto sans cjk kr",
    "noto sans kr",
    "source han sans kr",
    "source han sans k",
    "apple sd gothic neo",
    "nanumgothic",
    "undotum",
    "baekmuk gulim",
];
const THAI: &[&str] = &[
    "leelawadee ui",
    "leelawadee",
    "noto sans thai",
    "noto sans thai ui",
    "thonburi",
    "tahoma",
    "loma",
    "garuda",
];
const INDIC: &[&str] = &[
    "nirmala ui",
    "noto sans devanagari",
    "noto sans devanagari ui",
    "kohinoor devanagari",
    "devanagari sangam mn",
    "lohit devanagari",
    "mangal",
];
const ARABIC: &[&str] = &[
    "segoe ui",
    "noto sans arabic",
    "noto sans arabic ui",
    "geeza pro",
    "tahoma",
    "dejavu sans",
    "noto naskh arabic",
];
const HEBREW: &[&str] = &[
    "segoe ui",
    "noto sans hebrew",
    "arial hebrew",
    "tahoma",
    "dejavu sans",
];
const OTHER: &[&str] = &[
    "segoe ui",
    "noto sans",
    "dejavu sans",
    "ebrima",
    "gadugi",
    "segoe ui historic",
    "segoe ui symbol",
    "noto sans symbols",
    "noto sans symbols 2",
    "noto sans symbols2",
];

/// The families that write Chinese characters, kana and hangul, in the order the languages (culture
/// names, the most wanted first) ask for.
pub(crate) fn cjk_families(languages: &[String]) -> impl Iterator<Item = &'static str> {
    language_order(languages)
        .into_iter()
        .flat_map(|l| families_of(l).iter().copied())
}

fn families_of(l: Cjk) -> &'static [&'static str] {
    match l {
        Cjk::Simplified => SIMPLIFIED,
        Cjk::Traditional => TRADITIONAL,
        Cjk::Japanese => JAPANESE,
        Cjk::Korean => KOREAN,
    }
}

/// The families to try for `c`, best first, for the languages wanted (culture names).
fn families(c: char, languages: &[String]) -> Vec<&'static str> {
    if is_cjk(c) {
        return cjk_families(languages).collect();
    }
    match u32::from(c) {
        _ if is_hangul(c) => KOREAN,
        0x0E00..=0x0EFF => THAI,
        0x0900..=0x0DFF | 0xA8E0..=0xA8FF => INDIC,
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => HEBREW,
        0x0600..=0x06FF | 0x0750..=0x077F | 0x0870..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFE => ARABIC,
        _ => OTHER,
    }
    .to_vec()
}

/// The faces of one search: its files are read and checked at most once each.
struct Search<'a> {
    entries: &'a [FaceEntry],
    weight: u16,
    usable: fn(&FoundFace, char) -> bool,
    read: HashMap<usize, Option<(Arc<FoundFace>, LoadedFace)>>,
    bytes: usize,
}

impl Search<'_> {
    /// Face `i` when it is usable and draws `c`.
    fn with(&mut self, i: usize, c: char) -> Option<Arc<FoundFace>> {
        let (path, index) = self.entries.get(i)?.file()?;
        if !self.read.contains_key(&i) {
            let read = open(path, index, MAX_BYTES.saturating_sub(self.bytes));
            self.bytes += read.as_ref().map_or(0, |(f, _)| f.data.len());
            self.read.insert(i, read);
        }
        let (face, loaded) = self.read.get(&i)?.as_ref()?;
        catch_unwind(AssertUnwindSafe(|| (self.usable)(face, c) && loaded.draws(c)))
            .unwrap_or(false)
            .then(|| Arc::clone(face))
    }

    /// The upright faces of `family`, the closest to the weight looked for first.
    fn family(&self, family: &str) -> Vec<usize> {
        let mut out: Vec<(u32, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.italic && e.families.iter().any(|f| f == family))
            .map(|(i, e)| (fonts::weight_distance(self.weight, e.weight), i))
            .collect();
        out.sort_unstable();
        out.into_iter().map(|(_, i)| i).collect()
    }
}

/// Looks for a face for each character of `ask` among the fonts of `dirs`, then the system's when
/// `system`: files are read here, so it runs off the window's thread. Each file is read once per
/// search, and the directories are indexed once per process.
pub fn search(ask: &Ask, dirs: &[PathBuf], system: bool) -> Answer {
    search_for(ask, dirs, system, |_, _| true)
}

/// [`search`] among the faces `usable` for a character.
pub(crate) fn search_for(
    ask: &Ask,
    dirs: &[PathBuf],
    system: bool,
    usable: fn(&FoundFace, char) -> bool,
) -> Answer {
    let mut entries: Vec<FaceEntry> = Vec::new();
    let system = if system {
        fonts::system_font_dirs()
    } else {
        Vec::new()
    };
    for d in dirs.iter().chain(&system) {
        entries.extend(fonts::index_dir(d).iter().cloned());
    }
    let mut s = Search {
        entries: &entries,
        weight: ask.weight(),
        usable,
        read: HashMap::new(),
        bytes: 0,
    };
    let mut answer: Answer = Vec::new();
    let mut give = |face: Arc<FoundFace>, c: char| match answer.iter_mut().find(|(f, _)| f.name == face.name)
    {
        Some((_, chars)) => chars.push(c),
        None => answer.push((face, vec![c])),
    };
    let mut left: Vec<char> = Vec::new();
    for &c in ask.chars.iter().take(MAX_ASKED) {
        let mut tried = families(c, &ask.languages)
            .into_iter()
            .flat_map(|f| s.family(f))
            .collect::<Vec<_>>()
            .into_iter();
        match tried.find_map(|i| s.with(i, c)) {
            Some(face) => give(face, c),
            None => left.push(c),
        }
    }
    // then any upright face whose character map has the character, the closest weights first
    let mut others: Vec<(u32, usize)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !e.italic)
        .map(|(i, e)| (fonts::weight_distance(ask.weight(), e.weight), i))
        .collect();
    others.sort_unstable();
    for (_, i) in others.into_iter().take(MAX_PROBED) {
        if left.is_empty() {
            break;
        }
        let Some((path, index)) = entries.get(i).and_then(FaceEntry::file) else {
            continue;
        };
        let has = fonts::file_maps(path, index, &left);
        for c in has {
            if let Some(face) = s.with(i, c) {
                left.retain(|x| *x != c);
                give(face, c);
            }
        }
    }
    // the faces the program holds and the browser app leaves out of its download
    let mut held = fonts::BUNDLED_SCRIPTS.to_vec();
    held.sort_by_key(|(_, _, weight)| fonts::weight_distance(ask.weight(), *weight));
    for (family, bytes, weight) in held {
        if left.is_empty() {
            break;
        }
        let face = Arc::new(FoundFace {
            name: format!("{family} {weight}"),
            data: Arc::new(bytes.to_vec()),
            index: 0,
        });
        let Some(loaded) = LoadedFace::new(Arc::clone(&face.data), 0) else {
            continue;
        };
        left.retain(|c| {
            let has = usable(&face, *c) && loaded.draws(*c);
            if has {
                give(Arc::clone(&face), *c);
            }
            !has
        });
    }
    answer
}

/// Reads face `index` of the file at `path`, when it fits in `room` bytes and none of its outlines
/// panics the reader (in the window's thread, a panic would close the app).
fn open(path: &Path, index: u32, room: usize) -> Option<(Arc<FoundFace>, LoadedFace)> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > fonts::MAX_FONT_FILE || usize::try_from(len).ok()? > room {
        return None;
    }
    let face = FoundFace {
        name: format!("{}#{index}", path.display()),
        data: Arc::new(std::fs::read(path).ok()?),
        index,
    };
    let loaded = catch_unwind(AssertUnwindSafe(|| {
        let l = LoadedFace::new(Arc::clone(&face.data), index)?;
        l.read_outlines();
        Some(l)
    }))
    .ok()
    .flatten()?;
    Some((Arc::new(face), loaded))
}

/// A face for tests, whose result must not depend on the machine's fonts: family `family`, each
/// of `chars` drawn as the bundled Selawik draws `like`.
#[doc(hidden)]
pub fn stand_in(family: &str, chars: &[char], like: char) -> Option<Vec<u8>> {
    stand_in_each(family, &chars.iter().map(|c| (*c, like)).collect::<Vec<_>>())
}

/// [`stand_in`] with, for each character, the one it is drawn as.
#[doc(hidden)]
pub fn stand_in_each(family: &str, chars: &[(char, char)]) -> Option<Vec<u8>> {
    let selawik = LoadedFace::new(Arc::new(fonts::SELAWIK_REGULAR.to_vec()), 0)?;
    let units: Vec<u8> = family.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let mut name = Vec::new();
    // one record: Windows, Unicode BMP, en-US, family name
    let len = u16::try_from(units.len()).ok()?;
    for x in [0u16, 1, 18, 3, 1, 0x409, 1, len, 0] {
        name.extend_from_slice(&x.to_be_bytes());
    }
    name.extend_from_slice(&units);
    let map = chars
        .iter()
        .map(|(c, like)| Some((*c, selawik.glyph(*like)?.0)))
        .collect::<Option<_>>()?;
    let tables = ttf_subset::tables(fonts::SELAWIK_REGULAR, 0)?
        .into_iter()
        .filter(|(tag, _)| !matches!(tag, b"GSUB" | b"GPOS" | b"GDEF"))
        .map(|(tag, body)| {
            let body = match &tag {
                b"cmap" => ttf_subset::cmap(&map),
                b"name" => name.clone(),
                _ => body.to_vec(),
            };
            (tag, body)
        })
        .collect();
    Some(ttf_subset::sfnt(0x0001_0000, tables))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;
    use crate::{Font, FontBook};

    /// U+4E2D, a Chinese character; U+05D0, a Hebrew letter.
    const ZHONG: char = '\u{4e2d}';
    const ALEF: char = '\u{5d0}';

    /// A folder of its own (folders are indexed once per process).
    struct Dir {
        path: PathBuf,
        _guard: TempDir,
    }

    impl Dir {
        fn new(name: &str, files: &[(&str, Vec<u8>)]) -> Dir {
            let guard = TempDir::new(name);
            for (n, bytes) in files {
                std::fs::write(guard.path().join(n), bytes).unwrap();
            }
            Dir {
                path: guard.path().to_path_buf(),
                _guard: guard,
            }
        }
    }

    fn face(family: &str, chars: &[char], like: char) -> Vec<u8> {
        stand_in(family, chars, like).unwrap()
    }

    fn ask(c: char, languages: &[&str]) -> Ask {
        Ask::new(vec![c], languages.iter().map(|l| (*l).to_string()).collect())
    }

    /// The file chosen for `c`.
    fn chosen(dir: &Dir, c: char, languages: &[&str]) -> Option<String> {
        let answer = search(&ask(c, languages), std::slice::from_ref(&dir.path), false);
        let (face, chars) = answer.first()?;
        assert_eq!((answer.len(), chars.as_slice()), (1, &[c][..]));
        let file = Path::new(face.name.split('#').next()?).file_name()?;
        Some(file.to_string_lossy().into_owned())
    }

    #[test]
    fn the_first_language_written_with_chinese_characters_chooses() {
        let dir = Dir::new(
            "language",
            &[
                ("a-other.ttf", face("Some Face", &[ZHONG, ALEF], 'a')),
                ("ja.ttf", face("Yu Gothic UI", &[ZHONG], 'b')),
                ("ko.ttf", face("Malgun Gothic", &[ZHONG], 'c')),
                ("sc.ttf", face("Microsoft YaHei UI", &[ZHONG], 'd')),
                ("tc.ttf", face("Microsoft JhengHei UI", &[ZHONG], 'e')),
            ],
        );
        for (languages, file) in [
            (&["ja-JP", "zh-CN"][..], "ja.ttf"),
            (&["fr-FR", "ko-KR"], "ko.ttf"),
            (&["zh-TW"], "tc.ttf"),
            (&["zh-Hant-HK"], "tc.ttf"),
            (&["zh-CN", "ja"], "sc.ttf"),
            (&["en-US", "fr"], "sc.ttf"),
            (&[], "sc.ttf"),
        ] {
            assert_eq!(
                chosen(&dir, ZHONG, languages).as_deref(),
                Some(file),
                "{languages:?}"
            );
        }
        // no family known for Hebrew is there: any face with the letter
        assert_eq!(chosen(&dir, ALEF, &["he-IL"]).as_deref(), Some("a-other.ttf"));
        assert_eq!(chosen(&dir, '\u{e81}', &["lo-LA"]), None);
    }

    /// The same face said to be bold (its `OS/2` weight).
    fn heavy(mut font: Vec<u8>) -> Vec<u8> {
        let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
        let record = (0..count).map(|i| 12 + 16 * i);
        let os2 = record.into_iter().find(|r| &font[*r..r + 4] == b"OS/2").unwrap();
        let at = u32::from_be_bytes(font[os2 + 8..os2 + 12].try_into().unwrap()) as usize;
        font[at + 4..at + 6].copy_from_slice(&700u16.to_be_bytes());
        font
    }

    /// Bold text is drawn by the bold face of the family, and by the regular one until it comes.
    #[test]
    fn bold_text_takes_the_bold_face_of_the_family() {
        let dir = Dir::new(
            "bold",
            &[
                ("regular.ttf", face("Yu Gothic UI", &[ZHONG, ALEF], 'i')),
                ("z-bold.ttf", heavy(face("Yu Gothic UI", &[ZHONG, ALEF], 'W'))),
            ],
        );
        let faces = Fallback::new();
        let book = FontBook::bundled_only().with_fallback(Arc::clone(&faces));
        let (regular, bold) = (
            Font::new("Segoe UI", 20.0),
            Font::new("Segoe UI", 20.0).weight(700),
        );
        for text in [ZHONG, ALEF].map(String::from) {
            book.measure(&bold, &text);
            let mut wide = Vec::new();
            while let Some(ask) = faces.take() {
                let answer = search(&ask, std::slice::from_ref(&dir.path), false);
                faces.provide(&ask, answer);
                wide.push((ask.bold, book.measure(&bold, &text)));
            }
            let [(false, stand_in), (true, own)] = wide[..] else {
                panic!("the regular face, then the bold one: {wide:?}");
            };
            assert_eq!(stand_in, book.measure(&regular, &text));
            assert!(own > stand_in, "{own} {stand_in}");
        }
        assert_ne!(faces.faces(true)[0].name, faces.faces(false)[0].name);
        assert!(faces.unresolved().is_empty() && book.missing_glyphs().is_empty());
    }

    /// Thai is drawn without any font installed, its marks over their letter, in regular and bold.
    #[test]
    fn thai_needs_no_font_of_the_computer() {
        let book = FontBook::bundled_only();
        let text = "ยอดขายที่เพิ่มขึ้น";
        let font = Font::new("Segoe UI", 20.0);
        let (regular, bold) = (
            book.measure(&font, text),
            book.measure(&font.clone().weight(700), text),
        );
        assert!(book.missing_glyphs().is_empty());
        assert!(bold > regular, "{bold} {regular}");
        assert_eq!(
            book.measure(&font, "ที่"),
            book.measure(&font, "ท"),
            "marks take no room"
        );
        // the app's own text and the browser's server find the same faces by looking for them
        for weight in [false, true] {
            let ask = ask('\u{e01}', &[]).for_bold(weight);
            let [(face, _)] = search(&ask, &[], false).try_into().unwrap();
            assert!(
                face.name.ends_with(if weight { "700" } else { "400" }),
                "{face:?}"
            );
        }
    }

    #[test]
    fn hostile_font_files_are_skipped() {
        let good = face("Microsoft YaHei UI", &[ZHONG], 'a');
        let mut files = vec![
            ("0-garbage.ttf".to_string(), vec![0xA5; 4096]),
            ("1-empty.ttf".to_string(), Vec::new()),
        ];
        // cut short, and with bytes overwritten all along the tables
        for i in 1..16 {
            files.push((format!("2-cut-{i}.ttf"), good[..good.len() * i / 16].to_vec()));
            let mut bad = good.clone();
            for at in (200 + i * 7..bad.len()).step_by(61) {
                bad[at] ^= 0xFF;
            }
            files.push((format!("3-flipped-{i}.ttf"), bad));
        }
        files.push(("9-good.ttf".to_string(), good));
        let files: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        let dir = Dir::new("hostile", &files);
        // a face larger than the bound is not read
        let huge = std::fs::File::create(dir.path.join("8-huge.ttf")).unwrap();
        huge.set_len(fonts::MAX_FONT_FILE + 1).unwrap();
        drop(huge);
        let answer = search(&ask(ZHONG, &["zh-CN"]), std::slice::from_ref(&dir.path), false);
        let (found, _) = answer.first().expect("the good face is found");
        // whatever was chosen draws
        let book = FontBook::bundled_only().with_fallback(filled(&ask(ZHONG, &[]), found));
        let font = Font::new("Segoe UI", 20.0);
        assert_eq!(book.layout(&font, "\u{4e2d}").0.len(), 1);
        assert!(book.missing_glyphs().is_empty());
        assert!(open(&dir.path.join("8-huge.ttf"), 0, usize::MAX).is_none());
        assert!(
            open(&dir.path.join("9-good.ttf"), 0, 1000).is_none(),
            "past the room left"
        );
    }

    fn filled(ask: &Ask, face: &Arc<FoundFace>) -> Arc<Fallback> {
        let f = Fallback::new();
        f.provide(ask, vec![(Arc::clone(face), ask.chars.clone())]);
        f
    }

    fn found(name: &str, data: Vec<u8>) -> Arc<FoundFace> {
        Arc::new(FoundFace {
            name: name.into(),
            data: Arc::new(data),
            index: 0,
        })
    }

    #[test]
    fn a_character_is_a_box_until_its_face_comes() {
        let faces = Fallback::new();
        let with = FontBook::bundled_only().with_fallback(Arc::clone(&faces));
        let without = FontBook::bundled_only();
        let font = Font::new("Segoe UI", 20.0);
        // text the bundled faces have asks for nothing
        assert_eq!(
            with.measure(&font, "Ventes été 2026"),
            without.measure(&font, "Ventes été 2026")
        );
        assert!(faces.take().is_none());
        let boxed = with.measure(&font, "a\u{4e2d}b");
        assert_eq!(boxed, without.measure(&font, "a\u{4e2d}b"));
        assert_eq!(with.missing_glyphs(), [ZHONG]);
        let asked = faces.take().expect("the character is wanted");
        assert_eq!(asked.chars, [ZHONG]);
        assert!(faces.take().is_none(), "one search at a time");
        faces.provide(&asked, vec![(found("w", face("W", &[ZHONG], 'W')), vec![ZHONG])]);
        // drawn as the face draws it, and no longer missing
        let drawn = with.measure(&font, "a\u{4e2d}b");
        assert_ne!(drawn, boxed);
        assert!(with.missing_glyphs().is_empty());
        assert!(!faces.pending());
        assert_eq!(with.measure(&font, "ab"), without.measure(&font, "ab"));
    }

    #[test]
    fn a_new_language_looks_for_chinese_characters_again() {
        let faces = Fallback::new();
        faces.set_languages(&["zh-CN", "fr"]);
        for c in [ZHONG, ALEF] {
            assert!(faces.face(c, false).is_none());
        }
        let asked = faces.take().unwrap();
        let (sc, he) = (found("sc", vec![1]), found("he", vec![2]));
        faces.provide(&asked, vec![(sc, vec![ZHONG]), (he, vec![ALEF])]);
        assert_eq!(faces.face(ZHONG, false).unwrap().name, "sc");
        // the same order of Chinese characters: nothing to look for
        let before = faces.generation();
        faces.set_languages(&["de-DE", "zh-CN"]);
        assert_eq!(faces.generation(), before);
        faces.set_languages(&["ja-JP", "fr"]);
        assert_ne!(faces.generation(), before);
        assert!(faces.face(ZHONG, false).is_none());
        assert_eq!(
            faces.face(ALEF, false).unwrap().name,
            "he",
            "other scripts keep their face"
        );
        // an answer to the languages of before comes too late
        faces.provide(&asked, vec![(found("late", vec![3]), vec![ZHONG])]);
        assert!(faces.face(ZHONG, false).is_none());
        assert_eq!(faces.take().unwrap().chars, [ZHONG]);
    }

    #[test]
    fn faces_are_held_within_the_memory_bound() {
        let faces = Fallback::new();
        let chars = [ZHONG, ALEF, '\u{e01}'];
        for c in chars {
            faces.face(c, false);
        }
        let asked = faces.take().unwrap();
        let half = MAX_BYTES / 2;
        let answer = chars
            .iter()
            .enumerate()
            .map(|(i, c)| (found(&i.to_string(), vec![0; half]), vec![*c]))
            .collect();
        faces.provide(&asked, answer);
        let held: usize = faces.faces(false).iter().map(|f| f.data.len()).sum();
        assert!(held <= MAX_BYTES && !faces.faces(false).is_empty(), "{held}");
        assert_eq!(
            faces.unresolved(),
            ['\u{e01}'],
            "the character without a face is told"
        );
    }
}
