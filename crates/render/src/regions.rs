//! The regions and states of the maps, and every country's names in the interface's languages:
//! Natural Earth's 1:10m admin-1 areas (public domain), packed by `cargo xtask geo-bundle
//! --regions` into `geo/ne_10m_regions.bin` (format in xtask/src/geo_regions.rs, provenance in
//! geo/SOURCE-regions.txt, docs/formats/maps.md "Regions and states").
//!
//! The browser app asks its server for them when a map first needs them (`bicraft_parts`): until
//! then [`regions`] gives the 1:110m countries only. A damaged asset does the same.
//!
//! Role: parse map-visual

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::geo::{self, Bounds, Reader, bounds_of, fold};

/// A country, with or without an outline at 1:110m (Singapore has none).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Nation {
    /// Natural Earth's own code (`FRA`), which its places and regions use.
    pub adm0: String,
    /// ISO 3166-1 codes, empty when it has none.
    pub iso2: String,
    pub iso3: String,
    /// The English and the French name.
    pub name: String,
    pub name_fr: String,
    /// Its other names: long and formal, German, Spanish, Japanese, Portuguese, Chinese.
    pub names: Vec<String>,
    /// Where a bubble of the country goes (longitude, latitude).
    pub label: (f64, f64),
}

impl Nation {
    fn keys(&self) -> impl Iterator<Item = &String> {
        [&self.iso2, &self.iso3, &self.name, &self.name_fr]
            .into_iter()
            .chain(&self.names)
            .filter(|s| !s.is_empty())
    }

    /// Its outline at 1:110m, an index of [`geo::countries`].
    pub fn outline(&self) -> Option<usize> {
        if !self.iso3.is_empty() {
            return geo::countries().iter().position(|c| c.iso3 == self.iso3);
        }
        geo::countries()
            .iter()
            .position(|c| c.iso3.is_empty() && (c.name == self.name || self.names.contains(&c.name)))
    }

    /// Its outline at 1:50m, an index of [`geo::basemap`]'s countries.
    pub fn area(&self) -> Option<usize> {
        geo::basemap().countries.iter().position(|a| {
            if self.iso3.is_empty() {
                a.iso3 == self.adm0 || a.admin == self.name || self.names.contains(&a.admin)
            } else {
                a.iso3 == self.iso3
            }
        })
    }

    /// The bounds of its main land.
    pub fn bounds(&self) -> Option<Bounds> {
        if let Some(c) = self.outline().and_then(|i| geo::countries().get(i)) {
            return c.main_bounds();
        }
        let a = self.area().and_then(|i| geo::basemap().countries.get(i))?;
        a.bounds.iter().copied().max_by(|a, b| {
            let size = |r: &Bounds| (r.2 - r.0) * (r.3 - r.1);
            size(a).total_cmp(&size(b))
        })
    }
}

/// A region, state, province, county…
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    /// ISO 3166-2 code (`US-TX`), empty when it has none.
    pub iso: String,
    /// Its country, an index of [`Regions::nations`].
    pub nation: usize,
    /// 1: a region that groups those of level 2 (Bretagne, Scotland); 2: the others.
    pub level: u8,
    /// The local, the English and the French name.
    pub name: String,
    pub name_en: String,
    pub name_fr: String,
    pub names: Vec<String>,
    /// Abbreviations (`TX`, `Tex.`).
    pub codes: Vec<String>,
    /// Where its bubble goes (longitude, latitude).
    pub label: (f64, f64),
    /// Each ring as numbers of [`Regions`]' borders (`!n`: border n backwards).
    rings: Vec<Vec<i32>>,
}

impl Region {
    /// Its rings, each as the borders ([`Regions::border`]) that make it, and whether each is
    /// followed backwards.
    pub fn borders(&self) -> impl Iterator<Item = Vec<(usize, bool)>> {
        self.rings.iter().map(|ring| {
            ring.iter()
                .filter_map(|&a| Some((usize::try_from(if a < 0 { !a } else { a }).ok()?, a < 0)))
                .collect()
        })
    }
}

