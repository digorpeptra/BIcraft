//! `cargo xtask geo-bundle --regions DIR`: the regions and states of the maps
//! (`crates/render/geo/ne_10m_regions.bin`, docs/formats/maps.md "Regions and states") from two
//! Natural Earth shapefiles, each `.shp` and `.dbf` SHA-256 checked:
//! `ne_10m_admin_1_states_provinces_lakes` (4,596 regions, cut at the large lakes) and the
//! attributes of `ne_10m_admin_0_countries`.
//!
//! The borders are kept once: every ring is cut at the points where borders meet, each piece (an
//! arc) is simplified once ([`TOLERANCE`]) and the regions on both sides name it, so neighbours
//! have no gap between them. The regions people name in France, Italy, Spain, Belgium and the
//! United Kingdom group Natural Earth's areas ([`GROUPS`]): their outlines are the arcs that a
//! single member has. The format is read by `crates/render/src/regions.rs`:
//!
//! ```text
//! "BCREG\x01\0\0"
//! u16 country count; per country: str adm0_a3, str iso2, str iso3, str name, str French name,
//!                    names, i16 label lon, i16 label lat (1/100 °)
//! u32 arc count;     per arc: u16 point count, zigzag LEB128 deltas of lon, lat (1/100 °)
//! u16 region count;  per region: str ISO 3166-2 code, u16 country, u8 level (1: a group, 2),
//!                    str name, str English name, str French name (both empty when the same),
//!                    names, names (abbreviations), i16 label lon, i16 label lat,
//!                    u16 ring count; per ring: u16 arc count, then zigzag LEB128 arc numbers
//!                    (`!n`: arc n backwards)
//! names:             u8 count, str…
//! str:               u8 byte length, UTF-8
//! ```
//!
//! Role: convert map-visual

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::geo_bundle::{put_points, put_str, put_u16, put_var};

type Pt = (i32, i32);

/// Longest distance, in 1/100 °, of a point left out from the border drawn (about 1.5 km).
const TOLERANCE: f64 = 1.4;
/// Islands under this area, in 1/10,000 square degrees, are left out of a region that has a
/// larger part.
const SMALL: f64 = 12.0;

const REGIONS: &str = "ne_10m_admin_1_states_provinces_lakes";
const COUNTRIES: &str = "ne_10m_admin_0_countries";
/// The sources: (file, SHA-256).
const SRC: &[(&str, &str)] = &[
    (
        "ne_10m_admin_1_states_provinces_lakes.shp",
        "b098410f9e6a5bc6f45fc6c1b3448dc1aa10729724086957a8a33e36572aab18",
    ),
    (
        "ne_10m_admin_1_states_provinces_lakes.dbf",
        "f527dd13f861511edfb48653e86c280d0f1d68482bd0590a7af95fa557ebe75e",
    ),
    (
        "ne_10m_admin_0_countries.dbf",
        "c5dbd3dd5fd7e2ef49051fc88562c03819e8ea63a382642df6eadd1243bf4b49",
    ),
];
const OUT: &str = "crates/render/geo/ne_10m_regions.bin";
const SOURCE: &str = "crates/render/geo/SOURCE-regions.txt";

/// Names of countries in common use that Natural Earth's columns lack.
const COUNTRY_ALIASES: &[(&str, &str)] = &[
    (
        "GBR",
        "UK|Great Britain|Grande-Bretagne|Großbritannien|Gran Bretaña|Grã-Bretanha",
    ),
    (
        "USA",
        "USA|U.S.|United States|Etats-Unis d'Amérique|EE. UU.|EUA|アメリカ|米国",
    ),
    ("ARE", "UAE|EAU|Emirats arabes unis"),
    ("NLD", "Holland|Hollande|The Netherlands"),
    ("CHN", "Chine|中国"),
    (
        "KOR",
        "Korea, Republic of|Korea, South|Republic of Korea|韓国|韩国",
    ),
    ("PRK", "Korea, North|北朝鮮|朝鲜"),
    (
        "COD",
        "DRC|DR Congo|Democratic Republic of Congo|RDC|Congo-Kinshasa",
    ),
    ("COG", "Congo-Brazzaville|Republic of Congo"),
    ("CPV", "Cape Verde"),
    ("MMR", "Burma"),
    ("MKD", "Macedonia"),
    ("TUR", "Türkiye"),
    ("TWN", "台湾|台灣"),
    ("TLS", "East Timor"),
    ("VNM", "Viet Nam|Viêt Nam"),
    ("LAO", "Lao PDR"),
    ("SYR", "Syrian Arab Republic"),
    ("IRN", "Iran, Islamic Republic of"),
    ("BOL", "Bolivia, Plurinational State of"),
    ("VEN", "Venezuela, Bolivarian Republic of"),
    ("TZA", "Tanzania, United Republic of"),
    ("MDA", "Moldova, Republic of"),
];

/// A region made of several of Natural Earth's: its country, the column that names it there and
/// its value, its ISO 3166-2 code, its name, then the English, French, German, Spanish and
/// Portuguese names (empty: as the name).
type Group = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    [&'static str; 6],
);

