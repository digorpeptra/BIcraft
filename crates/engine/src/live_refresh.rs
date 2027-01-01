//! How fresh the values queried live from DirectQuery sources must be (`report.live_refresh`, G1004): the
//! oldest a report shows, and how often a page left open asks its sources again. Both are kept with the report, in an annotation
//! BIcraft owns (`BIcraft_LiveRefresh`, seconds) of `report.json` or of the page.
//!
//! Role: schedule query (direct-query)
//!
//! Power BI Desktop has a page's own automatic refresh (Microsoft Learn, "Automatic page refresh in Power BI Desktop"),
//! which the published page schema holds as `objects.pageRefresh` {show, refreshType, duration}, the theme schema
//! naming its two types: `APR`, at an interval, and `CDM`, when a measure changes. BIcraft follows a page whose times it can
//! read, and never writes that object: how Desktop writes a time was not observed. Its own annotation
//! wins over it, 0 included.
//!
//! Whoever shows a report asks how long its values still hold
//! ([`Session::live_holds`]) and, once they do not, has them dropped ([`Session::renew_live`]); the next drawing reads them.
//! Nothing here reads a source, but for the measure a page watches (`CDM`): it is asked at each of its times, apart from what is kept, and the
//! values are dropped when it is no more what it was ([`Watched`]).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bicraft_report::{Page, Properties, Report};
use serde_json::{Map, Value, json};

use crate::direct_query::Due;
use crate::params::allow;
use crate::report::{page_at_mut, page_index, parts};
use crate::{Interactions, Session};

/// The annotation's name (PBIR `annotations`: `{name, value}`).
const ANNOTATION: &str = "BIcraft_LiveRefresh";
/// The longest that can be asked for, in seconds: a day.
pub(crate) const MAX_SECONDS: u64 = 86_400;

/// The seconds in `extra`'s annotation; `None` without one, or with a value BIcraft does not know.
fn annotated(extra: &Properties) -> Option<u64> {
    let list = extra.get("annotations")?.as_array()?;
    let ours = list
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(ANNOTATION))?;
    let seconds: u64 = ours.get("value")?.as_str()?.parse().ok()?;
    (seconds <= MAX_SECONDS).then_some(seconds)
}

/// Writes `seconds` in `extra`'s annotations (`None`: takes it away), the others kept.
fn annotate(extra: &mut Properties, seconds: Option<u64>) {
    let mut list = match extra.get("annotations") {
        Some(Value::Array(list)) => list.clone(),
        _ => Vec::new(),
    };
    list.retain(|a| a.get("name").and_then(Value::as_str) != Some(ANNOTATION));
    if let Some(n) = seconds {
        list.push(json!({"name": ANNOTATION, "value": n.to_string()}));
    }
    if list.is_empty() {
        extra.shift_remove("annotations");
    } else {
        extra.insert("annotations".into(), Value::Array(list));
    }
}

/// The seconds of a time span written `[days.]hours:minutes:seconds`, a part of a second dropped.
fn time_span(text: &str) -> Option<u64> {
    let (days, clock) = match text.split_once('.') {
        // (a point after the clock starts the part of a second)
        Some((d, rest)) if !d.contains(':') => (d.parse().ok()?, rest),
        _ => (0u64, text),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let [h, m, s] = parts.as_slice() else {
        return None;
    };
    let whole = s.split('.').next()?;
    let (h, m, s): (u64, u64, u64) = (h.parse().ok()?, m.parse().ok()?, whole.parse().ok()?);
    days.checked_mul(24)?
        .checked_add(h)?
        .checked_mul(60)?
        .checked_add(m)?
        .checked_mul(60)?
        .checked_add(s)
}

/// The properties of the page's own automatic refresh of Desktop, when it is on.
fn card(page: &Page) -> Option<&Value> {
    let entry = page
        .extra
        .get("objects")?
        .get("pageRefresh")?
        .as_array()?
        .first()?;
    let properties = entry.get("properties")?;
    (literal(properties, "show")? == "true").then_some(properties)
}

fn literal<'p>(properties: &'p Value, key: &str) -> Option<&'p str> {
    let text = properties.get(key)?.pointer("/expr/Literal/Value")?.as_str()?;
    Some(text.trim_matches('\''))
}

/// The seconds the property `key` says, when it is a time that can be read.
fn seconds(properties: &Value, key: &str) -> Option<u64> {
    time_span(literal(properties, key)?)
        .filter(|n| *n > 0)
        .map(|n| n.min(MAX_SECONDS))
}

