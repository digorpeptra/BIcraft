//! The incremental refresh policy applied by `model.refresh` (docs/formats/model-objects.md, "The
//! policy applied"): which range partitions a table has at a date, which of the rows held go into
//! each, and which ranges are read from the source.
//!
//! Role: load partition (import-mode)
//!
//! From Microsoft Learn ("Incremental refresh and real-time data for semantic models", "Advanced
//! incremental refresh and real-time data with the XMLA endpoint", "Refresh command (TMSL)"):
//!
//! - the refresh period is the last `incrementalPeriods` periods, the current one included, or
//!   ending with the last complete one (`incrementalPeriodsOffset`); each is a partition, read
//!   at every refresh, or only when its `pollingExpression` gives another value than last time;
//! - the archive starts `rollingWindowPeriods` whole periods before the current one and is held in
//!   the largest whole periods that ended before the refresh period, never larger than the
//!   archive's unit: as periods close, their partitions are merged; it is not read again;
//! - partitions are named by period: `2021`, `2021Q1`, `2021Q101`, `2021Q10201`; one out of the
//!   archive is removed.
//!
//! What Learn does not say, and is chosen here: a stretch of the archive nobody read (refreshes
//! missed, a longer archive, finer periods than those held) is read once, alone, beside the rows
//! held for the rest of its partition. With *Get the latest data in real time* (`mode: hybrid`), the service keeps a
//! DirectQuery partition for every row after the refresh period; BIcraft, which has no live partition beside
//! imported ones, reads these rows at each refresh, the last partition, and says so.
//!
//! A PBIX keeps the ranges as the table's `policyRange` partitions. A project keeps them with the
//! rows, in a note of its data file ([`State::note`]): its definition files do not change, and rows
//! and ranges are replaced together.

use bicraft_data::{CellValue, SourceOptions};
use bicraft_locale::calendar::{civil_from_days, days_from_civil};
use bicraft_model::{Partition, SemanticModel, Table};
use serde_json::{Value, json};

use crate::params::{opt_bool, opt_str};
use crate::refresh_policy::{query_of, text_of};

/// The snapshot note that holds a table's ranges.
const NOTE: &str = "ranges";
/// Most partitions a policy gives a table.
const MAX_PARTITIONS: usize = 4_000;
/// The longest polled value kept as it is; a longer one is kept as its fingerprint.
const MAX_BOOKMARK: usize = 200;
/// The longest note written (a snapshot's reader takes texts up to 1 MiB).
const MAX_NOTE_BYTES: usize = 1 << 20;
/// Days from 1899-12-30, the refresh clock's epoch, to 1970-01-01.
const EPOCH_DAYS: i64 = 25_569;
const DAY_MS: i64 = 86_400_000;

/// A period's unit, from the smallest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unit {
    Day,
    Month,
    Quarter,
    Year,
}