#[rustfmt::skip]
const GROUPS: &[Group] = &[
    ("FRA", "region", "Auvergne-Rhône-Alpes", "FR-ARA", ["Auvergne-Rhône-Alpes", "", "", "", "Auvernia-Ródano-Alpes", "Auvérnia-Ródano-Alpes"]),
    ("FRA", "region", "Bourgogne-Franche-Comté", "FR-BFC", ["Bourgogne-Franche-Comté", "Burgundy-Franche-Comté", "", "Burgund-Franche-Comté", "Borgoña-Franco Condado", "Borgonha-Franco-Condado"]),
    ("FRA", "region", "Bretagne", "FR-BRE", ["Bretagne", "Brittany", "", "", "Bretaña", "Bretanha"]),
    ("FRA", "region", "Centre-Val de Loire", "FR-CVL", ["Centre-Val de Loire", "", "", "", "Centro-Valle de Loira", "Centro-Vale do Loire"]),
    ("FRA", "region", "Corse", "FR-20R", ["Corse", "Corsica", "", "Korsika", "Córcega", "Córsega"]),
    ("FRA", "region", "Grand Est", "FR-GES", ["Grand Est", "", "", "", "Gran Este", "Grande Leste"]),
    ("FRA", "region", "Hauts-de-France", "FR-HDF", ["Hauts-de-France", "", "", "", "Alta Francia", "Altos da França"]),
    ("FRA", "region", "Île-de-France", "FR-IDF", ["Île-de-France", "Ile de France", "", "", "Isla de Francia", "Ilha de França"]),
    ("FRA", "region", "Normandie", "FR-NOR", ["Normandie", "Normandy", "", "", "Normandía", "Normandia"]),
    ("FRA", "region", "Nouvelle-Aquitaine", "FR-NAQ", ["Nouvelle-Aquitaine", "New Aquitaine", "", "Neu-Aquitanien", "Nueva Aquitania", "Nova Aquitânia"]),
    ("FRA", "region", "Occitanie", "FR-OCC", ["Occitanie", "", "", "Okzitanien", "Occitania", "Occitânia"]),
    ("FRA", "region", "Pays de la Loire", "FR-PDL", ["Pays de la Loire", "Loire Region", "", "", "Países del Loira", "País do Loire"]),
    ("FRA", "region", "Provence-Alpes-Côte-d'Azur", "FR-PAC", ["Provence-Alpes-Côte d'Azur", "PACA", "", "", "Provenza-Alpes-Costa Azul", "Provença-Alpes-Costa Azul"]),
    ("ITA", "region", "Abruzzo", "IT-65", ["Abruzzo", "", "Abruzzes", "Abruzzen", "Abruzos", "Abruzos"]),
    ("ITA", "region", "Apulia", "IT-75", ["Puglia", "Apulia", "Pouilles", "Apulien", "Apulia", "Apúlia"]),
    ("ITA", "region", "Basilicata", "IT-77", ["Basilicata", "", "Basilicate", "Basilikata", "", ""]),
    ("ITA", "region", "Calabria", "IT-78", ["Calabria", "", "Calabre", "Kalabrien", "", "Calábria"]),
    ("ITA", "region", "Campania", "IT-72", ["Campania", "", "Campanie", "Kampanien", "", "Campânia"]),
    ("ITA", "region", "Emilia-Romagna", "IT-45", ["Emilia-Romagna", "", "Émilie-Romagne", "", "Emilia-Romaña", "Emília-Romanha"]),
    ("ITA", "region", "Friuli-Venezia Giulia", "IT-36", ["Friuli-Venezia Giulia", "", "Frioul-Vénétie Julienne", "Friaul-Julisch Venetien", "Friul-Venecia Julia", "Friul-Veneza Júlia"]),
    ("ITA", "region", "Lazio", "IT-62", ["Lazio", "Latium", "", "Latium", "Lacio", "Lácio"]),
    ("ITA", "region", "Liguria", "IT-42", ["Liguria", "", "Ligurie", "Ligurien", "", "Ligúria"]),
    ("ITA", "region", "Lombardia", "IT-25", ["Lombardia", "Lombardy", "Lombardie", "Lombardei", "Lombardía", ""]),
    ("ITA", "region", "Marche", "IT-57", ["Marche", "", "Marches", "Marken", "Las Marcas", "Marcas"]),
    ("ITA", "region", "Molise", "IT-67", ["Molise", "", "", "", "", ""]),
    ("ITA", "region", "Piemonte", "IT-21", ["Piemonte", "Piedmont", "Piémont", "Piemont", "Piamonte", ""]),
    ("ITA", "region", "Sardegna", "IT-88", ["Sardegna", "Sardinia", "Sardaigne", "Sardinien", "Cerdeña", "Sardenha"]),
    ("ITA", "region", "Sicily", "IT-82", ["Sicilia", "Sicily", "Sicile", "Sizilien", "", "Sicília"]),
    ("ITA", "region", "Toscana", "IT-52", ["Toscana", "Tuscany", "Toscane", "Toskana", "", ""]),
    ("ITA", "region", "Trentino-Alto Adige", "IT-32", ["Trentino-Alto Adige", "Trentino-South Tyrol", "Trentin-Haut-Adige", "Trentino-Südtirol", "Trentino-Alto Adigio", "Trentino-Alto Ádige"]),
    ("ITA", "region", "Umbria", "IT-55", ["Umbria", "", "Ombrie", "Umbrien", "", "Úmbria"]),
    ("ITA", "region", "Valle d'Aosta", "IT-23", ["Valle d'Aosta", "Aosta Valley", "Vallée d'Aoste", "Aostatal", "Valle de Aosta", "Vale de Aosta"]),
    ("ITA", "region", "Veneto", "IT-34", ["Veneto", "", "Vénétie", "Venetien", "Véneto", "Vêneto"]),
    ("ESP", "region", "Andalucía", "ES-AN", ["Andalucía", "Andalusia", "Andalousie", "Andalusien", "", "Andaluzia"]),
    ("ESP", "region", "Aragón", "ES-AR", ["Aragón", "", "", "Aragonien", "", "Aragão"]),
    ("ESP", "region", "Asturias", "ES-AS", ["Asturias", "", "Asturies", "Asturien", "Principado de Asturias", "Astúrias"]),
    ("ESP", "region", "Canary Is.", "ES-CN", ["Canarias", "Canary Islands", "Îles Canaries", "Kanarische Inseln", "Islas Canarias", "Ilhas Canárias"]),
    ("ESP", "region", "Cantabria", "ES-CB", ["Cantabria", "", "Cantabrie", "Kantabrien", "", "Cantábria"]),
    ("ESP", "region", "Castilla y León", "ES-CL", ["Castilla y León", "Castile and León", "Castille-et-León", "Kastilien und León", "", "Castela e Leão"]),
    ("ESP", "region", "Castilla-La Mancha", "ES-CM", ["Castilla-La Mancha", "Castile-La Mancha", "Castille-La Manche", "Kastilien-La Mancha", "", "Castela-Mancha"]),
    ("ESP", "region", "Cataluña", "ES-CT", ["Cataluña", "Catalonia", "Catalogne", "Katalonien", "Catalunya", "Catalunha"]),
    ("ESP", "region", "Extremadura", "ES-EX", ["Extremadura", "", "Estrémadure", "", "", "Estremadura"]),
    ("ESP", "region", "Foral de Navarra", "ES-NC", ["Navarra", "Navarre", "Navarre", "", "Comunidad Foral de Navarra", ""]),
    ("ESP", "region", "Galicia", "ES-GA", ["Galicia", "", "Galice", "Galicien", "", "Galiza"]),
    ("ESP", "region", "Islas Baleares", "ES-IB", ["Islas Baleares", "Balearic Islands", "Îles Baléares", "Balearen", "Illes Balears", "Ilhas Baleares"]),
    ("ESP", "region", "La Rioja", "ES-RI", ["La Rioja", "", "", "", "", ""]),
    ("ESP", "region", "Madrid", "ES-MD", ["Comunidad de Madrid", "Community of Madrid", "Communauté de Madrid", "Autonome Gemeinschaft Madrid", "Madrid", "Comunidade de Madrid"]),
    ("ESP", "region", "Murcia", "ES-MC", ["Región de Murcia", "Region of Murcia", "Région de Murcie", "Region Murcia", "Murcia", "Região de Múrcia"]),
    ("ESP", "region", "País Vasco", "ES-PV", ["País Vasco", "Basque Country", "Pays basque", "Baskenland", "Euskadi", "País Basco"]),
    ("ESP", "region", "Valenciana", "ES-VC", ["Comunidad Valenciana", "Valencian Community", "Communauté valencienne", "Valencianische Gemeinschaft", "Comunitat Valenciana", "Comunidade Valenciana"]),
    ("GBR", "geonunit", "England", "GB-ENG", ["England", "", "Angleterre", "", "Inglaterra", "Inglaterra"]),
    ("GBR", "geonunit", "Scotland", "GB-SCT", ["Scotland", "", "Écosse", "Schottland", "Escocia", "Escócia"]),
    ("GBR", "geonunit", "Wales", "GB-WLS", ["Wales", "", "Pays de Galles", "", "Gales", "País de Gales"]),
    ("GBR", "geonunit", "Northern Ireland", "GB-NIR", ["Northern Ireland", "", "Irlande du Nord", "Nordirland", "Irlanda del Norte", "Irlanda do Norte"]),
    ("BEL", "region", "Flemish", "BE-VLG", ["Vlaanderen", "Flanders", "Flandre", "Flandern", "Flandes", "Flandres"]),
    ("BEL", "region", "Walloon", "BE-WAL", ["Wallonie", "Wallonia", "", "Wallonien", "Valonia", "Valónia"]),
];

