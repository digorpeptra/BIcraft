//! What a history step keeps of the model and of the report, sharing with the step before it
//! everything the edit left alone.
//!
//! Role: cache report model
//!
//! The report is kept in pieces: each page, bookmark and resource, and the rest (its *frame*). An edit
//! of one page copies that page, whatever the report holds, and the steps weigh what their edits
//! changed. The model is kept whole.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use bicraft_model::SemanticModel;
use bicraft_report::{NamedDocument, Page, Report, Resource};
use bicraft_scan::pool::Once as _;
use serde::Serialize;

#[cfg(test)]
thread_local! {
    /// How many pieces were measured on this thread.
    pub(crate) static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many pieces of a model or a report were copied on this thread.
    pub(crate) static COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A piece kept once, however many steps hold it.
#[derive(Debug)]
pub(crate) struct Piece<T> {
    value: T,
    /// Estimated heap size, measured when the history's size is asked for (the states inside an
    /// atomic batch never are: measuring a model writes it whole).
    bytes: OnceLock<usize>,
}

impl<T: Clone> Piece<T> {
    pub(crate) fn copy(value: &T) -> Arc<Self> {
        #[cfg(test)]
        COPIED.with(|n| n.set(n.get() + 1));
        Arc::new(Self {
            value: value.clone(),
            bytes: OnceLock::new(),
        })
    }
}

impl<T> Piece<T> {
    pub(crate) fn get(&self) -> &T {
        &self.value
    }

    /// Its size the first time `seen` meets it, else 0.
    fn weigh(self: &Arc<Self>, seen: &mut HashSet<usize>, size: impl FnOnce(&T) -> usize) -> usize {
        if seen.insert(Arc::as_ptr(self).addr()) {
            *self.bytes.once(|| size(&self.value))
        } else {
            0
        }
    }
}

/// A part of the session as the history keeps it.
pub(crate) trait Part: Sized {
    type Kept: std::fmt::Debug;

    fn same(kept: &Self::Kept, live: &Self) -> bool;
    /// A copy of `live`, sharing with `old` what is equal in both.
    fn keep(old: Option<&Self::Kept>, live: &Self) -> Self::Kept;
    fn whole(kept: &Self::Kept) -> Self;
    /// The estimated bytes of the pieces `seen` has not met yet.
    fn weigh(kept: &Self::Kept, seen: &mut HashSet<usize>) -> usize;
}

impl Part for SemanticModel {
    type Kept = Arc<Piece<SemanticModel>>;

    fn same(kept: &Self::Kept, live: &Self) -> bool {
        kept.value == *live
    }

    fn keep(_: Option<&Self::Kept>, live: &Self) -> Self::Kept {
        Piece::copy(live)
    }

    fn whole(kept: &Self::Kept) -> Self {
        kept.value.clone()
    }

    fn weigh(kept: &Self::Kept, seen: &mut HashSet<usize>) -> usize {
        kept.weigh(seen, twice_json)
    }
}

/// A report in pieces.
#[derive(Debug)]
pub(crate) struct KeptReport {
    /// The report without its pages, bookmarks and resources.
    frame: Arc<Piece<Report>>,
    pages: Vec<Arc<Piece<Page>>>,
    bookmarks: Vec<Arc<Piece<NamedDocument>>>,
    resources: Vec<Arc<Piece<Resource>>>,
}

impl Part for Report {
    type Kept = KeptReport;

    fn same(kept: &Self::Kept, live: &Self) -> bool {
        same_frame(&kept.frame.value, live)
            && same_list(&kept.pages, &live.pages)
            && same_list(&kept.bookmarks, &live.bookmarks)
            && same_list(&kept.resources, &live.resources)
    }

    fn keep(old: Option<&Self::Kept>, live: &Self) -> Self::Kept {
        let frame = match old {
            Some(o) if same_frame(&o.frame.value, live) => Arc::clone(&o.frame),
            _ => Piece::copy(&frame_of(live)),
        };
        KeptReport {
            frame,
            pages: keep_list(old.map(|o| o.pages.as_slice()), &live.pages, |p| &p.name),
            bookmarks: keep_list(old.map(|o| o.bookmarks.as_slice()), &live.bookmarks, |b| &b.name),
            resources: keep_list(old.map(|o| o.resources.as_slice()), &live.resources, |r| &r.path),
        }
    }

    fn whole(kept: &Self::Kept) -> Self {
        Report {
            pages: whole_list(&kept.pages),
            bookmarks: whole_list(&kept.bookmarks),
            resources: whole_list(&kept.resources),
            ..kept.frame.value.clone()
        }
    }

    fn weigh(kept: &Self::Kept, seen: &mut HashSet<usize>) -> usize {
        let pages = kept.pages.iter().map(|p| p.weigh(seen, twice_json));
        let mut total = pages.fold(0usize, usize::saturating_add);
        for b in &kept.bookmarks {
            total = total.saturating_add(b.weigh(seen, twice_json));
        }
        for r in &kept.resources {
            total = total.saturating_add(r.weigh(seen, |r| r.path.len().saturating_add(r.bytes.len())));
        }
        total.saturating_add(kept.frame.weigh(seen, twice_json))
    }
}

/// Everything of `r` but the lists kept in pieces. No `..`: a new field of the report must be placed
/// here and in [`same_frame`].
fn frame_of(r: &Report) -> Report {
    Report {
        schemas: r.schemas.clone(),
        pages: Vec::new(),
        active_page: r.active_page.clone(),
        theme_collection: r.theme_collection.clone(),
        filter_config: r.filter_config.clone(),
        bookmarks: Vec::new(),
        resources: Vec::new(),
        extra: r.extra.clone(),
        pages_extra: r.pages_extra.clone(),
        version_extra: r.version_extra.clone(),
    }
}

fn same_frame(frame: &Report, live: &Report) -> bool {
    let Report {
        schemas,
        pages: _,
        active_page,
        theme_collection,
        filter_config,
        bookmarks: _,
        resources: _,
        extra,
        pages_extra,
        version_extra,
    } = live;
    frame.schemas == *schemas
        && frame.active_page == *active_page
        && frame.theme_collection == *theme_collection
        && frame.filter_config == *filter_config
        && frame.extra == *extra
        && frame.pages_extra == *pages_extra
        && frame.version_extra == *version_extra
}

fn same_list<T: PartialEq>(kept: &[Arc<Piece<T>>], live: &[T]) -> bool {
    kept.len() == live.len() && kept.iter().zip(live).all(|(k, l)| k.value == *l)
}

fn whole_list<T: Clone>(kept: &[Arc<Piece<T>>]) -> Vec<T> {
    kept.iter().map(|k| k.value.clone()).collect()
}

/// `live` in pieces: an item equal to the one of its place, or of its name when items moved, is that
/// one.
fn keep_list<T: Clone + PartialEq>(
    old: Option<&[Arc<Piece<T>>]>,
    live: &[T],
    name: impl Fn(&T) -> &str,
) -> Vec<Arc<Piece<T>>> {
    let old = old.unwrap_or_default();
    let mut named: Option<HashMap<&str, &Arc<Piece<T>>>> = None;
    live.iter()
        .enumerate()
        .map(|(i, l)| {
            let key = name(l);
            let found = match old.get(i).filter(|o| name(&o.value) == key) {
                Some(o) => Some(o),
                None => named
                    .get_or_insert_with(|| old.iter().map(|o| (name(&o.value), o)).collect())
                    .get(key)
                    .copied(),
            };
            match found.filter(|o| o.value == *l) {
                Some(o) => Arc::clone(o),
                None => Piece::copy(l),
            }
        })
        .collect()
}

/// Writes nothing, counts bytes.
struct Counter(usize);

impl std::io::Write for Counter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Twice the length of `v` as JSON: the estimate of its size in memory.
fn twice_json<T: Serialize>(v: &T) -> usize {
    #[cfg(test)]
    MEASURED.with(|m| m.set(m.get() + 1));
    let mut c = Counter(0);
    // A failure only makes the estimate low.
    let _ = serde_json::to_writer(&mut c, v);
    c.0.saturating_mul(2)
}
