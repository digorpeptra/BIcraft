//! Every row of a visual's result as it is kept for its windows (`visual.rows`, G165): its columns
//! ([`ColumnRows`]), its matrix's subtotal levels, and what its rows are dressed with when a
//! window writes them ([`Dress`]): conditional formatting, a measure's colours and error bars,
//! each made from the row's own cells and what was found over every row (a colour scale's ends).
//! The formats of its values are evaluated for the window (`preview_eval_formats.rs`).
//! Role: format row visual

use bicraft_report::FieldRef;
use serde_json::{Map, Value, json};

use super::columns::ColumnRows;
use super::format::{Rules, Scaled};
use super::{Out, num_json, out_num, same_field};
use crate::visual_extras::ErrorBars;

/// The key of a visual's data that stands for its rows kept apart (`State::every`): their number,
/// the one the rows carry ([`Every::number`]).
pub(crate) const EVERY: &str = "bicraft_every";

/// The numbers of a result's rows, every one of them.
pub(super) trait Numbers {
    fn count(&self) -> usize;
    /// The number field `field` holds on row `row`.
    fn number(&self, row: usize, field: usize) -> Option<f64>;
}

impl Numbers for Vec<Vec<Out>> {
    fn count(&self) -> usize {
        self.len()
    }

    fn number(&self, row: usize, field: usize) -> Option<f64> {
        self.get(row)?.get(field).and_then(out_num)
    }
}

/// The lowest and the highest number of field `field` of `rows` (infinite when it has none).
pub(super) fn ends(rows: &dyn Numbers, field: usize) -> (f64, f64) {
    (0..rows.count())
        .filter_map(|r| rows.number(r, field))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(x), hi.max(x))
        })
}

/// A visual's rows and what they are dressed with.
#[derive(Debug)]
pub(crate) struct Part {
    pub(crate) rows: ColumnRows,
    pub(super) dress: Dress,
}

/// Every row of a visual's result.
#[derive(Debug)]
pub(crate) struct Every {
    /// Which data it is of ([`EVERY`]).
    pub(crate) number: u64,
    pub(crate) main: Part,
    /// A matrix's subtotal levels, by entry of `subtotals`; `None` for one written there.
    pub(crate) levels: Vec<Option<Part>>,
}

impl Every {
    /// The bytes held in memory.
    pub(crate) fn size(&self) -> usize {
        self.levels
            .iter()
            .flatten()
            .chain([&self.main])
            .map(|p| p.rows.size())
            .fold(0, usize::saturating_add)
    }

    /// Leaves the rows as a table lists them: without a matrix's levels, nor the marks only the
    /// visual itself draws (`visual_rows::NOT_OF_A_TABLE`).
    pub(crate) fn as_table(&mut self) {
        self.levels.clear();
        self.main.dress.colours.clear();
        self.main.dress.bars.clear();
    }
}

/// The keys of a visual's data that [`Dressed::put`] writes.
pub(super) const DRESSED: [&str; 3] = ["cell_styles", "row_colors", "error_bars"];

/// What a visual's data says of the rows it writes, besides their values.
#[derive(Debug, Default)]
pub(crate) struct Dressed {
    /// `cell_styles`.
    pub(crate) styles: Vec<Value>,
    /// `row_colors`.
    pub(crate) colours: Map<String, Value>,
    /// `error_bars`.
    pub(crate) bars: Vec<Value>,
}

impl Dressed {
    /// Puts it in data `o`, under the keys it has something for.
    pub(crate) fn put(self, o: &mut Map<String, Value>) {
        if !self.styles.is_empty() {
            o.insert("cell_styles".into(), Value::Array(self.styles));
        }
        if !self.colours.is_empty() {
            o.insert("row_colors".into(), Value::Object(self.colours));
        }
        if !self.bars.is_empty() {
            o.insert("error_bars".into(), Value::Array(self.bars));
        }
    }
}

impl Part {
    /// Dresses the rows with `rules` too, which read or format visual calculations: `at` tells the field
    /// of the `k`-th binding of a field of the visual.
    pub(super) fn dress_too(
        &mut self,
        rules: &Rules,
        at: &dyn Fn(&ColumnRows, &FieldRef, usize) -> Option<usize>,
    ) {
        self.rows.read_added();
        let rows = &self.rows;
        let pos = |f: &FieldRef, k: usize| at(rows, f, k);
        let made = rules.scaled(rows, &pos, rows.evaluated_fields());
        let colours = rules.colour_fields(&pos);
        self.dress.rules.extend(made);
        self.dress.colours.extend(colours);
    }