/// The Japanese and Chinese names of the [`GROUPS`], by their code. A Japanese name ending in 地域圏
/// (region of France) is known without it too.
#[rustfmt::skip]
const GROUPS_CJK: &[(&str, &str, &str)] = &[
    ("FR-ARA", "オーヴェルニュ＝ローヌ＝アルプ地域圏", "奥弗涅-罗讷-阿尔卑斯"),
    ("FR-BFC", "ブルゴーニュ＝フランシュ＝コンテ地域圏", "勃艮第-弗朗什-孔泰"),
    ("FR-BRE", "ブルターニュ地域圏", "布列塔尼"),
    ("FR-CVL", "サントル＝ヴァル・ド・ロワール地域圏", "中央-卢瓦尔河谷"),
    ("FR-20R", "コルシカ", "科西嘉"),
    ("FR-GES", "グラン・テスト地域圏", "大东部"),
    ("FR-HDF", "オー＝ド＝フランス地域圏", "上法兰西"),
    ("FR-IDF", "イル＝ド＝フランス地域圏", "法兰西岛"),
    ("FR-NOR", "ノルマンディー地域圏", "诺曼底"),
    ("FR-NAQ", "ヌーヴェル＝アキテーヌ地域圏", "新阿基坦"),
    ("FR-OCC", "オクシタニー地域圏", "奥克西塔尼"),
    ("FR-PDL", "ペイ・ド・ラ・ロワール地域圏", "卢瓦尔河地区"),
    ("FR-PAC", "プロヴァンス＝アルプ＝コート・ダジュール地域圏", "普罗旺斯-阿尔卑斯-蓝色海岸"),
    ("IT-65", "アブルッツォ州", "阿布鲁佐"),
    ("IT-75", "プッリャ州", "普利亚"),
    ("IT-77", "バジリカータ州", "巴西利卡塔"),
    ("IT-78", "カラブリア州", "卡拉布里亚"),
    ("IT-72", "カンパニア州", "坎帕尼亚"),
    ("IT-45", "エミリア＝ロマーニャ州", "艾米利亚-罗马涅"),
    ("IT-36", "フリウリ＝ヴェネツィア・ジュリア州", "弗留利-威尼斯朱利亚"),
    ("IT-62", "ラツィオ州", "拉齐奥"),
    ("IT-42", "リグーリア州", "利古里亚"),
    ("IT-25", "ロンバルディア州", "伦巴第"),
    ("IT-57", "マルケ州", "马尔凯"),
    ("IT-67", "モリーゼ州", "莫利塞"),
    ("IT-21", "ピエモンテ州", "皮埃蒙特"),
    ("IT-88", "サルデーニャ州", "撒丁"),
    ("IT-82", "シチリア州", "西西里"),
    ("IT-52", "トスカーナ州", "托斯卡纳"),
    ("IT-32", "トレンティーノ＝アルト・アディジェ州", "特伦蒂诺-上阿迪杰"),
    ("IT-55", "ウンブリア州", "翁布里亚"),
    ("IT-23", "ヴァッレ・ダオスタ州", "瓦莱达奥斯塔"),
    ("IT-34", "ヴェネト州", "威尼托"),
    ("ES-AN", "アンダルシア州", "安达卢西亚"),
    ("ES-AR", "アラゴン州", "阿拉贡"),
    ("ES-AS", "アストゥリアス州", "阿斯图里亚斯"),
    ("ES-CN", "カナリア諸島", "加那利群岛"),
    ("ES-CB", "カンタブリア州", "坎塔布里亚"),
    ("ES-CL", "カスティーリャ・イ・レオン州", "卡斯蒂利亚-莱昂"),
    ("ES-CM", "カスティーリャ＝ラ・マンチャ州", "卡斯蒂利亚-拉曼恰"),
    ("ES-CT", "カタルーニャ州", "加泰罗尼亚"),
    ("ES-EX", "エストレマドゥーラ州", "埃斯特雷马杜拉"),
    ("ES-NC", "ナバラ州", "纳瓦拉"),
    ("ES-GA", "ガリシア州", "加利西亚"),
    ("ES-IB", "バレアレス諸島", "巴利阿里群岛"),
    ("ES-RI", "ラ・リオハ州", "拉里奥哈"),
    ("ES-MD", "マドリード州", "马德里自治区"),
    ("ES-MC", "ムルシア州", "穆尔西亚"),
    ("ES-PV", "バスク州", "巴斯克"),
    ("ES-VC", "バレンシア州", "巴伦西亚自治区"),
    ("GB-ENG", "イングランド", "英格兰"),
    ("GB-SCT", "スコットランド", "苏格兰"),
    ("GB-WLS", "ウェールズ", "威尔士"),
    ("GB-NIR", "北アイルランド", "北爱尔兰"),
    ("BE-VLG", "フランデレン地域", "弗拉芒"),
    ("BE-WAL", "ワロン地域", "瓦隆"),
];

