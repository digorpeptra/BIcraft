//! `file.take_changes`: what another program changed in the open file since the session read it comes
//! into the session, beside its unsaved edits (`docs/dev/several-programs.md`). The file is read into a
//! session of its own and merged by object (`history.rs`, `take_in`); a file that does not read, or a
//! change of the same thing on both sides, leaves the session as it was.
//!
//! Role: merge model report

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::params::allow;
use crate::{Session, Source, convert, disk, field_param_queries};

/// What the refusal of `file.take_changes` says when both sides changed the same thing, and only then.
const CLASH: &str = "its changes cannot be brought in beside the unsaved edits";

/// Whether `error`, of `file.take_changes`, asks the user to choose; any other goes once the file reads.
pub fn is_clash(error: &str) -> bool {
    error.contains(CLASH)
}

impl Session {
    /// Whether what another program changes in the open file can come into the session
    /// (`file.take_changes`): not for a model imported from a file that is not its own, as a workbook.
    pub fn follows_its_file(&self) -> bool {
        self.disk.is_some() && self.source.is_some()
    }

    /// The state of the open file when another program changed it since the session read or wrote it
    /// (`file.take_changes` brings that in); `None`: it is as it was, or cannot be told.
    pub fn changed_by_another_program(&self) -> Option<u64> {
        let (seen, source) = (self.disk.as_ref()?, self.source.as_ref()?);
        if disk::differs(Some(seen), source) != Ok(true) {
            return None;
        }
        let path = crate::commands::source_path(source);
        Some(crate::watch::fingerprint(&crate::watch::watch_roots(path, self)))
    }
}

/// `keep`: whose version of what both sides changed stays, for all of it (`"mine"`, `"theirs"`) or for each
/// thing by the place a refusal names it by.
fn kept(p: &Value) -> Result<impl Fn(&str) -> Option<bool>, String> {
    let side = |v: &Value| match v.as_str() {
        Some("mine") => Ok(true),
        Some("theirs") => Ok(false),
        _ => Err(
            "`keep` must be \"mine\", \"theirs\", or an object of them by the place of each thing"
                .to_string(),
        ),
    };
    let (all, each) = match p.get("keep") {
        None | Some(Value::Null) => (None, HashMap::new()),
        Some(Value::Object(o)) => {
            let each = o.iter().map(|(at, v)| Ok((at.clone(), side(v)?)));
            (None, each.collect::<Result<HashMap<_, _>, String>>()?)
        }
        Some(v) => (Some(side(v)?), HashMap::new()),
    };
    Ok(move |at: &str| each.get(at).copied().or(all))
}

/// `file.take_changes {keep?}`.
pub(crate) fn file_take_changes(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["keep"])?;
    let mine = kept(p)?;
    let source = s.source.as_ref().ok_or("no file is open (run file.open first)")?;
    let path = crate::commands::source_path(source).to_path_buf();
    let shown = path.display().to_string();
    let answer = |s: &Session, changed: bool| {
        Ok(json!({
            "path": shown,
            "changed": changed,
            "dirty": s.dirty,
            "report_dirty": s.report_dirty,
        }))
    };
    if !disk::differs(s.disk.as_ref(), source)? {
        // the rows alone, refreshed by another program: the session's next queries read them
        let rows = disk::note_rows(s);
        return answer(s, rows);
    }
    let mut fresh = Session {
        server: s.server.clone(),
        ..Session::default()
    };
    // read under the session's memory budget, and what was decompressed on the way stays for its queries
    std::mem::swap(&mut s.preview, &mut fresh.preview);
    let read = crate::commands::file_open(&mut fresh, &json!({"path": path}));
    std::mem::swap(&mut s.preview, &mut fresh.preview);
    let done = read
        .and_then(|_| readable(s, &fresh))
        .map_err(|why| {
            format!(
                "{shown} changed on the disk and cannot be read as it is now ({why}): this session keeps \
                 what it had"
            )
        })
        .and_then(|()| {
            if convert::source_is_legacy(&fresh) {
                field_param_queries::adopt_legacy(fresh.model.as_ref(), fresh.report.as_mut());
            }
            crate::history::take_in(s, &mut fresh, &mine).map_err(|why| {
                format!(
                    "{shown} changed on the disk, and {CLASH}: {why}. Nothing was changed, here or on the disk: say whose version to keep \
                     (file.take_changes with \"keep\": \"mine\", \"theirs\", or {{\"<place>\": \"mine\"}}), save the edits under another \
                     name (file.save_as), write them over the file (file.save with \"overwrite\": true), or \
                     open the file again without them (file.open)"
                )
            })
        });
    let changed = match done {
        Ok(changed) => changed,
        Err(e) => {
            s.preview.forget_seed();
            return Err(e);
        }
    };
    s.vpax_statistics = None;
    s.import_notes = fresh.import_notes.take();
    answer(s, changed)
}

/// The file reads as well as it did: half a file, or one with git's conflict markers in it, opens with
/// an error in place of its model or its report.
fn readable(s: &Session, fresh: &Session) -> Result<(), String> {
    match (&fresh.model_error, &fresh.report_error) {
        (Some(e), _) if s.model.is_some() => Err(e.clone()),
        (_, Some(e)) if s.report.is_some() => Err(e.clone()),
        _ => Ok(()),
    }
}

/// Whether the two sources hold the same bytes: a file only touched, or fetched again.
pub(crate) fn same_package(a: Option<&Source>, b: Option<&Source>) -> bool {
    match (a, b) {
        (Some(Source::Package { package: a, .. }), Some(Source::Package { package: b, .. })) => a == b,
        _ => true,
    }
}
