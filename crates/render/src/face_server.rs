//! The faces a server sends the browser app for the characters its bundled faces lack
//! ([`crate::fallback`]): one request names characters and languages ([`path`], [`parse`]) and
//! nothing else, never a file, a folder or a font; the answer ([`encode`], [`decode`]) holds
//! fonts made for it, with the glyphs of those characters only (for a script whose letters join,
//! stack or reorder, the glyphs of that script and its layout tables, so its words shape as with
//! the whole font).
//!
//! The font chosen must allow it: one whose `OS/2` `fsType` restricts embedding or forbids
//! subsetting is passed over for the next.
//!
//! Role: write font (server)

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use crate::fallback::{self, Answer, Ask, FoundFace, MAX_ASKED};
use crate::fonts::LoadedFace;
use crate::ttf_subset;

/// The route, relative to the viewer; `<languages>/<characters>` follows ([`path`]).
pub const ROUTE: &str = "/api/font/";
/// Largest answer (bytes).
pub const MAX_ANSWER: usize = 16 << 20;
/// Largest face made for a script with layout tables (bytes).
const MAX_SHAPED: usize = 4 << 20;
/// Bytes of answers kept.
const MAX_KEPT: usize = 16 << 20;
/// Characters named for one face of an answer.
const MAX_NAMED: usize = 8192;
/// Languages read from a request.
const MAX_LANGUAGES: usize = 4;
/// The end of a request for bold text.
const BOLD: &str = "/bold";
const MAGIC: &[u8; 4] = b"BFA1";

/// The end of the route for `ask`: its languages joined by `,` (`-` for none), then its
/// characters in hexadecimal joined by `-` (`ja-JP,fr/58f2-4e0a`), and `/bold` for bold text.
pub fn path(ask: &Ask) -> String {
    let languages: Vec<&str> = ask
        .languages
        .iter()
        .map(String::as_str)
        .filter(|l| is_language(l))
        .take(MAX_LANGUAGES)
        .collect();
    let languages = if languages.is_empty() {
        "-".to_string()
    } else {
        languages.join(",")
    };
    let chars: Vec<String> = ask
        .chars
        .iter()
        .take(MAX_ASKED)
        .map(|c| format!("{:x}", u32::from(*c)))
        .collect();
    let bold = if ask.bold { BOLD } else { "" };
    format!("{languages}/{}{bold}", chars.join("-"))
}

fn is_language(l: &str) -> bool {
    (2..=35).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Reads [`path`] back; `None` for anything else (hostile input).
pub fn parse(rest: &str) -> Option<Ask> {
    let (languages, chars) = rest.split_once('/')?;
    let (chars, bold) = match chars.strip_suffix(BOLD) {
        Some(c) => (c, true),
        None => (chars, false),
    };
    let languages: Vec<String> = match languages {
        "-" => Vec::new(),
        l => l
            .split(',')
            .take(MAX_LANGUAGES + 1)
            .map(|l| is_language(l).then(|| l.to_string()))
            .collect::<Option<_>>()?,
    };
    let chars: BTreeSet<char> = chars
        .split('-')
        .take(MAX_ASKED + 1)
        .map(|h| {
            let hex = (1..=6).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit());
            hex.then(|| u32::from_str_radix(h, 16).ok().and_then(char::from_u32))?
                .filter(|c| !c.is_control())
        })
        .collect::<Option<_>>()?;
    (languages.len() <= MAX_LANGUAGES && chars.len() <= MAX_ASKED)
        .then(|| Ask::new(chars.into_iter().collect(), languages).for_bold(bold))
}

/// An answer as bytes: `BFA1`, then each face as its characters and its font, little endian:
/// `u32` count and `u32` each, `u32` length and the bytes.
pub fn encode(answer: &Answer) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let len = |n: usize| u32::try_from(n).unwrap_or(0).to_le_bytes();
    for (face, chars) in answer {
        out.extend_from_slice(&len(chars.len()));
        for c in chars {
            out.extend_from_slice(&u32::from(*c).to_le_bytes());
        }
        out.extend_from_slice(&len(face.data.len()));
        out.extend_from_slice(&face.data);
    }
    out
}

/// Reads [`encode`] back; `None` when it is not one.
pub fn decode(bytes: &[u8]) -> Option<Answer> {
    decode_for(bytes, false)
}