struct Region {
    iso: String,
    country: usize,
    level: u8,
    name: String,
    en: String,
    fr: String,
    names: Vec<String>,
    codes: Vec<String>,
    label: (f64, f64),
    /// Each ring as arc numbers (`!n` backwards).
    rings: Vec<Vec<i32>>,
}

pub fn cmd(dir: &str) -> Result<(), String> {
    let mut files: HashMap<&str, Vec<u8>> = HashMap::new();
    let mut src_lines = String::new();
    for (name, sha) in SRC {
        let p = std::path::Path::new(dir).join(name);
        let bytes = std::fs::read(&p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
        let got = crate::font_subset::sha256_hex(&bytes);
        if got != *sha {
            return Err(format!("{}: SHA-256 {got}, expected {sha}", p.display()));
        }
        src_lines.push_str(&format!(
            "           {name} ({} bytes)\n             SHA-256 {sha}\n",
            bytes.len()
        ));
        files.insert(name, bytes);
    }
    let file = |n: &str, ext: &str| {
        files
            .get(format!("{n}.{ext}").as_str())
            .map(Vec::as_slice)
            .ok_or_else(|| format!("{n}.{ext} missing"))
    };
    let countries = dbf(file(COUNTRIES, "dbf")?)?;
    let rows = dbf(file(REGIONS, "dbf")?)?;
    let shapes = shp(file(REGIONS, "shp")?)?;
    if rows.len() != shapes.len() {
        return Err(format!(
            "{} attribute rows for {} shapes",
            rows.len(),
            shapes.len()
        ));
    }
    let (arcs, ring_arcs) = topology(&shapes);
    let regions = regions(&countries, &rows, &ring_arcs, &arcs)?;

    let mut out = b"BCREG\x01\0\0".to_vec();
    put_u16(&mut out, countries.len())?;
    let taken: BTreeSet<&str> = countries.iter().map(|c| col(c, "ADM0_A3")).collect();
    for c in &countries {
        let adm0 = col(c, "ADM0_A3");
        put_str(&mut out, adm0)?;
        // a dependency under its owner's code (Clipperton: FRA) has none of its own
        let iso3 = code(col(c, "ISO_A3_EH"));
        let own = iso3 == adm0 || !taken.contains(iso3);
        put_str(&mut out, if own { code(col(c, "ISO_A2_EH")) } else { "" })?;
        put_str(&mut out, if own { iso3 } else { "" })?;
        let (name, fr) = (col(c, "NAME_EN"), col(c, "NAME_FR"));
        put_str(&mut out, name)?;
        put_str(&mut out, fr)?;
        let mut names = Vec::new();
        for k in [
            "NAME",
            "NAME_LONG",
            "ADMIN",
            "FORMAL_EN",
            "FORMAL_FR",
            "NAME_SORT",
            "NAME_ALT",
            "BRK_NAME",
            "NAME_CIAWF",
            "NAME_DE",
            "NAME_ES",
            "NAME_JA",
            "NAME_PT",
            "NAME_ZH",
            "ABBREV",
        ] {
            add(&mut names, col(c, k), &[name, fr]);
        }
        for a in COUNTRY_ALIASES
            .iter()
            .filter(|a| a.0 == adm0)
            .flat_map(|a| a.1.split('|'))
        {
            add(&mut names, a, &[name, fr]);
        }
        put_names(&mut out, &names)?;
        put_label(&mut out, (number(c, "LABEL_X"), number(c, "LABEL_Y")))?;
    }
    out.extend_from_slice(
        &u32::try_from(arcs.len())
            .map_err(|e| e.to_string())?
            .to_le_bytes(),
    );
    let mut points = 0;
    for a in &arcs {
        points += put_points(&mut out, a)?;
    }
    put_u16(&mut out, regions.len())?;
    for r in &regions {
        put_str(&mut out, &r.iso)?;
        put_u16(&mut out, r.country)?;
        out.push(r.level);
        put_str(&mut out, &r.name)?;
        for n in [&r.en, &r.fr] {
            put_str(&mut out, if *n == r.name { "" } else { n })?;
        }
        put_names(&mut out, &r.names)?;
        put_names(&mut out, &r.codes)?;
        put_label(&mut out, r.label)?;
        put_u16(&mut out, r.rings.len())?;
        for ring in &r.rings {
            put_u16(&mut out, ring.len())?;
            for a in ring {
                put_var(&mut out, *a);
            }
        }
    }
    let root = crate::root();
    std::fs::write(root.join(OUT), &out).map_err(|e| format!("{OUT}: {e}"))?;
    let stats = format!(
        "{} countries, {} regions ({} of them groups), {} borders, {points} points",
        countries.len(),
        regions.len(),
        GROUPS.len(),
        arcs.len()
    );
    let source = format!(
        "ne_10m_regions.bin: the regions and states of the renderer's maps (crates/render/src/regions.rs),\n\
         made by `cargo xtask geo-bundle --regions DIR` (xtask/src/geo_regions.rs) from Natural Earth.\n\n\
         Upstream:  Natural Earth, 1:10m Cultural Vectors (https://www.naturalearthdata.com/):\n\
         \x20          Admin 1 - States, Provinces, without large lakes; Admin 0 - Countries (attributes)\n\
         Copy read: the unmodified shapefiles in the conda-forge package\n\
         \x20          noarch/cartopy_offlinedata-0.26.0-pyh5ded981_0.conda, SHA-256\n\
         \x20          f1e2fe384fe95d1911421667d872f404324ecf10a46d0c5647de786c2d4d82f8,\n\
         \x20          under share/cartopy/shapefiles/natural_earth/cultural/. The package's own licence\n\
         \x20          label (GPL-3.0-only) is for other files in it; its\n\
         \x20          share/cartopy/licenses/LICENSE_NACISCDN_NaturalEarth says that Natural Earth's are\n\
         \x20          in the public domain. Nothing else of the package was used.\n\
         Same files: https://github.com/nvkelso/natural-earth-vector, tag v5.1.2, 10m_cultural/\n\
         Sources:\n{src_lines}\
         Licence:   public domain (https://www.naturalearthdata.com/about/terms-of-use/)\n\
         Kept:      codes, names (English, French, German, Spanish, Japanese, Portuguese, Chinese, local),\n\
         \x20          abbreviations, label points; borders quantized to 0.01 degree and simplified by at\n\
         \x20          most {} degree, islands under {} square degree left out\n\
         Added:     the regions of France, Italy, Spain, Belgium and the United Kingdom that group\n\
         \x20          Natural Earth's areas, their ISO 3166-2 codes and names, and other names of\n\
         \x20          countries (our own tables in xtask/src/geo_regions.rs)\n\
         Output:    {stats}, {} bytes\n\
         \x20          SHA-256 {}\n",
        format_args!("{:.3}", TOLERANCE / 100.0),
        SMALL / 10_000.0,
        out.len(),
        crate::font_subset::sha256_hex(&out),
    );
    std::fs::write(root.join(SOURCE), source).map_err(|e| format!("{SOURCE}: {e}"))?;
    println!("geo-bundle --regions: {stats}: {OUT} ({} bytes)", out.len());
    Ok(())
}

// --- shapefiles ---

type Row = HashMap<String, String>;

fn u32_at(b: &[u8], at: usize) -> Result<usize, String> {
    b.get(at..at + 4)
        .and_then(|s| s.try_into().ok())
        .map(|s| u32::from_le_bytes(s) as usize)
        .ok_or_else(|| "file too short".into())
}

fn f64_at(b: &[u8], at: usize) -> Result<f64, String> {
    b.get(at..at + 8)
        .and_then(|s| s.try_into().ok())
        .map(f64::from_le_bytes)
        .ok_or_else(|| "file too short".into())
}

/// The rows of a dBASE III table (UTF-8 text).
fn dbf(b: &[u8]) -> Result<Vec<Row>, String> {
    let n = u32_at(b, 4)?;
    let sizes = u32_at(b, 8)?;
    let (head, len) = (sizes & 0xffff, sizes >> 16);
    let mut fields = Vec::new();
    let mut at = 32;
    while let Some(d) = b.get(at..at + 32).filter(|d| d[0] != 0x0d) {
        let name: Vec<u8> = d[..11].iter().copied().take_while(|c| *c != 0).collect();
        fields.push((String::from_utf8_lossy(&name).into_owned(), usize::from(d[16])));
        at += 32;
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mut at = head + i * len + 1;
        let mut row = Row::new();
        for (name, w) in &fields {
            let v = b.get(at..at + w).ok_or("file too short")?;
            let v = String::from_utf8_lossy(v);
            row.insert(name.clone(), v.trim_matches(['\0', ' ', '\t']).to_string());
            at += w;
        }
        out.push(row);
    }
    Ok(out)
}

/// The rings of each polygon record, quantized to 1/100 °, repeated points dropped, not closed.
fn shp(b: &[u8]) -> Result<Vec<Vec<Vec<Pt>>>, String> {
    let mut out = Vec::new();
    let mut at = 100;
    while at + 12 <= b.len() {
        let words = b[at + 4..at + 8]
            .iter()
            .fold(0usize, |n, x| n << 8 | usize::from(*x));
        let rec = at + 8;
        let mut rings = Vec::new();
        if u32_at(b, rec)? == 5 {
            let (parts, points) = (u32_at(b, rec + 36)?, u32_at(b, rec + 40)?);
            let first = rec + 44 + 4 * parts;
            for p in 0..parts {
                let from = u32_at(b, rec + 44 + 4 * p)?;
                let to = if p + 1 < parts {
                    u32_at(b, rec + 48 + 4 * p)?
                } else {
                    points
                };
                let mut ring: Vec<Pt> = Vec::new();
                for i in from..to {
                    let q = |x: f64| (x * 100.0).round() as i32;
                    let pt = (q(f64_at(b, first + 16 * i)?), q(f64_at(b, first + 16 * i + 8)?));
                    if ring.last() != Some(&pt) {
                        ring.push(pt);
                    }
                }
                if ring.len() > 1 && ring.first() == ring.last() {
                    ring.pop();
                }
                if ring.len() >= 3 {
                    rings.push(ring);
                }
            }
        }
        out.push(rings);
        at = rec + 2 * words;
    }
    Ok(out)
}

// --- borders ---

fn area(ring: &[Pt]) -> f64 {
    let next = ring.iter().cycle().skip(1);
    let twice: f64 = ring
        .iter()
        .zip(next)
        .map(|(a, b)| f64::from(a.0) * f64::from(b.1) - f64::from(b.0) * f64::from(a.1))
        .sum();
    (twice / 2.0).abs()
}

/// The arcs of the shapes' rings, and each ring as arc numbers (`!n` backwards).
fn topology(shapes: &[Vec<Vec<Pt>>]) -> (Vec<Vec<Pt>>, Vec<Vec<Vec<i32>>>) {
    // islands too small to see
    let kept: Vec<Vec<&Vec<Pt>>> = shapes
        .iter()
        .map(|rings| {
            let most = rings.iter().map(|r| area(r)).fold(0.0, f64::max);
            rings
                .iter()
                .filter(|r| {
                    let a = area(r);
                    a >= SMALL || a >= most
                })
                .collect()
        })
        .collect();
    // borders meet at the points that do not always have the same two neighbours
    let mut sides: HashMap<Pt, (Pt, Pt)> = HashMap::new();
    let mut meet: BTreeSet<Pt> = BTreeSet::new();
    for ring in kept.iter().flatten() {
        let n = ring.len();
        for (i, p) in ring.iter().enumerate() {
            let (a, b) = (ring[(i + n - 1) % n], ring[(i + 1) % n]);
            let s = (a.min(b), a.max(b));
            if *sides.entry(*p).or_insert(s) != s {
                meet.insert(*p);
            }
        }
    }
    let mut numbers: HashMap<Vec<Pt>, i32> = HashMap::new();
    let mut arcs: Vec<Vec<Pt>> = Vec::new();
    let mut number = |arc: Vec<Pt>| -> i32 {
        let back: Vec<Pt> = arc.iter().rev().copied().collect();
        if let Some(n) = numbers.get(&arc) {
            return *n;
        }
        if let Some(n) = numbers.get(&back) {
            return !*n;
        }
        let n = arcs.len() as i32;
        arcs.push(arc.clone());
        numbers.insert(arc, n);
        n
    };
    let rings: Vec<Vec<Vec<i32>>> = kept
        .iter()
        .map(|rings| {
            rings
                .iter()
                .map(|ring| {
                    // start where borders meet, else at the ring's lowest point
                    let start = ring
                        .iter()
                        .position(|p| meet.contains(p))
                        .or_else(|| ring.iter().enumerate().min_by_key(|(_, p)| **p).map(|(i, _)| i))
                        .unwrap_or(0);
                    let mut arc = vec![ring[start]];
                    let mut out = Vec::new();
                    for p in ring.iter().cycle().skip(start + 1).take(ring.len()) {
                        arc.push(*p);
                        if meet.contains(p) {
                            out.push(number(std::mem::replace(&mut arc, vec![*p])));
                        }
                    }
                    if arc.len() > 1 {
                        out.push(number(arc));
                    }
                    out
                })
                .collect()
        })
        .collect();
    let mut thin: Vec<Vec<Pt>> = arcs.iter().map(|a| simplify(a)).collect();
    // a region that simplification flattened keeps its borders whole
    for region in &rings {
        let flat = region
            .iter()
            .all(|r| points_of(r, &thin).len() < 3 || area(&points_of(r, &thin)) < 1.0);
        if flat {
            for a in region.iter().flatten() {
                let a = if *a < 0 { !*a } else { *a } as usize;
                thin[a] = arcs[a].clone();
            }
        }
    }
    (thin, rings)
}

/// The points of a ring of arcs, not closed.
fn points_of(ring: &[i32], arcs: &[Vec<Pt>]) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for a in ring {
        let mut pts = arcs[if *a < 0 { !*a } else { *a } as usize].clone();
        if *a < 0 {
            pts.reverse();
        }
        out.pop();
        out.extend(pts);
    }
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// The points of a border (its ends always) from which no other is farther than [`TOLERANCE`]
/// (Douglas-Peucker); a closed border is halved at the point farthest from its start.
fn simplify(arc: &[Pt]) -> Vec<Pt> {
    let n = arc.len();
    if n < 3 {
        return arc.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut todo = Vec::new();
    if arc[0] == arc[n - 1] {
        let d = |p: &Pt| (f64::from(p.0 - arc[0].0)).hypot(f64::from(p.1 - arc[0].1));
        let far = (1..n - 1)
            .max_by(|a, b| d(&arc[*a]).total_cmp(&d(&arc[*b])))
            .unwrap_or(1);
        keep[far] = true;
        todo.extend([(0, far), (far, n - 1)]);
    } else {
        todo.push((0, n - 1));
    }
    while let Some((a, b)) = todo.pop() {
        let (p, q) = (arc[a], arc[b]);
        let (dx, dy) = (f64::from(q.0 - p.0), f64::from(q.1 - p.1));
        let len = dx.hypot(dy);
        let far = |i: usize| {
            let (x, y) = (f64::from(arc[i].0 - p.0), f64::from(arc[i].1 - p.1));
            if len == 0.0 {
                x.hypot(y)
            } else {
                (x * dy - y * dx).abs() / len
            }
        };
        if let Some(i) = (a + 1..b).max_by(|i, j| far(*i).total_cmp(&far(*j)))
            && far(i) > TOLERANCE
        {
            keep[i] = true;
            todo.extend([(a, i), (i, b)]);
        }
    }
    arc.iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(p, _)| *p)
        .collect()
}

// --- regions ---

fn col<'a>(r: &'a Row, k: &str) -> &'a str {
    r.get(k).map_or("", String::as_str)
}