/// What the page's own automatic refresh of Desktop says, when it is on, at an interval that can be read.
fn of_desktop(page: &Page) -> Option<u64> {
    let card = card(page)?;
    if literal(card, "refreshType").is_some_and(|t| t != "APR") {
        return None;
    }
    seconds(card, "duration")
}

/// What a page watches to know when to ask its sources again, as a DAX expression, and how often; `None`: nothing, or BIcraft's own
/// annotation says when.
fn watch(page: &Page) -> Option<(String, Duration)> {
    if annotated(&page.extra).is_some() {
        return None;
    }
    let card = card(page)?;
    if literal(card, "refreshType")? != "CDM" {
        return None;
    }
    let measure = bicraft_report::query::field_ref(card.get("measure")?.get("expr"));
    let every = seconds(card, "checkEvery")?;
    Some((
        crate::preview::perf::value_dax(&measure)?,
        Duration::from_secs(every),
    ))
}

/// Longest a watched measure may take, in milliseconds: whoever shows the page waits for it.
const WATCH_MILLIS: u64 = 10_000;
/// Most measures remembered: a page's, for each who sees other rows.
const MAX_WATCHED: usize = 64;

/// The measures pages watch, as they last were, by their expression and who asked.
#[derive(Debug, Default)]
pub(crate) struct Watched(HashMap<(String, String), Seen>);

#[derive(Debug)]
struct Seen {
    at: Instant,
    /// Its value as written; `None`: the source did not say.
    value: Option<String>,
}

/// How often `page`, while it is shown, asks its sources again, in seconds; `None`: never by itself.
pub(crate) fn of_page(page: &Page) -> Option<u64> {
    annotated(&page.extra)
        .or_else(|| of_desktop(page))
        .filter(|n| *n > 0)
}

/// The oldest `report` lets its live values be, in seconds; `None`: until a refresh.
pub(crate) fn of_report(report: &Report) -> Option<u64> {
    annotated(&report.extra).filter(|n| *n > 0)
}

/// The snapshot's field of a page that asks its sources again.
pub(crate) fn put_page(o: &mut Map<String, Value>, page: &Page) {
    if let Some(n) = of_page(page) {
        o.insert("live_refresh".into(), json!(n));
    } else if let Some((_, every)) = watch(page) {
        o.insert("live_watch".into(), json!(every.as_secs()));
    }
}

/// Who looks at live values.
#[derive(Clone, Copy)]
pub enum LiveFor<'a> {
    /// A question or a command: the interval of a page says nothing to it.
    Question,
    /// The page the session itself shows.
    Window,
    /// The page of a view of a server's.
    View(&'a Interactions),
}

/// The page shown to `who`.
fn page_of<'s>(s: &'s Session, who: LiveFor<'_>) -> Option<&'s Page> {
    let view = match who {
        LiveFor::Question => return None,
        LiveFor::Window => &s.interactions,
        LiveFor::View(view) => view,
    };
    let report = s.report.as_ref()?;
    let named = |name: Option<&str>| report.pages.iter().find(|p| Some(p.name.as_str()) == name);
    named(view.current_page())
        .or_else(|| named(report.active_page.as_deref()))
        .or_else(|| report.pages.first())
}

/// The interval of the page shown to `who`.
fn shown(s: &Session, who: LiveFor<'_>) -> Option<Duration> {
    of_page(page_of(s, who)?).map(Duration::from_secs)
}

/// The measure the page shown to `who` watches, with who asks: under roles it may be another's; and how long until it is asked again.
fn watched(s: &Session, who: LiveFor<'_>) -> Option<((String, String), Duration)> {
    if !s.queries_live() || s.preview.dq_retry_in().is_some() {
        return None;
    }
    let (measure, every) = watch(page_of(s, who)?)?;
    let roles = s.security_now().map_or(String::new(), |r| format!("{r:?}"));
    let key = (measure, roles);
    let left = s
        .watched
        .0
        .get(&key)
        .map(|x| every.saturating_sub(x.at.elapsed()));
    Some((key, left.unwrap_or_default()))
}

