//! How fresh the values queried live from DirectQuery sources must be (`report.live_refresh`, G1004): the
//! oldest a report shows, and how often a page left open asks its sources again. Both are kept with the report, in an annotation
//! BIcraft owns (`BIcraft_LiveRefresh`, seconds) of `report.json` or of the page.
//!
//! Role: schedule query (direct-query)
//!
//! Power BI Desktop has a page's own automatic refresh (Microsoft Learn, "Automatic page refresh in Power BI Desktop"),
//! which the published page schema holds as `objects.pageRefresh` {show, refreshType, duration}, the theme schema
//! naming its two types: `APR`, at an interval, and `CDM`, when a measure changes. BIcraft follows a page's `APR` whose
//! duration it can read, and never writes that object: how Desktop writes its duration was not observed. Its own annotation
//! wins over it, 0 included.
//!
//! Nothing here reads a source: whoever shows a report asks how long its values still hold
//! ([`Session::live_holds`]) and, once they do not, has them dropped ([`Session::renew_live`]); the next drawing reads them.

use std::time::Duration;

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

/// What the page's own automatic refresh of Desktop says, when it is on, at an interval that can be read.
fn of_desktop(page: &Page) -> Option<u64> {
    let entry = page
        .extra
        .get("objects")?
        .get("pageRefresh")?
        .as_array()?
        .first()?;
    let literal = |k: &str| {
        let text = entry
            .get("properties")?
            .get(k)?
            .pointer("/expr/Literal/Value")?
            .as_str()?;
        Some(text.trim_matches('\''))
    };
    if literal("show")? != "true" || literal("refreshType").is_some_and(|t| t != "APR") {
        return None;
    }
    time_span(literal("duration")?)
        .filter(|n| *n > 0)
        .map(|n| n.min(MAX_SECONDS))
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

/// The interval of the page shown to `who`.
fn shown(s: &Session, who: LiveFor<'_>) -> Option<Duration> {
    let view = match who {
        LiveFor::Question => return None,
        LiveFor::Window => &s.interactions,
        LiveFor::View(view) => view,
    };
    let report = s.report.as_ref()?;
    let named = |name: Option<&str>| report.pages.iter().find(|p| Some(p.name.as_str()) == name);
    let page = named(view.current_page())
        .or_else(|| named(report.active_page.as_deref()))
        .or_else(|| report.pages.first())?;
    of_page(page).map(Duration::from_secs)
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
        crate::direct_query::holds(self, every)
    }

    /// Drops the values queried live that hold no more ([`Session::live_holds`]): the next question or drawing asks the sources.
    /// Whether it dropped any; the session's revision then goes up, and [`Session::same_edits`] knows that nothing was edited.
    pub fn renew_live(&mut self, who: LiveFor<'_>) -> bool {
        let every = shown(self, who);
        self.renew_due(crate::direct_query::due(self, every))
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