/// [`decode`] for an [`Ask::bold`]: its faces are named apart from the regular ones of the same
/// characters.
pub fn decode_for(bytes: &[u8], bold: bool) -> Option<Answer> {
    let of = if bold { "server, bold" } else { "server" };
    let mut rest = bytes.strip_prefix(MAGIC)?;
    let number = |rest: &mut &[u8]| -> Option<u32> {
        let (n, r) = rest.split_first_chunk::<4>()?;
        *rest = r;
        Some(u32::from_le_bytes(*n))
    };
    let mut out: Answer = Vec::new();
    while !rest.is_empty() {
        let count = number(&mut rest)? as usize;
        if count > MAX_NAMED {
            return None;
        }
        let chars: Vec<char> = (0..count)
            .map(|_| number(&mut rest).and_then(char::from_u32))
            .collect::<Option<_>>()?;
        let len = number(&mut rest)? as usize;
        let (font, r) = rest.split_at_checked(len)?;
        rest = r;
        // a face is named by its characters: another answer has others
        let name: String = chars.iter().collect();
        let face = FoundFace {
            name: format!("{of}: {name}"),
            data: Arc::new(font.to_vec()),
            index: 0,
        };
        out.push((Arc::new(face), chars));
    }
    Some(out)
}

/// An answer kept: the request it is for, and its bytes.
type Kept = (String, Arc<Vec<u8>>);

/// What a server answers [`ROUTE`] from: the fonts of its folders, then its system's, then the
/// faces it holds itself ([`FaceServer::with_last`]).
#[derive(Debug, Default)]
pub struct FaceServer {
    dirs: Vec<PathBuf>,
    system: bool,
    last: Vec<Arc<FoundFace>>,
    /// The latest answers, the most recently used last. Held while one is made, so one search
    /// runs at a time.
    kept: Mutex<VecDeque<Kept>>,
}

impl FaceServer {
    pub fn new(dirs: Vec<PathBuf>, system: bool) -> FaceServer {
        FaceServer {
            dirs,
            system,
            last: Vec::new(),
            kept: Mutex::default(),
        }
    }

    /// Faces for the characters no font file has, the best first: a server without any font still
    /// gives what they draw.
    #[must_use]
    pub fn with_last(mut self, faces: &[&'static [u8]]) -> FaceServer {
        self.last = faces
            .iter()
            .enumerate()
            .map(|(i, f)| {
                Arc::new(FoundFace {
                    name: format!("held {i}"),
                    data: Arc::new(f.to_vec()),
                    index: 0,
                })
            })
            .collect();
        self
    }

    /// The bytes answering the end of a request's path; `None` when it is malformed.
    pub fn answer(&self, rest: &str) -> Option<Arc<Vec<u8>>> {
        let ask = parse(rest)?;
        let key = path(&ask);
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = kept.iter().position(|(k, _)| *k == key) {
            let hit = kept.remove(i)?;
            let bytes = Arc::clone(&hit.1);
            kept.push_back(hit);
            return Some(bytes);
        }
        let mut found = fallback::search_for(&ask, &self.dirs, self.system, may_serve);
        for face in &self.last {
            let Some(loaded) = LoadedFace::new(Arc::clone(&face.data), face.index) else {
                continue;
            };
            let without = |c: &char| !found.iter().any(|(_, has)| has.contains(c));
            let has: Vec<char> = ask.chars.iter().copied().filter(without).collect();
            let has: Vec<char> = has
                .into_iter()
                .filter(|c| may_serve(face, *c) && loaded.draws(*c))
                .collect();
            if !has.is_empty() {
                found.push((Arc::clone(face), has));
            }
        }
        let mut left = MAX_ANSWER;
        let mut answer: Answer = Vec::new();
        for (face, chars) in found {
            let (shaped, plain): (Vec<char>, Vec<char>) = chars.into_iter().partition(|c| shapes(*c));
            for (chars, layout) in [(plain, false), (shaped, true)] {
                if chars.is_empty() {
                    continue;
                }
                if let Some((data, chars)) = made_for(&face, &chars, layout)
                    && data.len() <= left
                {
                    left -= data.len();
                    let face = FoundFace {
                        name: String::new(),
                        data: Arc::new(data),
                        index: 0,
                    };
                    answer.push((Arc::new(face), chars));
                }
            }
        }
        let bytes = Arc::new(encode(&answer));
        kept.push_back((key, Arc::clone(&bytes)));
        while kept.iter().map(|(k, b)| k.len() + b.len()).sum::<usize>() > MAX_KEPT && kept.len() > 1 {
            kept.pop_front();
        }
        Some(bytes)
    }
}

/// Whether the face may be sent in part, and can be made smaller.
fn may_serve(face: &FoundFace, c: char) -> bool {
    ttf_subset::info(&face.data, face.index)
        .is_some_and(|i| i.embeddable() && (i.glyf || (i.cff && !shapes(c))))
}

/// Whether one of `blocks` (first and last code points) has `c`.
fn within(blocks: &[(u32, u32)], c: u32) -> bool {
    blocks.iter().any(|(first, last)| (*first..=*last).contains(&c))
}

/// The blocks of the script of `c`, when its letters join, stack or reorder.
fn script_of(c: char) -> Option<&'static [(u32, u32)]> {
    const SCRIPTS: &[&[(u32, u32)]] = &[
        // Hebrew
        &[(0x0590, 0x05FF), (0xFB1D, 0xFB4F)],
        // Arabic
        &[
            (0x0600, 0x06FF),
            (0x0750, 0x077F),
            (0x0870, 0x08FF),
            (0xFB50, 0xFDFF),
            (0xFE70, 0xFEFE),
        ],
        &[(0x0700, 0x074F)],
        &[(0x0780, 0x07BF)],
        &[(0x07C0, 0x07FF)],
        // Devanagari, then the other scripts of India and Sri Lanka
        &[(0x0900, 0x097F), (0xA8E0, 0xA8FF)],
        &[(0x0980, 0x09FF)],
        &[(0x0A00, 0x0A7F)],
        &[(0x0A80, 0x0AFF)],
        &[(0x0B00, 0x0B7F)],
        &[(0x0B80, 0x0BFF)],
        &[(0x0C00, 0x0C7F)],
        &[(0x0C80, 0x0CFF)],
        &[(0x0D00, 0x0D7F)],
        &[(0x0D80, 0x0DFF)],
        // Thai, Lao, Tibetan, Myanmar, Khmer
        &[(0x0E00, 0x0E7F)],
        &[(0x0E80, 0x0EFF)],
        &[(0x0F00, 0x0FFF)],
        &[(0x1000, 0x109F), (0xA9E0, 0xA9FF), (0xAA60, 0xAA7F)],
        &[(0x1780, 0x17FF), (0x19E0, 0x19FF)],
    ];
    let c = u32::from(c);
    SCRIPTS.iter().copied().find(|s| within(s, c))
}