fn number(r: &Row, k: &str) -> f64 {
    col(r, k).parse().unwrap_or(0.0)
}

fn code(s: &str) -> &str {
    if s.starts_with('-') { "" } else { s }
}

/// Adds each name of `text` (`|` between them) that is new and not one of `besides`; a name
/// whose characters were lost upstream (`Yuk¢n`) is left out.
fn add(names: &mut Vec<String>, text: &str, besides: &[&str]) {
    for n in text.split('|').map(str::trim) {
        let lost = n
            .chars()
            .any(|c| ('\u{80}'..'\u{c0}').contains(&c) || c == '\u{fffd}' || c == '?');
        if !n.is_empty() && !lost && !besides.contains(&n) && !names.iter().any(|x| x == n) {
            names.push(n.to_string());
        }
    }
}

fn put_names(out: &mut Vec<u8>, names: &[String]) -> Result<(), String> {
    out.push(u8::try_from(names.len()).map_err(|e| e.to_string())?);
    names.iter().try_for_each(|n| put_str(out, n))
}

fn put_label(out: &mut Vec<u8>, (lon, lat): (f64, f64)) -> Result<(), String> {
    for c in [lon, lat] {
        let c = i16::try_from((c * 100.0).round() as i32).map_err(|_| "label out of range")?;
        out.extend_from_slice(&c.to_le_bytes());
    }
    Ok(())
}

