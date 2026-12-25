//! Writes one small workbook as each of the files `Excel.Workbook` reads: `.xlsx`, `.xlsb`, `.xls`
//! of Excel 97 (version 8) and of Excel 95 (version 5, in a code page), and `.ods`. Written from the
//! public specifications for the tests and the fuzzers' seeds; nothing here comes from a file of
//! another program.
//!
//! Role: write excel (test)

use std::collections::BTreeMap;

/// What a cell holds.
#[derive(Clone, Debug, PartialEq)]
pub enum V {
    Number(f64),
    Text(String),
    /// A text with two formats and, where the file can, a phonetic text.
    Rich(String),
    Logical(bool),
    /// An error's code.
    Error(u8),
    /// A serial number of whole days and seconds of the day, shown as a date and time.
    Moment(u32, u32),
    /// Seconds, shown as a duration.
    Time(u32),
    /// A formula's kept value.
    Formula(Box<V>),
    /// A format and no value.
    Blank,
}

pub struct Table {
    pub name: String,
    /// The first and last rows, the first and last columns.
    pub rows: (u32, u32),
    pub cols: (u32, u32),
    /// The columns' names, when no header row shows them.
    pub headless: Option<Vec<String>>,
}

#[derive(Default)]
pub struct Sheet {
    pub name: String,
    pub hidden: bool,
    pub cells: BTreeMap<(u32, u32), V>,
    pub tables: Vec<Table>,
}

pub struct Name {
    pub name: String,
    pub hidden: bool,
    pub local: Option<u32>,
    pub sheet: u32,
    pub rows: (u32, u32),
    pub cols: (u32, u32),
}

#[derive(Default)]
pub struct Book {
    pub sheets: Vec<Sheet>,
    pub names: Vec<Name>,
    pub date1904: bool,
}

const ERRORS: [(u8, &str); 7] = [
    (0x00, "#NULL!"),
    (0x07, "#DIV/0!"),
    (0x0F, "#VALUE!"),
    (0x17, "#REF!"),
    (0x1D, "#NAME?"),
    (0x24, "#NUM!"),
    (0x2A, "#N/A"),
];

pub fn error_text(code: u8) -> &'static str {
    ERRORS.iter().find(|(c, _)| *c == code).unwrap().1
}

/// The cell formats of every file: a number, a date and time (a format of the workbook's own, in
/// French order), a duration, a number whose format has a letter that is none of a date's.
const FORMATS: [u16; 4] = [0, 164, 46, 165];
const CODES: [(u16, &str); 2] = [(164, "dd/mm/yyyy hh:mm:ss"), (165, "0.00\\ \"day\"")];

fn style(v: &V) -> u16 {
    match v {
        V::Moment(..) => 1,
        V::Time(_) => 2,
        V::Formula(v) => style(v),
        V::Number(n) if *n < 0.0 => 3,
        _ => 0,
    }
}

fn serial(v: &V) -> f64 {
    match v {
        V::Moment(d, s) => f64::from(*d) + f64::from(*s) / 86_400.0,
        V::Time(s) => f64::from(*s) / 86_400.0,
        V::Number(n) => *n,
        _ => 0.0,
    }
}

fn xml(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
        .replace('\n', "&#10;")
}

/// A number as Excel's XML writes it: 15 digits when they are enough, else 17.
fn digits(n: f64) -> String {
    let short = format!("{n:.14e}");
    if short.parse::<f64>().unwrap() == n {
        short
    } else {
        format!("{n:.16e}")
    }
}

pub fn col_name(mut c: u32) -> String {
    let mut s = String::new();
    c += 1;
    while c > 0 {
        s.insert(0, char::from(b'A' + ((c - 1) % 26) as u8));
        c = (c - 1) / 26;
    }
    s
}

fn at(r: u32, c: u32) -> String {
    format!("{}{}", col_name(c), r + 1)
}

fn zip(parts: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let mut pkg = bicraft_opc::Package::default();
    for (n, d) in parts {
        pkg.put(&n, d, false);
    }
    pkg.to_bytes().unwrap()
}

fn relations(targets: &[(String, String)]) -> Vec<u8> {
    let mut s = String::from(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let base = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    for (i, (kind, t)) in targets.iter().enumerate() {
        s.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"{base}/{kind}\" Target=\"{t}\"/>",
            i + 1
        ));
    }
    (s + "</Relationships>").into_bytes()
}

/// The parts both packages of Excel have: the types, the relations of the package, the
/// workbook, the sheets and their tables.
fn office_parts(b: &Book, ext: &str) -> Vec<(String, Vec<u8>)> {
    let bin = ext == "bin";
    let main = if bin {
        "application/vnd.ms-excel.sheet.binary.macroEnabled.main"
    } else {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
    };
    let kind = |n: &str| match (bin, n) {
        (true, n) => format!("application/vnd.ms-excel.{n}"),
        (false, n) => format!("application/vnd.openxmlformats-officedocument.spreadsheetml.{n}+xml"),
    };
    let mut types = format!(
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"{ext}\" ContentType=\"{main}\"/>\
         <Override PartName=\"/xl/styles.{ext}\" ContentType=\"{}\"/>\
         <Override PartName=\"/xl/sharedStrings.{ext}\" ContentType=\"{}\"/>",
        kind("styles"),
        kind("sharedStrings"),
    );
    let mut links = Vec::new();
    let mut parts = Vec::new();
    let mut tables = 0;
    for (i, s) in b.sheets.iter().enumerate() {
        let n = i + 1;
        links.push(("worksheet".to_string(), format!("worksheets/sheet{n}.{ext}")));
        let of = kind("worksheet");
        types.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{n}.{ext}\" ContentType=\"{of}\"/>"
        ));
        let mut own = Vec::new();
        for _ in &s.tables {
            tables += 1;
            own.push(("table".to_string(), format!("../tables/table{tables}.{ext}")));
            let of = kind("table");
            types.push_str(&format!(
                "<Override PartName=\"/xl/tables/table{tables}.{ext}\" ContentType=\"{of}\"/>"
            ));
        }
        if !own.is_empty() {
            parts.push((
                format!("xl/worksheets/_rels/sheet{n}.{ext}.rels"),
                relations(&own),
            ));
        }
    }
    links.push(("styles".into(), format!("styles.{ext}")));
    links.push(("sharedStrings".into(), format!("sharedStrings.{ext}")));
    parts.push(("[Content_Types].xml".into(), (types + "</Types>").into_bytes()));
    let doc = [("officeDocument".to_string(), format!("xl/workbook.{ext}"))];
    parts.push(("_rels/.rels".into(), relations(&doc)));
    parts.push((format!("xl/_rels/workbook.{ext}.rels"), relations(&links)));
    parts
}

