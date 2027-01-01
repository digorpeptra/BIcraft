//! `cargo xtask geo-bundle --geonames DIR`: the smaller towns and the postal codes of the maps
//! (`crates/render/geo/geonames.bin`, docs/formats/maps.md "Smaller towns and postal codes"), from
//! GeoNames (CC BY 4.0), each file SHA-256 checked.
//!
//! A town Natural Earth has too ([`crate::geo_places`]) is left out: one place, one dot. The codes
//! a postal service gives large companies are left out as well, and the longest codes are cut where
//! people stop reading them ([`POSTAL`]). The format is read by `crates/render/src/geonames.rs`:
//!
//! ```text
//! "BCGEO\x01\0\0"
//! u16 country count; per country: str adm0_a3, u16 state count
//! per state:         str name, u16 town count
//! per town:          str name, str its name in plain letters ("": the same), zigzag LEB128 lon
//!                    and lat from the town before (1/100 °), population in thousands
//! u16 block count; per block of postal codes: str adm0_a3, u8 length of a whole code, u8 kept,
//!                    u16 code count
//! per code:          u8 letters shared with the code before, str the others, zigzag LEB128 lon
//!                    and lat from the code before (1/100 °)
//! str:               u8 byte length, UTF-8
//! ```
//!
//! Role: convert map-visual

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use crate::font_subset::sha256_hex;
use crate::geo_bundle::{features, put_str, put_u16, put_var};
use crate::geo_places::{fold, text};

const OUT: &str = "crates/render/geo/geonames.bin";
const SOURCE: &str = "crates/render/geo/SOURCE-geonames.txt";

/// The towns, the names of their states, and Natural Earth's two files: (file, SHA-256).
const SRC: [(&str, &str); 4] = [
    (
        "cities5000.json",
        "6f65c327a0f7374cb7ee629ed6e5128d6d3a2a4d92ed98fc7629690f5074ed55",
    ),
    (
        "admin1.json",
        "5f4623943a4ef606aca8635cad56aa04911c449a5c128b6168e36a4d0d646e86",
    ),
    (
        "ne_10m_populated_places.geojson",
        "9b8e3de09048ef00dfc70357dbb9fa324493f214b5e0ae4daf1aa79a8d10116b",
    ),
    (
        "ne_10m_admin_0_countries.geojson",
        "239eec57ac17f100a11e2536cffc56752c318b50ae765b0918ff7aab4ce8f255",
    ),
];

