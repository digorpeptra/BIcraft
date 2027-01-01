//! `cargo xtask visuals-speed`: how long each visual takes from its rows to its picture, apart from
//! the query, and what it makes to get there (docs/dev/visuals-speed.md).
//!
//! Every visual of BIcraft and the usual ones are drawn over one synthetic table of 10, 1,000,
//! 10,000 and 100,000 rows: by BIcraft's renderer, which the window, the browser app and the
//! exports share, and, for BIcraft's own, by the packaged script in a real browser, as a host page
//! runs it. Each is drawn first, then again after a filter, a selection, a change of size and a
//! change of a setting; the pointer is then moved over its marks.
//!
//! The measures need the engine, which xtask only links with the `bench` feature, in a release
//! build: the command runs itself again so.
//!
//! Role: measure visual
#![cfg_attr(not(feature = "bench"), allow(dead_code))]

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::Value;

#[cfg(feature = "bench")]
mod drawn;
#[cfg(feature = "bench")]
mod host_page;

/// The rows of the table the visuals are drawn over.
const POINTS: [usize; 4] = [10, 1_000, 10_000, 100_000];

/// The longest a drawing may take and the longest it should, in milliseconds, for up to [`WHOLE`] points of a
/// visual; twice as much past them (docs/dev/visuals-speed.md "Limits").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub aim: f64,
    pub limit: f64,
}

/// The most points the bounds are for as they are.
const WHOLE: usize = 10_000;
/// What a slower drawing is told from: more than this share of the one before, and than a millisecond.
const SLOWER: f64 = 0.10;

/// What the visual (or `ten` of them, a page) has to do `action` over `points` rows; none for what no one waits for.
pub fn bounds(ten: bool, action: &str, points: usize) -> Option<Bounds> {
    // (`first, shown`: until the browser has painted it)
    let (aim, limit) = match action.split(',').next().unwrap_or_default() {
        "hover" => (16.0, 33.0),
        "load" => return None,
        _ if ten => (200.0, 500.0),
        "first" => (100.0, 200.0),
        _ => (50.0, 100.0),
    };
    let more = if points > WHOLE { 2.0 } else { 1.0 };
    Some(Bounds {
        aim: aim * more,
        limit: limit * more,
    })
}

/// How a figure of `took` milliseconds stands: nothing within the aim, `over the aim`, `OVER THE LIMIT`.
pub fn stands(took: f64, b: Option<Bounds>) -> &'static str {
    match b {
        Some(b) if took > b.limit => "OVER THE LIMIT",
        Some(b) if took > b.aim => "over the aim",
        _ => "",
    }
}

/// The figures of a run (`--json`): the drawer, the visual, the points, the action and the time.
fn figures(run: &Value) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    for drawer in ["renderer", "browser"] {
        for r in run[drawer].as_array().into_iter().flatten() {
            let name = format!(
                "{drawer}, {}, {} points",
                r["visual"].as_str().unwrap_or("?"),
                r["points"]
            );
            for (action, ms) in r["ms"].as_object().into_iter().flatten() {
                if let Some(ms) = ms.as_f64() {
                    out.push((format!("{name}, {action}"), ms));
                }
            }
        }
    }
    out
}

/// The figures of `now` slower than those of the run `before` by more than a tenth, slowest gain first, and how many both have.
pub fn slower(before: &Value, now: &Value) -> (Vec<(String, f64, f64)>, usize) {
    let before: HashMap<String, f64> = figures(before).into_iter().collect();
    let both: Vec<(String, f64, f64)> = figures(now)
        .into_iter()
        .filter_map(|(name, ms)| before.get(&name).map(|b| (name.clone(), *b, ms)))
        .collect();
    let compared = both.len();
    let mut l: Vec<_> = both
        .into_iter()
        .filter(|(_, b, ms)| *ms > b * (1.0 + SLOWER) && ms - b > 1.0)
        .collect();
    l.sort_by(|a, b| (b.2 / b.1.max(0.1)).total_cmp(&(a.2 / a.1.max(0.1))));
    (l, compared)
}

