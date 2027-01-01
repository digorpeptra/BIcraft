//! `cargo xtask geo-bundle --places DIR`: the towns of the maps, and the continent of each country
//! (`crates/render/geo/ne_10m_places.bin`, docs/formats/maps.md "Towns and continents"), from two
//! Natural Earth files, each SHA-256 checked: `ne_10m_populated_places` (7,342 places) and the
//! attributes of `ne_10m_admin_0_countries`.
//!
//! Towns are kept under their state and country, so neither is repeated. A name is kept when it is
//! matched otherwise than the ones before it, when no other town has it as its own name and when
//! it is not its country's (Mexico City is `Mexico` in French); the Japanese and Chinese ones, half
//! the bytes, are kept down to [`CJK_RANK`]. The format is read by `crates/render/src/towns.rs`:
//!
//! ```text
//! "BCPLC\x01\0\0"
//! u16 country count; per country: str adm0_a3, u8 continent (0: none, else its place in
//!                    [`CONTINENTS`] from 1), u16 state count
//! per state:         str name, u16 town count
//! per town:          str name, u8 count of other names, str…, i16 lon, i16 lat (1/100 °),
//!                    u8 scalerank (+ 128: national capital), zigzag LEB128 population in thousands
//! str:               u8 byte length, UTF-8
//! ```
//!
//! Role: convert map-visual

use std::collections::{BTreeMap, HashSet};

use serde_json::Value;

use crate::geo_bundle::{COMMIT, features, put_str, put_u16, put_var};

/// The sources: (file under `geojson/`, SHA-256).
const SRC: [(&str, &str); 2] = [
    (
        "ne_10m_populated_places.geojson",
        "9b8e3de09048ef00dfc70357dbb9fa324493f214b5e0ae4daf1aa79a8d10116b",
    ),
    (
        "ne_10m_admin_0_countries.geojson",
        "239eec57ac17f100a11e2536cffc56752c318b50ae765b0918ff7aab4ce8f255",
    ),
];
const OUT: &str = "crates/render/geo/ne_10m_places.bin";
const SOURCE: &str = "crates/render/geo/SOURCE-places.txt";

/// `CONTINENT` of the countries, in the order of the bundle's numbers.
const CONTINENTS: [&str; 7] = [
    "Africa",
    "Antarctica",
    "Asia",
    "Europe",
    "North America",
    "Oceania",
    "South America",
];

/// The countries Natural Earth puts in "Seven seas (open ocean)": where the United Nations'
/// standard M49 (<https://unstats.un.org/unsd/methodology/m49/>) has them.
const OF_THE_SEAS: [(&str, &str); 9] = [
    ("ATF", "Africa"),
    ("CLP", "North America"),
    ("HMD", "Oceania"),
    ("IOT", "Africa"),
    ("MDV", "Asia"),
    ("MUS", "Africa"),
    ("SGS", "South America"),
    ("SHN", "Africa"),
    ("SYC", "Africa"),
];

/// Codes the places have and the countries do not: South Sudan's other code, Svalbard and Tokelau.
const CODES: [(&str, &str); 3] = [("SSD", "SDS"), ("SJM", "NOR"), ("TKL", "NZL")];

/// The columns that name a town besides `NAME`.
const NAMES: [&str; 9] = [
    "NAMEASCII",
    "NAMEPAR",
    "NAMEALT",
    "MEGANAME",
    "NAME_EN",
    "NAME_FR",
    "NAME_DE",
    "NAME_ES",
    "NAME_PT",
];
/// The columns that name a country.
const COUNTRY_NAMES: [&str; 7] = [
    "NAME",
    "NAME_LONG",
    "NAME_EN",
    "NAME_FR",
    "NAME_DE",
    "NAME_ES",
    "NAME_PT",
];
const CJK_NAMES: [&str; 2] = ["NAME_JA", "NAME_ZH"];
/// The least important towns (Natural Earth's `SCALERANK`) with their Japanese and Chinese names.
const CJK_RANK: f64 = 4.0;