/// `report.live_refresh {seconds, page?}`.
pub(crate) fn report_live_refresh(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["seconds", "page"])?;
    let seconds = p
        .get("seconds")
        .and_then(Value::as_u64)
        .filter(|n| *n <= MAX_SECONDS)
        .ok_or_else(|| {
            format!("`seconds` is required: a whole number from 0 (never by itself) to {MAX_SECONDS}")
        })?;
    let key = crate::params::opt_str(p, "page")?;
    if crate::convert::source_is_legacy(s) {
        return Err(
            "the report is a legacy layout (Report/Layout), which has no place for it: convert it first \
             (file.save_as with report_format: pbir)"
                .into(),
        );
    }
    let (_, r) = parts(s)?;
    let mut out = json!({"seconds": seconds});
    let changed = match key {
        Some(key) => {
            let i = page_index(r, key)?;
            let page = page_at_mut(r, i)?;
            out["page"] = json!(page.name);
            let before = page.extra.clone();
            annotate(&mut page.extra, (seconds > 0).then_some(seconds));
            // (0 says no to what Desktop would do)
            if seconds == 0 && of_page(page).is_some() {
                annotate(&mut page.extra, Some(0));
            }
            page.extra != before
        }
        None => {
            let before = r.extra.clone();
            annotate(&mut r.extra, (seconds > 0).then_some(seconds));
            r.extra != before
        }
    };
    out["changed"] = json!(changed);
    if changed {
        s.report_dirty = true;
    }
    if s.direct_query.allow.is_empty() {
        out["note"] = json!(
            "no source is queried live yet: view.set_direct_query says which connectors may be, in each session"
        );
    }
    Ok(out)
}

impl Session {
    /// Whether the session may query sources live (`view.set_direct_query`).
    pub fn queries_live(&self) -> bool {
        !self.direct_query.allow.is_empty()
    }

    /// How long the values queried live still hold for `who`: the time
    /// left before a page that asks its sources again does, or before what the report or the session lets
    /// them age is over. Zero: [`Session::renew_live`] has something to drop. `None`: they hold until something is done.
    pub fn live_holds(&self, who: LiveFor<'_>) -> Option<Duration> {
        let every = shown(self, who);
        let asked = watched(self, who).map(|(_, left)| left);
        [crate::direct_query::holds(self, every), asked]
            .into_iter()
            .flatten()
            .min()
    }

    /// Drops the values queried live that hold no more ([`Session::live_holds`]): the next question or drawing asks the sources.
    /// Whether it dropped any; the session's revision then goes up, and [`Session::same_edits`] knows that nothing was edited.
    pub fn renew_live(&mut self, who: LiveFor<'_>) -> bool {
        let every = shown(self, who);
        let renewed = self.renew_due(crate::direct_query::due(self, every));
        let changed = match watched(self, who) {
            Some((key, left)) if left.is_zero() => self.has_changed(key),
            _ => false,
        };
        // (what was just dropped is not there to drop)
        renewed || changed && self.renew_due(Due::All)
    }

    /// Asks the source for the watched measure `key` again; whether it is no more what it was. The first time, it is only noted.
    fn has_changed(&mut self, key: (String, String)) -> bool {
        // asked apart: what is kept of the sources answers nothing of it, and stays
        let kept = std::mem::take(&mut self.preview);
        let query = format!("EVALUATE ROW(\"v\", {})", key.0);
        let told = crate::preview::dax_evaluate(self, &json!({"query": query, "timeout_ms": WATCH_MILLIS}));
        self.preview = kept;
        let value = told
            .ok()
            .and_then(|v| Some(v.pointer("/results/0/rows")?.to_string()));
        let before = self.watched.0.remove(&key).and_then(|x| x.value);
        // (a source that did not say tells of no change)
        let changed = before.is_some() && value.is_some() && before != value;
        if self.watched.0.len() >= MAX_WATCHED {
            self.watched.0.clear();
        }
        // (one that does not answer makes whoever shows the page wait: it is asked again after a while)
        let now = Instant::now();
        let later = || now.checked_add(crate::direct_query::RETRY).unwrap_or(now);
        let at = if value.is_some() { now } else { later() };
        let value = value.or(before);
        self.watched.0.insert(key, Seen { at, value });
        changed
    }

    /// Drops what is `due`, as [`Session::renew_live`].
    pub(crate) fn renew_due(&mut self, due: Due) -> bool {
        if due == Due::Nothing {
            return false;
        }
        crate::direct_query::renew(self, due);
        let from = match self.renewed {
            Some((from, to)) if to == self.revision => from,
            _ => self.revision,
        };
        self.revision = self.revision.saturating_add(1);
        self.renewed = Some((from, self.revision));
        self.preview.revised();
        true
    }

    /// Whether nothing but live values read again ([`Session::renew_live`]) lies between `revision` and now: who read the
    /// session then has seen every edit.
    pub fn same_edits(&self, revision: u64) -> bool {
        revision == self.revision
            || self
                .renewed
                .is_some_and(|(from, to)| to == self.revision && (from..=to).contains(&revision))
    }
}

#[cfg(test)]
#[path = "live_refresh_tests.rs"]
mod tests;
