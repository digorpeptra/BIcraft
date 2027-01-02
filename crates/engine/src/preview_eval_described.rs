//! Tables described by the DAX evaluator ([`super`]): `TOCSV`, `TOJSON` (a table as a text) and
//! `COLUMNSTATISTICS` (one row per column of the model).
//!
//! Role: render dax-expression table
//!
//! Sources: each function's page of the public DAX reference (learn.microsoft.com/dax,
//! `<name>-function-dax`, read 2026-12-23). The texts have the layout of the pages' examples, whose
//! tables hold whole numbers and texts. `TOCSV` writes the others as Power BI Desktop 2.161.851.0 did on
//! 2027-01-01; what was not asked is refused: a fixed decimal number, a moment of the day, a text on several
//! lines, another culture than `en-US`, and all of them in `TOJSON` (`docs/formats/dax-functions.md`, "Tables as
//! text").

#[cfg(test)]
use super::Scope;
#[cfg(test)]
use super::arg;
#[cfg(test)]
use super::need;
#[cfg(test)]
use bicraft_dax::ast::Expr;
use std::sync::Arc;

use bicraft_model::DataType;
use bicraft_vertipaq::CellValue;

use super::super::Fail;
use super::text::MAX_TEXT;
use super::{Engine, TCol, Tab, V, dax_error, num, order_vals, text_of, truth, unsupported};

/// Rows written when the call does not say how many, as the pages tell.
const DEFAULT_ROWS: f64 = 10.0;

/// Functions of this module that give a text.
#[cfg(test)]
pub(super) fn handles_text(up: &str) -> bool {
    matches!(up, "TOCSV" | "TOJSON")
}

/// `text` as a JSON string.
fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// What the two functions say of a value whose text is not known.
fn untold<R>(up: &str, more: &str) -> Result<R, Fail> {
    unsupported(format!(
        "{up}() of a table that holds more than whole numbers and texts{more}: the reference does not say how \
         the others are written"
    ))
}

impl Engine<'_, '_> {
    /// `TOCSV(table [, max_rows [, delimiter [, include_headers]]])` and
    /// `TOJSON(table [, max_rows])`.
    #[cfg(test)]
    pub(super) fn table_as_text(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let t = self.table(need(args, 0, up)?, s)?;
        let mut given = Vec::new();
        for i in 1..4 {
            given.push(match arg(args, i) {
                Some(e) => Some(self.scalar(e, s)?),
                None => None,
            });
        }
        self.text_of_table(up, &t, &given)
    }

    /// [`Engine::table_as_text`] of the table `t`, with the values of the arguments after it.
    pub(super) fn text_of_table(&mut self, up: &str, t: &Tab, given: &[Option<V>]) -> Result<V, Fail> {
        let json = up == "TOJSON";
        let given = |i: usize| given.get(i).and_then(Option::as_ref);
        let most = match given(0) {
            Some(v) => num(v)?.unwrap_or(0.0),
            None => DEFAULT_ROWS,
        };
        if most < 0.0 || most.fract() != 0.0 {
            return unsupported(format!("{up}() of {most} rows: a whole number of rows is needed"));
        }
        let comma = match given(1) {
            Some(v) => text_of(v),
            None => ",".to_string(),
        };
        let headers = match given(2) {
            Some(v) => truth(v)?,
            None => true,
        };
        let cols = self.tab_cols(t);
        let names: Vec<String> = cols.iter().map(|c| self.full_name(c)).collect();
        let picked: Vec<usize> = (0..t.len()).take_while(|i| (*i as f64) < most).collect();
        let rows = self.tab_values(&super::subset(t, &picked))?;
        let mut lines: Vec<String> = Vec::with_capacity(rows.len().saturating_add(1));
        let mut bytes = 0usize;
        let english = super::convert_locale().name.eq_ignore_ascii_case("en-US");
        if headers && !json {
            lines.push(names.join(&comma));
        }
        for r in rows.iter() {
            let mut cells = Vec::with_capacity(r.len());
            for (v, c) in r.iter().zip(&cols) {
                let ty = c.ty.or_else(|| c.lin.and_then(|l| self.col_type(l)));
                cells.push(match (v, ty) {
                    (V::Num(_), Some(DataType::Int64)) | (V::Whole(_), _) => text_of(v),
                    (V::Text(x), _) if json => quoted(x),
                    (V::Text(x), _) if x.contains(['\n', '\r']) => return untold(up, " on one line"),
                    (V::Text(x), _) if x.contains('"') || x.contains(&comma) => {
                        format!("\"{}\"", x.replace('"', "\"\""))
                    }
                    (V::Text(x), _) => x.clone(),
                    (V::Blank | V::Bool(_), _) if !json => text_of(v),
                    (V::Num(_), _) if !json && english => text_of(v),
                    (V::Date(x), _) if !json && english && x.fract() == 0.0 => text_of(v),
                    _ => {
                        let more = ", or in TOCSV decimal numbers, dates, logical values and blanks in en-US";
                        return untold(up, more);
                    }
                });
            }
            let line = if json {
                format!("[{}]", cells.join(", "))
            } else {
                cells.join(&comma)
            };
            bytes = bytes.saturating_add(line.len());
            if bytes > MAX_TEXT {
                return unsupported(format!("{up}(): the result is too long a text"));
            }
            lines.push(line);
        }
        if !json {
            return Ok(V::Text(lines.join("\n")));
        }
        let header: Vec<String> = names.iter().map(|n| quoted(n)).collect();
        Ok(V::Text(format!(
            "{{\n\"header\": [{}],\n\"rowCount\": {},\n\"data\": [\n{}\n]\n}}",
            header.join(", "),
            t.len(),
            lines.join(",\n")
        )))
    }