impl Unit {
    fn parse(text: &str) -> Option<Self> {
        Some(match text.to_ascii_lowercase().as_str() {
            "day" => Unit::Day,
            "month" => Unit::Month,
            "quarter" => Unit::Quarter,
            "year" => Unit::Year,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Unit::Day => "day",
            Unit::Month => "month",
            Unit::Quarter => "quarter",
            Unit::Year => "year",
        }
    }

    /// The number of the period `day` is in.
    fn index(self, day: i64) -> i64 {
        let (y, m, _) = civil_from_days(day);
        let months = y.saturating_mul(12).saturating_add(m.saturating_sub(1));
        match self {
            Unit::Day => day,
            Unit::Month => months,
            Unit::Quarter => months.div_euclid(3),
            Unit::Year => y,
        }
    }

    /// The first day of period `index`.
    fn start(self, index: i64) -> i64 {
        let months = match self {
            Unit::Day => return index,
            Unit::Month => index,
            Unit::Quarter => index.saturating_mul(3),
            Unit::Year => index.saturating_mul(12),
        };
        days_from_civil(months.div_euclid(12), months.rem_euclid(12).saturating_add(1), 1)
    }

    /// The name of the partition of the period that starts on `day`.
    fn partition_name(self, day: i64) -> String {
        let (y, m, d) = civil_from_days(day);
        let q = m.saturating_add(2).div_euclid(3);
        match self {
            Unit::Year => format!("{y:04}"),
            Unit::Quarter => format!("{y:04}Q{q}"),
            Unit::Month => format!("{y:04}Q{q}{m:02}"),
            Unit::Day => format!("{y:04}Q{q}{m:02}{d:02}"),
        }
    }
}

/// `yyyy-MM-dd` of a day since 1970-01-01.
fn date_text(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The day a date, or a date at midnight, names; `None` for anything else.
fn day_of(text: &str) -> Option<i64> {
    let (date, time) = text.trim().split_once('T').unwrap_or((text.trim(), ""));
    if time.chars().any(|c| c.is_ascii_digit() && c != '0') {
        return None;
    }
    let p: Vec<i64> = date
        .split('-')
        .map(|x| {
            x.bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| x.parse().ok())
                .flatten()
        })
        .collect::<Option<_>>()?;
    let &[y, m, d] = p.as_slice() else { return None };
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let day = days_from_civil(y, m, d);
    (civil_from_days(day) == (y, m, d)).then_some(day)
}

/// How a `model.refresh` treats the tables that have a policy.
#[derive(Debug, Clone, Default)]
pub(crate) struct Asked {
    /// `apply_refresh_policy`; `None`: applied to the tables it was applied to before.
    apply: Option<bool>,
    /// `effective_date`, else the refresh's local date.
    today: i64,
    /// Local time minus UTC, in minutes (`None`: the process's local clock, at each instant).
    offset_minutes: Option<i32>,
    /// `partitions`: these only, whole, of the one table named.
    only: Option<Vec<String>>,
}

impl Asked {
    /// The parameters of a refresh that starts at `clock` (ms since 1899-12-30 UTC).
    pub(crate) fn of(p: &Value, clock: i64, offset_minutes: Option<i32>) -> Result<Self, String> {
        let apply = opt_bool(p, "apply_refresh_policy")?;
        let only = crate::refresh::string_list(p, "partitions")?;
        if only.is_some() {
            if apply == Some(true) {
                return Err(
                    "`partitions` reads the partitions named again as they are: it goes without \
                     apply_refresh_policy: true"
                        .into(),
                );
            }
            if crate::refresh::string_list(p, "tables")?.is_none_or(|t| t.len() != 1) {
                return Err("`partitions` needs `tables` to name the one table they are of".into());
            }
            if only.as_ref().is_some_and(Vec::is_empty) {
                return Err("`partitions` names no partition".into());
            }
        }
        let today = match opt_str(p, "effective_date")? {
            Some(t) => {
                day_of(t).ok_or_else(|| format!("`effective_date` must be a date (yyyy-MM-dd), not `{t}`"))?
            }
            None => clock
                .saturating_add(i64::from(offset_at(clock, offset_minutes)).saturating_mul(60_000))
                .div_euclid(DAY_MS)
                .saturating_sub(EPOCH_DAYS),
        };
        Ok(Self {
            apply,
            today,
            offset_minutes,
            only,
        })
    }
}

impl Asked {
    /// An error when `partitions` was given and no table read by ranges (`found`) has them.
    pub(crate) fn named(&self, found: bool) -> Result<(), String> {
        if self.only.is_some() && !found {
            return Err(
                "`partitions`: the table named has no partitions of a refresh policy that can be refreshed"
                    .into(),
            );
        }
        Ok(())
    }
}

/// A table's policy, as its `refreshPolicy` says.
struct Policy {
    store: (i64, Unit),
    refresh: (i64, Unit),
    offset: i64,
    polling: Option<String>,
    /// The rows after the refresh period too (the service queries them live).
    latest: bool,
}

/// Where the days a model holds end: the end of the partition of the latest rows.
fn last_day() -> i64 {
    days_from_civil(9999, 1, 1)
}

fn is_live(p: &Partition) -> bool {
    p.mode
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("directQuery"))
}

fn is_range(p: &Partition) -> bool {
    p.source_type.eq_ignore_ascii_case("policyRange")
}

