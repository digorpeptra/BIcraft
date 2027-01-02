//! What place each location of a map means (docs/formats/maps.md "Which place a name means"):
//! a country, a region or state, a city or a continent of the bundled Natural Earth data
//! ([`crate::regions`], [`crate::towns`], [`crate::continents`]), a smaller town or a postal code
//! of GeoNames ([`crate::geonames`]), never an online service.
//!
//! A name is read as its column says: the data category (Country, State or Province, City…), the
//! countries and states beside it (a hierarchy's upper levels, a legend, the level drilled into)
//! or after it (`Portland, Oregon`), then the other names of the column. What is still a choice
//! between places is told ([`Answer::guessed`]), and a name that means no known place, or several
//! with nothing to choose by, is [`Miss`]ed: it is never put somewhere without a word.
//!
//! Role: find map-visual

use std::collections::{HashMap, HashSet};

use crate::continents;
use crate::geonames::{Postal, SMALLER, postals, postals_named};
use crate::regions::regions;
use crate::towns::{City, cities_named, towns};

/// A place of the bundled data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// An index of `regions().nations`.
    Country(usize),
    /// An index of `regions().regions`.
    Region(usize),
    /// An index of `towns().cities`.
    City(usize),
    /// A continent of [`continents`].
    Continent(usize),
    /// An index of `postals().all`.
    Postal(usize),
    /// An area of the outlines a BIcraft Map is given, which knows its name and its place.
    Own(usize),
}

fn postal(i: usize) -> Option<&'static Postal> {
    postals().all.get(i)
}

fn city(i: usize) -> Option<&'static City> {
    towns().cities.get(i)
}

impl Place {
    /// Its country, an index of `regions().nations`.
    pub(crate) fn nation(self) -> Option<usize> {
        match self {
            Place::Country(i) => Some(i),
            Place::Region(i) => regions().regions.get(i).map(|r| r.nation),
            Place::City(i) => {
                let c = city(i)?;
                regions().nations.iter().position(|n| n.adm0 == c.adm0)
            }
            Place::Continent(_) | Place::Own(_) => None,
            Place::Postal(i) => {
                let of = postals().blocks.get(postal(i)?.block)?;
                regions().nations.iter().position(|n| n.adm0 == of.adm0)
            }
        }
    }

    /// Whether it is one GeoNames gives, whose credit the map carries.
    pub(crate) fn of_geonames(self) -> bool {
        match self {
            Place::City(i) => city(i).is_some_and(|c| c.rank == SMALLER),
            Place::Postal(_) => true,
            _ => false,
        }
    }

    /// Where its bubble goes (longitude, latitude).
    /// Whether a filled map fills it: a continent, a country, a region.
    pub fn is_area(self) -> bool {
        !matches!(self, Place::City(_) | Place::Postal(_))
    }

    pub fn point(self) -> Option<(f64, f64)> {
        match self {
            Place::Country(i) => regions().nations.get(i).map(|n| n.label),
            Place::Region(i) => regions().regions.get(i).map(|r| r.label),
            Place::City(i) => city(i).map(|c| (c.lon, c.lat)),
            Place::Continent(i) => continents::label(i),
            Place::Postal(i) => postal(i).map(|p| (p.lon, p.lat)),
            Place::Own(_) => None,
        }
    }

    /// Whether it is on continent `c`.
    fn on(self, c: usize) -> bool {
        let nation = self.nation().and_then(|i| regions().nations.get(i));
        self == Place::Continent(c)
            || nation
                .zip(self.point())
                .is_some_and(|(n, at)| continents::holds(c, n, at))
    }