    /// A column's name as the pages write it: `'Table'[Column]`, `[Column]` for one a query named.
    fn full_name(&self, c: &TCol) -> String {
        match c.lin.filter(|_| c.name.is_none() || c.qualified) {
            Some(l) => {
                let table = self
                    .cols
                    .get(l)
                    .and_then(|i| self.tabs.get(i.table))
                    .map_or("", |t| t.name.as_str());
                format!("'{}'[{}]", table.replace('\'', "''"), self.tcol_name(c))
            }
            None => format!("[{}]", self.tcol_name(c)),
        }
    }

    /// `COLUMNSTATISTICS()`: the smallest and largest value of each column of the model, how many
    /// different ones it holds (a blank is one) and the length of its longest text.
    pub(super) fn column_statistics(&mut self, filtered: bool) -> Result<Tab, Fail> {
        if filtered {
            return dax_error("COLUMNSTATISTICS() cannot be evaluated under a filter");
        }
        if self.ctx.st.security.is_some() {
            return unsupported("COLUMNSTATISTICS() under the roles of the model");
        }
        let mut rows = Vec::new();
        for t in 0..self.tabs.len() {
            let table = self.tabs.get(t).map(|i| i.name.clone()).unwrap_or_default();
            for c in self.table_cols(t) {
                let ty = self.col_type(c);
                let n = self.rows(t)?;
                let d = self.col(c)?;
                self.tick(n)?;
                // (a column may keep values no row has any more)
                let mut used = vec![false; d.values.len()];
                for row in 0..n {
                    if let Some(u) = used.get_mut(d.codes.get(row).unwrap_or(0) as usize) {
                        *u = true;
                    }
                }
                let (mut low, mut high): (Option<V>, Option<V>) = (None, None);
                let (mut count, mut longest) = (0usize, None);
                for (value, _) in d.values.cells().zip(&used).filter(|(_, used)| **used) {
                    count = count.saturating_add(1);
                    if ty == Some(DataType::Binary) || matches!(*value, CellValue::Null) {
                        continue;
                    }
                    let v = V::of_cell(&value);
                    if let V::Text(x) = &v {
                        longest = longest.max(Some(super::utf16_units(x)));
                    }
                    let first = |held: &Option<V>, than| match held {
                        None => Ok(true),
                        Some(h) => order_vals(self.lang, &v, h).map(|o| o == than),
                    };
                    if first(&low, std::cmp::Ordering::Less)? {
                        low = Some(v.clone());
                    }
                    if first(&high, std::cmp::Ordering::Greater)? {
                        high = Some(v);
                    }
                }
                rows.push(vec![
                    V::Text(table.clone()),
                    V::Text(self.cols.get(c).map(|i| i.name.clone()).unwrap_or_default()),
                    low.unwrap_or(V::Blank),
                    high.unwrap_or(V::Blank),
                    V::Num(count as f64),
                    longest.map_or(V::Blank, |n| V::Num(n as f64)),
                ]);
            }
        }
        Ok(Tab::Tuples {
            cols: Arc::new(statistics_cols()),
            rows: rows.into(),
            levels: None,
        })
    }
}

/// The columns of `COLUMNSTATISTICS`.
pub(super) fn statistics_cols() -> Vec<TCol> {
    let cols = [
        ("Table Name", Some(DataType::String)),
        ("Column Name", Some(DataType::String)),
        ("Min", None),
        ("Max", None),
        ("Cardinality", Some(DataType::Int64)),
        ("Max Length", Some(DataType::Int64)),
    ];
    cols.iter().map(|(n, t)| TCol::named(*n, *t)).collect()
}