fn shapes(c: char) -> bool {
    script_of(c).is_some()
}

/// The font sent for `chars`, and the characters it is for: with `layout`, their whole scripts
/// with the layout tables (letters taken from two faces would not join); else theirs alone,
/// renumbered. `None` when it cannot be made or does not draw `chars`.
fn made_for(face: &FoundFace, chars: &[char], layout: bool) -> Option<(Vec<u8>, Vec<char>)> {
    let made = || {
        let made = if layout {
            script_font(face, chars)?
        } else {
            glyph_font(face, chars)?
        };
        // read back as the browser will: a page there cannot survive a font that panics it
        let read = LoadedFace::new(Arc::new(made), 0)?;
        read.read_outlines();
        if !chars.iter().all(|c| read.draws(*c)) {
            return None;
        }
        let mut named = chars.to_vec();
        if layout {
            let more = read.characters().into_iter().map(|(c, _)| c);
            named.extend(more.filter(|c| shapes(*c) && !chars.contains(c)));
            named.truncate(MAX_NAMED);
        }
        Some((read.bytes(), named))
    };
    catch_unwind(AssertUnwindSafe(made)).ok().flatten()
}

/// The glyphs of `chars` alone, renumbered (TrueType and CFF outlines).
fn glyph_font(face: &FoundFace, chars: &[char]) -> Option<Vec<u8>> {
    let loaded = LoadedFace::new(Arc::clone(&face.data), face.index)?;
    let mut remap = subsetter::GlyphRemapper::new();
    let map: BTreeMap<char, u16> = chars
        .iter()
        .map(|c| Some((*c, remap.remap(loaded.glyph(*c)?.0))))
        .collect::<Option<_>>()?;
    let small = subsetter::subset(&face.data, face.index, &remap).ok()?;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = ttf_subset::tables(&small, 0)?
        .into_iter()
        .map(|(t, b)| (t, b.to_vec()))
        .collect();
    tables.push((*b"cmap", ttf_subset::cmap(&map)));
    // the line metrics and the licence bits
    if let Some((t, b)) = ttf_subset::tables(&face.data, face.index)?
        .into_iter()
        .find(|(t, _)| t == b"OS/2")
    {
        tables.push((t, b.to_vec()));
    }
    let cff = tables.iter().any(|(t, _)| t == b"CFF ");
    let version = if cff {
        u32::from_be_bytes(*b"OTTO")
    } else {
        0x0001_0000
    };
    Some(ttf_subset::sfnt(version, tables))
}