    /// Its full name (`Portland, Oregon, United States of America`), in French or English.
    pub fn full_name(self, french: bool) -> String {
        let all = regions();
        let country = self.nation().and_then(|i| all.nations.get(i)).map_or("", |n| {
            if french && !n.name_fr.is_empty() {
                &n.name_fr
            } else {
                &n.name
            }
        });
        let parts = match self {
            Place::Country(_) => vec![country],
            Place::Region(i) => {
                let name = all
                    .regions
                    .get(i)
                    .map_or("", |r| if french { &r.name_fr } else { &r.name_en });
                vec![name, country]
            }
            Place::City(i) => {
                let c = city(i);
                vec![
                    c.map_or("", |c| c.name.as_str()),
                    c.map_or("", |c| c.adm1.as_str()),
                    country,
                ]
            }
            Place::Continent(i) => vec![continents::name(i, french)],
            Place::Postal(i) => vec![postal(i).map_or("", |p| p.code.as_str()), country],
            Place::Own(_) => Vec::new(),
        };
        let mut out: Vec<&str> = Vec::new();
        for p in parts {
            if !p.is_empty() && out.last() != Some(&p) {
                out.push(p);
            }
        }
        out.join(", ")
    }
}

/// What the texts of a column name, from its data category (TMSL `dataCategory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Meaning {
    /// No category, or one that says no more (Place).
    #[default]
    Any,
    Country,
    /// State or province, county.
    Region,
    City,
    Latitude,
    Longitude,
    /// Addresses: only an online service knows where they are.
    Address,
    Postal,
    Continent,
}

impl Meaning {
    pub fn of(category: &str) -> Meaning {
        match category.trim().to_ascii_lowercase().as_str() {
            "country" | "countryregion" | "country/region" => Meaning::Country,
            "stateorprovince" | "county" => Meaning::Region,
            "city" => Meaning::City,
            "latitude" => Meaning::Latitude,
            "longitude" => Meaning::Longitude,
            "address" => Meaning::Address,
            "postalcode" => Meaning::Postal,
            "continent" => Meaning::Continent,
            _ => Meaning::Any,
        }
    }

    /// The category that gives it.
    pub(crate) fn category(self) -> &'static str {
        match self {
            Meaning::Any => "",
            Meaning::Country => "Country",
            Meaning::Region => "StateOrProvince",
            Meaning::City => "City",
            Meaning::Latitude => "Latitude",
            Meaning::Longitude => "Longitude",
            Meaning::Address => "Address",
            Meaning::Postal => "PostalCode",
            Meaning::Continent => "Continent",
        }
    }
}

/// Why a location is on no place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miss {
    /// No place of the bundled data has this name (where its column says it is).
    Unknown,
    /// Several places have it, and nothing says which.
    Several,
    /// An address.
    Address,
    /// No area of a shape map's custom map has it as a key.
    NoArea,
}

/// The place of one location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub place: Result<Place, Miss>,
    /// Another place has the same name: the reader should check this one.
    pub guessed: bool,
}

/// Whether a field of data role `role` is a level of a map's locations.
pub fn is_level(role: &str) -> bool {
    crate::data::role_class(role) == crate::data::Rc::Cat
}

/// Whether a field of data role `role` is a map's legend.
pub fn is_legend(role: &str) -> bool {
    crate::data::role_class(role) == crate::data::Rc::Leg
}

/// What stands beside a location: the continent, the country and the region it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Beside {
    /// Used to tell namesakes apart, and no more: people do not all put Russia on the same one.
    pub continent: Option<usize>,
    pub nation: Option<usize>,
    pub region: Option<usize>,
    /// A text beside it names no place known: what it says is not taken into account.
    pub unread: bool,
}

/// Most parts of a location read (`city, state, country`).
const MAX_PARTS: usize = 4;
/// Longest location read.
const MAX_CHARS: usize = 200;

const COUNTRY: usize = 0;
const CITY: usize = 1;
const REGION: usize = 2;
const CONTINENT: usize = 3;
const POSTAL: usize = 4;
/// How many kinds there are.
const KINDS: usize = 5;

/// The places a text may mean, by kind.
type Found = [Vec<Place>; KINDS];

fn is_code(key: &str) -> bool {
    key.ends_with('.') || !key.chars().any(char::is_lowercase)
}

