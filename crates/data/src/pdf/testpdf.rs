//! A small PDF writer for the tests: numbered objects, a classic cross-reference table or a
//! compressed cross-reference stream with object streams, and page builders with a Helvetica
//! font whose glyphs are all 500 units wide.
//!
//! Role: create pdf (tests)

/// Objects numbered from 1, in the order they were added or reserved.
#[derive(Default)]
pub(crate) struct Writer {
    objs: Vec<Vec<u8>>,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn add(&mut self, body: impl Into<Vec<u8>>) -> u32 {
        self.objs.push(body.into());
        self.objs.len() as u32
    }

    pub(crate) fn reserve(&mut self) -> u32 {
        self.add(Vec::new())
    }

    pub(crate) fn set(&mut self, n: u32, body: impl Into<Vec<u8>>) {
        self.objs[n as usize - 1] = body.into();
    }

    /// A stream object's body.
    pub(crate) fn stream(extra: &str, data: &[u8]) -> Vec<u8> {
        let mut v = format!("<< /Length {} {extra} >>\nstream\n", data.len()).into_bytes();
        v.extend_from_slice(data);
        v.extend_from_slice(b"\nendstream");
        v
    }

    /// A Flate-compressed stream object's body.
    pub(crate) fn flate(extra: &str, data: &[u8]) -> Vec<u8> {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
        Self::stream(&format!("/Filter /FlateDecode {extra}"), &packed)
    }

    fn header() -> Vec<u8> {
        b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec()
    }

    /// The file with a classic cross-reference table.
    pub(crate) fn finish(&self, root: u32, trailer_extra: &str) -> Vec<u8> {
        let mut out = Self::header();
        let mut offsets = Vec::new();
        for (i, body) in self.objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", self.objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root {root} 0 R {trailer_extra} >>\nstartxref\n{xref}\n%%EOF\n",
                self.objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// The file with the objects `packed` in one object stream and a cross-reference stream
    /// (Flate with the PNG Up predictor).
    pub(crate) fn finish_compressed(&self, root: u32, packed: &[u32]) -> Vec<u8> {
        let mut out = Self::header();
        let total = self.objs.len() as u32;
        let stm_num = total + 1;
        let xref_num = total + 2;
        // (type, field 2, field 3) per object 0..=xref_num
        let mut entries = vec![(0u8, 0u32, 65_535u32); xref_num as usize + 1];
        let mut head = String::new();
        let mut body = Vec::new();
        for (i, &n) in packed.iter().enumerate() {
            head.push_str(&format!("{n} {} ", body.len()));
            body.extend_from_slice(&self.objs[n as usize - 1]);
            body.push(b'\n');
            entries[n as usize] = (2, stm_num, i as u32);
        }
        for (i, b) in self.objs.iter().enumerate() {
            let n = i as u32 + 1;
            if packed.contains(&n) {
                continue;
            }
            entries[n as usize] = (1, out.len() as u32, 0);
            out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
            out.extend_from_slice(b);
            out.extend_from_slice(b"\nendobj\n");
        }
        let mut stm = head.into_bytes();
        let first = stm.len();
        stm.extend_from_slice(&body);
        entries[stm_num as usize] = (1, out.len() as u32, 0);
        out.extend_from_slice(format!("{stm_num} 0 obj\n").as_bytes());
        out.extend_from_slice(&Self::flate(
            &format!("/Type /ObjStm /N {} /First {first}", packed.len()),
            &stm,
        ));
        out.extend_from_slice(b"\nendobj\n");
        let xref_at = out.len();
        entries[xref_num as usize] = (1, xref_at as u32, 0);
        // rows of 1 + 4 + 2 bytes, each after the Up filter byte
        let mut raw = Vec::new();
        let mut prev = [0u8; 7];
        for (t, a, b) in entries {
            let mut row = [0u8; 7];
            row[0] = t;
            row[1..5].copy_from_slice(&a.to_be_bytes());
            row[5..7].copy_from_slice(&(b as u16).to_be_bytes());
            raw.push(2);
            for k in 0..7 {
                raw.push(row[k].wrapping_sub(prev[k]));
            }
            prev = row;
        }
        out.extend_from_slice(format!("{xref_num} 0 obj\n").as_bytes());
        out.extend_from_slice(&Self::flate(
            &format!(
                "/Type /XRef /Size {} /W [1 4 2] /Root {root} 0 R /DecodeParms << /Predictor 12 /Columns 7 >>",
                xref_num + 1
            ),
            &raw,
        ));
        out.extend_from_slice(format!("\nendobj\nstartxref\n{xref_at}\n%%EOF\n").as_bytes());
        out
    }
}

/// A Helvetica font in `WinAnsiEncoding`, every glyph 500 units wide.
pub(crate) fn helvetica() -> String {
    let widths = vec!["500"; 224].join(" ");
    format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /FirstChar 32 /LastChar 255 /Widths [{widths}] >>"
    )
}

