//! What a history step keeps of the model and of the report, sharing with the step before it
//! everything the edit left alone.
//!
//! Role: cache report model
//!
//! The report is kept in pieces: each page, bookmark and resource, and the rest (its *frame*). An edit
//! of one page copies that page, whatever the report holds, and the steps weigh what their edits
//! changed. So is the model: each measure, each table without its measures, and the rest.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use bicraft_model::{Measure, SemanticModel, Table};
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

/// A table in pieces.
#[derive(Debug)]
struct KeptTable {
    /// The table without its measures.
    frame: Arc<Piece<Table>>,
    measures: Vec<Arc<Piece<Measure>>>,
}

impl KeptTable {
    fn same(&self, live: &Table) -> bool {
        same_table_frame(&self.frame.value, live) && same_list(&self.measures, &live.measures)
    }

    fn keep(old: Option<&Self>, live: &Table) -> Self {
        let frame = match old {
            Some(o) if same_table_frame(&o.frame.value, live) => Arc::clone(&o.frame),
            _ => Piece::copy(&table_frame_of(live)),
        };
        Self {
            frame,
            measures: keep_list(old.map(|o| o.measures.as_slice()), &live.measures, |m| &m.name),
        }
    }

    fn whole(&self) -> Table {
        Table {
            measures: whole_list(&self.measures),
            ..self.frame.value.clone()
        }
    }

    fn weigh(&self, seen: &mut HashSet<usize>) -> usize {
        let measures = self.measures.iter().map(|m| m.weigh(seen, twice_json));
        let measures = measures.fold(0usize, usize::saturating_add);
        measures.saturating_add(self.frame.weigh(seen, twice_json))
    }
}

/// A model in pieces.
#[derive(Debug)]
pub(crate) struct KeptModel {
    /// The model without its tables.
    frame: Arc<Piece<SemanticModel>>,
    tables: Vec<Arc<KeptTable>>,
    /// Put together again, for who reads it as a model.
    model: OnceLock<SemanticModel>,
}

impl KeptModel {
    /// The model whole, put together the first time it is asked for.
    pub(crate) fn get(&self) -> &SemanticModel {
        self.model.once(|| self.put_together())
    }

    fn put_together(&self) -> SemanticModel {
        SemanticModel {
            tables: self.tables.iter().map(|t| t.whole()).collect(),
            ..self.frame.value.clone()
        }
    }
}

impl Part for SemanticModel {
    type Kept = KeptModel;

    fn same(kept: &Self::Kept, live: &Self) -> bool {
        same_model_frame(&kept.frame.value, live)
            && kept.tables.len() == live.tables.len()
            && kept.tables.iter().zip(&live.tables).all(|(k, l)| k.same(l))
    }

    fn keep(old: Option<&Self::Kept>, live: &Self) -> Self::Kept {
        let frame = match old {
            Some(o) if same_model_frame(&o.frame.value, live) => Arc::clone(&o.frame),
            _ => Piece::copy(&model_frame_of(live)),
        };
        let old = old.map(|o| o.tables.as_slice());
        let mut before = Before::of(old, |t: &KeptTable| &t.frame.value.name);
        let tables = live.tables.iter().enumerate();
        let tables = tables.map(|(i, l)| {
            // (a table renamed in its place shares its measures)
            let was = before.find(i, &l.name).or_else(|| old?.get(i));
            match was.filter(|w| w.same(l)) {
                Some(w) => Arc::clone(w),
                None => Arc::new(KeptTable::keep(was.map(Arc::as_ref), l)),
            }
        });
        KeptModel {
            frame,
            tables: tables.collect(),
            model: OnceLock::new(),
        }
    }

    fn whole(kept: &Self::Kept) -> Self {
        match kept.model.get() {
            Some(m) => m.clone(),
            None => kept.put_together(),
        }
    }

    fn weigh(kept: &Self::Kept, seen: &mut HashSet<usize>) -> usize {
        let mut total = kept.frame.weigh(seen, twice_json);
        for t in &kept.tables {
            if seen.insert(Arc::as_ptr(t).addr()) {
                total = total.saturating_add(t.weigh(seen));
            }
        }
        if kept.model.get().is_some() && seen.insert(std::ptr::from_ref(kept).addr()) {
            // what the pieces weigh, held a second time
            let mut all = HashSet::new();
            total = total.saturating_add(kept.frame.weigh(&mut all, twice_json));
            for t in &kept.tables {
                total = total.saturating_add(t.weigh(&mut all));
            }
        }
        total
    }
}