/// The regions, their countries and the borders they share.
#[derive(Debug, Default)]
pub struct Regions {
    pub nations: Vec<Nation>,
    pub regions: Vec<Region>,
    borders: Vec<Vec<(f64, f64)>>,
    nation_named: HashMap<String, usize>,
    named: HashMap<String, Vec<usize>>,
    coded: HashMap<String, Vec<usize>>,
    iso: HashMap<String, usize>,
}

/// Adds region `i` under `key`, as names are matched.
fn index(m: &mut HashMap<String, Vec<usize>>, key: &str, i: usize) {
    let k = fold(key);
    if !k.is_empty() {
        let v = m.entry(k).or_default();
        if v.last() != Some(&i) {
            v.push(i);
        }
    }
}

/// A Japanese or Chinese name without its kind of region (`テキサス州`: `テキサス`).
fn bare(name: &str) -> Option<&str> {
    let short = name.strip_suffix(['州', '省', '県', '县', '市', '都', '府', '区', '區'])?;
    (short.chars().count() > 1).then_some(short)
}

impl Regions {
    fn indexed(nations: Vec<Nation>, regions: Vec<Region>, borders: Vec<Vec<(f64, f64)>>) -> Regions {
        let mut nation_named = HashMap::new();
        // the countries with a code of their own first: Congo before a dependency of that name
        for own in [true, false] {
            for (i, n) in nations
                .iter()
                .enumerate()
                .filter(|(_, n)| n.iso3.is_empty() != own)
            {
                for k in n.keys() {
                    nation_named.entry(fold(k)).or_insert(i);
                }
            }
        }
        let mut named: HashMap<String, Vec<usize>> = HashMap::new();
        let mut coded: HashMap<String, Vec<usize>> = HashMap::new();
        let mut iso = HashMap::new();
        for (i, r) in regions.iter().enumerate() {
            let all = [&r.name, &r.name_en, &r.name_fr].into_iter().chain(&r.names);
            for k in all.flat_map(|n| [Some(n.as_str()), bare(n)]).flatten() {
                index(&mut named, k, i);
            }
            for k in &r.codes {
                index(&mut coded, k, i);
            }
            if let Some((_, code)) = r.iso.split_once('-') {
                iso.insert(fold(&r.iso), i);
                // `NSW` as well as Natural Earth's own abbreviation
                if code.chars().all(char::is_alphabetic) {
                    index(&mut coded, code, i);
                }
            }
        }
        Regions {
            nations,
            regions,
            borders,
            nation_named,
            named,
            coded,
            iso,
        }
    }

    /// The country named or coded `key` (an index of `nations`).
    pub fn nation(&self, key: &str) -> Option<usize> {
        self.nation_named.get(&fold(key)).copied()
    }

    /// The regions named `key` in any country, or whose ISO 3166-2 code it is.
    pub fn named(&self, key: &str) -> Vec<usize> {
        let k = fold(key);
        if let Some(i) = self.iso.get(&k) {
            return vec![*i];
        }
        self.named.get(&k).cloned().unwrap_or_default()
    }

    /// The regions whose abbreviation is `key`.
    pub fn coded(&self, key: &str) -> &[usize] {
        self.coded.get(&fold(key)).map_or(&[], Vec::as_slice)
    }

    /// The region of country `nation` whose code there is `key` (`75` in France: `FR-75`).
    pub fn local_code(&self, nation: usize, key: &str) -> Option<usize> {
        let iso2 = &self.nations.get(nation)?.iso2;
        if iso2.is_empty() {
            return None;
        }
        self.iso.get(&fold(&format!("{iso2}-{}", key.trim()))).copied()
    }

    /// The keys as they are matched: the countries' names and codes, the regions' names, their
    /// abbreviations and their ISO 3166-2 codes.
    #[allow(clippy::type_complexity)]
    pub(crate) fn keys(
        &self,
    ) -> (
        &HashMap<String, usize>,
        &HashMap<String, Vec<usize>>,
        &HashMap<String, Vec<usize>>,
        &HashMap<String, usize>,
    ) {
        (&self.nation_named, &self.named, &self.coded, &self.iso)
    }

    /// The borders' points.
    pub(crate) fn all_borders(&self) -> &[Vec<(f64, f64)>] {
        &self.borders
    }