/// Whether a partition of `t` is a range of an applied policy.
pub(crate) fn ranged(t: &Table) -> bool {
    t.partitions.iter().any(is_range)
}

impl Policy {
    fn of(t: &Table) -> Result<Option<Self>, String> {
        let Some(p) = t.extra.get("refreshPolicy") else {
            return Ok(None);
        };
        let period = |n: &str, unit: &str| -> Result<(i64, Unit), String> {
            let count = p.get(n).and_then(Value::as_i64).filter(|n| *n >= 1);
            let of = p.get(unit).and_then(Value::as_str).and_then(Unit::parse);
            count
                .zip(of)
                .ok_or_else(|| format!("its refresh policy has no readable `{n}` and `{unit}`"))
        };
        Ok(Some(Self {
            store: period("rollingWindowPeriods", "rollingWindowGranularity")?,
            refresh: period("incrementalPeriods", "incrementalGranularity")?,
            offset: p
                .get("incrementalPeriodsOffset")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            polling: text_of(p.get("pollingExpression")),
            latest: p
                .get("mode")
                .and_then(Value::as_str)
                .is_some_and(|m| m.eq_ignore_ascii_case("hybrid")),
        }))
    }

    /// The partitions at `today`, oldest first.
    fn targets(&self, today: i64) -> Result<Vec<Target>, String> {
        let (count, unit) = self.refresh;
        let last = unit.index(today).saturating_add(self.offset);
        let first = last.saturating_sub(count).saturating_add(1);
        // a date M and a model can hold
        let floor = days_from_civil(1, 1, 1);
        let ceiling = last_day();
        let refresh_start = unit.start(first);
        let (n, largest) = self.store;
        let mut at = largest.start(largest.index(today).saturating_sub(n)).max(floor);
        let mut out: Vec<Target> = Vec::new();
        let mut add = |start: i64, end: i64, unit: Unit, refresh: bool| {
            if start < floor || end > ceiling {
                return Err("its refresh policy leaves the years 1 to 9998".to_string());
            }
            if out.len() >= MAX_PARTITIONS {
                return Err(format!(
                    "its refresh policy gives more than {MAX_PARTITIONS} partitions: use larger periods"
                ));
            }
            out.push(Target {
                name: unit.partition_name(start),
                start,
                end,
                unit,
                refresh,
            });
            Ok(())
        };
        while at < refresh_start {
            let found = [Unit::Year, Unit::Quarter, Unit::Month, Unit::Day]
                .into_iter()
                .filter(|u| *u <= largest)
                .find_map(|u| {
                    let i = u.index(at);
                    let end = u.start(i.saturating_add(1));
                    (u.start(i) == at && end <= refresh_start).then_some((u, end))
                });
            // (a day always fits; without one the walk would not end)
            let Some((u, end)) = found else { break };
            add(at, end, u, false)?;
            at = end;
        }
        for i in first..=last {
            add(unit.start(i), unit.start(i.saturating_add(1)), unit, true)?;
        }
        if self.latest {
            add(unit.start(last.saturating_add(1)), ceiling, unit, true)?;
        }
        Ok(out)
    }
}

/// A partition the policy asks for: days `start..end`, since 1970-01-01.
#[derive(Debug, Clone, PartialEq)]
struct Target {
    name: String,
    start: i64,
    end: i64,
    unit: Unit,
    /// Of the refresh period.
    refresh: bool,
}

/// A partition whose rows are held.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Held {
    pub name: String,
    start: i64,
    end: i64,
    unit: Unit,
    pub rows: usize,
    /// What the polling expression gave when its rows were read.
    bookmark: Option<String>,
    /// When its rows were read, ISO text (UTC); empty: unknown.
    pub refreshed: String,
}

/// Where rows of a partition come from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Piece {
    /// Rows held: the first, and how many.
    Held(usize, usize),
    /// Days read from the source.
    Read(i64, i64),
}

/// A partition the refresh writes.
#[derive(Debug, Clone)]
struct Step {
    target: Target,
    pieces: Vec<Piece>,
    bookmark: Option<String>,
    /// When the rows held were read; `None`: some are read now.
    refreshed: Option<String>,
}