/// The regions `key` names, or is the abbreviation of.
fn regions_of(key: &str, nation: Option<usize>) -> Vec<usize> {
    let all = regions();
    let mut out = all.named(key);
    if is_code(key) {
        out.extend(all.coded(key));
    }
    if let Some(n) = nation {
        out.extend(all.local_code(n, key));
        out.retain(|i| all.regions.get(*i).is_some_and(|r| r.nation == n));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Whether `p` is in region `r`.
fn within(p: Place, r: usize) -> bool {
    let all = regions();
    let Some(region) = all.regions.get(r) else {
        return false;
    };
    match p {
        Place::Country(_) | Place::Continent(_) | Place::Own(_) => false,
        // (a code is one place in its country: the state beside it says no more)
        Place::Postal(_) => p.nation() == Some(region.nation),
        Place::Region(i) if i == r => true,
        Place::Region(i) => all
            .regions
            .get(i)
            .is_some_and(|x| x.nation == region.nation && x.level > region.level && all.contains(r, x.label)),
        Place::City(i) => city(i).is_some_and(|c| {
            all.nations.get(region.nation).is_some_and(|n| n.adm0 == c.adm0)
                && (all.named(&c.adm1).contains(&r) || all.contains(r, (c.lon, c.lat)))
        }),
    }
}

/// The places of the whole text `key`.
fn places_of(key: &str, nation: Option<usize>) -> Found {
    [
        regions().nation(key).map(Place::Country).into_iter().collect(),
        cities_named(key).iter().map(|i| Place::City(*i)).collect(),
        regions_of(key, nation).into_iter().map(Place::Region).collect(),
        continents::find(key, false)
            .map(Place::Continent)
            .into_iter()
            .collect(),
        postals_named(key, false).into_iter().map(Place::Postal).collect(),
    ]
}

/// The places `text` may mean, given what stands beside it.
fn candidates(text: &str, beside: Beside) -> Found {
    let text: String = text.trim().chars().take(MAX_CHARS).collect();
    let mut found = places_of(&text, beside.nation);
    if found.iter().all(Vec::is_empty)
        && let Some((name, rest)) = text.split_once(',')
    {
        // `city, state, country`: each part after the name says where it is
        let parts: Vec<&str> = rest.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
        if parts.is_empty() || parts.len() >= MAX_PARTS {
            return found;
        }
        let nation = parts.last().and_then(|p| regions().nation(p));
        found = places_of(name, beside.nation.or(nation));
        for part in parts {
            let country = regions().nation(part);
            let states = regions_of(part, None);
            for kind in &mut found {
                kind.retain(|p| {
                    (country.is_some() && p.nation() == country) || states.iter().any(|r| within(*p, *r))
                });
            }
        }
    }
    for kind in &mut found {
        kind.retain(|p| {
            beside.nation.is_none_or(|n| p.nation() == Some(n)) && beside.region.is_none_or(|r| within(*p, r))
        });
    }
    if let Some(c) = beside.continent
        && found.iter().flatten().any(|p| p.on(c))
    {
        for kind in &mut found {
            kind.retain(|p| p.on(c));
        }
    }
    found
}

/// What the texts beside a location say, from the widest to the nearest (continent, country, state).
pub fn beside<'a>(texts: impl IntoIterator<Item = (&'a str, Meaning)>) -> Beside {
    let mut out = Beside::default();
    for (text, meaning) in texts {
        if text.trim().is_empty() {
            continue;
        }
        if meaning == Meaning::Continent {
            out.continent = continents::find(text, true);
            out.unread |= out.continent.is_none();
            continue;
        }
        let country = regions()
            .nation(text)
            .filter(|n| meaning != Meaning::Region && out.nation.is_none_or(|x| x == *n));
        if let Some(n) = country {
            out.nation = Some(n);
            continue;
        }
        if let Some(c) = continents::find(text, false) {
            out.continent = Some(c);
            continue;
        }
        let states = if meaning == Meaning::Country {
            Vec::new()
        } else {
            regions_of(text, out.nation)
        };
        // a group and the area of the same name that it is made of: the group
        let widest = states
            .iter()
            .min_by_key(|i| regions().regions.get(**i).map_or(u8::MAX, |r| r.level));
        match widest {
            Some(w) if states.iter().all(|s| s == w || within(Place::Region(*s), *w)) => {
                out.nation = out.nation.or(regions().regions.get(*w).map(|r| r.nation));
                out.region = Some(*w);
            }
            _ => out.unread = true,
        }
    }
    out
}

