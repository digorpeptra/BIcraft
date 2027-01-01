//! The towns of the maps, and which continent each country is of: Natural Earth's 1:10m populated
//! places and countries (public domain), packed by `cargo xtask geo-bundle --places` into
//! `geo/ne_10m_places.bin` (format in xtask/src/geo_places.rs, provenance in
//! geo/SOURCE-places.txt, docs/formats/maps.md "Towns and continents").
//!
//! [`cities_named`] finds the towns of a name; [`crate::places`] settles which one is meant. The
//! browser app asks its server for them when a map first needs them (`bicraft_parts`); until then,
//! and with a damaged asset, there are none.
//!
//! Role: parse map-visual

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::geo::{Reader, fold};
use crate::geonames::smaller;

/// A populated place.
#[derive(Debug, Clone, PartialEq)]
pub struct City {
    pub name: String,
    /// Its other names: ASCII, former, English, French, German, Spanish, Portuguese and, for the
    /// larger ones, Japanese and Chinese.
    pub names: Vec<String>,
    /// The country's code (`FRA`), as [`crate::regions::Nation::adm0`].
    pub adm0: String,
    /// The state, province or region.
    pub adm1: String,
    pub lon: f64,
    pub lat: f64,
    /// Natural Earth's `scalerank` (0: shown at the smallest scales).
    pub rank: u8,
    /// A national capital.
    pub capital: bool,
    /// In thousands, rounded up.
    pub pop: u32,
}

/// The towns and the countries' continents.
#[derive(Debug, Default)]
pub struct Towns {
    pub cities: Vec<City>,
    /// By the country's code, from 1 ([`crate::continents`]).
    continents: HashMap<String, u8>,
    named: HashMap<String, Vec<usize>>,
}

impl Towns {
    /// The continent of country `adm0`, 0 when it is not known.
    pub fn continent(&self, adm0: &str) -> u8 {
        self.continents.get(adm0).copied().unwrap_or(0)
    }

    /// The towns of each name as it is matched, the most populous first.
    pub(crate) fn keys(&self) -> &HashMap<String, Vec<usize>> {
        &self.named
    }
}

fn decode(b: &[u8]) -> Option<Towns> {
    let mut r = Reader::new(b);
    if r.bytes(8)? != b"BCPLC\x01\0\0" {
        return None;
    }
    let mut out = Towns::default();
    for _ in 0..r.u16()? {
        let adm0 = r.str()?;
        out.continents.insert(adm0.clone(), r.u8()?);
        for _ in 0..r.u16()? {
            let adm1 = r.str()?;
            for _ in 0..r.u16()? {
                let name = r.str()?;
                let mut names = Vec::new();
                for _ in 0..r.u8()? {
                    names.push(r.str()?);
                }
                let (lon, lat) = (r.i16()?, r.i16()?);
                let rank = r.u8()?;
                out.cities.push(City {
                    name,
                    names,
                    adm0: adm0.clone(),
                    adm1: adm1.clone(),
                    lon,
                    lat,
                    rank: rank & 0x7f,
                    capital: rank & 0x80 != 0,
                    pop: u32::try_from(r.var()?).ok()?,
                });
            }
        }
    }
    Some(out)
}

/// Names the towns, the smaller ones of [`crate::geonames`] after them.
fn joined(mut out: Towns, smaller: &[City]) -> Towns {
    out.cities.extend_from_slice(smaller);
    for (i, c) in out.cities.iter().enumerate() {
        for k in std::iter::once(&c.name).chain(&c.names) {
            let k = fold(k);
            if !k.is_empty() {
                let v = out.named.entry(k).or_default();
                if v.last() != Some(&i) {
                    v.push(i);
                }
            }
        }
    }
    let cities = &out.cities;
    for v in out.named.values_mut() {
        v.sort_by_key(|&i| std::cmp::Reverse(cities.get(i).map_or(0, |c| c.pop)));
    }
    out
}

/// The bundled towns.
pub fn towns() -> &'static Towns {
    static ALL: OnceLock<Towns> = OnceLock::new();
    static NONE: OnceLock<Towns> = OnceLock::new();
    if let Some(t) = ALL.get() {
        return t;
    }
    static FEW: OnceLock<Towns> = OnceLock::new();
    let Some(b) = bicraft_parts::embedded!(
        bicraft_parts::PLACES,
        include_bytes!("../geo/ne_10m_places.bin").as_slice()
    ) else {
        return NONE.get_or_init(Towns::default);
    };
    let largest = || decode(b).unwrap_or_default();
    match smaller() {
        Some(s) => ALL.get_or_init(|| joined(largest(), s)),
        // (the browser: the towns that have come, until the smaller ones have)
        None => FEW.get_or_init(|| joined(largest(), &[])),
    }
}

/// The towns one of whose names is `key`, the most populous first.
pub fn cities_named(key: &str) -> &'static [usize] {
    let (named, key) = (&towns().named, fold(key));
    named
        .get(&key)
        .or_else(|| named.get(key.strip_suffix('市')?))
        .map_or(&[], Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    static ASSET: &[u8] = include_bytes!("../geo/ne_10m_places.bin");

    fn first(key: &str) -> &'static City {
        &towns().cities[cities_named(key)[0]]
    }

    #[test]
    fn small_towns_and_names_in_other_languages_are_found() {
        // the last two are too small for Natural Earth's 1:50m list
        for (key, adm0, lon, lat) in [
            ("Paris", "FRA", 2.35, 48.86),
            ("Amiens", "FRA", 2.3, 49.9),
            ("Springfield", "USA", -93.3, 37.2),
        ] {
            let c = &towns().cities[*cities_named(key)
                .iter()
                .find(|i| (towns().cities[**i].lon - lon).abs() < 0.1)
                .unwrap()];
            assert_eq!(c.adm0, adm0, "{key}");
            assert!((c.lat - lat).abs() < 0.1, "{key}: {}", c.lat);
        }
        for (key, name) in [
            ("Londres", "London"),
            ("Mailand", "Milan"),
            ("  münchen ", "Munich"),
            ("Pékin", "Beijing"),
            ("東京", "Tokyo"),
            ("京都市", "Kyoto"),
        ] {
            assert_eq!(first(key).name, name, "{key}");
        }
        assert!(first("Tokyo").capital && !first("Milan").capital);
        assert!(cities_named("North").is_empty() && cities_named("").is_empty());
    }

    #[test]
    fn every_region_country_has_its_continent() {
        let without: Vec<&str> = crate::regions::regions()
            .nations
            .iter()
            .filter(|n| towns().continent(&n.adm0) == 0)
            .map(|n| n.adm0.as_str())
            .collect();
        assert!(without.is_empty(), "{without:?}");
    }

    #[test]
    fn a_damaged_asset_yields_nothing() {
        for n in [0, 9, 100, 10_000, ASSET.len() - 1] {
            assert!(decode(&ASSET[..n]).is_none(), "{n}");
        }
        for step in [7, 1009] {
            let mut bad = ASSET.to_vec();
            for b in bad.iter_mut().skip(10).step_by(step) {
                *b ^= 0x55;
            }
            let _ = decode(&bad);
        }
    }
}