/// The ranges of one table a refresh loads.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    /// The table's query.
    pub source: String,
    steps: Vec<Step>,
    /// The partitions held that are no longer there, merged or out of the archive.
    removed: Vec<String>,
    held: Vec<Held>,
    effective: Option<i64>,
    warnings: Vec<String>,
}

/// What to do with a table of a refresh.
pub(crate) enum Decision {
    /// Its partitions as they are, as a table without a policy.
    Plain,
    /// The same, and it has a policy that was not applied.
    NotApplied,
    Ranges(Box<Job>),
    /// Why it cannot be refreshed.
    Skip(String),
}

/// The ranges declared by the model's own `policyRange` partitions, `rows` those stored for
/// each, by name. A range that is not whole days cannot be told from its dates: an error.
pub(crate) fn declared(
    t: &Table,
    rows: impl Fn(&str) -> usize,
    refreshed: impl Fn(&str) -> String,
) -> Result<Vec<Held>, String> {
    t.partitions
        .iter()
        .map(|p| {
            let text = |k: &str| p.source_extra.get(k).and_then(Value::as_str);
            let day = |k: &str| text(k).and_then(day_of);
            // (the live partition of the service has no end of its own)
            let end = day("end").or_else(|| is_live(p).then(last_day));
            let (Some(start), Some(end)) = (day("start"), end) else {
                return Err(format!(
                    "partition `{}` has no `start` and `end` that are whole days",
                    p.name
                ));
            };
            Ok(Held {
                name: p.name.clone(),
                start,
                end,
                unit: text("granularity").and_then(Unit::parse).unwrap_or(Unit::Day),
                rows: rows(&p.name),
                bookmark: text("refreshBookmark").map(str::to_string),
                refreshed: refreshed(&p.name),
            })
        })
        .collect()
}