/// Command-line options.
#[derive(Debug, Clone, PartialEq)]
pub struct Opts {
    pub points: Vec<usize>,
    /// Only the visuals whose name holds one of these.
    pub only: Vec<String>,
    /// How many times each change is drawn; the median is told.
    pub runs: usize,
    /// The browser the packaged scripts run in; none: they are not run.
    pub browser: Option<PathBuf>,
    /// Leave the renderer out.
    pub no_renderer: bool,
    /// Where the measures go as JSON.
    pub json: Option<PathBuf>,
    /// A run saved with `--json`, that this one is compared with.
    pub against: Option<PathBuf>,
    /// Where each drawing goes (the renderer's PNG, the script's SVG), to compare two builds.
    pub pictures: Option<PathBuf>,
    /// Where the snapshots drawn go, to draw them with another build of the renderer.
    pub snapshots: Option<PathBuf>,
}

impl Opts {
    pub fn parse(args: &[String]) -> Result<Opts, String> {
        let mut o = Opts {
            points: POINTS.to_vec(),
            only: Vec::new(),
            runs: 5,
            browser: None,
            no_renderer: false,
            json: None,
            against: None,
            pictures: None,
            snapshots: None,
        };
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let mut value = || {
                it.next()
                    .cloned()
                    .ok_or(format!("visuals-speed: {a} needs a value"))
            };
            let list = |v: String| {
                v.split(',')
                    .map(|x| x.trim().to_string())
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
            };
            match a.as_str() {
                "--points" => {
                    o.points = list(value()?)
                        .iter()
                        .map(|n| match n.parse() {
                            Ok(n) if (1..=1_000_000).contains(&n) => Ok(n),
                            _ => Err(format!("visuals-speed: `{n}` is not 1 to 1000000 points")),
                        })
                        .collect::<Result<_, _>>()?;
                }
                "--only" => o.only = list(value()?.to_ascii_lowercase()),
                "--runs" => {
                    let v = value()?;
                    o.runs = v
                        .parse()
                        .ok()
                        .filter(|n| (1..=100).contains(n))
                        .ok_or(format!("visuals-speed: `{v}` is not 1 to 100 runs"))?;
                }
                "--browser" => o.browser = Some(PathBuf::from(value()?)),
                "--no-renderer" => o.no_renderer = true,
                "--json" => o.json = Some(PathBuf::from(value()?)),
                "--against" => o.against = Some(PathBuf::from(value()?)),
                "--pictures" => o.pictures = Some(PathBuf::from(value()?)),
                "--snapshots" => o.snapshots = Some(PathBuf::from(value()?)),
                other => return Err(format!("visuals-speed: unexpected argument `{other}`")),
            }
        }
        Ok(o)
    }
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let opts = Opts::parse(args)?;
    #[cfg(feature = "bench")]
    {
        drawn::run(&opts)
    }
    #[cfg(not(feature = "bench"))]
    {
        let _ = opts;
        let mut c = crate::cargo();
        c.args([
            "run",
            "--release",
            "--quiet",
            "-p",
            "xtask",
            "--features",
            "bench",
        ]);
        c.args(["--", "visuals-speed"]).args(args);
        crate::run(
            c,
            "cargo run --release -p xtask --features bench -- visuals-speed",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_figure_over_its_bounds_or_slower_than_before_is_told() {
        let at = |ten, action, points, took| stands(took, bounds(ten, action, points));
        assert_eq!(at(false, "filter", 10_000, 40.0), "");
        assert_ne!(
            at(false, "filter", 10_000, 80.0),
            at(false, "filter", 10_000, 180.0)
        );
        // twice the time past ten thousand points, more for a page of ten, less for the pointer
        assert_eq!(at(false, "filter", 100_000, 80.0), "");
        assert_eq!(at(true, "filter", 10_000, 180.0), "");
        assert_ne!(at(false, "hover", 1_000, 40.0), "");
        let run = |first: f64, hover: f64| serde_json::json!({"renderer": [{"visual": "v", "points": 10, "ms": {"first": first, "hover": hover, "size": null}}]});
        let (l, compared) = slower(&run(50.0, 0.01), &run(60.0, 0.05));
        assert_eq!((l.len(), compared), (1, 2));
        assert!(l[0].0.contains("first"));
        assert!(slower(&run(50.0, 0.01), &run(52.0, 0.01)).0.is_empty());
    }

    #[test]
    fn a_wrong_option_is_said_and_a_list_is_read() {
        let of = |l: &[&str]| Opts::parse(&l.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
        let o = of(&["--points", "10, 500", "--only", "Scatter,bullet"]).unwrap();
        assert_eq!((o.points, o.only.len()), (vec![10, 500], 2));
        for wrong in [&["--points", "0"][..], &["--runs"], &["--runs", "x"], &["--else"]] {
            assert!(of(wrong).is_err(), "{wrong:?}");
        }
    }
}