/// The postal codes kept: the country, the length of a whole code when only its start is kept (0:
/// it is kept whole), how many letters are kept (for a length of 0, how many are dropped at the
/// end of a longer code), and the file's SHA-256.
const POSTAL: [(&str, u8, u8, &str); 28] = [
    (
        "AT",
        0,
        0,
        "02917adfabc1ccbc105357896a1c3be4491f6e11b4076c724befc3a576d3edb6",
    ),
    (
        "AU",
        0,
        0,
        "7b63df859cffd555f804c25c4e9117408b8024352c4ac23af26677980286eea3",
    ),
    (
        "BE",
        0,
        0,
        "cca0f5499c4d9291aa49f94918207919e40c525ee5e89605edb06ac8637a34f5",
    ),
    (
        "CA",
        6,
        3,
        "9a59f3681e4f930fa36b874b0a77de2770d0b641d852113d8d70bb6807f808f5",
    ),
    (
        "CH",
        0,
        0,
        "2b1c9a43954c34376e4d4481c7628a75ac97e5b6f38bbe2686d70faf755443e1",
    ),
    (
        "CZ",
        0,
        0,
        "c097db92946b25901544375c7671eacee01a6a0cf4c453a5aa2942614f1bb0ea",
    ),
    (
        "DE",
        0,
        0,
        "9a5945b771eed32dca33ed1302f9f738926a75fd7ba7d7403efc00c0cabe3bae",
    ),
    (
        "DK",
        0,
        0,
        "66c12718c97a8dfbb211938d9d5220c12a86952ae1312ed7422d95d24d792ab0",
    ),
    (
        "ES",
        0,
        0,
        "e30ece0b94e37edd6eb54b16fd7be01a2a4654e8e992019afa68395e81e99c77",
    ),
    (
        "FI",
        0,
        0,
        "9dcb4978fada41c143acc995e933d045e28d9fc135e4934327d1b6b83bdb7bcf",
    ),
    (
        "FR",
        0,
        0,
        "295ac11aaefd6952afdd3ec81ce745e93f7bfcb9aaabb7b4f6660e42082d3cc8",
    ),
    (
        "GB",
        0,
        3,
        "c8ad3938eb4373f789eaca0df4a4a8da2e5a74abd0e4c4fbc2925eb0f6f8695d",
    ),
    (
        "GF",
        0,
        0,
        "45df3c31cc6a4e1de85fc47cbfc170d7eb8c2477eeccf26c81c68fbab62d4d92",
    ),
    (
        "GP",
        0,
        0,
        "0135ce31389321822498d4a7208ab505e49bb48a86698fbfd48770f29792e224",
    ),
    (
        "IE",
        7,
        3,
        "25f6b184be41d683010dc6143b02c24912af4d15d697f12cc11fad5a2e3fe6db",
    ),
    (
        "IT",
        0,
        0,
        "c45b2e5564248239153dc2449b4d0db1f0cfe85243a704b2b01f3fe917e91b9e",
    ),
    (
        "JP",
        7,
        3,
        "87637a13d2f62167b798dad855981980d380f8906d18d23b3d5db3ac92e2d516",
    ),
    (
        "LU",
        0,
        0,
        "ed4b1c56a4958a1e3a697abb7d9128ce13a56d61f3be009a2a9a97519400b36e",
    ),
    (
        "MQ",
        0,
        0,
        "8da1905c82b3f584e0b6d9a75cc0cb8591c1024a00cf2f4869a80d4e4804f8e8",
    ),
    (
        "NL",
        6,
        4,
        "df8e9a858b1d6c2aa84aabd8b11e1898bde5b30fc625cdfe0fd5efc0a375368f",
    ),
    (
        "NO",
        0,
        0,
        "3b0de744e9b0728828a0eccdbffbadca32d1cf5fa1e53921ee4a7c44ffe35e5f",
    ),
    (
        "NZ",
        0,
        0,
        "32a7a7866b9d4be4192b732ce455fd574952d4fe52914a4a3ef54d029efd50b2",
    ),
    (
        "PL",
        0,
        0,
        "600c7b8b4341537fa43f0ff06d4ffe5a8204b3b7e94f1925a884dcee622ae86d",
    ),
    (
        "PT",
        7,
        4,
        "6b77bc77cd1beb1c26bb51391cd6bf6a595478e9c5a8477536c883cc68e7d216",
    ),
    (
        "RE",
        0,
        0,
        "63b2fbdc48fa988b7f79215bb84b0f9450a05582564444a33007907165f28971",
    ),
    (
        "SE",
        0,
        0,
        "be08e8aa4493681ba8fabf5b9b6961b385efcfd27a6371713ce0904fe7bce66e",
    ),
    (
        "US",
        0,
        0,
        "61316c6cbcfaccd7bb4069ae3acba05df11072ff1d81a86ba64b6de49fa25ed8",
    ),
    (
        "YT",
        0,
        0,
        "927ff977b6e48631853c73f230e377dd73d0884f3dc20208739c9a97245ba329",
    ),
];

/// The countries whose code in GeoNames is not one of Natural Earth's ISO codes: the lands that it
/// draws with the country they are part of.
const PART_OF: [(&str, &str); 14] = [
    ("BQ", "NLD"),
    ("CC", "AUS"),
    ("CX", "AUS"),
    ("GF", "FRA"),
    ("GP", "FRA"),
    ("MQ", "FRA"),
    ("RE", "FRA"),
    ("SJ", "NOR"),
    ("TK", "NZL"),
    ("YT", "FRA"),
    ("BV", "NOR"),
    ("GI", "GIB"),
    ("TV", "TUV"),
    ("UM", "UMI"),
];

/// How near two towns of one name are the same one, in degrees.
const SAME: f64 = 0.35;

struct Town {
    name: String,
    plain: String,
    lon: i32,
    lat: i32,
    /// In thousands, rounded up.
    pop: i32,
}

fn hundredths(v: &Value, k: &str) -> i32 {
    (v.get(k).and_then(Value::as_f64).unwrap_or(0.0) * 100.0).round() as i32
}

