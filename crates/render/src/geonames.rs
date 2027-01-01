//! The smaller towns and the postal codes of the maps: GeoNames' (CC BY 4.0), packed by
//! `cargo xtask geo-bundle --geonames` into `geo/geonames.bin` (format in xtask/src/geo_names.rs,
//! provenance in geo/SOURCE-geonames.txt, docs/formats/maps.md "Smaller towns and postal codes").
//!
//! The towns are given to [`crate::towns`], which has them after Natural Earth's;
//! [`postals_named`] finds the places of a postal code. The browser app asks its server for the
//! file as it does for the towns; without it, or with a damaged one, there are only Natural
//! Earth's.
//!
//! Role: parse map-visual

use std::sync::OnceLock;

use crate::geo::Reader;
use crate::towns::City;

/// A postal code of one country.
#[derive(Debug, Clone, PartialEq)]
pub struct Postal {
    /// Its letters and figures alone (`SW1A`).
    pub code: String,
    /// Its block ([`Postals::blocks`]).
    pub block: usize,
    pub lon: f64,
    pub lat: f64,
}

/// The codes of a country, or of a land it draws with it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    /// The country's code (`FRA`), as [`crate::regions::Nation::adm0`].
    pub adm0: String,
    /// The length of a whole code when only its start is known; 0: any.
    pub whole: usize,
    /// How much of a whole code is known; with `whole` 0, what a longer code may end with.
    pub kept: usize,
    /// Its first code in [`Postals::all`], and how many it has.
    pub first: usize,
    pub count: usize,
    /// The length of its codes, when all are of one length and made of figures.
    pub figures: usize,
}

#[derive(Debug, Default)]
pub struct Postals {
    /// Block after block, each in order.
    pub all: Vec<Postal>,
    pub(crate) blocks: Vec<Block>,
}

#[derive(Debug, Default)]
struct GeoNames {
    cities: Vec<City>,
    postals: Postals,
}

fn decode(b: &[u8]) -> Option<GeoNames> {
    let mut r = Reader::new(b);
    if r.bytes(8)? != b"BCGEO\x01\0\0" {
        return None;
    }
    let mut out = GeoNames::default();
    let hundredth = |v: i32| f64::from(v) / 100.0;
    for _ in 0..r.u16()? {
        let adm0 = r.str()?;
        for _ in 0..r.u16()? {
            let adm1 = r.str()?;
            let mut at = (0i32, 0i32);
            for _ in 0..r.u16()? {
                let (name, plain) = (r.str()?, r.str()?);
                at = (at.0.checked_add(r.var()?)?, at.1.checked_add(r.var()?)?);
                out.cities.push(City {
                    name,
                    names: if plain.is_empty() { Vec::new() } else { vec![plain] },
                    adm0: adm0.clone(),
                    adm1: adm1.clone(),
                    lon: hundredth(at.0),
                    lat: hundredth(at.1),
                    rank: SMALLER,
                    capital: false,
                    pop: u32::try_from(r.var()?).ok()?,
                });
            }
        }
    }
    let p = &mut out.postals;
    for block in 0..r.u16()? {
        let adm0 = r.str()?;
        let (whole, kept) = (usize::from(r.u8()?), usize::from(r.u8()?));
        let first = p.all.len();
        let (mut code, mut at) = (String::new(), (0i32, 0i32));
        for _ in 0..r.u16()? {
            let shared = usize::from(r.u8()?);
            code = code.get(..shared)?.to_string() + &r.str()?;
            at = (at.0.checked_add(r.var()?)?, at.1.checked_add(r.var()?)?);
            p.all.push(Postal {
                code: code.clone(),
                block,
                lon: hundredth(at.0),
                lat: hundredth(at.1),
            });
        }
        let of = p.all.get(first..).unwrap_or_default();
        let length = of.first().map_or(0, |c| c.code.len());
        let same = |c: &Postal| c.code.len() == length && c.code.bytes().all(|b| b.is_ascii_digit());
        p.blocks.push(Block {
            adm0,
            whole,
            kept,
            first,
            count: of.len(),
            figures: if whole == 0 && of.iter().all(same) {
                length
            } else {
                0
            },
        });
    }
    Some(out)
}

/// The rank of GeoNames' towns, past Natural Earth's (`scalerank`, 0 to 10): drawn from nearby only.
pub(crate) const SMALLER: u8 = 20;

/// The file, once it is here.
fn all() -> Option<&'static GeoNames> {
    static ALL: OnceLock<GeoNames> = OnceLock::new();
    if let Some(t) = ALL.get() {
        return Some(t);
    }
    let b = bicraft_parts::embedded!(
        bicraft_parts::GEONAMES,
        include_bytes!("../geo/geonames.bin").as_slice()
    )?;
    Some(ALL.get_or_init(|| decode(b).unwrap_or_default()))
}

/// The towns Natural Earth does not have, and whether they have come.
pub(crate) fn smaller() -> Option<&'static [City]> {
    all().map(|g| g.cities.as_slice())
}