fn regions(
    countries: &[Row],
    rows: &[Row],
    rings: &[Vec<Vec<i32>>],
    arcs: &[Vec<Pt>],
) -> Result<Vec<Region>, String> {
    let country_of: HashMap<&str, usize> = countries
        .iter()
        .enumerate()
        .map(|(i, c)| (col(c, "ADM0_A3"), i))
        .collect();
    // a code several areas share is the largest one's (New South Wales, not Lord Howe Island),
    // or no region's when none is far larger than the others
    let size = |i: usize| -> f64 {
        let rings = rings.get(i).into_iter().flatten();
        rings.map(|r| area(&points_of(r, arcs))).sum()
    };
    let mut uses: BTreeMap<&str, Vec<(f64, usize)>> = BTreeMap::new();
    for (i, r) in rows.iter().enumerate() {
        uses.entry(col(r, "iso_3166_2")).or_default().push((size(i), i));
    }
    let owner: HashMap<&str, usize> = uses
        .into_iter()
        .filter_map(|(iso, mut l)| {
            l.sort_by(|a, b| b.0.total_cmp(&a.0));
            match l.as_slice() {
                [(_, i)] => Some((iso, *i)),
                [(first, i), (second, _), ..] if *first >= 10.0 * second => Some((iso, *i)),
                _ => None,
            }
        })
        .collect();
    let mut out = Vec::new();
    for (adm0, column, value, iso, names) in GROUPS {
        let members: Vec<usize> = (0..rows.len())
            .filter(|i| col(&rows[*i], "adm0_a3") == *adm0 && col(&rows[*i], column) == *value)
            .collect();
        if members.is_empty() {
            return Err(format!("no member of {iso} ({column} {value})"));
        }
        let [name, en, fr, more @ ..] = names;
        let or = |n: &'static str| if n.is_empty() { *name } else { n };
        let mut also = Vec::new();
        for n in more.iter().chain([value]) {
            add(&mut also, n, &[name, en, fr]);
        }
        let (_, ja, zh) = GROUPS_CJK
            .iter()
            .find(|x| x.0 == *iso)
            .ok_or_else(|| format!("no Japanese and Chinese names of {iso}"))?;
        for n in [Some(*ja), ja.strip_suffix("地域圏"), Some(*zh)]
            .into_iter()
            .flatten()
        {
            add(&mut also, n, &[name, en, fr]);
        }
        let outline = dissolve(members.iter().flat_map(|i| &rings[*i]), arcs)?;
        let label = outline
            .iter()
            .map(|r| points_of(r, arcs))
            .max_by(|a, b| area(a).total_cmp(&area(b)))
            .map_or((0.0, 0.0), |r| centroid(&r));
        out.push(Region {
            iso: (*iso).to_string(),
            country: *country_of.get(adm0).ok_or("unknown country")?,
            level: 1,
            name: (*name).to_string(),
            en: or(en).to_string(),
            fr: or(fr).to_string(),
            names: also,
            codes: Vec::new(),
            label,
            rings: outline,
        });
    }
    for (i, (r, rings)) in rows.iter().zip(rings).enumerate() {
        let (name, en, fr) = (col(r, "name"), col(r, "name_en"), col(r, "name_fr"));
        let name = if name.is_empty() { en } else { name };
        let Some(&country) = country_of.get(col(r, "adm0_a3")) else {
            continue;
        };
        if name.is_empty() || rings.is_empty() {
            continue;
        }
        let or = |n: &str| {
            if n.is_empty() {
                name.to_string()
            } else {
                n.to_string()
            }
        };
        let mut codes = Vec::new();
        for k in ["postal", "abbrev"] {
            add(&mut codes, col(r, k), &[name]);
        }
        let mut names = Vec::new();
        let besides: Vec<&str> = [name, en, fr]
            .into_iter()
            .chain(codes.iter().map(String::as_str))
            .collect();
        for k in [
            "name_local",
            "name_alt",
            "gn_name",
            "name_de",
            "name_es",
            "name_ja",
            "name_pt",
            "name_zh",
        ] {
            for n in col(r, k).split('|') {
                // an abbreviation among the other names (`TX|Tex.`)
                if n.ends_with('.') || (n.len() < 4 && n.is_ascii()) {
                    continue;
                }
                add(&mut names, n, &besides);
            }
        }
        let iso = col(r, "iso_3166_2");
        let own = !iso.starts_with('-') && !iso.ends_with('~') && owner.get(iso) == Some(&i);
        out.push(Region {
            iso: if own { iso.to_string() } else { String::new() },
            country,
            level: 2,
            name: name.to_string(),
            en: or(en),
            fr: or(fr),
            names,
            codes,
            label: (number(r, "longitude"), number(r, "latitude")),
            rings: rings.clone(),
        });
    }
    // another name that several regions of a country have is that of what they are in
    // (`Brittany` for each of its departments)
    let mut shared: HashMap<(usize, String), usize> = HashMap::new();
    for r in &out {
        for n in &r.names {
            *shared.entry((r.country, n.clone())).or_default() += 1;
        }
    }
    for r in out.iter_mut().filter(|r| r.level == 2) {
        let country = r.country;
        r.names.retain(|n| shared.get(&(country, n.clone())) == Some(&1));
    }
    Ok(out)
}