struct Town {
    name: String,
    names: Vec<String>,
    lon: i16,
    lat: i16,
    rank: u8,
    capital: bool,
    /// In thousands, rounded up.
    pop: i32,
}

pub fn cmd(dir: &str) -> Result<(), String> {
    let mut docs = Vec::new();
    let mut src_lines = String::new();
    for (name, sha) in SRC {
        let p = std::path::Path::new(dir).join(name);
        let bytes = std::fs::read(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
        let got = crate::font_subset::sha256_hex(&bytes);
        if got != sha {
            return Err(format!(
                "{}: SHA-256 {got}, expected {sha} (geojson/{name} at {COMMIT})",
                p.display()
            ));
        }
        src_lines.push_str(&format!(
            "           geojson/{name} ({} bytes)\n             SHA-256 {sha}\n",
            bytes.len()
        ));
        docs.push(serde_json::from_slice::<Value>(&bytes).map_err(|e| format!("{name}: {e}"))?);
    }
    let [places, countries] = docs.as_slice() else {
        return Err("two sources expected".into());
    };
    let (out, stats) = encode(features(places)?, features(countries)?)?;
    let root = crate::root();
    std::fs::write(root.join(OUT), &out).map_err(|e| format!("{OUT}: {e}"))?;
    let source = format!(
        "ne_10m_places.bin: the towns of the renderer's maps and the continent of each country\n\
         (crates/render/src/towns.rs), made by `cargo xtask geo-bundle --places DIR`\n\
         (xtask/src/geo_places.rs) from Natural Earth.\n\n\
         Upstream:  Natural Earth, 1:10m Cultural Vectors (https://www.naturalearthdata.com/):\n\
         \x20          Populated Places, Admin 0 - Countries (attributes only)\n\
         Mirror:    https://github.com/nvkelso/natural-earth-vector, commit {COMMIT}\n\
         Sources:\n{src_lines}\
         Licence:   public domain (https://www.naturalearthdata.com/about/terms-of-use/)\n\
         Kept:      places NAME, {},\n\
         \x20          and down to SCALERANK {CJK_RANK} {}, those matched alike, that\n\
         \x20          another place is named or that are its country's left out; ADM0_A3, ADM1NAME, LONGITUDE and LATITUDE to 0.01 degree,\n\
         \x20          SCALERANK, ADM0CAP, POP_MAX in thousands; countries ADM0_A3, CONTINENT\n\
         Output:    {stats}, {} bytes\n\
         \x20          SHA-256 {}\n",
        NAMES.join(", "),
        CJK_NAMES.join(", "),
        out.len(),
        crate::font_subset::sha256_hex(&out),
    );
    std::fs::write(root.join(SOURCE), source).map_err(|e| format!("{SOURCE}: {e}"))?;
    println!("geo-bundle --places: {stats}: {OUT} ({} bytes)", out.len());
    Ok(())
}

/// A name nearly as the renderer matches it (`geo::fold`): a name kept for nothing costs bytes only.
pub(crate) fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            '’' => '\'',
            c => c,
        })
        .collect()
}

/// A column's text, without the direction marks some names end with.
pub(crate) fn text<'a>(p: &'a Value, k: &str) -> &'a str {
    p.get(k)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '\u{200e}' | '\u{200f}'))
}