/// What `asked` makes of table `t`, whose rows are `held` (`None`: none, or not read by ranges), one
/// range after the other; `applied`: its policy was applied by an earlier refresh. `poll` gives the polling expression's value over days of the source.
pub(crate) fn decide(
    t: &Table,
    held: Option<Vec<Held>>,
    applied: bool,
    asked: &Asked,
    poll: impl Fn(&str, &str, i64, i64) -> Result<String, String>,
) -> Result<Decision, String> {
    let policy = match Policy::of(t) {
        Ok(Some(p)) => p,
        Ok(None) if ranged(t) => {
            return Ok(Decision::Skip(
                "its partitions are ranges of a refresh policy the table no longer has: \
                 table.set_refresh_policy gives it one"
                    .into(),
            ));
        }
        Ok(None) if asked.only.is_some() => {
            return Err(format!(
                "`partitions`: table '{}' has no incremental refresh policy, its partitions are refreshed \
                 together",
                t.name
            ));
        }
        Ok(None) => return Ok(Decision::Plain),
        Err(e) => return Ok(Decision::Skip(e)),
    };
    let applied = applied || ranged(t) || held.is_some();
    if !applied && asked.apply != Some(true) {
        if asked.only.is_some() {
            return Err(format!(
                "`partitions`: the refresh policy of table '{}' was not applied yet (apply_refresh_policy: \
                 true makes its partitions)",
                t.name
            ));
        }
        return Ok(match asked.apply {
            None => Decision::NotApplied,
            Some(_) => Decision::Plain,
        });
    }
    // (a range the service queries live is one BIcraft reads; a table that is all live holds no rows)
    if t.partitions.iter().any(|p| is_live(p) && !is_range(p)) {
        return Ok(Decision::Skip(
            "it is queried live (DirectQuery): its refresh policy has no rows to load".into(),
        ));
    }
    let Some(source) = query_of(t) else {
        return Ok(Decision::Skip(
            "its refresh policy has no `sourceExpression` to run".into(),
        ));
    };
    if let Some(why) = crate::refresh_policy::wrong_signs(&source) {
        return Ok(Decision::Skip(why));
    }
    let held = held.unwrap_or_default();
    let polled = |start: i64, end: i64| -> Result<Option<String>, String> {
        policy
            .polling
            .as_deref()
            .map(|e| poll(&source, e, start, end))
            .transpose()
    };
    let mut first_row = 0usize;
    let mut firsts = Vec::with_capacity(held.len());
    for h in &held {
        firsts.push(first_row);
        first_row = first_row.saturating_add(h.rows);
    }
    let mut steps = Vec::new();
    let mut warnings = Vec::new();
    let as_they_are = asked.only.is_some() || asked.apply == Some(false);
    if as_they_are {
        // the partitions stay, those asked for are read whole
        let mut kept: Vec<(Held, Option<usize>)> = held
            .iter()
            .cloned()
            .zip(firsts.iter().copied().map(Some))
            .collect();
        if kept.is_empty() {
            kept = declared(t, |_| 0, |_| String::new())?
                .into_iter()
                .map(|h| (h, None))
                .collect();
        }
        if let Some(only) = &asked.only
            && let Some(n) = only
                .iter()
                .find(|n| !kept.iter().any(|(h, _)| h.name.eq_ignore_ascii_case(n)))
        {
            return Err(format!("table '{}' has no partition `{n}`", t.name));
        }
        for (h, first) in kept {
            let read = asked
                .only
                .as_ref()
                .is_none_or(|o| o.iter().any(|n| n.eq_ignore_ascii_case(&h.name)));
            let (piece, bookmark, refreshed) = match (read, first) {
                (false, Some(f)) => (Piece::Held(f, h.rows), h.bookmark, Some(h.refreshed)),
                (false, None) => {
                    return Err(format!(
                        "`partitions`: the rows of the other partitions of table '{}' are not held; refresh \
                         the whole table first",
                        t.name
                    ));
                }
                (true, _) => (Piece::Read(h.start, h.end), polled(h.start, h.end)?, None),
            };
            steps.push(Step {
                target: Target {
                    name: h.name,
                    start: h.start,
                    end: h.end,
                    unit: h.unit,
                    refresh: read,
                },
                pieces: vec![piece],
                bookmark,
                refreshed,
            });
        }
    } else {
        // the last refresh's time: what it read and left before its end is told once
        let last = held.iter().map(|h| h.refreshed.as_str()).max().unwrap_or("");
        for target in policy.targets(asked.today)? {
            let same = held
                .iter()
                .zip(&firsts)
                .find(|(h, _)| h.start == target.start && h.end == target.end);
            if target.refresh {
                let latest = policy.latest && target.end == last_day();
                if latest {
                    warnings.push(format!(
                        "table '{}': its refresh policy gets the latest data in real time, which Power BI queries \
                         live; bicraft read the rows from {} on now, and reads them again at the next refresh",
                        t.name,
                        date_text(target.start)
                    ));
                }
                // (the latest rows are read each time: nothing says that none was added)
                let bookmark = if latest {
                    None
                } else {
                    polled(target.start, target.end)?
                };
                let unchanged = same.filter(|(h, _)| bookmark.is_some() && h.bookmark == bookmark);
                let (piece, refreshed) = match unchanged {
                    Some((h, f)) => (Piece::Held(*f, h.rows), Some(h.refreshed.clone())),
                    None => (Piece::Read(target.start, target.end), None),
                };
                steps.push(Step {
                    target,
                    pieces: vec![piece],
                    bookmark,
                    refreshed,
                });
                continue;
            }
            let mut inside: Vec<(&Held, usize)> = held
                .iter()
                .zip(firsts.iter().copied())
                .filter(|(h, _)| h.start >= target.start && h.end <= target.end && h.start < h.end)
                .collect();
            inside.sort_by_key(|(h, _)| (h.start, h.end));
            let mut pieces = Vec::new();
            let mut at = target.start;
            let mut refreshed = Some(String::new());
            for (h, first) in inside {
                if h.start < at {
                    continue;
                }
                if h.start > at {
                    pieces.push(Piece::Read(at, h.start));
                    refreshed = None;
                }
                pieces.push(Piece::Held(first, h.rows));
                at = h.end;
                if let Some(r) = &mut refreshed
                    && *r < h.refreshed
                {
                    r.clone_from(&h.refreshed);
                }
                if !last.is_empty()
                    && h.refreshed == last
                    && before(&h.refreshed, asked.offset_minutes, h.end)
                {
                    warnings.push(format!(
                        "table '{}': `{}` was read at {}, before it ended, and is now in the archive, which is \
                         not read again: rows added to it since are missing (refresh it once with \
                         `partitions`, or give the policy a longer refresh period or complete periods only)",
                        t.name, h.name, h.refreshed
                    ));
                }
            }
            if at < target.end {
                pieces.push(Piece::Read(at, target.end));
                refreshed = None;
            }
            steps.push(Step {
                bookmark: same.and_then(|(h, _)| h.bookmark.clone()),
                target,
                pieces,
                refreshed,
            });
        }
    }
    let removed = held
        .iter()
        .filter(|h| !steps.iter().any(|s| s.target.name == h.name))
        .map(|h| h.name.clone())
        .collect();
    Ok(Decision::Ranges(Box::new(Job {
        source,
        steps,
        removed,
        held,
        effective: (!as_they_are).then_some(asked.today),
        warnings,
    })))
}