fn reference(b: &Book, n: &Name) -> String {
    let sheet = b.sheets[n.sheet as usize].name.replace('\'', "''");
    let ((r0, r1), (c0, c1)) = (n.rows, n.cols);
    if (r0, r1) == (0, 1_048_575) {
        return format!("'{sheet}'!${}:${}", col_name(c0), col_name(c1));
    }
    format!(
        "'{sheet}'!${}${}:${}${}",
        col_name(c0),
        r0 + 1,
        col_name(c1),
        r1 + 1
    )
}

const MAIN: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
                    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";

pub fn xlsx(b: &Book) -> Vec<u8> {
    let mut parts = office_parts(b, "xml");
    let mut wb = format!(
        "<workbook {MAIN}><workbookPr date1904=\"{}\"/><sheets>",
        u8::from(b.date1904)
    );
    let mut shared: Vec<String> = Vec::new();
    let mut tables = 0;
    for (i, s) in b.sheets.iter().enumerate() {
        let n = i + 1;
        let state = if s.hidden { " state=\"hidden\"" } else { "" };
        wb.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{n}\"{state} r:id=\"rId{n}\"/>",
            xml(&s.name)
        ));
        let mut x = format!("<worksheet {MAIN}><sheetData>");
        let mut row = None;
        for ((r, c), v) in &s.cells {
            if row != Some(*r) {
                x.push_str(if row.is_some() { "</row>" } else { "" });
                x.push_str(&format!("<row r=\"{}\">", r + 1));
                row = Some(*r);
            }
            let (f, v) = match v {
                V::Formula(v) => ("<f>1</f>", &**v),
                v => ("", v),
            };
            let (kind, text) = match v {
                V::Blank => ("n", None),
                V::Text(t) | V::Rich(t) if f.is_empty() => {
                    shared.push(match v {
                        V::Rich(t) => format!(
                            "<si><r><t xml:space=\"preserve\">{}</t></r><r><rPr><b/></rPr><t>z</t></r><rPh sb=\"0\" eb=\"1\"><t>pho</t></rPh></si>",
                            xml(t)
                        ),
                        _ => format!("<si><t xml:space=\"preserve\">{}</t></si>", xml(t)),
                    });
                    ("s", Some((shared.len() - 1).to_string()))
                }
                V::Text(t) | V::Rich(t) => ("str", Some(xml(t))),
                V::Logical(l) => ("b", Some(u8::from(*l).to_string())),
                V::Error(e) => ("e", Some(error_text(*e).to_string())),
                v => ("n", Some(digits(serial(v)))),
            };
            let text = text.map(|t| format!("<v>{t}</v>")).unwrap_or_default();
            x.push_str(&format!(
                "<c r=\"{}\" s=\"{}\" t=\"{kind}\">{f}{text}</c>",
                at(*r, *c),
                style(v)
            ));
        }
        x.push_str(if row.is_some() {
            "</row></sheetData>"
        } else {
            "</sheetData>"
        });
        if !s.tables.is_empty() {
            x.push_str(&format!("<tableParts count=\"{}\">", s.tables.len()));
            for (k, t) in s.tables.iter().enumerate() {
                x.push_str(&format!("<tablePart r:id=\"rId{}\"/>", k + 1));
                tables += 1;
                let range = format!("{}:{}", at(t.rows.0, t.cols.0), at(t.rows.1, t.cols.1));
                let head = if t.headless.is_some() {
                    " headerRowCount=\"0\""
                } else {
                    ""
                };
                let mut y = format!(
                    "<table {MAIN} id=\"{tables}\" name=\"{0}\" displayName=\"{0}\" ref=\"{range}\"{head}><tableColumns>",
                    xml(&t.name)
                );
                for (j, c) in table_columns(s, t).iter().enumerate() {
                    y.push_str(&format!("<tableColumn id=\"{}\" name=\"{}\"/>", j + 1, xml(c)));
                }
                y.push_str("</tableColumns></table>");
                parts.push((format!("xl/tables/table{tables}.xml"), y.into_bytes()));
            }
            x.push_str("</tableParts>");
        }
        parts.push((
            format!("xl/worksheets/sheet{n}.xml"),
            (x + "</worksheet>").into_bytes(),
        ));
    }
    wb.push_str("</sheets><definedNames>");
    for n in &b.names {
        let local = n
            .local
            .map(|l| format!(" localSheetId=\"{l}\""))
            .unwrap_or_default();
        let hidden = if n.hidden { " hidden=\"1\"" } else { "" };
        wb.push_str(&format!(
            "<definedName name=\"{}\"{local}{hidden}>{}</definedName>",
            xml(&n.name),
            xml(&reference(b, n))
        ));
    }
    parts.push((
        "xl/workbook.xml".into(),
        (wb + "</definedNames></workbook>").into_bytes(),
    ));
    let codes: String = CODES
        .iter()
        .map(|(i, c)| format!("<numFmt numFmtId=\"{i}\" formatCode=\"{}\"/>", xml(c)))
        .collect();
    let xfs: String = FORMATS
        .iter()
        .map(|f| format!("<xf numFmtId=\"{f}\"/>"))
        .collect();
    let styles = format!(
        "<styleSheet {MAIN}><numFmts>{codes}</numFmts><fonts><font/></fonts><fills><fill/></fills>\
         <borders><border/></borders><cellStyleXfs><xf/></cellStyleXfs><cellXfs>{xfs}</cellXfs></styleSheet>"
    );
    parts.push(("xl/styles.xml".into(), styles.into_bytes()));
    parts.push((
        "xl/sharedStrings.xml".into(),
        format!("<sst {MAIN}>{}</sst>", shared.concat()).into_bytes(),
    ));
    zip(parts)
}

/// The columns' names of a table: its own, or the texts of its header row.
fn table_columns(s: &Sheet, t: &Table) -> Vec<String> {
    if let Some(h) = &t.headless {
        return h.clone();
    }
    let text = |c| match s.cells.get(&(t.rows.0, c)) {
        Some(V::Text(t)) => t.clone(),
        _ => format!("Column{}", c + 1),
    };
    (t.cols.0..=t.cols.1).map(text).collect()
}

/// A double's 30-bit form ([MS-XLS] 2.5.217), when it has one.
fn rk(n: f64) -> Option<u32> {
    for (bit, v) in [(0u32, n), (1, n * 100.0)] {
        let back = |x: f64| if bit == 1 { x / 100.0 } else { x };
        if v.fract() == 0.0 && v.abs() < 536_870_912.0 && back(v) == n {
            return Some(((v as i32) << 2) as u32 | 2 | bit);
        }
        if v.to_bits() & 0x3_FFFF_FFFF == 0 && back(v) == n {
            return Some((v.to_bits() >> 32) as u32 | bit);
        }
    }
    None
}