    /// The rows `at`, written, and what dresses them, by column of the data.
    pub(crate) fn window(&self, at: &[usize]) -> (Value, Dressed) {
        let mut d = Dressed::default();
        if !self.dress.is_empty() {
            let rows: Vec<Vec<Out>> = at.iter().map(|i| self.rows.row(*i)).collect();
            d = self.dress.write(&rows);
            // the fields evaluated, where the data writes them
            let moved = |list: &mut Vec<Value>, key: &str| {
                for x in list.iter_mut() {
                    let field = x.get(key).and_then(Value::as_u64);
                    let to = field.and_then(|f| self.rows.column_of(usize::try_from(f).ok()?));
                    if let Some(to) = to {
                        x[key] = json!(to);
                    }
                }
            };
            moved(&mut d.styles, "c");
            moved(&mut d.bars, "column");
        }
        (self.rows.pick(at), d)
    }
}

/// An error bar of a series: the fields its bounds are read from.
#[derive(Debug)]
struct Bar {
    series: usize,
    upper: Option<usize>,
    lower: Option<usize>,
    relative: bool,
}

/// What the rows of a result are dressed with. The fields it reads are those evaluated.
#[derive(Debug, Default)]
pub(crate) struct Dress {
    rules: Vec<Scaled>,
    /// The colours a measure sets row by row (`object.property`), and its field.
    colours: Vec<(String, usize)>,
    bars: Vec<Bar>,
}

impl Dress {
    /// What dresses the rows of a result whose fields are `all`, the `shown` first the visual's,
    /// and whose every row is `rows`; `coloured`: the colours of a measure are read.
    pub(super) fn of(
        rules: &Rules,
        bars: &[ErrorBars],
        (all, shown): (&[&FieldRef], usize),
        rows: &dyn Numbers,
        coloured: bool,
    ) -> Dress {
        let nth = |f: &FieldRef, k: usize| {
            all.iter()
                .enumerate()
                .filter(|(_, x)| same_field(x, f))
                .nth(k)
                .map(|(i, _)| i)
        };
        // a hidden field's column: after the visual's own
        let hidden = |f: &FieldRef| {
            all.iter()
                .enumerate()
                .skip(shown)
                .find(|(_, x)| same_field(x, f))
                .map(|(i, _)| i)
                .or_else(|| all.iter().take(shown).position(|x| same_field(x, f)))
        };
        let bar = |b: &ErrorBars| {
            let at = |f: &Option<FieldRef>| f.as_ref().map(hidden);
            let (upper, lower) = (at(&b.upper), at(&b.lower));
            // a bound that was asked for and was not evaluated: nothing to draw
            if matches!(upper, Some(None)) || matches!(lower, Some(None)) {
                return None;
            }
            Some(Bar {
                series: b.series,
                upper: upper.flatten(),
                lower: lower.flatten(),
                relative: b.relative,
            })
        };
        Dress {
            rules: rules.scaled(rows, &nth, shown),
            colours: match coloured {
                true => rules.colour_fields(&nth),
                false => Vec::new(),
            },
            bars: bars.iter().filter_map(bar).collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.colours.is_empty() && self.bars.is_empty()
    }

    /// What dresses `rows` (each its fields evaluated), numbered from 0.
    pub(super) fn write(&self, rows: &[Vec<Out>]) -> Dressed {
        Dressed {
            styles: super::format::styles(&self.rules, rows),
            colours: super::format::row_colours(&self.colours, rows),
            bars: self.bars.iter().map(|b| b.write(rows)).collect(),
        }
    }
}

impl Bar {
    /// `{column, upper, lower}`: the bounds of each of `rows` (a number or null). Relative bounds are
    /// the series' value plus the bound's (as Power BI users report Desktop draws them; not
    /// measured).
    fn write(&self, rows: &[Vec<Out>]) -> Value {
        let bound = |at: Option<usize>| -> Value {
            let of = |r: &Vec<Out>| -> Value {
                let Some(x) = at.and_then(|i| r.get(i)).and_then(out_num) else {
                    return Value::Null;
                };
                match (self.relative, r.get(self.series).and_then(out_num)) {
                    (false, _) => num_json(x),
                    (true, Some(s)) => num_json(s + x),
                    (true, None) => Value::Null,
                }
            };
            rows.iter().map(of).collect()
        };
        json!({"column": self.series, "upper": bound(self.upper), "lower": bound(self.lower)})
    }
}
