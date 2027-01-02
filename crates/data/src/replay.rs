//! What a connector answered, kept for the length of a command that evaluates one query several times
//! ([`Replay`]): a preview evaluates its query again when the rows do not load as they are, and to find the
//! step an error starts at, and a service that bills its calls or a statement that writes must not be asked
//! again for it.
//!
//! Each evaluation is a pass ([`Replay::again`]). The n-th time a pass asks one same thing, it is given what
//! the n-th asking of an earlier pass got, a failure too, and what no pass asked yet goes to the source. So a
//! command sends what one evaluation of its query sends, and a query that asks an address until it answers
//! (`IsRetry`) still does. An answer larger than the room left ([`ROOM`]) is asked for again. A source whose
//! evaluation is over serves the next one, with its connection and what it read of the catalogue.
//! Role: cache connector

use std::any::Any;
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::connect::{
    Arg, ConnectError, Connector, Connectors, Contents, CubeFields, CubeQuery, ForeignKey, NativeQuery,
    NavData, NavEntry, Pred, RemoteColumn, RemoteQuery, RemoteRows, RemoteType, RemoteValue, RowsFolding,
    ScriptRun, Source, TableKeys,
};

/// The bytes the answers of one command may take, estimated.
const ROOM: usize = 64 << 20;
/// Most rows a query asks for that are read to their end though the evaluation has no more use for them, so
/// that the next pass has them.
const READ_ON: u64 = 20_000;

type Answer = Arc<dyn Any + Send + Sync>;

#[derive(Default)]
struct Memory {
    /// What each question got, in the order it was asked (`None`: not kept).
    answers: HashMap<String, Vec<Option<Answer>>>,
    /// How many times this pass asked each.
    asked: HashMap<String, usize>,
    bytes: usize,
    /// The sources that no evaluation uses, each by the call that opens it.
    idle: HashMap<String, Vec<Box<dyn Source>>>,
}

/// The answers of the sources of one command: see the module's documentation.
#[derive(Clone, Default)]
pub struct Replay(Arc<Mutex<Memory>>);

impl Debug for Replay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Replay")
    }
}

impl Replay {
    /// `connectors`, their answers kept here.
    pub fn over(&self, connectors: &Connectors) -> Connectors {
        connectors.map(|inner| {
            Arc::new(Kept {
                inner: Arc::clone(inner),
                memory: self.clone(),
            })
        })
    }

    /// Starts a pass: what was asked before is answered from here.
    pub fn again(&self) {
        self.lock().asked.clear();
    }

    /// A source that an evaluation that is over had from the call `scope`.
    fn idle_source(&self, scope: &str) -> Option<Box<dyn Source>> {
        self.lock().idle.get_mut(scope)?.pop()
    }

    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The place of this asking of `key`, and what an earlier pass got there.
    fn earlier<T: Clone + 'static>(&self, key: &str) -> (usize, Option<T>) {
        let mut m = self.lock();
        let n = m.asked.entry(key.to_string()).or_default();
        let at = *n;
        *n = n.saturating_add(1);
        let got = m
            .answers
            .get(key)
            .and_then(|a| a.get(at)?.as_ref()?.downcast_ref::<T>().cloned());
        (at, got)
    }

    /// Keeps what asking `at` of `key` got (`None`: it is not kept).
    fn keep<T: Send + Sync + 'static>(&self, key: String, at: usize, answer: Option<T>, bytes: usize) {
        let mut m = self.lock();
        let bytes = bytes.saturating_add(key.len());
        let fits = m.bytes.saturating_add(bytes) <= ROOM;
        let answer = answer.filter(|_| fits).map(|a| Arc::new(a) as Answer);
        if answer.is_some() {
            m.bytes = m.bytes.saturating_add(bytes);
        }
        let all = m.answers.entry(key).or_default();
        // (two threads of a pass can ask one thing: the later place may come first)
        while all.len() <= at && all.len() < 10_000 {
            all.push(None);
        }
        if let Some(slot) = all.get_mut(at) {
            *slot = answer;
        }
    }

    /// The answer to `key`: an earlier pass's, else `ask`'s, kept; `size` its bytes.
    fn once<T: Clone + Send + Sync + 'static>(
        &self,
        key: String,
        size: impl FnOnce(&T) -> usize,
        ask: impl FnOnce() -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let (at, earlier) = self.earlier::<Result<T, ConnectError>>(&key);
        if let Some(a) = earlier {
            return a;
        }
        let a = ask();
        let bytes = a.as_ref().map_or(200, size);
        self.keep(key, at, Some(a.clone()), bytes);
        a
    }
}