/// The outline of several areas together: the borders two of them share cancel out (one runs
/// each way), the others are joined end to end.
fn dissolve<'a>(
    rings: impl Iterator<Item = &'a Vec<i32>>,
    arcs: &[Vec<Pt>],
) -> Result<Vec<Vec<i32>>, String> {
    let mut net: BTreeMap<i32, i32> = BTreeMap::new();
    for a in rings.flatten() {
        let (arc, way) = if *a < 0 { (!*a, -1) } else { (*a, 1) };
        *net.entry(arc).or_default() += way;
    }
    let ends = |a: i32| -> Option<(Pt, Pt)> {
        let arc = arcs.get(usize::try_from(if a < 0 { !a } else { a }).ok()?)?;
        let (p, q) = (*arc.first()?, *arc.last()?);
        Some(if a < 0 { (q, p) } else { (p, q) })
    };
    let mut from: BTreeMap<Pt, Vec<i32>> = BTreeMap::new();
    for (arc, n) in net {
        let a = if n < 0 { !arc } else { arc };
        for _ in 0..n.abs() {
            from.entry(ends(a).ok_or("no such border")?.0)
                .or_default()
                .push(a);
        }
    }
    let mut out = Vec::new();
    while let Some((&start, _)) = from.iter().find(|(_, l)| !l.is_empty()) {
        let mut ring = Vec::new();
        let mut at = start;
        while ring.is_empty() || at != start {
            let next = from
                .get_mut(&at)
                .and_then(Vec::pop)
                .ok_or("an outline does not close")?;
            ring.push(next);
            at = ends(next).ok_or("no such border")?.1;
        }
        out.push(ring);
    }
    Ok(out)
}

/// The centre of a ring, in degrees.
fn centroid(ring: &[Pt]) -> (f64, f64) {
    let (mut x, mut y, mut a) = (0.0, 0.0, 0.0);
    for (p, q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let (px, py, qx, qy) = (f64::from(p.0), f64::from(p.1), f64::from(q.0), f64::from(q.1));
        let w = px * qy - qx * py;
        x += (px + qx) * w;
        y += (py + qy) * w;
        a += w;
    }
    if a == 0.0 {
        return ring
            .first()
            .map_or((0.0, 0.0), |p| (f64::from(p.0) / 100.0, f64::from(p.1) / 100.0));
    }
    (x / (3.0 * a) / 100.0, y / (3.0 * a) / 100.0)
}