fn wide(t: &str) -> Vec<u8> {
    t.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A record of a binary workbook ([MS-XLSB] 2.1.4).
fn brt(out: &mut Vec<u8>, kind: u32, body: &[u8]) {
    out.push((kind & 0x7F) as u8 | if kind > 0x7F { 0x80 } else { 0 });
    if kind > 0x7F {
        out.push((kind >> 7) as u8);
    }
    let mut n = body.len();
    loop {
        let more = n > 0x7F;
        out.push((n & 0x7F) as u8 | if more { 0x80 } else { 0 });
        n >>= 7;
        if !more {
            break;
        }
    }
    out.extend_from_slice(body);
}

fn le(parts: &[u32]) -> Vec<u8> {
    parts.iter().flat_map(|p| p.to_le_bytes()).collect()
}

fn long(t: &str) -> Vec<u8> {
    let w = wide(t);
    [&le(&[(w.len() / 2) as u32])[..], &w].concat()
}

pub fn xlsb(b: &Book) -> Vec<u8> {
    zip(xlsb_parts(b))
}

pub fn xlsb_parts(b: &Book) -> Vec<(String, Vec<u8>)> {
    let mut parts = office_parts(b, "bin");
    let mut wb = Vec::new();
    brt(&mut wb, 131, &[]);
    brt(
        &mut wb,
        153,
        &[&le(&[u32::from(b.date1904), 0])[..], &long("")].concat(),
    );
    brt(&mut wb, 143, &[]);
    let mut shared: Vec<Vec<u8>> = Vec::new();
    let mut tables = 0;
    for (i, s) in b.sheets.iter().enumerate() {
        let n = i as u32 + 1;
        let id = long(&format!("rId{n}"));
        brt(
            &mut wb,
            156,
            &[&le(&[u32::from(s.hidden), n])[..], &id, &long(&s.name)].concat(),
        );
        let mut x = Vec::new();
        brt(&mut x, 129, &[]);
        brt(&mut x, 145, &[]);
        let mut row = None;
        for ((r, c), v) in &s.cells {
            if row != Some(*r) {
                brt(
                    &mut x,
                    0,
                    &[&le(&[*r, 0])[..], &[0x2C, 1, 0, 0, 0], &le(&[1, *c, *c])].concat(),
                );
                row = Some(*r);
            }
            let (f, v) = match v {
                V::Formula(v) => (true, &**v),
                v => (false, v),
            };
            let mut body = le(&[*c, u32::from(style(v))]);
            let kind = match v {
                V::Blank => 1,
                V::Text(t) | V::Rich(t) if f => {
                    body.extend(long(t));
                    8
                }
                V::Text(t) if t.len() % 3 == 0 => {
                    body.extend(long(t));
                    6
                }
                V::Text(t) => {
                    shared.push([&[0u8][..], &long(t)].concat());
                    body.extend(le(&[shared.len() as u32 - 1]));
                    7
                }
                V::Rich(t) => {
                    // a run of another format from the last letter, then the phonetic text
                    let own = t.encode_utf16().count() as u16;
                    let mut s = vec![3u8];
                    s.extend(long(&format!("{t}z")));
                    s.extend(le(&[1]));
                    s.extend(own.to_le_bytes());
                    s.extend([0, 0]);
                    s.extend(long("pho"));
                    s.extend(le(&[1]));
                    s.extend([0u8; 8]);
                    shared.push(s);
                    body.extend(le(&[shared.len() as u32 - 1]));
                    7
                }
                V::Logical(l) => {
                    body.push(u8::from(*l));
                    if f { 10 } else { 4 }
                }
                V::Error(e) => {
                    body.push(*e);
                    if f { 11 } else { 3 }
                }
                v => match rk(serial(v)).filter(|_| !f) {
                    Some(bits) => {
                        body.extend(le(&[bits]));
                        2
                    }
                    None => {
                        body.extend(serial(v).to_le_bytes());
                        if f { 9 } else { 5 }
                    }
                },
            };
            if f {
                // the formula 1
                body.extend([0, 0]);
                body.extend(le(&[3]));
                body.extend([0x1E, 1, 0]);
                body.extend(le(&[0]));
            }
            brt(&mut x, kind, &body);
        }
        brt(&mut x, 146, &[]);
        if !s.tables.is_empty() {
            brt(&mut x, 660, &le(&[s.tables.len() as u32]));
            for (k, t) in s.tables.iter().enumerate() {
                brt(&mut x, 661, &long(&format!("rId{}", k + 1)));
                tables += 1;
                let mut y = Vec::new();
                let head = u32::from(t.headless.is_none());
                let mut l = le(&[t.rows.0, t.rows.1, t.cols.0, t.cols.1, 0, tables, head, 0, 0]);
                l.extend([0xFF; 24]);
                l.extend(le(&[0]));
                l.extend(long(&t.name));
                l.extend(long(&t.name));
                l.extend([0xFF; 16]);
                brt(&mut y, 343, &l);
                let columns = table_columns(s, t);
                brt(&mut y, 345, &le(&[columns.len() as u32]));
                for (j, c) in columns.iter().enumerate() {
                    let mut l = le(&[j as u32 + 1, 0]);
                    l.extend([0xFF; 12]);
                    l.extend(le(&[0]));
                    l.extend([0xFF; 4]);
                    l.extend(long(c));
                    l.extend([0xFF; 16]);
                    brt(&mut y, 347, &l);
                    brt(&mut y, 348, &[]);
                }
                brt(&mut y, 346, &[]);
                brt(&mut y, 344, &[]);
                parts.push((format!("xl/tables/table{tables}.bin"), y));
            }
            brt(&mut x, 662, &[]);
        }
        brt(&mut x, 130, &[]);
        parts.push((format!("xl/worksheets/sheet{n}.bin"), x));
    }
    brt(&mut wb, 144, &[]);
    // the links: another book's first, so that this one's number is not 0
    brt(&mut wb, 353, &[]);
    brt(&mut wb, 667, &[]);
    brt(&mut wb, 357, &[]);
    let mut x = le(&[b.sheets.len() as u32]);
    for i in 0..b.sheets.len() as u32 {
        x.extend(le(&[1, i, i]));
    }
    brt(&mut wb, 362, &x);
    brt(&mut wb, 354, &[]);
    for n in &b.names {
        let builtin = n.name.starts_with("_xlnm.");
        let mut x = le(&[u32::from(n.hidden) | u32::from(builtin) << 5]);
        x.push(0);
        x.extend(le(&[n.local.unwrap_or(u32::MAX)]));
        x.extend(long(&n.name));
        let one = n.rows.0 == n.rows.1 && n.cols.0 == n.cols.1;
        let mut f = vec![if one { 0x3A } else { 0x3B }];
        f.extend((n.sheet as u16).to_le_bytes());
        f.extend(if one {
            le(&[n.rows.0])
        } else {
            le(&[n.rows.0, n.rows.1])
        });
        f.extend((n.cols.0 as u16).to_le_bytes());
        if !one {
            f.extend((n.cols.1 as u16).to_le_bytes());
        }
        x.extend(le(&[f.len() as u32]));
        x.extend(f);
        x.extend(le(&[0, u32::MAX]));
        brt(&mut wb, 39, &x);
    }
    brt(&mut wb, 132, &[]);
    parts.push(("xl/workbook.bin".into(), wb));
    let mut x = Vec::new();
    brt(&mut x, 278, &[]);
    brt(&mut x, 615, &le(&[CODES.len() as u32]));
    for (i, c) in CODES {
        brt(&mut x, 44, &[&i.to_le_bytes()[..], &long(c)].concat());
    }
    brt(&mut x, 616, &[]);
    let xf = |parent: u16, f: u16| {
        let ids: Vec<u8> = [parent, f, 0, 0, 0]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        [&ids[..], &[0, 0, 0, 0x10, 1, 0]].concat()
    };
    brt(&mut x, 626, &le(&[1]));
    brt(&mut x, 47, &xf(0xFFFF, 14));
    brt(&mut x, 627, &[]);
    brt(&mut x, 617, &le(&[FORMATS.len() as u32]));
    for f in FORMATS {
        brt(&mut x, 47, &xf(0, f));
    }
    brt(&mut x, 618, &[]);
    brt(&mut x, 279, &[]);
    parts.push(("xl/styles.bin".into(), x));
    let mut x = Vec::new();
    brt(&mut x, 159, &le(&[shared.len() as u32, shared.len() as u32]));
    for s in &shared {
        brt(&mut x, 19, s);
    }
    brt(&mut x, 160, &[]);
    parts.push(("xl/sharedStrings.bin".into(), x));
    parts
}

/// How a `.xls` is written.
#[derive(Clone, Copy)]
pub struct Xls {
    /// Version 5: texts in this code page (its number, the encoding), no shared strings.
    pub page: Option<(u16, &'static encoding_rs::Encoding)>,
    /// The most bytes of a record; the format's is 8,224.
    pub record: usize,
}

fn half(parts: &[u32]) -> Vec<u8> {
    parts.iter().flat_map(|p| (*p as u16).to_le_bytes()).collect()
}

/// The characters of a text and the byte that says how wide they are.
fn chars(t: &str) -> (bool, Vec<u8>) {
    if t.chars().all(|c| u32::from(c) < 0x100) {
        (false, t.chars().map(|c| u32::from(c) as u8).collect())
    } else {
        (true, wide(t))
    }
}

impl Xls {
    fn record(self, out: &mut Vec<u8>, kind: u16, body: &[u8]) {
        out.extend(half(&[u32::from(kind), body.len() as u32]));
        out.extend_from_slice(body);
    }

    /// A text after its length, of two bytes or one.
    fn text(self, t: &str, short: bool) -> Vec<u8> {
        let (flag, bytes) = match self.page {
            Some((_, e)) => (None, e.encode(t).0.into_owned()),
            None => {
                let (w, b) = chars(t);
                (Some(u8::from(w)), b)
            }
        };
        let n = if flag == Some(1) {
            bytes.len() / 2
        } else {
            bytes.len()
        } as u32;
        let mut out = if short { vec![n as u8] } else { half(&[n]) };
        out.extend(flag);
        out.extend(bytes);
        out
    }

    /// The text of a formula, over as many records as it takes.
    fn string(self, out: &mut Vec<u8>, t: &str) {
        let mut all = Cut::new(self.record);
        match self.page {
            None => {
                let (w, b) = chars(t);
                all.whole(&half(&[t.encode_utf16().count() as u32]));
                all.chars(w, &b, true);
            }
            Some(_) => all.any(&self.text(t, false)),
        }
        all.write(out, 0x0207);
    }

    pub fn stream(self, b: &Book) -> Vec<u8> {
        let v8 = self.page.is_none();
        let bof = |dt: u32| {
            let mut x = half(&[if v8 { 0x600 } else { 0x500 }, dt, 0x0DBB, 0x07CC]);
            x.extend(if v8 { le(&[0xC1, 0x306]) } else { Vec::new() });
            x
        };
        let mut shared: Vec<&V> = Vec::new();
        let mut sheets = Vec::new();
        for s in &b.sheets {
            let mut x = Vec::new();
            self.record(&mut x, 0x0809, &bof(0x10));
            // the rows and columns used, which the first cell's record follows
            self.record(&mut x, 0x0200, &vec![0; if v8 { 14 } else { 10 }]);
            let mut cells = s.cells.iter().peekable();
            while let Some(((r, c), v)) = cells.next() {
                let xf = |v: &V| 16 + u32::from(style(v));
                let place = half(&[*r, *c, xf(v)]);
                match v {
                    V::Blank => self.record(&mut x, 0x0201, &place),
                    V::Text(_) | V::Rich(_) if v8 => {
                        shared.push(v);
                        self.record(
                            &mut x,
                            0x00FD,
                            &[&place[..], &le(&[shared.len() as u32 - 1])].concat(),
                        );
                    }
                    V::Text(t) => self.record(&mut x, 0x0204, &[&place[..], &self.text(t, false)].concat()),
                    V::Rich(t) => {
                        // (a run of another format: a byte for its place, one for its font)
                        let t = self.text(&format!("{t}z"), false);
                        self.record(&mut x, 0x00D6, &[&place[..], &t, &[1, 1, 0]].concat());
                    }
                    V::Logical(l) => self.record(&mut x, 0x0205, &[&place[..], &[u8::from(*l), 0]].concat()),
                    V::Error(e) => self.record(&mut x, 0x0205, &[&place[..], &[*e, 1]].concat()),
                    V::Formula(f) => {
                        let value: [u8; 8] = match &**f {
                            V::Text(t) | V::Rich(t) if t.is_empty() && v8 => [3, 0, 0, 0, 0, 0, 0xFF, 0xFF],
                            V::Text(_) | V::Rich(_) => [0, 0, 0, 0, 0, 0, 0xFF, 0xFF],
                            V::Logical(l) => [1, 0, u8::from(*l), 0, 0, 0, 0xFF, 0xFF],
                            V::Error(e) => [2, 0, *e, 0, 0, 0, 0xFF, 0xFF],
                            v => serial(v).to_le_bytes(),
                        };
                        let rest = [&[0u8; 6][..], &half(&[3]), &[0x1E, 1, 0]].concat();
                        self.record(&mut x, 0x0006, &[&place[..], &value, &rest].concat());
                        if let V::Text(t) | V::Rich(t) = &**f
                            && value[0] == 0
                        {
                            self.string(&mut x, t);
                        }
                    }
                    v => {
                        // the numbers of a row beside each other go in one record
                        let mut many = Vec::new();
                        let mut last = *c;
                        many.extend(rk(serial(v)).map(|b| (xf(v), b)));
                        while !many.is_empty()
                            && let Some(((r2, c2), v2)) = cells.peek()
                            && (*r2, *c2) == (*r, last + 1)
                            && matches!(v2, V::Number(_) | V::Moment(..) | V::Time(_))
                            && let Some(b) = rk(serial(v2))
                        {
                            many.push((xf(v2), b));
                            last += 1;
                            cells.next();
                        }
                        match many.as_slice() {
                            [] => {
                                self.record(&mut x, 0x0203, &[&place[..], &serial(v).to_le_bytes()].concat())
                            }
                            [(_, b)] => self.record(&mut x, 0x027E, &[&place[..], &le(&[*b])].concat()),
                            all => {
                                let mut m = half(&[*r, *c]);
                                for (f, b) in all {
                                    m.extend(half(&[*f]));
                                    m.extend(le(&[*b]));
                                }
                                m.extend(half(&[last]));
                                self.record(&mut x, 0x00BD, &m);
                            }
                        }
                    }
                }
            }
            // a chart on the sheet: records of its own, with a number that is no cell
            self.record(&mut x, 0x0809, &bof(0x20));
            self.record(
                &mut x,
                0x0203,
                &[&half(&[0, 0, 0])[..], &99f64.to_le_bytes()].concat(),
            );
            self.record(&mut x, 0x000A, &[]);
            for (i, t) in s.tables.iter().enumerate().filter(|_| v8) {
                self.table(&mut x, s, t, i as u32 + 1);
            }
            self.record(&mut x, 0x000A, &[]);
            sheets.push(x);
        }
        let globals = |starts: &[usize]| {
            let mut g = Vec::new();
            self.record(&mut g, 0x0809, &bof(5));
            let page = self.page.map_or(1200, |(p, _)| u32::from(p));
            self.record(&mut g, 0x0042, &half(&[page]));
            self.record(&mut g, 0x0022, &half(&[u32::from(b.date1904)]));
            for _ in 0..5 {
                let font = [
                    &half(&[200, 0, 0x7FFF, 400, 0])[..],
                    &[0, 0, 0, 0],
                    &self.text("Arial", true),
                ]
                .concat();
                self.record(&mut g, 0x0031, &font);
            }
            for (i, c) in CODES {
                let code = self.text(c, !v8);
                self.record(&mut g, 0x041E, &[&i.to_le_bytes()[..], &code].concat());
            }
            // the 15 formats of the built-in styles, the default one, then the cells'
            let own = FORMATS.iter().map(|f| (u32::from(*f), 1));
            let builtin = std::iter::repeat_n((0, 0xFFF5), 15);
            for (f, kind) in builtin.chain([(0, 1)]).chain(own) {
                let rest = vec![0u8; if v8 { 14 } else { 10 }];
                self.record(&mut g, 0x00E0, &[&half(&[0, f, kind])[..], &rest].concat());
            }
            for (s, at) in b.sheets.iter().zip(starts) {
                let head = [&le(&[*at as u32])[..], &[u8::from(s.hidden), 0]].concat();
                self.record(&mut g, 0x0085, &[&head[..], &self.text(&s.name, true)].concat());
            }
            if v8 {
                self.record(&mut g, 0x01AE, &half(&[1, 0x3A01]));
                self.record(&mut g, 0x01AE, &half(&[b.sheets.len() as u32, 0x0401]));
            } else {
                self.record(&mut g, 0x0016, &half(&[b.sheets.len() as u32]));
                for s in &b.sheets {
                    let t = self.text(&s.name, true);
                    let own = [&t[..1], &[3], &t[1..]].concat();
                    self.record(&mut g, 0x0017, &own);
                }
            }
            if v8 {
                let mut x = half(&[b.sheets.len() as u32]);
                for i in 0..b.sheets.len() as u32 {
                    x.extend(half(&[1, i, i]));
                }
                self.record(&mut g, 0x0017, &x);
            }
            for n in &b.names {
                self.name(&mut g, n);
            }
            if v8 {
                let mut all = Cut::new(self.record);
                all.whole(&le(&[shared.len() as u32, shared.len() as u32]));
                for v in &shared {
                    let (t, rich) = match v {
                        V::Rich(t) => (format!("{t}z"), true),
                        V::Text(t) => (t.clone(), false),
                        _ => continue,
                    };
                    let (w, b) = chars(&t);
                    let mut head = half(&[t.encode_utf16().count() as u32]);
                    head.push(u8::from(w) | if rich { 12 } else { 0 });
                    if rich {
                        head.extend(half(&[1]));
                        head.extend(le(&[7]));
                    }
                    all.whole(&head);
                    all.chars(w, &b, false);
                    if rich {
                        all.any(&[1, 0, 1, 0]);
                        all.any(b"phoneme");
                    }
                }
                all.write(&mut g, 0x00FC);
            }
            self.record(&mut g, 0x000A, &[]);
            g
        };
        let mut at = globals(&vec![0; sheets.len()]).len();
        let mut starts = Vec::new();
        for s in &sheets {
            starts.push(at);
            at += s.len();
        }
        let mut out = globals(&starts);
        out.extend(sheets.concat());
        out
    }

    fn name(self, g: &mut Vec<u8>, n: &Name) {
        let builtin = [("_xlnm.Print_Area", 6u8), ("_xlnm._FilterDatabase", 13)];
        let code = builtin.iter().find(|(b, _)| *b == n.name).map(|(_, c)| *c);
        let text = match code {
            Some(c) => vec![0, c],
            None => self.text(&n.name, true)[1..].to_vec(),
        };
        let text = if code.is_some() && self.page.is_some() {
            text[1..].to_vec()
        } else {
            text
        };
        let count = match (code, self.page) {
            (Some(_), _) => 1,
            (None, None) => n.name.encode_utf16().count(),
            _ => text.len(),
        };
        let one = n.rows.0 == n.rows.1 && n.cols.0 == n.cols.1;
        let mut f = vec![if one { 0x3A } else { 0x3B }];
        let ends = if one { 1 } else { 2 };
        let most = if self.page.is_some() { 0x3FFF } else { 0xFFFF };
        let rows = [n.rows.0.min(most), n.rows.1.min(most)];
        let cols = [n.cols.0, n.cols.1];
        if self.page.is_none() {
            f.extend(half(&[n.sheet]));
            f.extend(half(&rows[..ends]));
            f.extend(half(&cols[..ends]));
        } else {
            f.extend(half(&[0u32.wrapping_sub(n.sheet + 1)]));
            f.extend([0; 8]);
            f.extend(half(&[n.sheet, n.sheet]));
            f.extend(half(&rows[..ends]));
            f.extend(cols[..ends].iter().map(|c| *c as u8));
        }
        let local = n.local.map_or(0, |l| l + 1);
        let flags = u32::from(n.hidden) | if code.is_some() { 0x20 } else { 0 };
        let mut x = half(&[flags]);
        x.extend([0, count as u8]);
        x.extend(half(&[
            f.len() as u32,
            if self.page.is_some() { local } else { 0 },
            local,
        ]));
        x.extend([0; 4]);
        x.extend(text);
        x.extend(f);
        self.record(g, 0x0018, &x);
    }

    /// A table ([MS-XLS] 2.4.114), over several records when it is long.
    fn table(self, x: &mut Vec<u8>, s: &Sheet, t: &Table, id: u32) {
        let kind: u16 = if t.headless.is_some() { 0x0878 } else { 0x0872 };
        let columns = table_columns(s, t);
        let head = u32::from(t.headless.is_none());
        let mut f = le(&[
            0,
            id,
            head,
            0,
            columns.len() as u32 + 1,
            64,
            0,
            head << 1 | 0xB << 16,
        ]);
        f.extend([0; 32]);
        f.extend(self.text(&t.name, false));
        f.extend(half(&[columns.len() as u32]));
        for (i, c) in columns.iter().enumerate() {
            f.extend(le(&[i as u32 + 1, 0, 0, 0, 0, u32::MAX, 0, 0, u32::MAX]));
            f.extend(self.text(c, false));
            f.extend(self.text(c, false));
            if head == 1 {
                f.extend(le(&[0]));
                f.extend([0, 0]);
            } else {
                f.extend(le(&[0]));
            }
        }
        let mut all = half(&[u32::from(kind), 0, t.rows.0, t.rows.1, t.cols.0, t.cols.1, 5]);
        all.extend([0; 5]);
        all.extend(half(&[1]));
        all.extend(le(&[f.len() as u32]));
        all.extend([0; 2]);
        all.extend(half(&[t.rows.0, t.rows.1, t.cols.0, t.cols.1]));
        all.extend(f);
        let most = self.record.max(64);
        self.record(x, kind, &all[..all.len().min(most)]);
        for c in all.get(most..).unwrap_or(&[]).chunks(most) {
            self.record(x, 0x0875, &[&half(&[0x0875, 0, 0, 0, 0, 0])[..], c].concat());
        }
    }

    pub fn write(self, b: &Book) -> Vec<u8> {
        compound(
            if self.page.is_some() { "Book" } else { "Workbook" },
            &self.stream(b),
        )
    }
}

/// Data cut into records of a most size, a text's width said again after a cut.
struct Cut {
    most: usize,
    all: Vec<Vec<u8>>,
}

impl Cut {
    fn new(most: usize) -> Self {
        Cut {
            most,
            all: vec![Vec::new()],
        }
    }

    fn room(&mut self) -> usize {
        if self.all.last().unwrap().len() >= self.most {
            self.all.push(Vec::new());
        }
        self.most - self.all.last().unwrap().len()
    }

    /// Bytes that stay in one record.
    fn whole(&mut self, b: &[u8]) {
        if self.room() < b.len() {
            self.all.push(Vec::new());
        }
        self.all.last_mut().unwrap().extend_from_slice(b);
    }

    fn any(&mut self, mut b: &[u8]) {
        while !b.is_empty() {
            let n = self.room().min(b.len());
            self.all.last_mut().unwrap().extend_from_slice(&b[..n]);
            b = &b[n..];
        }
    }

    fn chars(&mut self, wide: bool, mut b: &[u8], flag: bool) {
        if flag {
            self.whole(&[u8::from(wide)]);
        }
        let size = if wide { 2 } else { 1 };
        while !b.is_empty() {
            let left = self.most - self.all.last().unwrap().len();
            let n = (left / size * size).min(b.len());
            if n == 0 {
                self.all.push(vec![u8::from(wide)]);
                continue;
            }
            self.all.last_mut().unwrap().extend_from_slice(&b[..n]);
            b = &b[n..];
        }
    }

    fn write(&self, out: &mut Vec<u8>, kind: u16) {
        for (i, r) in self.all.iter().enumerate() {
            out.extend(half(&[
                if i == 0 { u32::from(kind) } else { 0x3C },
                r.len() as u32,
            ]));
            out.extend_from_slice(r);
        }
    }
}

/// A compound file of one stream ([MS-CFB]), beside a storage that has a stream of the same name.
pub fn compound(name: &str, data: &[u8]) -> Vec<u8> {
    const S: usize = 512;
    const END: u32 = 0xFFFF_FFFE;
    let mini = data.len() < 4096;
    let sectors = |n: usize| n.div_ceil(S);
    // the sectors in order: the directory (2), the mini table, the data, the table
    let table_of_mini = if mini {
        sectors(data.len().div_ceil(64) * 4)
    } else {
        0
    };
    let body = sectors(data.len());
    let used = 2 + table_of_mini + body;
    let mut tables = 1;
    while (used + tables) > tables * (S / 4) {
        tables += 1;
    }
    assert!(tables <= 109);
    let chain = |fat: &mut Vec<u32>, n: usize| {
        let from = fat.len() as u32;
        fat.extend((1..=n as u32).map(|i| if i == n as u32 { END } else { from + i }));
        if n == 0 { END } else { from }
    };
    let mut fat = Vec::new();
    let dir = chain(&mut fat, 2);
    let small = chain(&mut fat, table_of_mini);
    let start = chain(&mut fat, body);
    let first_table = fat.len() as u32;
    fat.extend(std::iter::repeat_n(0xFFFF_FFFD, tables));
    let mut out = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    out.extend([0; 16]);
    out.extend(half(&[0x3E, 3, 0xFFFE, 9, 6, 0, 0, 0]));
    out.extend(le(&[
        0,
        tables as u32,
        dir,
        0,
        4096,
        small,
        table_of_mini as u32,
        END,
        0,
    ]));
    out.extend((0..109u32).flat_map(|i| {
        let t = if (i as usize) < tables {
            first_table + i
        } else {
            u32::MAX
        };
        t.to_le_bytes()
    }));
    let entry = |name: &str, kind: u8, (left, right, child): (u32, u32, u32), start: u32, size: usize| {
        let mut e = wide(name);
        let len = if name.is_empty() { 0 } else { e.len() + 2 };
        e.resize(64, 0);
        e.extend(half(&[len as u32]));
        e.extend([kind, 1]);
        e.extend(le(&[left, right, child]));
        e.extend([0; 36]);
        e.extend(le(&[start, size as u32, 0]));
        e
    };
    let no = u32::MAX;
    // a storage of an embedded workbook, whose stream has the name of the workbook's own
    let mut d = match mini {
        true => entry("Root Entry", 5, (no, no, 1), start, data.len().div_ceil(64) * 64),
        false => entry("Root Entry", 5, (no, no, 1), END, 0),
    };
    d.extend(entry("MBD0001", 1, (no, 3, 2), 0, 0));
    d.extend(entry(name, 2, (no, no, no), 0, 0));
    d.extend(entry(
        name,
        2,
        (no, no, no),
        if mini { 0 } else { start },
        data.len(),
    ));
    d.resize(2 * S, 0);
    out.extend(d);
    let n = data.len().div_ceil(64) as u32;
    let mut m: Vec<u32> = (1..=n).map(|i| if i == n { END } else { i }).collect();
    m.resize(table_of_mini * S / 4, u32::MAX);
    out.extend(le(&m));
    out.extend_from_slice(data);
    out.resize((used + 1) * S, 0);
    fat.resize(tables * S / 4, u32::MAX);
    out.extend(le(&fat));
    out
}

/// An OpenDocument sheet; the same cells beside each other, and the same rows under each other, are
/// written once.
pub fn ods(b: &Book) -> Vec<u8> {
    let kind = "application/vnd.oasis.opendocument.spreadsheet";
    let manifest = format!(
        "<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\">\
         <manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"{kind}\"/>\
         <manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>"
    );
    zip(vec![
        ("mimetype".into(), kind.as_bytes().to_vec()),
        ("content.xml".into(), ods_content(b).into_bytes()),
        ("META-INF/manifest.xml".into(), manifest.into_bytes()),
    ])
}

fn iso(b: &Book, days: u32, seconds: u32) -> String {
    // a day of the 1900 system after February 1900, or one of the 1904 system
    let days = i64::from(days) + if b.date1904 { 1462 } else { 0 } - 25_569;
    let (z, era_days) = (days + 719_468, 146_097);
    let era = z.div_euclid(era_days);
    let doe = z.rem_euclid(era_days);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    let time = match seconds {
        0 => String::new(),
        s => format!("T{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
    };
    format!("{y:04}-{m:02}-{d:02}{time}")
}

fn ods_text(t: &str) -> String {
    t.split('\n')
        .map(|l| {
            format!(
                "<text:p>{}</text:p>",
                xml(l)
                    .replace("  ", " <text:s text:c=\"1\"/>")
                    .replace('\t', "<text:tab/>")
            )
        })
        .collect()
}

fn ods_cell(b: &Book, v: &V) -> String {
    let (f, v) = match v {
        V::Formula(v) => (" table:formula=\"of:=1\"", &**v),
        v => ("", v),
    };
    let typed = |kind: &str, value: String, text: String| {
        format!("{f} office:value-type=\"{kind}\" {value} calcext:value-type=\"{kind}\">{text}")
    };
    match v {
        V::Blank => ">".into(),
        V::Number(n) if *n > 0.0 && *n < 1.0 => typed(
            "percentage",
            format!("office:value=\"{}\"", digits(*n)),
            "<text:p>x</text:p>".into(),
        ),
        V::Number(n) => typed(
            "float",
            format!("office:value=\"{}\"", digits(*n)),
            "<text:p>x</text:p>".into(),
        ),
        V::Text(t) if t.is_empty() && !f.is_empty() => format!("{f}><text:p/>"),
        V::Text(t) => typed(
            "string",
            String::new(),
            format!(
                "<office:annotation><text:p>a comment</text:p></office:annotation>{}",
                ods_text(t)
            ),
        ),
        V::Rich(t) => {
            let p = ods_text(t);
            let end = if f.is_empty() {
                "<text:span>z</text:span></text:p>"
            } else {
                "</text:p>"
            };
            let p = p.strip_suffix("</text:p>").unwrap().to_string() + end;
            typed("string", String::new(), p)
        }
        V::Logical(l) => typed(
            "boolean",
            format!("office:boolean-value=\"{l}\""),
            "<text:p>x</text:p>".into(),
        ),
        V::Error(e) => format!(
            "{f} office:value-type=\"string\" office:string-value=\"\" calcext:value-type=\"error\"><text:p>{}</text:p>",
            error_text(*e)
        ),
        V::Moment(d, s) => typed(
            "date",
            format!("office:date-value=\"{}\"", iso(b, *d, *s)),
            "<text:p>x</text:p>".into(),
        ),
        V::Time(s) => typed(
            "time",
            format!(
                "office:time-value=\"PT{:02}H{:02}M{:02}S\"",
                s / 3600,
                s / 60 % 60,
                s % 60
            ),
            "<text:p>x</text:p>".into(),
        ),
        V::Formula(_) => ">".into(),
    }
}

pub fn ods_content(b: &Book) -> String {
    let mut x = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-content \
         xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
         xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
         xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
         xmlns:calcext=\"urn:org:documentfoundation:names:experimental:calc:xmlns:calcext:1.0\" \
         office:version=\"1.2\"><office:automatic-styles>\
         <style:style style:name=\"shown\" style:family=\"table\"><style:table-properties table:display=\"true\"/></style:style>\
         <style:style style:name=\"off\" style:family=\"table\"><style:table-properties table:display=\"false\"/></style:style>\
         </office:automatic-styles><office:body><office:spreadsheet>",
    );
    if b.date1904 {
        x.push_str("<table:calculation-settings><table:null-date table:date-value=\"1904-01-01\"/></table:calculation-settings>");
    }
    let range = |sheet: u32, rows: (u32, u32), cols: (u32, u32)| {
        let name = b.sheets[sheet as usize].name.replace('\'', "''");
        let corner = |r: u32, c: u32| match rows {
            (0, 1_048_575) => format!("${}", col_name(c)),
            _ => format!("${}${}", col_name(c), r + 1),
        };
        xml(&format!(
            "$'{name}'.{}:.{}",
            corner(rows.0, cols.0),
            corner(rows.1, cols.1)
        ))
    };
    let names = |local: Option<u32>| {
        let own = b
            .names
            .iter()
            .filter(|n| n.local == local && !n.name.starts_with("_xlnm."));
        let all: String = own
            .map(|n| {
                let r = range(n.sheet, n.rows, n.cols);
                format!(
                    "<table:named-range table:name=\"{}\" table:cell-range-address=\"{r}\"/>",
                    xml(&n.name)
                )
            })
            .collect();
        format!("<table:named-expressions>{all}</table:named-expressions>")
    };
    for (i, s) in b.sheets.iter().enumerate() {
        let style = if s.hidden { "off" } else { "shown" };
        x.push_str(&format!(
            "<table:table table:name=\"{}\" table:style-name=\"{style}\">",
            xml(&s.name)
        ));
        x.push_str("<table:table-column table:number-columns-repeated=\"16384\"/>");
        let mut rows: Vec<(u32, String)> = Vec::new();
        let mut next = 0;
        let last = s.cells.keys().map(|(r, _)| *r).max();
        for r in s
            .cells
            .keys()
            .map(|(r, _)| *r)
            .collect::<std::collections::BTreeSet<_>>()
        {
            if r > next {
                rows.push((
                    r - next,
                    "<table:table-cell table:number-columns-repeated=\"16384\"/>".into(),
                ));
            }
            next = r + 1;
            let mut runs: Vec<(u32, String)> = Vec::new();
            let mut col = 0;
            for ((_, c), v) in s.cells.range((r, 0)..(r + 1, 0)) {
                if *c > col {
                    runs.push((c - col, ">".into()));
                }
                col = c + 1;
                let cell = ods_cell(b, v);
                match runs.last_mut() {
                    Some((n, same)) if *same == cell => *n += 1,
                    _ => runs.push((1, cell)),
                }
            }
            let row: String = runs
                .iter()
                .map(|(n, c)| {
                    format!("<table:table-cell table:number-columns-repeated=\"{n}\"{c}</table:table-cell>")
                })
                .collect();
            match rows.last_mut() {
                Some((n, same)) if *same == row => *n += 1,
                _ => rows.push((1, row)),
            }
        }
        // the blank rows under the last one, up to the sheet's end
        rows.push((
            1_048_576 - last.map_or(0, |l| l + 1),
            "<table:table-cell/>".into(),
        ));
        for (n, row) in rows {
            x.push_str(&format!(
                "<table:table-row table:number-rows-repeated=\"{n}\">{row}</table:table-row>"
            ));
        }
        x.push_str(&names(Some(i as u32)));
        x.push_str("</table:table>");
    }
    x.push_str(&names(None));
    x.push_str("<table:database-ranges>");
    for (i, s) in b.sheets.iter().enumerate() {
        for t in &s.tables {
            let head = t.headless.is_none();
            x.push_str(&format!(
                "<table:database-range table:name=\"{}\" table:target-range-address=\"{}\" table:contains-header=\"{head}\"/>",
                xml(&t.name),
                range(i as u32, t.rows, t.cols)
            ));
        }
    }
    x + "</table:database-ranges></office:spreadsheet></office:body></office:document-content>"
}

/// A random book: `next` gives random numbers. `western`: only texts Windows-1252 has.
pub fn random(mut next: impl FnMut() -> u64, western: bool) -> Book {
    let mut below = move |n: u64| next() % n;
    let count = 1 + below(3);
    let mut b = Book {
        date1904: below(3) == 0,
        ..Book::default()
    };
    const TEXTS: [&str; 9] = [
        "",
        "Zoé & <co>",
        "00123",
        "a\nb",
        "deux  blancs",
        "Été",
        "true",
        "x\"y'z",
        "12,5",
    ];
    const WIDE: [&str; 4] = ["日本語", "smile 😀 é", "Ωmega", "שלום"];
    let titles = ["Ventes 2024", "It's", "Été", "Data"];
    for i in 0..count {
        let mut s = Sheet {
            name: titles[i as usize].into(),
            hidden: i > 0 && below(3) == 0,
            ..Sheet::default()
        };
        let (r0, c0) = (below(4) as u32 * below(5) as u32, below(3) as u32);
        let (rows, cols) = (below(25) as u32, 1 + below(6) as u32);
        for r in r0..r0 + rows {
            for c in c0..c0 + cols {
                let text = |below: &mut dyn FnMut(u64) -> u64| {
                    let mut t = match below(if western { 9 } else { 13 }) {
                        n @ 0..9 => TEXTS[n as usize],
                        n => WIDE[n as usize - 9],
                    }
                    .to_string();
                    if below(12) == 0 {
                        t = format!("{t}{}", "long é ".repeat(below(60) as usize));
                    }
                    t
                };
                let v = match below(16) {
                    0..3 => V::Number(below(2000) as f64 - 1000.0),
                    3 => V::Number(below(1_000_000) as f64 / 100.0),
                    4 => V::Number(f64::from_bits(0x3FF0_0000_0000_0000 | below(1 << 52))),
                    5 => V::Number([1e300, -2.5e-9, 0.1, 1.0 / 3.0, 123_456_789_012.5][below(5) as usize]),
                    6..9 => V::Text(text(&mut below)),
                    9 => V::Rich(text(&mut below) + "a"),
                    10 => V::Logical(below(2) == 0),
                    11 => V::Error(ERRORS[below(7) as usize].0),
                    12 => V::Moment(
                        61 + below(60_000) as u32,
                        if below(2) == 0 { 0 } else { below(86_400) as u32 },
                    ),
                    13 => V::Time(below(200_000) as u32),
                    14 => V::Blank,
                    _ => continue,
                };
                let v = match v {
                    // a text cell is not empty: a file has no other way to hold nothing
                    V::Text(t) if t.is_empty() => V::Formula(Box::new(V::Text(t))),
                    V::Blank => v,
                    v if below(5) == 0 => V::Formula(Box::new(v)),
                    v => v,
                };
                s.cells.insert((r, c), v);
            }
        }
        // rows given again as they are
        if rows > 0 && below(2) == 0 {
            let last = r0 + rows - 1;
            let same: Vec<_> = s
                .cells
                .range((last, 0)..(last + 1, 0))
                .map(|((_, c), v)| (*c, v.clone()))
                .collect();
            for r in last + 1..last + 1 + below(6) as u32 {
                s.cells.extend(same.iter().map(|(c, v)| ((r, *c), v.clone())));
            }
        }
        for k in 0..below(3) as u32 {
            let from = 40 + 10 * k;
            let headless = below(2) == 0;
            for (c, h) in ["Clé", "Valeur"].iter().enumerate().filter(|_| !headless) {
                s.cells.insert((from, c as u32), V::Text((*h).into()));
            }
            for r in from + u32::from(!headless)..from + 4 {
                s.cells.insert((r, 0), V::Number(f64::from(r)));
                s.cells.insert((r, 1), V::Text(format!("v{r}")));
            }
            s.tables.push(Table {
                name: format!("Tab_{i}_{k}"),
                rows: (from, from + 3),
                cols: (0, 1),
                headless: headless.then(|| vec!["Clé".into(), "Valeur".into()]),
            });
        }
        b.sheets.push(s);
    }
    for k in 0..below(4) {
        let (r, c) = (below(30) as u32, below(6) as u32);
        let sheet = below(count) as u32;
        let (name, local, rows, cols) = match k {
            0 => ("Zone", None, (r, r + below(5) as u32), (c, c + below(3) as u32)),
            1 => ("une_cellule", Some(sheet), (r, r), (c, c)),
            2 => ("Colonnes", None, (0, 1_048_575), (c, c + 1)),
            _ => ("_xlnm.Print_Area", Some(sheet), (0, r), (0, c)),
        };
        b.names.push(Name {
            name: name.into(),
            hidden: k != 3 && below(4) == 0,
            local,
            sheet,
            rows,
            cols,
        });
    }
    b
}