/// The bytes `v` takes, estimated.
fn size_of(v: &RemoteValue) -> usize {
    let held = match v {
        RemoteValue::Text(t) | RemoteValue::Decimal(t) => t.len(),
        RemoteValue::Binary(b) => b.len(),
        RemoteValue::List(l) => l.iter().map(size_of).fold(0, usize::saturating_add),
        RemoteValue::Record(r) => {
            let fields = r.iter().map(|(n, v)| size_of(v).saturating_add(n.len()));
            fields.fold(0, usize::saturating_add)
        }
        _ => 0,
    };
    held.saturating_add(size_of_val(v))
}

fn rows_size(r: &RemoteRows) -> usize {
    let cells = r
        .rows
        .iter()
        .flatten()
        .map(size_of)
        .fold(0, usize::saturating_add);
    cells.saturating_add(r.columns.len().saturating_mul(100))
}

/// A connector whose answers are kept.
struct Kept {
    inner: Arc<dyn Connector>,
    memory: Replay,
}

impl Kept {
    fn key(&self, what: &str, function: &str, args: &[Arg]) -> String {
        format!("{}|{what}|{function}|{args:?}", self.inner.name())
    }
}

impl Connector for Kept {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn handles(&self, function: &str) -> bool {
        self.inner.handles(function)
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let key = self.key("open", function, args);
        // a call that was refused is not made again; one that was not gives a source of its own
        let (at, refused) = self.memory.earlier::<ConnectError>(&key);
        if let Some(e) = refused {
            return Err(e);
        }
        let scope = self.key("", function, args);
        if let Some(inner) = self.memory.idle_source(&scope) {
            return Ok(Box::new(KeptSource::new(inner, scope, &self.memory)));
        }
        let opened = self.inner.open(function, args);
        self.memory.keep(key, at, opened.as_ref().err().cloned(), 200);
        Ok(Box::new(KeptSource::new(opened?, scope, &self.memory)))
    }

    fn opens_online(&self) -> bool {
        self.inner.opens_online()
    }

    fn returns_binary(&self, function: &str) -> bool {
        self.inner.returns_binary(function)
    }

    fn returns_workbook(&self, function: &str) -> bool {
        self.inner.returns_workbook(function)
    }

    fn contents(&self, function: &str, args: &[Arg], max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        self.described_contents(function, args, max_bytes)
            .map(|c| c.bytes)
    }

    fn described_contents(
        &self,
        function: &str,
        args: &[Arg],
        max_bytes: usize,
    ) -> Result<Contents, ConnectError> {
        self.memory.once(
            self.key("contents", function, args),
            |c: &Contents| c.bytes.len(),
            || self.inner.described_contents(function, args, max_bytes),
        )
    }

    fn runs_script(&self, function: &str) -> bool {
        self.inner.runs_script(function)
    }

    // (a script's connector keeps its own runs)
    fn run_script(
        &self,
        function: &str,
        script: &str,
        inputs: &[(String, RemoteRows)],
        run: &ScriptRun,
    ) -> Result<Vec<(String, RemoteRows)>, ConnectError> {
        self.inner.run_script(function, script, inputs, run)
    }
}

/// A source whose answers are kept, by the connector call that gave it (`scope`).
struct KeptSource {
    inner: Box<dyn Source>,
    scope: String,
    memory: Replay,
    /// Whether another evaluation may have it: not once an answer was left on the way.
    sound: bool,
    /// The last rows asked for.
    asked: String,
}

impl Drop for KeptSource {
    fn drop(&mut self) {
        if !self.sound {
            return;
        }
        let inner = std::mem::replace(&mut self.inner, Box::new(Gone));
        let scope = std::mem::take(&mut self.scope);
        self.memory.lock().idle.entry(scope).or_default().push(inner);
    }
}

/// In place of a source that was given back.
struct Gone;

impl Source for Gone {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(Vec::new())
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(Vec::new())
    }

    fn fetch(&mut self, _: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        Ok(RemoteRows::default())
    }
}