/// Local time minus UTC, in minutes, at `clock` (ms since 1899-12-30 UTC): the one given, else the
/// process's local clock then.
fn offset_at(clock: i64, given: Option<i32>) -> i32 {
    given.unwrap_or_else(|| crate::clock::offset_at_serial_ms(clock))
}

/// Whether the ISO time `at` (UTC) is before the start of day `end`, local time.
fn before(at: &str, offset_minutes: Option<i32>, end: i64) -> bool {
    let number = |r: std::ops::Range<usize>| at.get(r).and_then(|x| x.parse::<i64>().ok());
    let (Some(day), Some(h), Some(m)) = (at.get(..10).and_then(day_of), number(11..13), number(14..16))
    else {
        return false;
    };
    let utc = day
        .saturating_mul(1440)
        .saturating_add(h.saturating_mul(60))
        .saturating_add(m);
    let clock = utc
        .saturating_mul(60_000)
        .saturating_add(EPOCH_DAYS.saturating_mul(DAY_MS));
    let local = utc.saturating_add(i64::from(offset_at(clock, offset_minutes)));
    local < end.saturating_mul(1440)
}

/// What a refresh wrote for a table read by ranges.
#[derive(Debug, Clone)]
pub(crate) struct State {
    pub parts: Vec<Held>,
}

impl Job {
    /// Every declared range of `t` read again from its source, the partitions as they are.
    pub(crate) fn whole(t: &Table) -> Result<Self, String> {
        let source =
            query_of(t).ok_or_else(|| "its refresh policy has no `sourceExpression` to run".to_string())?;
        let held = declared(t, |_| 0, |_| String::new())?;
        let steps = held.iter().map(|h| Step {
            target: Target {
                name: h.name.clone(),
                start: h.start,
                end: h.end,
                unit: h.unit,
                refresh: true,
            },
            pieces: vec![Piece::Read(h.start, h.end)],
            bookmark: h.bookmark.clone(),
            refreshed: None,
        });
        Ok(Self {
            source,
            steps: steps.collect(),
            removed: Vec::new(),
            held,
            effective: None,
            warnings: Vec::new(),
        })
    }

    /// Whether the table is as it was: the same partitions, nothing read.
    pub(crate) fn nothing_new(&self) -> bool {
        self.removed.is_empty()
            && self.steps.len() == self.held.len()
            && self.steps.iter().zip(&self.held).all(|(s, h)| {
                s.target.name == h.name
                    && s.target.start == h.start
                    && s.target.end == h.end
                    && matches!(s.pieces.as_slice(), [Piece::Held(..)])
            })
    }

    /// Each partition's pieces, in order.
    pub(crate) fn pieces(&self) -> impl Iterator<Item = (&str, &[Piece])> {
        self.steps
            .iter()
            .map(|s| (s.target.name.as_str(), s.pieces.as_slice()))
    }