fn read(dir: &str, name: &str, sha: &str, lines: &mut String) -> Result<Vec<u8>, String> {
    let p = std::path::Path::new(dir).join(name);
    let bytes = std::fs::read(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    let got = sha256_hex(&bytes);
    if got != sha {
        return Err(format!("{}: SHA-256 {got}, expected {sha}", p.display()));
    }
    lines.push_str(&format!(
        "           {name} ({} bytes)\n             SHA-256 {sha}\n",
        bytes.len()
    ));
    Ok(bytes)
}

pub fn cmd(dir: &str) -> Result<(), String> {
    let mut lines = String::new();
    let mut docs = Vec::new();
    for (name, sha) in SRC {
        let bytes = read(dir, name, sha, &mut lines)?;
        docs.push(serde_json::from_slice::<Value>(&bytes).map_err(|e| format!("{name}: {e}"))?);
    }
    let [cities, states, places, countries] = docs.as_slice() else {
        return Err("four sources expected".into());
    };
    let mut adm0: HashMap<String, String> = HashMap::new();
    for c in features(countries)? {
        let p = c.get("properties").cloned().unwrap_or(Value::Null);
        for k in ["ISO_A2", "ISO_A2_EH"] {
            let iso = text(&p, k);
            if iso.len() == 2 && !iso.starts_with('-') {
                adm0.entry(iso.to_string())
                    .or_insert_with(|| text(&p, "ADM0_A3").to_string());
            }
        }
    }
    for (iso, of) in PART_OF {
        adm0.insert(iso.to_string(), of.to_string());
    }
    let mut out = b"BCGEO\x01\0\0".to_vec();
    let towns = put_towns(&mut out, cities, states, features(places)?, &adm0)?;
    put_u16(&mut out, POSTAL.len())?;
    let mut codes = 0usize;
    for (iso, whole, kept, sha) in POSTAL {
        let bytes = read(dir, &format!("{iso}.mjs"), sha, &mut lines)?;
        let of = adm0.get(iso).ok_or_else(|| format!("{iso}: no such country"))?;
        codes += put_codes(&mut out, &bytes, of, whole, kept).map_err(|e| format!("{iso}: {e}"))?;
    }
    let root = crate::root();
    std::fs::write(root.join(OUT), &out).map_err(|e| format!("{OUT}: {e}"))?;
    let stats = format!(
        "{towns} towns, {codes} postal codes of {} countries and territories",
        POSTAL.len()
    );
    let source = format!(
        "geonames.bin: the smaller towns and the postal codes of the maps\n\
         (crates/render/src/geonames.rs), made by `cargo xtask geo-bundle --geonames DIR`\n\
         (xtask/src/geo_names.rs) from GeoNames.\n\n\
         Upstream:  GeoNames (https://www.geonames.org/), its towns of more than 5,000 people and its\n\
         \x20          postal codes\n\
         Read from: geonamescache 3.0.2 (PyPI, MIT): geonamescache/data/cities5000.json\n\
         \x20          cities.json 1.1.67 (npm, CC BY 4.0): admin1.json\n\
         \x20          @worldkit/postal-data 2.0.0 (npm, code MIT, data CC BY 4.0): countries/*.mjs\n\
         \x20          Natural Earth, as SOURCE-places.txt: the towns left out, the countries' codes\n\
         Sources:\n{lines}\
         Licence:   Creative Commons Attribution 4.0 (https://creativecommons.org/licenses/by/4.0/)\n\
         Changes:   towns Natural Earth has too left out; positions to 0.01 degree, population in\n\
         \x20          thousands; postal codes without the French CEDEX, cut in Portugal and Japan, a\n\
         \x20          position for each code (the middle of its places)\n\
         Output:    {stats}, {} bytes\n\
         \x20          SHA-256 {}\n",
        out.len(),
        sha256_hex(&out),
    );
    std::fs::write(root.join(SOURCE), source).map_err(|e| format!("{SOURCE}: {e}"))?;
    println!("geo-bundle --geonames: {stats}: {OUT} ({} bytes)", out.len());
    Ok(())
}

/// A name in plain letters, when GeoNames gives one that differs from `name` by its accents only.
fn plain(name: &str, others: &Value) -> String {
    if name.is_ascii() {
        return String::new();
    }
    others
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|o| {
            o.is_ascii()
                && o.len() == name.chars().count()
                && o.chars().zip(name.chars()).all(|(a, b)| a == b || !b.is_ascii())
        })
        .filter(|o| fold(o) != fold(name))
        .unwrap_or("")
        .to_string()
}