/// The postal codes.
pub fn postals() -> &'static Postals {
    static NONE: OnceLock<Postals> = OnceLock::new();
    all().map_or_else(|| NONE.get_or_init(Postals::default), |g| &g.postals)
}

/// Longest text read as a postal code.
const LONGEST: usize = 12;

/// A text as postal codes are matched: its letters and figures, in capitals. `None`: no postal code.
fn key(text: &str) -> Option<String> {
    let mut out = String::new();
    for c in text.trim().chars() {
        match c {
            ' ' | '-' | '.' | '\u{a0}' | '\u{202f}' | '\u{2011}' => {}
            c if c.is_ascii_alphanumeric() && out.len() < LONGEST => out.push(c.to_ascii_uppercase()),
            _ => return None,
        }
    }
    out.bytes().any(|b| b.is_ascii_digit()).then_some(out)
}

/// The postal codes `text` may be, block after block; `bare`: of a column of postal codes, whose
/// first zeros a number has lost (`1000` for `01000`).
pub(crate) fn postals_named(text: &str, bare: bool) -> Vec<usize> {
    let p = postals();
    let Some(k) = key(text) else {
        return Vec::new();
    };
    let found = named(p, &k, bare);
    if !found.is_empty() {
        return found;
    }
    // `F-75001`, `CH-8000`: the letters of a country, then its code
    let figures = k.trim_start_matches(|c: char| c.is_ascii_uppercase());
    if (1..=2).contains(&(k.len() - figures.len())) && figures.len() >= 4 {
        let found = named(p, figures, false);
        if !found.is_empty() {
            return found;
        }
    }
    // `75001 Paris`: the code, then the town
    match text.trim().split_once(' ') {
        Some((first, rest)) if first.len() >= 4 && !rest.bytes().any(|b| b.is_ascii_digit()) => {
            key(first).map(|k| named(p, &k, false)).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

fn named(p: &Postals, k: &str, bare: bool) -> Vec<usize> {
    let find = |b: &Block, k: &str| {
        let of = p.all.get(b.first..b.first.checked_add(b.count)?)?;
        of.binary_search_by(|c| c.code.as_str().cmp(k))
            .ok()
            .map(|i| b.first + i)
    };
    let figures = k.bytes().all(|b| b.is_ascii_digit());
    p.blocks
        .iter()
        .filter_map(|b| {
            let start = match b.whole {
                // (the second half of a British code: a figure and two letters)
                0 if b.kept > 0 => k.len().checked_sub(b.kept).filter(|n| {
                    let end = k.as_bytes().get(*n..).unwrap_or_default();
                    *n >= 2
                        && matches!(end, [f, rest @ ..] if f.is_ascii_digit()
                            && rest.iter().all(u8::is_ascii_uppercase))
                }),
                n if n > 0 && k.len() == n => Some(b.kept),
                _ => None,
            };
            find(b, k).or_else(|| find(b, k.get(..start?)?)).or_else(|| {
                (bare && figures && k.len() + 1 == b.figures).then(|| find(b, &format!("0{k}")))?
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named_in(text: &str, bare: bool) -> Vec<(&'static str, &'static str)> {
        let p = postals();
        postals_named(text, bare)
            .into_iter()
            .map(|i| (p.blocks[p.all[i].block].adm0.as_str(), p.all[i].code.as_str()))
            .collect()
    }

    #[test]
    fn a_code_is_found_however_it_is_written() {
        for text in ["75001", " 75 001 ", "F-75001", "FR-75001", "75001 Paris"] {
            assert!(named_in(text, false).contains(&("FRA", "75001")), "{text}");
        }
        assert_eq!(named_in("SW1A 1AA", false), [("GBR", "SW1A")]);
        assert_eq!(named_in("sw1a", false), [("GBR", "SW1A")]);
        assert_eq!(named_in("K1A 0B1", false), [("CAN", "K1A")]);
        assert_eq!(named_in("1012 LG", false), [("NLD", "1012")]);
        assert!(named_in("1000-205", false).contains(&("PRT", "1000")));
        assert!(named_in("L-1111", false).contains(&("LUX", "1111")));
        // (a zero lost by a number, in a column of postal codes alone)
        assert!(named_in("1000", true).contains(&("FRA", "01000")));
        assert!(!named_in("1000", false).contains(&("FRA", "01000")));
        // a French code is not the start of a longer one of the Netherlands
        assert!(!named_in("10120", false).iter().any(|c| c.0 == "NLD"));
        for no in ["", "Paris", "99999999999999", "75001, Paris", "Paris 75001"] {
            assert!(named_in(no, true).is_empty(), "{no}");
        }
    }

    #[test]
    fn a_damaged_file_gives_nothing_and_ends_no_program() {
        let b = include_bytes!("../geo/geonames.bin");
        for cut in [0, 7, 8, 9, 100, 5_000, b.len() / 2, b.len() - 1] {
            assert!(decode(&b[..cut]).is_none(), "{cut}");
        }
        let mut bad = b[..50_000].to_vec();
        for i in (8..bad.len()).step_by(97) {
            bad[i] ^= 0x5a;
            let _ = decode(&bad);
        }
    }
}