    pub(crate) fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// When each partition's rows were read (`None`: some of them by this refresh).
    pub(crate) fn refreshed(&self) -> impl Iterator<Item = Option<&str>> {
        self.steps.iter().map(|s| s.refreshed.as_deref())
    }

    /// The partitions with their rows, read at `now` when not before.
    pub(crate) fn state(&self, rows: &[usize], now: &str) -> State {
        State {
            parts: self
                .steps
                .iter()
                .zip(rows)
                .map(|(s, n)| Held {
                    name: s.target.name.clone(),
                    start: s.target.start,
                    end: s.target.end,
                    unit: s.target.unit,
                    rows: *n,
                    bookmark: s.bookmark.clone(),
                    refreshed: s.refreshed.clone().unwrap_or_else(|| now.to_string()),
                })
                .collect(),
        }
    }

    /// What the refresh's answer says of the table.
    pub(crate) fn report(&self, state: &State) -> Value {
        let parts: Vec<Value> = self
            .steps
            .iter()
            .zip(&state.parts)
            .map(|(s, h)| {
                let read: Vec<Value> = s
                    .pieces
                    .iter()
                    .filter_map(|p| match p {
                        Piece::Read(a, b) => Some(json!([date_text(*a), date_text(*b)])),
                        Piece::Held(..) => None,
                    })
                    .collect();
                let mut v = h.json();
                v["read"] = Value::Array(read);
                v
            })
            .collect();
        json!({
            "effective_date": self.effective.map(date_text),
            "partitions": parts,
            "removed": self.removed,
        })
    }

    /// The table's partitions as a model holds them.
    pub(crate) fn partitions(&self, t: &Table) -> Vec<Partition> {
        let steps = self.steps.iter();
        steps
            .map(|s| {
                let days = (s.target.start, s.target.end);
                range_partition(t, &s.target.name, days, s.target.unit, s.bookmark.as_deref())
            })
            .collect()
    }
}

/// Partition `name` of `t` for days `start..end`: its own when the model has it, those days written in.
fn range_partition(
    t: &Table,
    name: &str,
    (start, end): (i64, i64),
    unit: Unit,
    bookmark: Option<&str>,
) -> Partition {
    let own = t.partitions.iter().find(|p| is_range(p) && p.name == name);
    let mut out = own.cloned().unwrap_or_else(|| {
        let mut p = Partition {
            name: name.to_string(),
            mode: Some("import".into()),
            source_type: "policyRange".into(),
            ..Partition::default()
        };
        if let Some(g) = t.partitions.iter().find_map(|p| p.extra.get("queryGroup")) {
            p.extra.insert("queryGroup".into(), g.clone());
        }
        p
    });
    // (its rows are held here, whatever the service made of it)
    out.mode = Some("import".into());
    let x = &mut out.source_extra;
    x.insert("start".into(), json!(format!("{}T00:00:00", date_text(start))));
    x.insert("end".into(), json!(format!("{}T00:00:00", date_text(end))));
    x.insert("granularity".into(), json!(unit.name()));
    match bookmark {
        Some(b) => x.insert("refreshBookmark".into(), json!(b)),
        None => x.shift_remove("refreshBookmark"),
    };
    out
}

impl Held {
    fn json(&self) -> Value {
        json!({
            "name": self.name,
            "start": date_text(self.start),
            "end": date_text(self.end),
            "granularity": self.unit.name(),
            "rows": self.rows,
            "refreshed_at": (!self.refreshed.is_empty()).then_some(&self.refreshed),
        })
    }

    pub(crate) fn start_text(&self) -> String {
        format!("{}T00:00:00", date_text(self.start))
    }

    pub(crate) fn end_text(&self) -> String {
        format!("{}T00:00:00", date_text(self.end))
    }
}

impl State {
    /// The partitions of `t` its rows were read by, as a model holds them.
    pub(crate) fn partitions(&self, t: &Table) -> Vec<Partition> {
        let parts = self.parts.iter();
        parts
            .map(|h| range_partition(t, &h.name, (h.start, h.end), h.unit, h.bookmark.as_deref()))
            .collect()
    }