impl KeptSource {
    fn new(inner: Box<dyn Source>, scope: String, memory: &Replay) -> Self {
        KeptSource {
            inner,
            scope,
            memory: memory.clone(),
            sound: true,
            asked: String::new(),
        }
    }

    fn once<T: Clone + Send + Sync + 'static>(
        &mut self,
        what: &str,
        of: &dyn Debug,
        ask: impl FnOnce(&mut dyn Source) -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let key = format!("{}|{what}|{of:?}", self.scope);
        let inner = self.inner.as_mut();
        // (names and types: small beside rows)
        let a = self.memory.once(key, |_| 1_000, || ask(inner));
        self.sound &= a.is_ok();
        a
    }

    fn rows(
        &mut self,
        what: &str,
        of: &dyn Debug,
        ask: impl FnOnce(&mut dyn Source) -> Result<RemoteRows, ConnectError>,
    ) -> Result<RemoteRows, ConnectError> {
        let key = format!("{}|{what}|{of:?}", self.scope);
        let inner = self.inner.as_mut();
        let a = self.memory.once(key, rows_size, || ask(inner));
        self.sound &= a.is_ok();
        a
    }
}

impl Source for KeptSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        self.once("lookup", &(path, name, kind), |s| s.lookup(path, name, kind))
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let key = format!("{}|list|{path:?}", self.scope);
        let inner = self.inner.as_mut();
        let size = |l: &Vec<NavEntry>| l.len().saturating_mul(200);
        self.memory.once(key, size, || inner.list(path))
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        self.inner.fields(path)
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.once("columns", &path, |s| s.columns(path))
    }

    fn structured(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        self.once("structured", &path, |s| s.structured(path))
    }

    fn may_hold_binary(&self) -> bool {
        self.inner.may_hold_binary()
    }

    fn whole_decimals(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        self.once("whole decimals", &path, |s| s.whole_decimals(path))
    }

    fn cents(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        self.once("cents", &path, |s| s.cents(path))
    }

    fn durations(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        self.once("durations", &path, |s| s.durations(path))
    }

    fn item(&mut self, parent: &[String], entry: &NavEntry) -> Result<Option<NavData>, ConnectError> {
        self.once("item", &(parent, entry), |s| s.item(parent, entry))
    }

    fn fetch(&mut self, query: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.asked = format!("{:?}", (query, max_rows));
        self.rows("rows", &(query, max_rows), |s| s.fetch(query, max_rows))
    }

    fn cut(&mut self) -> Vec<String> {
        let inner = self.inner.as_mut();
        let key = format!("{}|cut|{}", self.scope, self.asked);
        let told = |v: &Vec<String>| {
            v.iter()
                .map(|s| s.len().saturating_add(50))
                .fold(50, usize::saturating_add)
        };
        self.memory
            .once(key, told, || Ok(inner.cut()))
            .unwrap_or_default()
    }

    // `fetch_columns` stays the default, which reads these chunks
    fn fetch_chunked(
        &mut self,
        query: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        self.asked = format!("{:?}", (query, max_rows));
        let key = format!("{}|chunks|{}", self.scope, self.asked);
        let (at, earlier) = self.memory.earlier::<Result<Vec<RemoteRows>, ConnectError>>(&key);
        if let Some(a) = earlier {
            return a?.into_iter().try_for_each(chunk);
        }
        let left = ROOM.saturating_sub(self.memory.lock().bytes);
        let mut kept: Option<(Vec<RemoteRows>, usize)> = Some((Vec::new(), 0));
        let mut refused: Option<ConnectError> = None;
        let small = query.limit.is_some_and(|n| n <= READ_ON);
        let read = self.inner.fetch_chunked(query, max_rows, &mut |rows| {
            let room = |held: usize| held.saturating_add(rows_size(&rows));
            kept = kept
                .take()
                .filter(|(_, held)| room(*held) <= left)
                .map(|(mut all, held)| {
                    let held = room(held);
                    all.push(rows.clone());
                    (all, held)
                });
            if refused.is_some() {
                return Ok(());
            }
            match chunk(rows) {
                // what the rows hold does not load: the rest is read for the next pass when it is short
                Err(e) if small && kept.is_some() => {
                    refused = Some(e);
                    Ok(())
                }
                Err(e) => {
                    kept = None;
                    refused = Some(e.clone());
                    Err(e)
                }
                done => done,
            }
        });
        let (answer, bytes) = match (&read, kept) {
            (Ok(()), Some((all, held))) => (Some(Ok(all)), held),
            (Err(e), _) if refused.is_none() => (Some(Err(e.clone())), 200),
            _ => (None, 0),
        };
        self.memory.keep(key, at, answer, bytes);
        self.sound &= read.is_ok();
        refused.map_or(read, Err)
    }

    fn folds_sort(&self) -> bool {
        self.inner.folds_sort()
    }

    fn folds_filter(&self, pred: &Pred) -> bool {
        self.inner.folds_filter(pred)
    }

    fn folds_datetime(&self) -> bool {
        self.inner.folds_datetime()
    }

    fn folds_group(&self) -> bool {
        self.inner.folds_group()
    }

    fn folds_products(&self) -> bool {
        self.inner.folds_products()
    }

    fn folds_text_order(&self) -> bool {
        self.inner.folds_text_order()
    }

    fn folds_join(&self) -> bool {
        self.inner.folds_join()
    }

    fn folds_having(&self) -> bool {
        self.inner.folds_having()
    }

    fn joins_types(&self, a: RemoteType, b: RemoteType) -> bool {
        self.inner.joins_types(a, b)
    }

    fn folds_rows(&self) -> Option<RowsFolding> {
        self.inner.folds_rows()
    }

    fn folds_fill(&mut self) -> Result<bool, ConnectError> {
        self.once("fill", &(), |s| s.folds_fill())
    }

    fn table_keys(&mut self, path: &[String]) -> Result<TableKeys, ConnectError> {
        self.once("keys", &path, |s| s.table_keys(path))
    }

    fn folds_join_limit(&self) -> bool {
        self.inner.folds_join_limit()
    }

    fn folds_upper_key(&self) -> bool {
        self.inner.folds_upper_key()
    }

    fn folds_any_case(&self) -> bool {
        self.inner.folds_any_case()
    }

    fn folds_not(&self) -> bool {
        self.inner.folds_not()
    }

    fn folds_moments(&self) -> bool {
        self.inner.folds_moments()
    }

    fn folds_columns(&self) -> bool {
        self.inner.folds_columns()
    }

    fn folds_fractions(&self) -> bool {
        self.inner.folds_fractions()
    }

    fn named_within(&mut self, path: &[String]) -> Result<Option<String>, ConnectError> {
        self.once("within", &path, |s| s.named_within(path))
    }

    fn folds_union(&self) -> bool {
        self.inner.folds_union()
    }

    fn root_value(&mut self) -> Result<Option<RemoteValue>, ConnectError> {
        self.once("root", &(), |s| s.root_value())
    }

    fn count(&mut self, query: &RemoteQuery) -> Result<Option<u64>, ConnectError> {
        self.once("count", query, |s| s.count(query))
    }

    fn root_is_table(&self) -> bool {
        self.inner.root_is_table()
    }

    fn root_folds(&self) -> bool {
        self.inner.root_folds()
    }

    fn native_query(
        &mut self,
        path: &[String],
        query: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        let Some(inner) = self.inner.native_query(path, query)? else {
            return Ok(None);
        };
        let scope = format!("{}|native|{path:?}|{query:?}", self.scope);
        let mut native = KeptSource::new(inner, scope, &self.memory);
        // (its connection is this one's)
        native.sound = false;
        Ok(Some(Box::new(native)))
    }

    fn native(&mut self, query: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        self.inner.native(query)
    }

    fn foreign_keys(&mut self, tables: &[Vec<String>]) -> Result<Option<Vec<ForeignKey>>, ConnectError> {
        self.once("foreign", &tables, |s| s.foreign_keys(tables))
    }

    fn folds_cube(&self) -> bool {
        self.inner.folds_cube()
    }

    fn fetch_cube(&mut self, query: &CubeQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.asked = format!("{:?}", (query, max_rows));
        self.rows("cube", &(query, max_rows), |s| s.fetch_cube(query, max_rows))
    }

    fn cube_fields(&mut self, path: &[String]) -> Result<Option<CubeFields>, ConnectError> {
        self.once("fields", &path, |s| s.cube_fields(path))
    }
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