/// Whether every text names a country: a legend of countries says where the locations are.
pub fn all_countries<'a>(texts: impl IntoIterator<Item = &'a str>) -> bool {
    let mut any = false;
    for t in texts {
        any = true;
        if regions().nation(t).is_none() {
            return false;
        }
    }
    any
}

/// The place of each location of a column (`None`: a blank), with what stands beside each.
pub fn place_all(texts: &[(Option<&str>, Beside)], meaning: Meaning) -> Vec<Option<Answer>> {
    let mut read: HashMap<(&str, Beside), Found> = HashMap::new();
    for (text, by) in texts {
        if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
            read.entry((t, *by)).or_insert_with(|| match meaning {
                Meaning::Address | Meaning::Latitude | Meaning::Longitude => Found::default(),
                Meaning::Continent => {
                    let c = continents::find(t, true).map(Place::Continent);
                    let mut f = Found::default();
                    if let Some(f) = f.get_mut(CONTINENT) {
                        f.extend(c);
                    }
                    f
                }
                Meaning::Postal => {
                    let mut f = candidates(t, *by);
                    if let Some(f) = f.get_mut(POSTAL).filter(|f| f.is_empty()) {
                        f.extend(postals_named(t, true).into_iter().map(Place::Postal));
                        f.retain(|p| by.nation.is_none_or(|n| p.nation() == Some(n)));
                    }
                    f
                }
                _ => candidates(t, *by),
            });
        }
    }
    // how many locations each reading of the column explains
    let mut kinds = [0usize; KINDS];
    let mut nations: [HashMap<usize, usize>; KINDS] = Default::default();
    let mut levels: HashMap<(usize, u8), usize> = HashMap::new();
    for found in read.values() {
        for (k, places) in found.iter().enumerate() {
            let (Some(kind), Some(nations)) = (kinds.get_mut(k), nations.get_mut(k)) else {
                continue;
            };
            // (nor is a small town a reason to take a department for it: Mayenne, Vienne)
            let of_a_wider = k == CITY
                && places.iter().all(|p| p.of_geonames())
                && [COUNTRY, REGION]
                    .iter()
                    .any(|w| found.get(*w).is_some_and(|w| !w.is_empty()));
            *kind += usize::from(!places.is_empty() && !of_a_wider);
            // a town far smaller than its namesake says nothing of the column: London, Athens and
            // Rome are not three towns of the United States
            // (nor one of GeoNames' beside a larger one's: Hamilton in Ohio, with Toronto)
            let larger = k == CITY && places.iter().any(|p| !p.of_geonames());
            let of = places
                .iter()
                .filter(|p| !dwarfed(**p, places) && !(larger && p.of_geonames()));
            for n in of.filter_map(|p| p.nation()).collect::<HashSet<_>>() {
                *nations.entry(n).or_default() += 1;
            }
            let at: HashSet<(usize, u8)> = places.iter().filter_map(|p| level(*p)).collect();
            for l in at {
                *levels.entry(l).or_default() += 1;
            }
        }
    }
    // regions count as those of one country: `FR`, `DE` and `Luxembourg` are countries, though
    // Switzerland, the United States and Belgium have regions of these names or codes
    if let (Some(k), Some(n)) = (kinds.get_mut(REGION), nations.get(REGION)) {
        *k = n.values().copied().max().unwrap_or(0);
    }
    let order: Vec<usize> = match meaning {
        Meaning::Country => vec![COUNTRY],
        Meaning::Region => vec![REGION],
        Meaning::City => vec![CITY],
        Meaning::Continent => vec![CONTINENT],
        Meaning::Postal => vec![POSTAL],
        _ => {
            let mut o = vec![COUNTRY, CITY, REGION, CONTINENT, POSTAL];
            o.sort_by_key(|k| std::cmp::Reverse(kinds.get(*k).copied().unwrap_or(0)));
            o
        }
    };
    let votes = Votes {
        kinds,
        nations,
        levels,
    };
    let answers: HashMap<(&str, Beside), Answer> = read
        .into_iter()
        .map(|(k, found)| {
            let mut a = votes.choose(&found, &order);
            if meaning == Meaning::Address {
                a.place = Err(Miss::Address);
            }
            // a town or a region of another continent than the one beside it
            let away = a
                .place
                .is_ok_and(|p| !matches!(p, Place::Country(_)) && k.1.continent.is_some_and(|c| !p.on(c)));
            a.guessed = a.place.is_ok() && (a.guessed || k.1.unread || away);
            (k, a)
        })
        .collect();
    texts
        .iter()
        .map(|(t, by)| t.and_then(|t| answers.get(&(t, *by)).copied()))
        .collect()
}