    /// The snapshot note that holds them.
    pub(crate) fn note(&self, table: &str) -> Result<(String, String), String> {
        let parts: Vec<Value> = self
            .parts
            .iter()
            .map(|h| {
                let mut v = h.json();
                if let Some(b) = &h.bookmark {
                    v["bookmark"] = json!(b);
                }
                v
            })
            .collect();
        let text = json!({"table": table, "partitions": parts}).to_string();
        if text.len() > MAX_NOTE_BYTES {
            return Err(format!(
                "table '{table}': its refresh policy gives too many partitions: use larger periods"
            ));
        }
        Ok((NOTE.into(), text))
    }

    /// The ranges of `table` among a snapshot's notes, when they add up to its `rows`.
    pub(crate) fn of(notes: &[(String, String)], table: &str, rows: usize) -> Option<Self> {
        let v = notes
            .iter()
            .filter(|(k, _)| k == NOTE)
            .filter_map(|(_, v)| serde_json::from_str::<Value>(v).ok())
            .find(|v| v.get("table").and_then(Value::as_str) == Some(table))?;
        let parts = v
            .get("partitions")?
            .as_array()?
            .iter()
            .map(|p| {
                let text = |k: &str| p.get(k).and_then(Value::as_str);
                Some(Held {
                    name: text("name")?.to_string(),
                    start: day_of(text("start")?)?,
                    end: day_of(text("end")?)?,
                    unit: Unit::parse(text("granularity")?)?,
                    rows: usize::try_from(p.get("rows")?.as_u64()?).ok()?,
                    bookmark: text("bookmark").map(str::to_string),
                    refreshed: text("refreshed_at").unwrap_or_default().to_string(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let total = parts.iter().fold(0usize, |a, p| a.saturating_add(p.rows));
        (total == rows).then_some(Self { parts })
    }
}

/// Runs a query over days `start..end`: `RangeStart` and `RangeEnd` are those for it and every
/// query it reads.
pub(crate) fn bind(opts: &mut SourceOptions, start: i64, end: i64) {
    for (name, day) in [("RangeStart", start), ("RangeEnd", end)] {
        let (y, m, d) = civil_from_days(day);
        let text = format!("#datetime({y}, {m}, {d}, 0, 0, 0)");
        match opts.shared.iter_mut().find(|(n, _)| n == name) {
            Some((_, e)) => *e = text,
            None => opts.shared.push((name.into(), text)),
        }
    }
}

/// The value of polling expression `polling` over days `start..end` of table `t`, as a text to
/// compare; `opts` are the options of the text given, which reads the table's query by its name.
pub(crate) fn poll(
    model: &SemanticModel,
    t: &Table,
    (source, polling): (&str, &str),
    (start, end): (i64, i64),
    opts: impl Fn(&str) -> SourceOptions,
) -> Result<String, bicraft_data::Error> {
    let mut o = opts(polling);
    o.shared = crate::datasrc::shared_for(model, &t.name, &format!("{source}\n{polling}"));
    if !o.shared.iter().any(|(n, _)| *n == t.name) {
        o.shared.push((t.name.clone(), source.to_string()));
    }
    bind(&mut o, start, end);
    let m = format!(
        "let\n    __bicraft_value =\n{polling}\nin\n    #table({{\"Value\"}}, {{{{__bicraft_value}}}})"
    );
    let data = bicraft_data::m::load_m_with(&m, &o)?;
    let value = data
        .columns()
        .first()
        .and_then(|c| c.values.first())
        .cloned()
        .unwrap_or(CellValue::Null);
    let text = match value {
        CellValue::Null => "null".into(),
        CellValue::Int(n) => n.to_string(),
        CellValue::Decimal(n) => format!("{n}/10000"),
        CellValue::Real(x) => x.to_string(),
        CellValue::Bool(b) => b.to_string(),
        CellValue::DateTime(x) => format!("date {x}"),
        CellValue::Text(t) => t,
    };
    Ok(if text.len() > MAX_BOOKMARK {
        format!("{:016x}", bicraft_data::store::fingerprint(&[&text]))
    } else {
        text
    })
}