fn encode(places: &[Value], countries: &[Value]) -> Result<(Vec<u8>, String), String> {
    let props = |f: &'_ Value| f.get("properties").cloned().unwrap_or(Value::Null);
    // (continent, states and their towns) of each country
    let mut all: BTreeMap<String, (u8, BTreeMap<String, Vec<Town>>)> = BTreeMap::new();
    let mut country_names: HashSet<(String, String)> = HashSet::new();
    for c in countries {
        let p = props(c);
        let code = text(&p, "ADM0_A3");
        let continent = OF_THE_SEAS
            .iter()
            .find(|x| x.0 == code)
            .map_or(text(&p, "CONTINENT"), |x| x.1);
        let at = CONTINENTS.iter().position(|x| *x == continent);
        let n = at.map_or(0, |i| i + 1) as u8;
        all.entry(code.to_string()).or_default().0 = n;
        for k in COUNTRY_NAMES {
            country_names.insert((code.to_string(), fold(text(&p, k))));
        }
    }
    // what each town is called first: no other town takes it from a translation
    let own: HashSet<String> = places.iter().map(|f| fold(text(&props(f), "NAME"))).collect();
    let mut others = 0usize;
    for f in places {
        let p = props(f);
        let num = |k: &str| p.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let name = text(&p, "NAME");
        let code = text(&p, "ADM0_A3");
        let code = CODES
            .iter()
            .find(|x| x.0 == code)
            .map_or(code, |x| x.1)
            .to_string();
        let rank = num("SCALERANK").clamp(0.0, 127.0);
        let mut seen = HashSet::from([fold(name)]);
        let mut names = Vec::new();
        let cjk: &[&str] = if rank <= CJK_RANK { &CJK_NAMES } else { &[] };
        for k in NAMES.iter().chain(cjk) {
            // the parentheses of an Antarctic station say whose it is
            if *k == "NAMEPAR" && code == "ATA" {
                continue;
            }
            // several names in one text are separated by commas or bars
            for n in text(&p, k).split(['|', ',']).map(str::trim) {
                // "city" after a Japanese or Chinese name: `towns.rs` matches the name with it too
                let n = match n.strip_suffix('市') {
                    Some(short) if short.chars().count() > 1 => short,
                    _ if n == "東京都" => "東京",
                    _ => n,
                };
                let folded = fold(n);
                if n.chars().count() > 1
                    && !own.contains(&folded)
                    && !country_names.contains(&(code.clone(), folded.clone()))
                    && seen.insert(folded)
                {
                    names.push(n.to_string());
                }
            }
        }
        others += names.len();
        let at = |k: &str| {
            i16::try_from((num(k) * 100.0).round() as i32).map_err(|_| format!("{name}: {k} out of range"))
        };
        let town = Town {
            lon: at("LONGITUDE")?,
            lat: at("LATITUDE")?,
            name: name.to_string(),
            names,
            rank: rank as u8,
            capital: num("ADM0CAP") >= 1.0,
            pop: (num("POP_MAX").clamp(0.0, 1e9) / 1000.0).ceil() as i32,
        };
        all.entry(code)
            .or_default()
            .1
            .entry(text(&p, "ADM1NAME").to_string())
            .or_default()
            .push(town);
    }
    let mut out = b"BCPLC\x01\0\0".to_vec();
    let mut states = 0usize;
    put_u16(&mut out, all.len())?;
    for (adm0, (continent, by_state)) in &mut all {
        put_str(&mut out, adm0)?;
        out.push(*continent);
        put_u16(&mut out, by_state.len())?;
        for (state, towns) in by_state {
            states += 1;
            towns.sort_by(|a, b| b.pop.cmp(&a.pop).then_with(|| a.name.cmp(&b.name)));
            put_str(&mut out, state)?;
            put_u16(&mut out, towns.len())?;
            for t in towns {
                put_str(&mut out, &t.name)?;
                out.push(u8::try_from(t.names.len()).map_err(|_| "too many names")?);
                for n in &t.names {
                    put_str(&mut out, n)?;
                }
                out.extend_from_slice(&t.lon.to_le_bytes());
                out.extend_from_slice(&t.lat.to_le_bytes());
                out.push(t.rank | if t.capital { 0x80 } else { 0 });
                put_var(&mut out, t.pop);
            }
        }
    }
    let stats = format!(
        "{} places with {others} other names in {states} states of {} countries",
        places.len(),
        all.len()
    );
    Ok((out, stats))
}