/// How many times the people of a town its namesake has for the town not to be meant unless
/// something says so.
const DWARFED: u32 = 20;

/// Whether `p` is a town far less populous than the first of `places`, its namesakes with the
/// most populous first.
fn dwarfed(p: Place, places: &[Place]) -> bool {
    let pop = |p: Place| match p {
        Place::City(i) => city(i).map(|c| c.pop),
        _ => None,
    };
    let most = places.first().and_then(|q| pop(*q));
    pop(p)
        .zip(most)
        .is_some_and(|(p, most)| p.saturating_mul(DWARFED) < most)
}

/// Whether two places of one country are at the same spot, or nearly.
fn near(p: Place, q: Place) -> bool {
    p.nation() == q.nation()
        && p.point()
            .zip(q.point())
            .is_some_and(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1) < 1.0)
}

/// A region's country and level.
fn level(p: Place) -> Option<(usize, u8)> {
    match p {
        Place::Region(i) => regions().regions.get(i).map(|r| (r.nation, r.level)),
        _ => None,
    }
}

/// What the whole column says of its names: how many each kind, country and level explains.
struct Votes {
    kinds: [usize; KINDS],
    nations: [HashMap<usize, usize>; KINDS],
    levels: HashMap<(usize, u8), usize>,
}

impl Votes {
    fn choose(&self, found: &Found, order: &[usize]) -> Answer {
        let miss = |m| Answer {
            place: Err(m),
            guessed: false,
        };
        let of = |k: usize| found.get(k).map_or(&[][..], Vec::as_slice);
        let Some(&kind) = order.iter().find(|k| !of(**k).is_empty()) else {
            return miss(Miss::Unknown);
        };
        let mut places = of(kind).to_vec();
        // as many locations of the column are of another kind this one could be, elsewhere
        // (the department of Paris is where Paris is)
        let votes = |k: usize| self.kinds.get(k).copied().unwrap_or(0);
        let mut guessed = order.iter().any(|k| {
            *k != kind
                && votes(*k) >= votes(kind)
                && of(*k).iter().any(|q| !places.iter().any(|p| near(*p, *q)))
        });
        // the country most of the column's names are in
        let mut by_nation: Vec<(usize, usize)> = places
            .iter()
            .filter_map(|p| p.nation())
            .collect::<HashSet<_>>()
            .into_iter()
            .map(|n| {
                let v = self.nations.get(kind).and_then(|m| m.get(&n));
                (v.copied().unwrap_or(0), n)
            })
            .collect();
        by_nation.sort_unstable_by(|a, b| b.cmp(a));
        // whether another of these could be meant too
        let rivals = |of: &[Place]| of.iter().skip(1).any(|p| !dwarfed(*p, of));
        if let [(first, nation), (second, _), ..] = by_nation.as_slice() {
            if first > second {
                let most = places.first().and_then(|p| p.nation());
                if *first < 3 || *first <= second.saturating_mul(2) {
                    guessed |= rivals(&places) || most != Some(*nation);
                }
                places.retain(|p| p.nation() == Some(*nation));
            } else if kind == REGION {
                return miss(Miss::Several);
            } else {
                guessed |= rivals(&places);
            }
        }
        if kind == REGION && places.len() > 1 {
            // the level most of the column's names are of, else the wider one
            let best = places
                .iter()
                .filter_map(|p| level(*p))
                .max_by_key(|l| (self.levels.get(l).copied().unwrap_or(0), std::cmp::Reverse(l.1)));
            places.retain(|p| level(*p) == best);
            if places.len() > 1 {
                return miss(Miss::Several);
            }
        }
        // cities: the most populous comes first
        guessed |= rivals(&places);
        // GeoNames has a town for nearly every word: one that is not of the column's kind, or not
        // of the country most of its names are in, is to check (`Hillside` beside Lyon and Nice)
        if places.first().is_some_and(|p| p.of_geonames()) {
            let of = self.nations.get(kind);
            let own = places.first().and_then(|p| p.nation());
            let own = own.and_then(|n| of?.get(&n).copied()).unwrap_or(0);
            guessed |= of.is_some_and(|m| m.values().any(|v| *v > own))
                || order.iter().any(|k| votes(*k) > votes(kind));
        }
        match places.first() {
            Some(p) => Answer {
                place: Ok(*p),
                guessed,
            },
            None => miss(Miss::Unknown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(texts: &[&str], meaning: Meaning) -> Vec<(String, bool)> {
        beside_place(&texts.iter().map(|t| (*t, vec![])).collect::<Vec<_>>(), meaning)
    }

    /// Each location's full name (or why it has none), and whether it is a guess.
    fn beside_place(texts: &[(&str, Vec<&str>)], meaning: Meaning) -> Vec<(String, bool)> {
        let texts: Vec<_> = texts
            .iter()
            .map(|(t, by)| (Some(*t), beside(by.iter().map(|b| (*b, Meaning::Any)))))
            .collect();
        place_all(&texts, meaning)
            .into_iter()
            .map(|a| {
                let a = a.unwrap();
                (
                    a.place.map_or_else(|m| format!("{m:?}"), |p| p.full_name(false)),
                    a.guessed,
                )
            })
            .collect()
    }

    fn one(text: &str, meaning: Meaning) -> (String, bool) {
        place(&[text], meaning).remove(0)
    }

    fn sure(s: &str) -> (String, bool) {
        (s.to_string(), false)
    }

    const US: &str = "United States of America";

    #[test]
    fn a_data_category_says_which_georgia() {
        assert_eq!(one("Georgia", Meaning::Country), sure("Georgia"));
        assert_eq!(one("Georgia", Meaning::Region), (format!("Georgia, {US}"), false));
        assert_eq!(one("Georgia", Meaning::City), sure("Unknown"));
        // without one, a lone Georgia is the country, and the reader is told to check
        assert_eq!(one("Georgia", Meaning::Any), ("Georgia".into(), true));
        assert_eq!(one("75001", Meaning::Address), sure("Address"));
        assert_eq!(one("France", Meaning::City), sure("Unknown"));
    }

    #[test]
    fn the_other_names_of_the_column_say_which_kind_and_country() {
        let all = place(&["Georgia", "Texas", "Ohio", "New York"], Meaning::Any);
        for (a, name) in all.iter().zip(["Georgia", "Texas", "Ohio", "New York"]) {
            assert_eq!(a, &(format!("{name}, {US}"), false));
        }
        let codes = place(&["CA", "TX", "NY", "Fla."], Meaning::Region);
        assert_eq!(codes[0].0, format!("California, {US}"));
        assert_eq!(codes[3].0, format!("Florida, {US}"));
        assert!(
            place(&["WA", "NSW", "QLD"], Meaning::Region)[0]
                .0
                .starts_with("Western Australia")
        );
        // Punjab is in India and in Pakistan: told apart by the others, else by nobody
        assert_eq!(one("Punjab", Meaning::Region), sure("Several"));
        assert_eq!(
            place(&["Punjab", "Sindh"], Meaning::Region)[0],
            ("Punjab, Pakistan".into(), true)
        );
        // countries stay countries, whatever region has the same name or code
        for (a, name) in
            place(&["FR", "DE", "Luxembourg"], Meaning::Any)
                .iter()
                .zip(["France", "Germany", "Luxembourg"])
        {
            assert_eq!(a, &sure(name));
        }
    }

    #[test]
    fn a_country_or_state_beside_the_name_settles_it_or_leaves_it_out() {
        let by = |t: &str, by: Vec<&str>| beside_place(&[(t, by)], Meaning::City).remove(0);
        assert_eq!(by("Paris", vec!["France"]), sure("Paris, Île-de-France, France"));
        let texan = format!("Paris, Texas, {US}");
        assert_eq!(by("Paris", vec!["United States", "Texas"]), sure(&texan));
        assert_eq!(by("Paris", vec!["TX"]), sure(&texan));
        // no Paris is known in Oregon: it is never put in France
        assert_eq!(by("Paris", vec!["Oregon"]), sure("Unknown"));
        assert_eq!(
            by("Vancouver", vec!["USA", "WA"]),
            (format!("Vancouver, Washington, {US}"), false)
        );
        assert!(by("Córdoba", vec!["Andalusia"]).0.ends_with("Spain"));
        // a text beside it that is no place: used without it, and told
        assert!(by("Lyon", vec!["Freedonia"]).1);
        let r = beside_place(
            &[("Punjab", vec!["India"]), ("75", vec!["France"])],
            Meaning::Region,
        );
        assert_eq!(r, [sure("Punjab, India"), sure("Paris, France")]);
    }

    #[test]
    fn a_name_may_say_its_state_and_country() {
        let city = |t: &str| one(t, Meaning::Any).0;
        assert_eq!(city("Paris"), "Paris, Île-de-France, France");
        assert_eq!(city("São Paulo"), city("  sao   paulo"));
        assert!(city("Portland, Victoria").ends_with("Australia"));
        assert!(city("Portland, Australia").ends_with("Australia"));
        assert!(city("Portland, OR, USA").contains("Oregon"));
        assert!(city("Córdoba, Espagne").ends_with("Spain"));
        assert_eq!(city("Texas, USA"), format!("Texas, {US}"));
        for nowhere in [
            "Paris, Japan",
            "Paris, Oregon",
            "Paris, Nowhere",
            "North depot",
            "a,b,c,d,e,f",
        ] {
            assert_eq!(city(nowhere), "Unknown", "{nowhere}");
        }
        // the most populous of one name, and the reader is told
        let (portland, guessed) = one("Portland", Meaning::City);
        assert!(portland.contains("Oregon") && guessed, "{portland}");
        assert!(one("Córdoba", Meaning::City).0.ends_with("Argentina"));
        assert_eq!(
            place_all(
                &[(Some(" "), Beside::default()), (None, Beside::default())],
                Meaning::Any
            ),
            [None, None]
        );
    }

    #[test]
    fn regions_of_a_country_are_read_at_the_level_of_the_column() {
        let all = place(
            &["Bretagne", "Normandie", "Île-de-France", "Occitanie"],
            Meaning::Any,
        );
        assert_eq!(all[0], sure("Brittany, France"));
        let r = |i: usize| {
            place_all(
                &[
                    (Some("Madrid"), Beside::default()),
                    (Some(["Toledo", "Andalucía"][i]), Beside::default()),
                ],
                Meaning::Region,
            )[0]
            .unwrap()
            .place
            .ok()
            .and_then(level)
            .unwrap()
            .1
        };
        assert_eq!(
            (r(0), r(1)),
            (2, 1),
            "a province among provinces, else the community"
        );
    }

    #[test]
    fn a_small_namesake_neither_votes_nor_makes_a_doubt() {
        // Ontario and Kentucky have a London, Georgia an Athens, Alabama a Birmingham
        let all = place(&["London", "Athens", "Birmingham"], Meaning::City);
        assert_eq!(all[0], sure("London, Westminster, United Kingdom"));
        assert_eq!(all[1], sure("Athens, Attiki, Greece"));
        assert!(all[2].0.ends_with("United Kingdom"), "{:?}", all[2]);
        assert_eq!(one("London", Meaning::Any), all[0]);
        // unless the column is of its country
        let ontario = place(
            &["London", "Toronto", "Ottawa", "Hamilton", "Windsor"],
            Meaning::City,
        );
        assert_eq!(ontario[0].0, "London, Ontario, Canada");
        assert_eq!(one("London, ON", Meaning::Any), ontario[0]);
    }

    #[test]
    fn a_small_town_does_not_take_the_place_of_a_wider_one() {
        // the departments, though Mayenne, Vienne and Aube are towns too
        let all = place(&["Mayenne", "Vienne", "Sarthe", "Vendée"], Meaning::Any);
        for (a, name) in all.iter().zip(["Mayenne", "Vienne", "Sarthe", "Vendée"]) {
            assert_eq!(a, &sure(&format!("{name}, France")));
        }
        assert_eq!(one("Lebanon", Meaning::Any), sure("Lebanon"));
        // the towns, in a column of towns
        let all = place(&["Mayenne", "Laval", "Le Mans", "Angers"], Meaning::City);
        assert!(all[0].0.starts_with("Mayenne, ") && all[0].0.ends_with("France") && !all[0].1);
    }

    #[test]
    fn a_postal_code_is_of_the_country_most_codes_are_in() {
        // (10115, 20095 and 80331 alone could be of several)
        let all = place(&["10115", "20095", "80331", "01067", "04109"], Meaning::Postal);
        for (a, code) in all.iter().zip(["10115", "20095", "80331", "01067", "04109"]) {
            assert_eq!(a.0, format!("{code}, Germany"));
        }
        let by = |t: &str, by: &str| beside_place(&[(t, vec![by])], Meaning::Postal).remove(0);
        assert_eq!(by("10115", "Germany"), sure("10115, Germany"));
        assert_eq!(by("75001", "France"), sure("75001, France"));
        assert_eq!(by("75001", "Texas"), sure(&format!("75001, {US}")));
        assert_eq!(
            by("1000", "France"),
            sure("01000, France"),
            "a number's lost zero"
        );
        assert_eq!(one("75001, France", Meaning::Any), sure("75001, France"));
        assert_eq!(one("75001", Meaning::City), sure("Unknown"));
    }

    #[test]
    fn continents_are_placed_and_tell_namesakes_apart() {
        let all = place(&["Europe", "Asie", "North America", "Antarctica"], Meaning::Any);
        assert_eq!(
            all[..3],
            [sure("Europe"), sure("Asia"), sure("North America")],
            "without a data category"
        );
        assert_eq!(all[3], sure("Antarctica"));
        // a code is a continent's only in a column of continents
        assert_eq!(one("NA", Meaning::Continent), sure("North America"));
        assert_eq!(one("NA", Meaning::Any).0, "Namibia");
        assert_eq!(one("France", Meaning::Continent), sure("Unknown"));
        let by = |t: &str, by: &str, m| beside_place(&[(t, vec![by])], m).remove(0);
        assert_eq!(
            by("Birmingham", "North America", Meaning::City),
            (format!("Birmingham, Alabama, {US}"), false)
        );
        // people do not agree on Russia's; a town elsewhere is told
        assert_eq!(by("Russia", "Asia", Meaning::Country), sure("Russia"));
        assert_eq!(
            by("Lyon", "Asia", Meaning::City),
            ("Lyon, Rhône-Alpes, France".into(), true)
        );
    }
}