/// Everything of `m` but its tables. No `..`: a new field of the model must be placed here and in
/// [`same_model_frame`].
fn model_frame_of(m: &SemanticModel) -> SemanticModel {
    SemanticModel {
        name: m.name.clone(),
        compatibility_level: m.compatibility_level,
        culture: m.culture.clone(),
        description: m.description.clone(),
        tables: Vec::new(),
        relationships: m.relationships.clone(),
        expressions: m.expressions.clone(),
        roles: m.roles.clone(),
        annotations: m.annotations.clone(),
        database_extra: m.database_extra.clone(),
        extra: m.extra.clone(),
        unread: m.unread.clone(),
    }
}

fn same_model_frame(frame: &SemanticModel, live: &SemanticModel) -> bool {
    let SemanticModel {
        name,
        compatibility_level,
        culture,
        description,
        tables: _,
        relationships,
        expressions,
        roles,
        annotations,
        database_extra,
        extra,
        unread,
    } = live;
    frame.name == *name
        && frame.compatibility_level == *compatibility_level
        && frame.culture == *culture
        && frame.description == *description
        && frame.relationships == *relationships
        && frame.expressions == *expressions
        && frame.roles == *roles
        && frame.annotations == *annotations
        && frame.database_extra == *database_extra
        && frame.extra == *extra
        && frame.unread.0 == unread.0
}

/// Everything of `t` but its measures. No `..`, as [`model_frame_of`].
fn table_frame_of(t: &Table) -> Table {
    Table {
        name: t.name.clone(),
        description: t.description.clone(),
        lineage_tag: t.lineage_tag.clone(),
        is_hidden: t.is_hidden,
        columns: t.columns.clone(),
        measures: Vec::new(),
        partitions: t.partitions.clone(),
        annotations: t.annotations.clone(),
        extra: t.extra.clone(),
    }
}

fn same_table_frame(frame: &Table, live: &Table) -> bool {
    let Table {
        name,
        description,
        lineage_tag,
        is_hidden,
        columns,
        measures: _,
        partitions,
        annotations,
        extra,
    } = live;
    frame.name == *name
        && frame.description == *description
        && frame.lineage_tag == *lineage_tag
        && frame.is_hidden == *is_hidden
        && frame.columns == *columns
        && frame.partitions == *partitions
        && frame.annotations == *annotations
        && frame.extra == *extra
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

/// The items of the step before, found by their place or their name.
struct Before<'a, K, N> {
    items: &'a [Arc<K>],
    name: N,
    named: Option<HashMap<&'a str, &'a Arc<K>>>,
}

impl<'a, K, N: Fn(&'a K) -> &'a str> Before<'a, K, N> {
    fn of(items: Option<&'a [Arc<K>]>, name: N) -> Self {
        Self {
            items: items.unwrap_or_default(),
            name,
            named: None,
        }
    }

    /// The item of name `key`: the one at place `i`, else the one that moved.
    fn find(&mut self, i: usize, key: &str) -> Option<&'a Arc<K>> {
        let (items, name) = (self.items, &self.name);
        if let Some(there) = items.get(i).filter(|o| name(o) == key) {
            return Some(there);
        }
        let named = self
            .named
            .get_or_insert_with(|| items.iter().map(|o| (name(o), o)).collect());
        named.get(key).copied()
    }
}

/// `live` in pieces: an item equal to the one of its place, or of its name when items moved, is that
/// one.
fn keep_list<T: Clone + PartialEq>(
    old: Option<&[Arc<Piece<T>>]>,
    live: &[T],
    name: fn(&T) -> &str,
) -> Vec<Arc<Piece<T>>> {
    let mut before = Before::of(old, |o: &Piece<T>| name(&o.value));
    let items = live.iter().enumerate();
    let items = items.map(|(i, l)| match before.find(i, name(l)).filter(|o| o.value == *l) {
        Some(o) => Arc::clone(o),
        None => Piece::copy(l),
    });
    items.collect()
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