/// A line of text `s` (a PDF string's content) in font F1 at size 10 at (`x`, `y`).
pub(crate) fn text(x: f64, y: f64, s: &str) -> String {
    format!("BT /F1 10 Tf {x} {y} Td ({s}) Tj ET\n")
}

/// The objects of a document whose pages have the contents `pages` and the font F1 (`font`);
/// the catalog's number.
pub(crate) fn document(w: &mut Writer, pages: &[Vec<u8>], font: &str, compress: bool) -> u32 {
    let font = w.add(font.as_bytes().to_vec());
    let tree = w.reserve();
    let mut kids = Vec::new();
    for content in pages {
        let c = if compress {
            w.add(Writer::flate("", content))
        } else {
            w.add(Writer::stream("", content))
        };
        kids.push(w.add(format!(
            "<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 612 792] /Contents {c} 0 R >>"
        )));
    }
    let kid_refs: Vec<String> = kids.iter().map(|k| format!("{k} 0 R")).collect();
    w.set(
        tree,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} /Resources << /Font << /F1 {font} 0 R >> >> >>",
            kid_refs.join(" "),
            kids.len()
        ),
    );
    w.add(format!("<< /Type /Catalog /Pages {tree} 0 R >>"))
}

/// A file of pages in Helvetica with a classic cross-reference.
pub(crate) fn simple(pages: &[&str]) -> Vec<u8> {
    let mut w = Writer::new();
    let contents: Vec<Vec<u8>> = pages.iter().map(|p| p.as_bytes().to_vec()).collect();
    let root = document(&mut w, &contents, &helvetica(), false);
    w.finish(root, "")
}

/// The table page the tests read: a title, a header and three rows in two columns.
pub(crate) fn table_page() -> String {
    [
        text(72.0, 760.0, "Fruit list"),
        text(72.0, 700.0, "Name"),
        text(200.0, 700.0, "Amount"),
        text(72.0, 686.0, "Apple"),
        text(200.0, 686.0, "12"),
        text(72.0, 672.0, "Pear tree"),
        text(200.0, 672.0, "3"),
    ]
    .concat()
}

/// A ruled grid: cells `w` wide and 20 high from (`x`, `top`) down, each stroked with `re`, and
/// the texts `cells` (row by row, empty for none) inside them.
pub(crate) fn ruled_grid(x: f64, top: f64, w: f64, cells: &[&[&str]]) -> String {
    let mut out = String::from("0.5 w\n");
    for (r, row) in cells.iter().enumerate() {
        let y = top - 20.0 * (r as f64 + 1.0);
        for (c, t) in row.iter().enumerate() {
            let cx = x + w * c as f64;
            out.push_str(&format!("{cx} {y} {w} 20 re S\n"));
            if !t.is_empty() {
                out.push_str(&text(cx + 2.0, y + 6.0, t));
            }
        }
    }
    out
}

/// A stroked line.
pub(crate) fn line(x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    format!("{x0} {y0} m {x1} {y1} l S\n")
}

/// Rows of texts at the columns `xs`, each 20 below the one before from the baseline `y` down
/// (empty: none).
pub(crate) fn rows_at(xs: &[f64], y: f64, rows: &[&[&str]]) -> String {
    let mut out = String::new();
    for (r, row) in rows.iter().enumerate() {
        for (x, t) in xs.iter().zip(*row).filter(|(_, t)| !t.is_empty()) {
            out.push_str(&text(*x, y - 20.0 * r as f64, t));
        }
    }
    out
}