    /// The points of border `n` (longitude, latitude).
    pub fn border(&self, n: usize) -> Option<&[(f64, f64)]> {
        self.borders.get(n).map(Vec::as_slice)
    }

    /// The rings of region `i` (longitude, latitude), not closed.
    pub fn rings(&self, i: usize) -> Vec<Vec<(f64, f64)>> {
        let Some(r) = self.regions.get(i) else {
            return Vec::new();
        };
        r.borders()
            .map(|ring| {
                let mut out: Vec<(f64, f64)> = Vec::new();
                for (n, back) in ring {
                    let Some(pts) = self.border(n) else {
                        continue;
                    };
                    // a border starts where the one before ends
                    out.pop();
                    if back {
                        out.extend(pts.iter().rev());
                    } else {
                        out.extend(pts);
                    }
                }
                if out.len() > 1 && out.first() == out.last() {
                    out.pop();
                }
                out
            })
            .collect()
    }

    /// The polygons of region `i`: the number of the outer ring (of [`Regions::rings`]), then
    /// those of its holes (Berlin's in Brandenburg).
    pub fn polygons(&self, i: usize) -> Vec<Vec<usize>> {
        let rings = self.rings(i);
        // twice the area, its sign the way round: holes go the other way than the outer rings
        let turn = |r: &[(f64, f64)]| -> f64 {
            r.iter()
                .zip(r.iter().cycle().skip(1))
                .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
                .sum()
        };
        let turns: Vec<f64> = rings.iter().map(|r| turn(r)).collect();
        let way = turns
            .iter()
            .copied()
            .max_by(|a, b| a.abs().total_cmp(&b.abs()))
            .unwrap_or(0.0);
        let (outer, holes): (Vec<usize>, Vec<usize>) =
            (0..rings.len()).partition(|n| turns.get(*n).is_some_and(|t| t * way >= 0.0));
        let mut out: Vec<Vec<usize>> = outer.into_iter().map(|n| vec![n]).collect();
        for h in holes {
            let point = rings.get(h).and_then(|r| r.first()).copied();
            let holds = |p: &&mut Vec<usize>| {
                let ring = p.first().and_then(|n| rings.get(*n));
                ring.zip(point)
                    .is_some_and(|(r, (x, y))| crosses(std::slice::from_ref(r), x, y))
            };
            if let Some(p) = out.iter_mut().find(holds) {
                p.push(h);
            }
        }
        out
    }

    /// The bounds of region `i`'s largest part.
    pub fn bounds(&self, i: usize) -> Option<Bounds> {
        self.rings(i)
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| bounds_of(r))
            .max_by(|a, b| {
                let size = |r: &Bounds| (r.2 - r.0) * (r.3 - r.1);
                size(a).total_cmp(&size(b))
            })
    }

    /// Whether the place at (`lon`, `lat`) is in region `i`, or by its coast (borders are
    /// simplified: up to 0.05° outside).
    pub fn contains(&self, i: usize, (lon, lat): (f64, f64)) -> bool {
        let rings = self.rings(i);
        [(0.0, 0.0), (0.05, 0.0), (-0.05, 0.0), (0.0, 0.05), (0.0, -0.05)]
            .iter()
            .any(|(dx, dy)| crosses(&rings, lon + dx, lat + dy))
    }

    /// The regions of the same country and level as `i`, itself included.
    pub fn siblings(&self, nation: usize, level: u8) -> impl Iterator<Item = usize> {
        self.regions
            .iter()
            .enumerate()
            .filter(move |(_, r)| r.nation == nation && r.level == level)
            .map(|(i, _)| i)
    }
}

/// Whether (`x`, `y`) is inside `rings` (their holes left out).
pub(crate) fn crosses(rings: &[Vec<(f64, f64)>], x: f64, y: f64) -> bool {
    rings
        .iter()
        .flat_map(|r| r.iter().zip(r.iter().cycle().skip(1)))
        .filter(|((_, ay), (_, by))| (*ay > y) != (*by > y))
        .filter(|((ax, ay), (bx, by))| x < (bx - ax) * (y - ay) / (by - ay) + ax)
        .count()
        % 2
        == 1
}