/// The glyphs of the scripts of `chars`, at their own numbers, with the layout tables that name
/// them: those of the scripts' characters, and those no character has (joined, stacked and
/// reordered forms).
fn script_font(face: &FoundFace, chars: &[char]) -> Option<Vec<u8>> {
    let loaded = LoadedFace::new(Arc::clone(&face.data), face.index)?;
    let blocks: Vec<(u32, u32)> = chars
        .iter()
        .filter_map(|c| script_of(*c))
        .flatten()
        .copied()
        // the space, the dotted circle and the joiners a script's words hold
        .chain([(0x20, 0x20), (0xA0, 0xA0), (0x200B, 0x200F), (0x25CC, 0x25CC)])
        .collect();
    let mut map = BTreeMap::new();
    let mut others = BTreeSet::new();
    for (c, g) in loaded.characters() {
        if within(&blocks, u32::from(c)) {
            map.insert(c, g);
        } else {
            others.insert(g);
        }
    }
    let wanted: BTreeSet<u16> = map.values().copied().collect();
    let count = ttf_subset::info(&face.data, face.index)?.num_glyphs;
    let keep: BTreeSet<u16> = (0..count)
        .filter(|g| wanted.contains(g) || !others.contains(g))
        .collect();
    let small = ttf_subset::subset(&face.data, face.index, &keep)?;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = ttf_subset::tables(&small, 0)?
        .into_iter()
        .filter(|(t, _)| t != b"cmap")
        .map(|(t, b)| (t, b.to_vec()))
        .collect();
    tables.push((*b"cmap", ttf_subset::cmap(&map)));
    for (t, b) in ttf_subset::tables(&face.data, face.index)? {
        if matches!(&t, b"GSUB" | b"GPOS" | b"GDEF" | b"kern") {
            tables.push((t, b.to_vec()));
        }
    }
    let font = ttf_subset::sfnt(0x0001_0000, tables);
    (font.len() <= MAX_SHAPED).then_some(font)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fallback::stand_in;
    use crate::tempdir::TempDir;

    const ZHONG: char = '\u{4e2d}';
    const WEN: char = '\u{6587}';
    const ALEF: char = '\u{627}';
    const BEH: char = '\u{628}';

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

        fn server(&self) -> FaceServer {
            FaceServer::new(vec![self.path.clone()], false)
        }
    }

    fn ask(chars: &[char]) -> String {
        path(&Ask::new(chars.to_vec(), vec!["ja-JP".into()]))
    }

    #[test]
    fn a_request_names_characters_and_languages_only() {
        let a = Ask::new(vec![ZHONG, WEN], vec!["ja-JP".into(), "fr".into()]);
        assert_eq!(parse(&path(&a)), Some(a.clone()));
        let bold = a.for_bold(true);
        assert_eq!(parse(&path(&bold)), Some(bold));
        let none = Ask::new(vec![ZHONG], Vec::new());
        assert_eq!(parse(&path(&none)), Some(none));
        let many = vec!["4e2d"; MAX_ASKED + 1].join("-");
        for bad in [
            "",
            "-",
            "-/",
            "/4e2d",
            "-/4e2d/",
            "-/../4e2d",
            "../4e2d",
            "..%2f/4e2d",
            "ja/yu.ttf",
            "C:/4e2d",
            "-/d800",
            "-/110000",
            "-/0",
            "-/bold",
            "-/4e2d/bold/bold",
            "-/4e2d/../bold",
            "-/+4e2d",
            "-/4e2d--6587",
            "ja,,fr/4e2d",
            "a,b,c,d,e/4e2d",
            "aa,bb,cc,dd,ee/4e2d",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert!(parse(&format!("-/{many}")).is_none_or(|a| a.chars.len() <= MAX_ASKED));
    }

    #[test]
    fn an_answer_has_the_characters_asked_and_no_other() {
        let font = stand_in("Yu Gothic UI", &[ZHONG, WEN, '\u{4e00}'], 'W').unwrap();
        let dir = Dir::new("subset", &[("yu.ttf", font.clone())]);
        let server = dir.server();
        let bytes = server.answer(&ask(&[ZHONG, WEN])).unwrap();
        assert!(bytes.len() < font.len() / 4, "{} of {}", bytes.len(), font.len());
        let answer = decode(&bytes).unwrap();
        let [(face, chars)] = answer.as_slice() else {
            panic!("one face, not {answer:?}");
        };
        assert_eq!(chars, &[ZHONG, WEN]);
        assert!(!face.name.contains("yu.ttf"), "no path is told: {}", face.name);
        let read = LoadedFace::new(Arc::clone(&face.data), 0).unwrap();
        assert!(read.draws(ZHONG) && read.draws(WEN));
        let mapped: Vec<char> = read.characters().into_iter().map(|(c, _)| c).collect();
        assert_eq!(mapped, [ZHONG, WEN]);
        // the glyph is the font's own: as wide as before
        let whole = LoadedFace::new(Arc::new(font), 0).unwrap();
        assert_eq!(read.glyph(ZHONG).unwrap().1, whole.glyph(ZHONG).unwrap().1);
        // the same request again is answered from memory
        assert!(Arc::ptr_eq(&bytes, &server.answer(&ask(&[ZHONG, WEN])).unwrap()));
        assert_eq!(
            decode(&server.answer(&ask(&['\u{e81}'])).unwrap()).unwrap().len(),
            0
        );
        assert!(server.answer("../../secret").is_none());
    }

    /// The faces a server holds itself serve what its font files lack, and only that.
    #[test]
    fn a_servers_own_faces_come_after_its_files() {
        let held: &'static [u8] = stand_in("Held", &[ZHONG, WEN], 'W').unwrap().leak();
        let dir = Dir::new(
            "held",
            &[("yu.ttf", stand_in("Yu Gothic UI", &[ZHONG], 'W').unwrap())],
        );
        let given = |server: FaceServer| -> Vec<Vec<char>> {
            let bytes = server.answer(&ask(&[ZHONG, WEN])).unwrap();
            decode(&bytes).unwrap().into_iter().map(|(_, c)| c).collect()
        };
        assert_eq!(given(dir.server()), [[ZHONG]]);
        assert_eq!(given(dir.server().with_last(&[held])), [[ZHONG], [WEN]]);
        assert_eq!(
            given(FaceServer::new(Vec::new(), false).with_last(&[held])),
            [[ZHONG, WEN]]
        );
    }

    #[test]
    fn a_joining_script_comes_whole_in_one_face() {
        let font = stand_in("Segoe UI", &[ALEF, BEH, ZHONG], 'W').unwrap();
        let dir = Dir::new("script", &[("segoe.ttf", font)]);
        let answer = decode(&dir.server().answer(&ask(&[ALEF])).unwrap()).unwrap();
        let [(face, chars)] = answer.as_slice() else {
            panic!("one face, not {answer:?}");
        };
        assert_eq!(chars, &[ALEF, BEH]);
        let read = LoadedFace::new(Arc::clone(&face.data), 0).unwrap();
        assert!(read.draws(ALEF) && read.draws(BEH) && !read.draws(ZHONG));
        // the letters that came along are not asked for again
        let faces = fallback::Fallback::new();
        assert!(faces.face(ALEF, false).is_none());
        let asked = faces.take().unwrap();
        faces.provide(&asked, answer);
        assert!(faces.face(BEH, false).is_some());
        assert!(faces.take().is_none());
    }

    #[test]
    fn a_font_whose_licence_forbids_it_is_not_sent() {
        let restricted = |family: &str| {
            let mut font = stand_in(family, &[ZHONG], 'W').unwrap();
            let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
            let at = (0..count)
                .map(|i| 12 + 16 * i)
                .find(|r| &font[*r..r + 4] == b"OS/2")
                .map(|r| u32::from_be_bytes([font[r + 8], font[r + 9], font[r + 10], font[r + 11]]))
                .unwrap() as usize;
            font[at + 8..at + 10].copy_from_slice(&2u16.to_be_bytes());
            font
        };
        let dir = Dir::new("restricted", &[("yu.ttf", restricted("Yu Gothic UI"))]);
        assert!(
            decode(&dir.server().answer(&ask(&[ZHONG])).unwrap())
                .unwrap()
                .is_empty()
        );
        // the next face of the language is sent instead
        let open = stand_in("Meiryo", &[ZHONG], 'W').unwrap();
        let dir = Dir::new(
            "next",
            &[("yu.ttf", restricted("Yu Gothic UI")), ("meiryo.ttf", open)],
        );
        assert_eq!(
            decode(&dir.server().answer(&ask(&[ZHONG])).unwrap())
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn answers_cut_short_are_refused() {
        let face = FoundFace {
            name: String::new(),
            data: Arc::new(vec![7; 9]),
            index: 0,
        };
        let bytes = encode(&vec![(Arc::new(face), vec![ZHONG, WEN])]);
        assert_eq!(decode(&bytes).unwrap()[0].0.data.len(), 9);
        for n in (0..bytes.len()).filter(|n| *n != MAGIC.len()) {
            assert!(decode(&bytes[..n]).is_none(), "{n}");
        }
        // a count of characters past the bound
        assert!(decode(b"BFA1\xff\xff\xff\xff").is_none());
    }
}
