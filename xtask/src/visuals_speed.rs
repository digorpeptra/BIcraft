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

use std::path::PathBuf;

#[cfg(feature = "bench")]
mod drawn;
#[cfg(feature = "bench")]
mod host_page;

/// The rows of the table the visuals are drawn over.
const POINTS: [usize; 4] = [10, 1_000, 10_000, 100_000];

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
    fn a_wrong_option_is_said_and_a_list_is_read() {
        let of = |l: &[&str]| Opts::parse(&l.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
        let o = of(&["--points", "10, 500", "--only", "Scatter,bullet"]).unwrap();
        assert_eq!((o.points, o.only.len()), (vec![10, 500], 2));
        for wrong in [&["--points", "0"][..], &["--runs"], &["--runs", "x"], &["--else"]] {
            assert!(of(wrong).is_err(), "{wrong:?}");
        }
    }
}
