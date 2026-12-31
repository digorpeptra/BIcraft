//! The continents of the maps (docs/formats/maps.md "Towns and continents"): their names in the
//! interface's languages, where a bubble goes, what a map of one shows, and which pieces of a
//! country's outline are of it. The countries of each come from Natural Earth
//! ([`crate::towns::Towns::continent`]); names, codes and places here are our own table.
//!
//! Role: find map-visual

use crate::geo::{Bounds, fold};
use crate::regions::{Nation, regions};
use crate::towns::towns;

struct Continent {
    /// The numbers of the bundle it is made of.
    of: &'static [u8],
    /// Two letters, read only in a column of continents: `NA` is Namibia and `AS` American Samoa.
    code: &'static str,
    /// English, French, then German, Spanish, Portuguese, Japanese, Chinese and other names.
    names: &'static [&'static str],
    label: (f64, f64),
    /// What a map of it shows.
    view: Bounds,
}

const EUROPE: u8 = 4;

/// In the order of the bundle's numbers (from 1), then the Americas together.
const CONTINENTS: [Continent; 8] = [
    Continent {
        of: &[1],
        code: "AF",
        names: &["Africa", "Afrique", "Afrika", "África", "アフリカ", "非洲"],
        label: (20.0, 5.0),
        view: (-18.0, -35.0, 52.0, 38.0),
    },
    Continent {
        of: &[2],
        code: "AN",
        names: &[
            "Antarctica",
            "Antarctique",
            "Antarktis",
            "Antarktika",
            "Antártida",
            "南極",
            "南極大陸",
            "南极洲",
        ],
        label: (40.0, -80.0),
        view: (-180.0, -85.0, 180.0, -60.0),
    },
    Continent {
        of: &[3],
        code: "AS",
        names: &["Asia", "Asie", "Asien", "Ásia", "アジア", "亚洲", "亞洲"],
        label: (90.0, 40.0),
        view: (26.0, -11.0, 150.0, 55.0),
    },
    Continent {
        of: &[EUROPE],
        code: "EU",
        names: &["Europe", "Europa", "ヨーロッパ", "欧州", "欧洲", "歐洲"],
        label: (15.0, 50.0),
        view: (-25.0, 34.0, 60.0, 71.0),
    },
    Continent {
        of: &[5],
        code: "NA",
        names: &[
            "North America",
            "Amérique du Nord",
            "Nordamerika",
            "América del Norte",
            "Norteamérica",
            "América do Norte",
            "北アメリカ",
            "北米",
            "北美洲",
        ],
        label: (-100.0, 45.0),
        view: (-168.0, 7.0, -52.0, 74.0),
    },
    Continent {
        of: &[6],
        code: "OC",
        names: &[
            "Oceania",
            "Océanie",
            "Ozeanien",
            "Oceanía",
            "オセアニア",
            "大洋洲",
            "Australia and Oceania",
        ],
        label: (134.0, -25.0),
        view: (112.0, -47.0, 180.0, 1.0),
    },
    Continent {
        of: &[7],
        code: "SA",
        names: &[
            "South America",
            "Amérique du Sud",
            "Südamerika",
            "América del Sur",
            "Sudamérica",
            "Suramérica",
            "América do Sul",
            "南アメリカ",
            "南米",
            "南美洲",
        ],
        label: (-60.0, -15.0),
        view: (-82.0, -56.0, -34.0, 13.0),
    },
    Continent {
        of: &[5, 7],
        code: "",
        names: &[
            "Americas",
            "Amériques",
            "The Americas",
            "America",
            "Amérique",
            "Amerika",
            "América",
            "Américas",
        ],
        label: (-90.0, 15.0),
        view: (-168.0, -56.0, -34.0, 74.0),
    },
];

/// The continent named `key`, an index for the other functions; in a column of continents
/// (`only`), its code too, and Australia for Oceania.
pub fn find(key: &str, only: bool) -> Option<usize> {
    let k = fold(key);
    if k.is_empty() {
        return None;
    }
    let named = CONTINENTS
        .iter()
        .position(|c| c.names.iter().any(|n| fold(n) == k) || (only && fold(c.code) == k));
    named.or_else(|| {
        find("Oceania", false).filter(|_| only && matches!(k.as_str(), "australia" | "australie"))
    })
}