fn put_towns(
    out: &mut Vec<u8>,
    cities: &Value,
    states: &Value,
    places: &[Value],
    adm0: &HashMap<String, String>,
) -> Result<usize, String> {
    let states: HashMap<String, &str> = states
        .as_array()
        .ok_or("admin1.json: a list expected")?
        .iter()
        .map(|s| (text(s, "code").to_string(), text(s, "name")))
        .collect();
    // where Natural Earth has each name
    let mut known: HashMap<String, Vec<(f64, f64)>> = HashMap::new();
    for f in places {
        let p = f.get("properties").cloned().unwrap_or(Value::Null);
        let num = |k: &str| p.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let at = (num("LONGITUDE"), num("LATITUDE"));
        for k in [
            "NAME",
            "NAMEASCII",
            "NAMEPAR",
            "NAMEALT",
            "NAME_EN",
            "NAME_FR",
            "NAME_DE",
            "NAME_ES",
            "NAME_PT",
        ] {
            for n in text(&p, k).split(['|', ',']).map(fold) {
                known.entry(n.trim().to_string()).or_default().push(at);
            }
        }
    }
    let mut all: BTreeMap<String, BTreeMap<String, Vec<Town>>> = BTreeMap::new();
    let mut lost: HashSet<&str> = HashSet::new();
    let mut count = 0usize;
    let list = cities.as_object().ok_or("cities5000.json: an object expected")?;
    for c in list.values() {
        let name = text(c, "name");
        let iso = text(c, "countrycode");
        let Some(of) = adm0.get(iso) else {
            lost.insert(iso);
            continue;
        };
        let (lon, lat) = (hundredths(c, "longitude"), hundredths(c, "latitude"));
        let none = Value::Null;
        let others = c.get("alternatenames").unwrap_or(&none);
        let names =
            std::iter::once(name).chain(others.as_array().into_iter().flatten().filter_map(Value::as_str));
        let here = |n: &str| {
            known.get(&fold(n)).into_iter().flatten().any(|(x, y)| {
                let (dx, dy) = (x - f64::from(lon) / 100.0, y - f64::from(lat) / 100.0);
                (dx * y.to_radians().cos()).hypot(dy) < SAME
            })
        };
        if name.is_empty() || names.into_iter().any(here) {
            continue;
        }
        let state = states
            .get(&format!("{iso}.{}", text(c, "admin1code")))
            .copied()
            .unwrap_or("");
        let pop = c.get("population").and_then(Value::as_f64).unwrap_or(0.0);
        all.entry(of.clone())
            .or_default()
            .entry(state.to_string())
            .or_default()
            .push(Town {
                name: name.to_string(),
                plain: plain(name, others),
                lon,
                lat,
                pop: (pop.clamp(0.0, 1e9) / 1000.0).ceil() as i32,
            });
        count += 1;
    }
    if !lost.is_empty() {
        println!("no country for {lost:?}");
    }
    put_u16(out, all.len())?;
    for (of, by_state) in &mut all {
        put_str(out, of)?;
        put_u16(out, by_state.len())?;
        for (state, towns) in by_state {
            // from north to south, which makes the differences small
            towns.sort_by(|a, b| {
                b.lat
                    .cmp(&a.lat)
                    .then(a.lon.cmp(&b.lon))
                    .then_with(|| a.name.cmp(&b.name))
            });
            put_str(out, state)?;
            put_u16(out, towns.len())?;
            let mut was = (0, 0);
            for t in towns {
                put_str(out, &t.name)?;
                put_str(out, &t.plain)?;
                put_var(out, t.lon - was.0);
                put_var(out, t.lat - was.1);
                put_var(out, t.pop);
                was = (t.lon, t.lat);
            }
        }
    }
    Ok(count)
}

/// The codes of a module of `@worldkit/postal-data` (`JSON.parse("…")` of `{codes: [[code, places,
/// state, district, lat, lon]…]}`), one position each.
fn put_codes(out: &mut Vec<u8>, bytes: &[u8], of: &str, whole: u8, kept: u8) -> Result<usize, String> {
    let src = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let from = src.find("JSON.parse(").ok_or("no data")? + "JSON.parse(".len();
    let to = src.rfind(')').filter(|t| *t > from).ok_or("no end")?;
    let inner: String = serde_json::from_str(src.get(from..to).unwrap_or("")).map_err(|e| e.to_string())?;
    let doc: Value = serde_json::from_str(&inner).map_err(|e| e.to_string())?;
    let mut all: BTreeMap<String, (f64, f64, f64)> = BTreeMap::new();
    for c in doc.get("codes").and_then(Value::as_array).ok_or("no codes")? {
        let code = c.get(0).and_then(Value::as_str).unwrap_or("").to_uppercase();
        let (Some(lat), Some(lon)) = (c.get(4).and_then(Value::as_f64), c.get(5).and_then(Value::as_f64))
        else {
            continue;
        };
        if code.contains("CEDEX") {
            continue;
        }
        let mut key: String = code.chars().filter(char::is_ascii_alphanumeric).collect();
        // (Luxembourg's are written `L-1111`)
        if let Some(digits) = key.strip_prefix('L').filter(|_| of == "LUX") {
            key = digits.to_string();
        }
        // (France's post adds the letters of a service to some codes: `75303 SP 07`)
        if of == "FRA" && !key.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if whole > 0 {
            key.truncate(usize::from(kept));
        }
        let at = all.entry(key).or_default();
        *at = (at.0 + lon, at.1 + lat, at.2 + 1.0);
    }
    put_str(out, of)?;
    out.extend([whole, kept]);
    put_u16(out, all.len())?;
    let (mut before, mut was) = (String::new(), (0, 0));
    for (code, (lon, lat, n)) in &all {
        let shared = code
            .bytes()
            .zip(before.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        out.push(u8::try_from(shared).map_err(|e| e.to_string())?);
        put_str(out, code.get(shared..).unwrap_or(""))?;
        let at = ((lon / n * 100.0).round() as i32, (lat / n * 100.0).round() as i32);
        put_var(out, at.0 - was.0);
        put_var(out, at.1 - was.1);
        (before, was) = (code.clone(), at);
    }
    Ok(all.len())
}