fn decode(b: &[u8]) -> Option<Regions> {
    let mut r = Reader::new(b);
    if r.bytes(8)? != b"BCREG\x01\0\0" {
        return None;
    }
    let names = |r: &mut Reader<'_>| -> Option<Vec<String>> {
        let n = r.u8()?;
        (0..n).map(|_| r.str()).collect()
    };
    let mut nations = Vec::new();
    for _ in 0..r.u16()? {
        nations.push(Nation {
            adm0: r.str()?,
            iso2: r.str()?,
            iso3: r.str()?,
            name: r.str()?,
            name_fr: r.str()?,
            names: names(&mut r)?,
            label: (r.i16()?, r.i16()?),
        });
    }
    let n = usize::try_from(r.u32()?).ok()?;
    let mut borders = Vec::with_capacity(n.min(100_000));
    for _ in 0..n {
        borders.push(r.points()?);
    }
    let mut regions = Vec::new();
    for _ in 0..r.u16()? {
        let iso = r.str()?;
        let nation = r.u16()?;
        let level = r.u8()?;
        let name = r.str()?;
        let or = |r: &mut Reader<'_>| r.str().map(|s| if s.is_empty() { name.clone() } else { s });
        let (name_en, name_fr) = (or(&mut r)?, or(&mut r)?);
        let (more, codes) = (names(&mut r)?, names(&mut r)?);
        let label = (r.i16()?, r.i16()?);
        let mut rings = Vec::new();
        for _ in 0..r.u16()? {
            let n = r.u16()?;
            rings.push((0..n).map(|_| r.var()).collect::<Option<Vec<i32>>>()?);
        }
        nations.get(nation)?;
        regions.push(Region {
            iso,
            nation,
            level,
            name,
            name_en,
            name_fr,
            names: more,
            codes,
            label,
            rings,
        });
    }
    Some(Regions::indexed(nations, regions, borders))
}

/// The countries of the 1:110m outlines, without regions.
fn countries_only() -> Regions {
    let nations = geo::countries()
        .iter()
        .map(|c| Nation {
            adm0: c.iso3.clone(),
            iso2: c.iso2.clone(),
            iso3: c.iso3.clone(),
            name: c.name.clone(),
            name_fr: c.name_fr.clone(),
            names: vec![c.name_long.clone(), c.admin.clone(), c.formal_en.clone()],
            label: c.label,
        })
        .collect();
    Regions::indexed(nations, Vec::new(), Vec::new())
}

/// The regions; without them (not here yet, or unreadable) the 1:110m countries.
pub fn regions() -> &'static Regions {
    static ALL: OnceLock<Option<Regions>> = OnceLock::new();
    static FEW: OnceLock<Regions> = OnceLock::new();
    let all = match ALL.get() {
        Some(r) => r.as_ref(),
        None => bicraft_parts::embedded!(
            bicraft_parts::REGIONS,
            include_bytes!("../geo/ne_10m_regions.bin").as_slice()
        )
        .and_then(|b| ALL.get_or_init(|| decode(b)).as_ref()),
    };
    all.unwrap_or_else(|| FEW.get_or_init(countries_only))
}

#[cfg(test)]
mod tests {
    use super::*;

    static ASSET: &[u8] = include_bytes!("../geo/ne_10m_regions.bin");