/// Its name in English or French.
pub fn name(c: usize, french: bool) -> &'static str {
    let names = CONTINENTS.get(c).map_or(&[][..], |c| c.names);
    names.get(usize::from(french)).copied().unwrap_or("")
}

/// Where its bubble goes (longitude, latitude).
pub fn label(c: usize) -> Option<(f64, f64)> {
    CONTINENTS.get(c).map(|c| c.label)
}

/// What a map of it shows: Europe without Siberia, as Russia is of Europe here.
pub fn view(c: usize) -> Option<Bounds> {
    CONTINENTS.get(c).map(|c| c.view)
}

/// Whether the piece of country `n` around `at` is of continent `c`: French Guiana is of South
/// America and Réunion of Africa, though France is of Europe.
pub fn holds(c: usize, n: &Nation, at: (f64, f64)) -> bool {
    let own = own(n, at);
    CONTINENTS.get(c).is_some_and(|c| c.of.contains(&own))
}

/// The bundle's number of the continent the piece of country `n` around (`lon`, `lat`) is of (0: none).
pub(crate) fn own(n: &Nation, (lon, lat): (f64, f64)) -> u8 {
    match towns().continent(&n.adm0) {
        EUROPE if lat >= 27.0 => EUROPE,
        EUROPE if lon > -30.0 => 1,
        EUROPE if lat < 10.0 => 7,
        EUROPE => 5,
        own => own,
    }
}

/// What the packaged map is given of each continent: the numbers it holds, its names and its code.
pub(crate) fn table() -> impl Iterator<Item = (&'static [u8], &'static [&'static str], &'static str)> {
    CONTINENTS.iter().map(|c| (c.of, c.names, c.code))
}

/// The middle of some bounds.
pub fn middle(b: &Bounds) -> (f64, f64) {
    ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0)
}

/// The countries of the maps' two scales, by their place there: (1:110m, 1:50m).
pub fn outlines() -> (Vec<(usize, &'static Nation)>, Vec<(usize, &'static Nation)>) {
    let all = &regions().nations;
    (
        all.iter().filter_map(|n| Some((n.outline()?, n))).collect(),
        all.iter().filter_map(|n| Some((n.area()?, n))).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continents_are_found_by_name_and_by_code_only_where_continents_are() {
        let europe = find("Europe", false);
        assert!(europe.is_some());
        assert_eq!(find(" europa", false), europe);
        assert_eq!(find("Amérique du Sud", false), find("SA", true));
        assert_eq!(find("Australia", true), find("Océanie", false));
        for not in ["NA", "AS", "Australia", "France", ""] {
            assert_eq!(find(not, false), None, "{not}");
        }
        for c in 0..CONTINENTS.len() {
            assert_eq!(find(name(c, true), false), Some(c));
            assert_eq!(find(name(c, false), false), Some(c));
        }
    }

    #[test]
    fn a_country_is_of_one_continent_but_for_its_pieces_overseas() {
        let all = regions();
        let on = |country: &str, at: (f64, f64)| {
            let n = &all.nations[all.nation(country).unwrap()];
            (0..7)
                .filter(|c| holds(*c, n, at))
                .map(|c| name(c, false))
                .collect::<Vec<_>>()
        };
        assert_eq!(on("France", (2.0, 47.0)), ["Europe"]);
        assert_eq!(on("France", (-53.0, 4.0)), ["South America"]);
        assert_eq!(on("France", (55.5, -21.1)), ["Africa"]);
        assert_eq!(on("Japan", (138.0, 36.0)), ["Asia"]);
        assert_eq!(on("Egypt", (30.0, 26.0)), ["Africa"]);
        let americas = find("Americas", false).unwrap();
        for c in ["Brazil", "Canada"] {
            let n = &all.nations[all.nation(c).unwrap()];
            assert!(holds(americas, n, n.label), "{c}");
        }
    }
}