    fn one<'a>(r: &'a Regions, key: &str) -> &'a Region {
        let found = r.named(key);
        assert_eq!(found.len(), 1, "{key}: {found:?}");
        &r.regions[found[0]]
    }

    #[test]
    fn regions_are_found_by_code_and_by_their_names_in_each_language() {
        let r = regions();
        assert!(r.regions.len() > 4000 && r.nations.len() > 200);
        for key in ["US-TX", "us-tx", "Texas", "テキサス州", "テキサス", "得克萨斯州"] {
            assert_eq!(one(r, key).iso, "US-TX", "{key}");
        }
        for key in ["DE-BY", "Bayern", "Bavaria", "Bavière", "Baviera"] {
            assert_eq!(one(r, key).iso, "DE-BY", "{key}");
        }
        for key in ["FR-BRE", "Bretagne", "Brittany", "Bretaña"] {
            assert_eq!(one(r, key).iso, "FR-BRE", "{key}");
        }
        assert_eq!(one(r, "ecosse").iso, "GB-SCT");
        let fr = r.nation("Frankreich").unwrap();
        assert_eq!(r.nation("フランス"), Some(fr));
        assert_eq!(
            r.local_code(fr, "75").map(|i| r.regions[i].name.as_str()),
            Some("Paris")
        );
        for (key, iso) in [
            ("UK", "GB"),
            ("Singapour", "SG"),
            ("Deutschland", "DE"),
            ("中国", "CN"),
        ] {
            assert_eq!(r.nations[r.nation(key).unwrap()].iso2, iso, "{key}");
        }
    }

    /// Every country's own code leads to it, and no name of one country is a code of another.
    #[test]
    fn a_region_that_groups_others_has_its_japanese_and_chinese_names() {
        let r = regions();
        for (key, iso) in [
            ("ブルターニュ地域圏", "FR-BRE"),
            ("ブルターニュ", "FR-BRE"),
            ("托斯卡纳", "IT-52"),
            ("スコットランド", "GB-SCT"),
        ] {
            assert_eq!(one(r, key).iso, iso, "{key}");
        }
        for x in r.regions.iter().filter(|x| x.level == 1) {
            let cjk = |n: &&String| n.chars().any(|c| c > '\u{3000}');
            assert!(x.names.iter().filter(cjk).count() > 1, "{}", x.iso);
        }
    }

    #[test]
    fn a_country_is_found_by_its_code() {
        let r = regions();
        for (i, n) in r.nations.iter().enumerate().filter(|(_, n)| !n.iso3.is_empty()) {
            assert_eq!(r.nation(&n.iso3), Some(i), "{}", n.name);
            assert_eq!(r.nation(&n.name), Some(i), "{}", n.name);
        }
        for c in geo::countries() {
            let found = r.nation(&c.name).unwrap_or_else(|| panic!("{}", c.name));
            assert!(r.nations[found].outline().is_some(), "{}", c.name);
        }
    }

    #[test]
    fn a_group_holds_its_members_and_neighbours_do_not_overlap() {
        let r = regions();
        let idf = r.named("FR-IDF")[0];
        let (paris, lyon) = ((2.35, 48.86), (4.84, 45.76));
        assert!(r.contains(idf, paris) && !r.contains(idf, lyon));
        // the outline alone: the borders between its departments are not in it
        let members = [
            "FR-75", "FR-77", "FR-78", "FR-91", "FR-92", "FR-93", "FR-94", "FR-95",
        ];
        let points = |i: usize| r.rings(i).iter().map(Vec::len).sum::<usize>();
        let all: usize = members.iter().map(|m| points(r.named(m)[0])).sum();
        assert!(points(idf) * 2 < all, "{} of {all}", points(idf));
        assert_eq!(r.rings(idf).len(), 1);
        // Berlin is a hole of Brandenburg
        let (bb, be) = (r.named("DE-BB")[0], r.named("DE-BE")[0]);
        assert!(r.polygons(bb).iter().any(|p| p.len() > 1), "{:?}", r.polygons(bb));
        assert!(r.contains(be, (13.4, 52.5)) && !r.contains(bb, (13.4, 52.5)));
        let (co, ut) = (r.named("US-CO")[0], r.named("US-UT")[0]);
        assert!(r.contains(co, (-105.0, 39.7)) && !r.contains(ut, (-105.0, 39.7)));
    }

    #[test]
    fn a_damaged_asset_yields_nothing() {
        assert!(decode(b"").is_none());
        for n in [9, 100, 10_000, 400_000, ASSET.len() - 1] {
            assert!(decode(&ASSET[..n]).is_none(), "{n}");
        }
        for step in [7, 1009] {
            let mut bad = ASSET.to_vec();
            for b in bad.iter_mut().skip(10).step_by(step) {
                *b ^= 0x55;
            }
            if let Some(r) = decode(&bad) {
                for i in 0..r.regions.len() {
                    let _ = (r.bounds(i), r.contains(i, (0.0, 0.0)));
                }
            }
        }
    }
}
