//! The data privacy firewall of one evaluation ([`crate::privacy`]).
//!
//! The evaluator follows where the data of protected sources (organizational and private) and of
//! sources without a privacy level goes, step by step. Each step it evaluates (a binding of a `let`, a record field, a shared query)
//! is a partition: it records the protected sources it read itself (`own`) and those whose data
//! came with the steps and queries it referenced (`inherited`), and passes both on to the step
//! that references it, also when the step's value is reused. The steps of one query that reference no
//! other query are one partition together (Learn, *Behind the scenes of the Data Privacy Firewall*): the sources
//! with a level that they read, in one step or in several, must be ones that may exchange data
//! ([`Firewall::groups`]), whether any goes from one to the other or not. A connector value (a remote table)
//! keeps what its query may carry: the data the step that called the connector or folded a
//! step into its query held then.
//!
//! Before a request goes to a source (a file read, a `Web.Contents`, a listing, a lookup or a
//! query of a remote table), every protected source whose data it may carry must be allowed to
//! send to it ([`crate::privacy::may_send`]); the same source always may. Otherwise the request
//! is not sent and the evaluation stops with a `Formula.Firewall` error naming the query and
//! the step: when a source has no level, which sources need one and how to set it; else
//! *privacy levels which cannot be used together* when the step read the other source itself,
//! *references other queries or steps* when that data came from a referenced step or query. See `docs/formats/data-sources.md`, *Privacy levels and the firewall*.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::eval::Interp;
use super::value::{Res, fatal};
use crate::Error;
use crate::privacy::{Level, Privacy, followed, may_send};

/// Most protected sources one evaluation follows.
const MAX_TRACKED: usize = 61;

/// The bit of the public sources a step read itself. One step may read two sources only when
/// data may go both ways between them (Learn, *Behind the scenes of the Data Privacy Firewall*:
/// both public or both organizational), whichever is read first; what a referenced step or query
/// read from a public source goes anywhere, so the bit never passes to another step.
const OPEN: u64 = 1 << 63;

/// The bit of what came from another query that reads a source: such a step is a partition that references
/// others, apart from the one that reads this query's own sources.
const OTHER: u64 = 1 << 62;

/// The bit of a public source that a step of the same query read: nothing is refused for it, but a step kept from an
/// earlier evaluation tells it to the partition ([`Firewall::regroup`]).
const PUBLIC: u64 = 1 << 61;

/// A data source a request goes to, with its level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub kind: String,
    /// The set source that covers it, else its own normalized name.
    pub key: String,
    pub level: Option<Level>,
}

/// One step being evaluated.
#[derive(Debug)]
struct Mark {
    query: Rc<str>,
    step: Rc<str>,
    /// Bits of the protected sources this step read.
    own: u64,
    /// Bits of the protected sources whose data reached this step through its references.
    inherited: u64,
    /// Whether it, or what it references, read any source.
    any: bool,
}

/// What the firewall was before it followed steps read in pieces.
pub(crate) struct Before {
    trying: bool,
    apart: usize,
    asked: usize,
    stack: usize,
    read: (u64, u64, bool),
    groups: HashMap<Rc<str>, u64>,
}

impl Mark {
    /// The same step, nothing read.
    fn unread(&self) -> Mark {
        Mark {
            query: Rc::clone(&self.query),
            step: Rc::clone(&self.step),
            own: 0,
            inherited: 0,
            any: false,
        }
    }
}

/// A step of a query read in pieces. The files its expression names are opened when the steps are put together and its
/// tables made when their rows are wanted: what it reads is noted each time, as of one step.
#[derive(Debug)]
struct Apart {
    mark: Mark,
    /// The step that references it, when that one is read in pieces too.
    parent: Option<usize>,
}

#[derive(Debug)]
pub(crate) struct Firewall {
    privacy: Privacy,
    /// The protected sources read so far; bit `i` of a mask is `tracked[i]`.
    tracked: Vec<Rc<Target>>,
    /// The steps being evaluated, outermost first; the first is the query itself.
    stack: Vec<Mark>,
    /// By query, the bits of the sources its own steps read, but those that reference another query.
    groups: HashMap<Rc<str>, u64>,
    /// The steps read in pieces.
    apart: Vec<Apart>,
    /// The connectors' tables that they will ask for, each with what its query carries.
    asked: Vec<(Rc<Target>, u64)>,
    /// Whether steps are being read so: a refusal then sends the query to the evaluator, and is not the evaluation's.
    trying: bool,
    /// Whether a public source was read.
    open: bool,
    /// The first source refused beside those of its partition. The evaluation ends with it, though what tried to fold a
    /// step went on without the value that was not read.
    refused: RefCell<Option<Error>>,
}

impl Firewall {
    /// The firewall of an evaluation, when it runs.
    pub fn new(p: &Privacy) -> Option<Box<Self>> {
        if !p.enforce {
            return None;
        }
        let query: Rc<str> = Rc::from(if p.query.is_empty() {
            "Query1"
        } else {
            p.query.as_str()
        });
        Some(Box::new(Self {
            privacy: p.clone(),
            tracked: Vec::new(),
            stack: vec![Mark {
                step: Rc::clone(&query),
                query,
                own: 0,
                inherited: 0,
                any: false,
            }],
            groups: HashMap::new(),
            apart: Vec::new(),
            asked: Vec::new(),
            trying: false,
            open: false,
            refused: RefCell::new(None),
        }))
    }

    /// Whether nothing that the steps read in pieces read could be refused, in whatever order their requests were made:
    /// the sources with a level may all exchange data, and no step that reads one itself is given the data of another
    /// that may not go there. The order of the evaluator's requests would be another, so it decides when one might. The
    /// query of a connector's table carries what the step that made it held then, and no more, whichever step asks for its rows.
    pub fn agreed(&self) -> bool {
        let level = |t: &Target| t.level.filter(|l| *l != Level::None);
        // (organizational ones together, or a private one alone: no other two may send both ways)
        let mut levels = self.tracked.iter().filter_map(|t| level(t));
        let first = levels.next();
        let exchange = first.is_none_or(|a| {
            !self.open && levels.all(|b| may_send(Some(a), Some(b)) && may_send(Some(b), Some(a)))
        });
        let of = |bits: u64| {
            let tracked = self.tracked.iter().enumerate();
            tracked.filter(move |(i, _)| bits & (1u64 << i) != 0)
        };
        let given = |m: &Mark| {
            let carried = m.own | m.inherited;
            let others = |to: Option<usize>, level: Option<Level>| {
                of(carried).all(|(i, from)| Some(i) == to || may_send(from.level, level))
            };
            of(m.own).all(|(i, to)| others(Some(i), to.level))
                && (m.own & OPEN == 0 || others(None, Some(Level::Public)))
        };
        let sent = |(to, carried): &(Rc<Target>, u64)| {
            let protected = matches!(to.level, Some(Level::Organizational | Level::Private));
            let same = |from: &Target| from.kind == to.kind && from.key == to.key;
            of(*carried).all(|(_, from)| same(from) || may_send(from.level, to.level))
                && (carried & OPEN == 0 || !protected)
        };
        exchange
            && self.asked.iter().all(sent)
            && self.apart.iter().all(|a| given(&a.mark))
            && self.stack.last().is_none_or(given)
    }

    /// Starts reading the steps of the current one in pieces: what [`Firewall::tried`] goes back to.
    pub fn try_apart(&mut self) -> Before {
        let read = self.stack.last().map(|m| (m.own, m.inherited, m.any));
        Before {
            trying: std::mem::replace(&mut self.trying, true),
            apart: self.apart.len(),
            asked: self.asked.len(),
            stack: self.stack.len(),
            read: read.unwrap_or_default(),
            groups: self.groups.clone(),
        }
    }

    /// Ends what [`Firewall::try_apart`] started; not `done`: the current step is as it was, for the evaluator.
    pub fn tried(&mut self, before: Before, done: bool) {
        self.trying = before.trying;
        self.apart.truncate(before.apart);
        self.asked.truncate(before.asked);
        self.stack.truncate(before.stack);
        if let (Some(m), false) = (self.stack.last_mut(), done) {
            (m.own, m.inherited, m.any) = before.read;
            // (a refusal names the step that comes second)
            self.groups = before.groups;
        }
    }

    /// Starts the step `step` of a query read in pieces ([`Firewall::enter`]), which the step `parent` references: its
    /// number.
    pub fn enter_apart(&mut self, query: Option<&Rc<str>>, step: &Rc<str>, parent: Option<usize>) -> usize {
        self.enter(query, step);
        let mark = self.stack.last().map(Mark::unread);
        let n = self.apart.len();
        self.apart.extend(mark.map(|mark| Apart { mark, parent }));
        n
    }

    /// Goes on with the step `n` of [`Firewall::enter_apart`], until [`Firewall::pause`]; false: there is no such step.
    pub fn resume(&mut self, n: usize) -> bool {
        let Some(a) = self.apart.get(n) else { return false };
        let mut mark = a.mark.unread();
        (mark.own, mark.inherited, mark.any) = (a.mark.own, a.mark.inherited, a.mark.any);
        self.stack.push(mark);
        true
    }

    /// Ends the step `n` for now: the steps that reference it are given what it read, and so is the one the query is
    /// read from, whose functions are called with any of its rows.
    pub fn pause(&mut self, n: usize) {
        let Some(done) = self.stack.last() else { return };
        let read = (done.own, done.inherited, done.any);
        let query = Rc::clone(&done.query);
        if let Some(a) = self.apart.get_mut(n) {
            (a.mark.own, a.mark.inherited, a.mark.any) = read;
        }
        let t = self.leave();
        let (mut at, mut from) = (self.apart.get(n).and_then(|a| a.parent), query);
        // (a step is numbered after the one that references it)
        while let Some(a) = at.and_then(|i| self.apart.get_mut(i)) {
            let other = if a.mark.query != from && read.2 { OTHER } else { 0 };
            a.mark.inherited |= t | other;
            a.mark.any |= read.2;
            (at, from) = (a.parent, Rc::clone(&a.mark.query));
        }
    }

    /// The source `name` of kind `kind`.
    pub fn target(&self, kind: &str, name: &str) -> Rc<Target> {
        let (key, level) = self.privacy.level_of(kind, name);
        Rc::new(Target {
            kind: kind.to_string(),
            key,
            level,
        })
    }

    /// Starts evaluating the step `step` (of the shared query `query` when it is one).
    pub fn enter(&mut self, query: Option<&Rc<str>>, step: &Rc<str>) {
        let query = match query {
            Some(q) => Rc::clone(q),
            None => self
                .stack
                .last()
                .map_or_else(|| Rc::from("Query1"), |m| Rc::clone(&m.query)),
        };
        self.stack.push(Mark {
            query,
            step: Rc::clone(step),
            own: 0,
            inherited: 0,
            any: false,
        });
    }

    /// Ends the step [`Firewall::enter`] started: what its value carries, which the step that
    /// referenced it inherits.
    pub fn leave(&mut self) -> u64 {
        if self.stack.len() <= 1 {
            return 0;
        }
        let Some(done) = self.stack.pop() else {
            return 0;
        };
        let mut t = (done.own & !OPEN) | done.inherited;
        let back_at_root = self.stack.len() == 1;
        if let Some(m) = self.stack.last_mut() {
            if done.own & OPEN != 0 {
                t |= PUBLIC;
            }
            if m.query != done.query {
                t &= !PUBLIC;
                if done.any {
                    t |= OTHER;
                }
            }
            m.any |= done.any;
            m.inherited |= t;
            // what the query does with its result (a remote table read at the end) is named
            // after the last of its own steps it evaluated
            if back_at_root && m.query == done.query {
                m.step = done.step;
            }
        }
        t
    }

    /// The current step uses a value that carries `t`.
    pub fn inherit(&mut self, t: u64) {
        if let Some(m) = self.stack.last_mut() {
            m.inherited |= t & !OPEN;
        }
    }

    /// What the current step's data may carry.
    pub fn carried(&self) -> u64 {
        self.stack.last().map_or(0, |m| m.own | m.inherited)
    }

    /// Checks a request to `to` that may carry the data of `carried`.
    pub fn send(&self, to: &Target, carried: u64) -> Result<(), Error> {
        let Some(m) = self.stack.last() else {
            return Ok(());
        };
        if let Some(e) = self.refused() {
            return Err(e);
        }
        self.with_the_others(m, to)?;
        if carried & OPEN != 0 && matches!(to.level, Some(Level::Organizational | Level::Private)) {
            return Err(together(m));
        }
        for (i, from) in self.tracked.iter().enumerate() {
            let bit = 1u64 << i;
            if carried & bit == 0 || (from.kind == to.kind && from.key == to.key) {
                continue;
            }
            if !may_send(from.level, to.level) {
                if from.level.is_none() {
                    return Err(no_level(m, from, to));
                }
                if m.own & bit != 0 {
                    return Err(together(m));
                }
                let why = "references other queries or steps, so it may not directly access a data source.";
                return Err(Error::Evaluation {
                    reason: "Formula.Firewall".into(),
                    message: format!(
                        "Query '{}' (step '{}') {why} Please rebuild this data combination.",
                        m.query, m.step
                    ),
                });
            }
        }
        Ok(())
    }

    /// Checks a request of step `m` to `to` beside the sources that the other steps of its partition read. A source
    /// without a level, or whose level is None, is judged by where the data goes alone.
    fn with_the_others(&self, m: &Mark, to: &Target) -> Result<(), Error> {
        if (m.own | m.inherited) & OTHER != 0 || matches!(to.level, None | Some(Level::None)) {
            return Ok(());
        }
        let group = self.groups.get(&m.query).copied().unwrap_or(0);
        let protected = matches!(to.level, Some(Level::Organizational | Level::Private));
        let apart = self.tracked.iter().enumerate().any(|(i, from)| {
            group & (1u64 << i) != 0
                && from.level.is_some()
                && !(from.kind == to.kind && from.key == to.key)
                && !(may_send(from.level, to.level) && may_send(to.level, from.level))
        });
        if apart || (group & OPEN != 0 && protected) {
            let e = together(m);
            if !self.trying {
                *self.refused.borrow_mut() = Some(e.clone());
            }
            return Err(e);
        }
        Ok(())
    }

    /// The refusal the evaluation ends with, once there is one.
    pub fn refused(&self) -> Option<Error> {
        self.refused.borrow().clone()
    }

    /// The current step read data of `from`.
    pub fn read(&mut self, from: &Rc<Target>) -> Result<(), Error> {
        let bit = if followed(from.level) {
            self.track(from)?
        } else if from.level == Some(Level::Public) {
            self.open = true;
            OPEN
        } else {
            0
        };
        if let Some(m) = self.stack.last_mut() {
            m.own |= bit;
            m.any = true;
            if m.inherited & OTHER == 0 {
                *self.groups.entry(Rc::clone(&m.query)).or_insert(0) |= bit;
            }
        }
        Ok(())
    }

    /// The current step will read the rows of a connector's table of `from`, whose query carries `carried`: as if it had
    /// them from a step that reads them alone.
    pub fn foresee(&mut self, from: &Rc<Target>, carried: u64) -> Result<(), Error> {
        let (own, inherited) = self.stack.last().map_or((0, 0), |m| (m.own, m.inherited));
        self.read(from)?;
        if let Some(m) = self.stack.last_mut() {
            let open = if (m.own & !own) & OPEN != 0 { PUBLIC } else { 0 };
            m.inherited = inherited | (m.own & !own & !OPEN) | open;
            m.own = own;
        }
        self.asked.push((Rc::clone(from), carried));
        Ok(())
    }

    /// What `carried` says besides its sources ([`Firewall::targets`]), for a step kept with both.
    pub fn marks(carried: u64) -> u64 {
        carried & (OTHER | PUBLIC)
    }

    /// The current step uses a step kept from an earlier evaluation, that carries `t`: it stands for the reads it
    /// spares, in the partition of its query too.
    pub fn regroup(&mut self, t: u64) {
        self.inherit(t);
        if let Some(m) = self.stack.last_mut() {
            m.any |= t != 0;
            if t & OTHER == 0 {
                let open = if t & PUBLIC != 0 { OPEN } else { 0 };
                *self.groups.entry(Rc::clone(&m.query)).or_insert(0) |= (t & !PUBLIC) | open;
            }
        }
    }

    /// The bit of the protected source `from` (followed from now on).
    pub fn track(&mut self, from: &Target) -> Result<u64, Error> {
        let i = match self.tracked.iter().position(|t| **t == *from) {
            Some(i) => i,
            None if self.tracked.len() < MAX_TRACKED => {
                self.tracked.push(Rc::new(from.clone()));
                self.tracked.len() - 1
            }
            None => {
                return Err(Error::LimitExceeded(format!(
                    "more than {MAX_TRACKED} organizational, private or unset data sources in one evaluation"
                )));
            }
        };
        Ok(1u64 << i)
    }

    /// The protected sources of the bits of `carried`.
    pub fn targets(&self, carried: u64) -> Vec<Target> {
        self.tracked
            .iter()
            .enumerate()
            .filter(|(i, _)| carried & (1u64 << i) != 0)
            .map(|(_, t)| (**t).clone())
            .collect()
    }
}

/// The refusal of a step that reads sources whose data may not go both ways.
fn together(m: &Mark) -> Error {
    Error::Evaluation {
        reason: "Formula.Firewall".into(),
        message: format!(
            "Query '{}' (step '{}') is accessing data sources that have privacy levels which cannot be \
             used together. Please rebuild this data combination.",
            m.query, m.step
        ),
    }
}

/// The refusal of a request to `to` carrying the data of `from`, a source without a level.
fn no_level(m: &Mark, from: &Target, to: &Target) -> Error {
    let name = |t: &Target| format!("{} {}", t.kind, t.key);
    let sources = if to.level.is_none() {
        format!("{} and {} have", name(from), name(to))
    } else {
        format!("{} has", name(from))
    };
    Error::Evaluation {
        reason: "Formula.Firewall".into(),
        message: format!(
            "Query '{}' (step '{}') combines data sources, and information about data privacy is \
             required: {sources} no privacy level. Set the privacy level of each source \
             (source.privacy, or Home › Data source settings), then try again.",
            m.query, m.step
        ),
    }
}

impl Interp {
    /// The source `kind`/`name` a request goes to, when the firewall runs.
    pub(crate) fn fw_target(&self, kind: &str, name: &str) -> Option<Rc<Target>> {
        self.firewall.as_ref().map(|f| f.target(kind, name))
    }

    /// What the current step's data may carry (0 without a firewall).
    pub(crate) fn fw_carried(&self) -> u64 {
        self.firewall.as_ref().map_or(0, |f| f.carried())
    }

    /// A request to `to` carrying `carried` that comes before the one counted as the step's:
    /// checked only.
    pub(crate) fn fw_check(&self, to: Option<&Rc<Target>>, carried: u64) -> Res<()> {
        match (self.firewall.as_ref(), to) {
            (Some(f), Some(to)) => f.send(to, carried).or_else(fatal),
            _ => Ok(()),
        }
    }

    /// A request to `to` carrying `carried`: checked, then `to` counts as read by the step.
    pub(crate) fn fw_request(&mut self, to: Option<&Rc<Target>>, carried: u64) -> Res<()> {
        let (Some(f), Some(to)) = (self.firewall.as_mut(), to) else {
            return Ok(());
        };
        if let Err(e) = f.send(to, carried) {
            return fatal(e);
        }
        f.read(to).or_else(fatal)
    }

    /// The current step will ask `to` for rows, by a query carrying `carried` ([`Firewall::foresee`]).
    pub(crate) fn fw_foresee(&mut self, to: Option<&Rc<Target>>, carried: u64) -> Res<()> {
        match (self.firewall.as_mut(), to) {
            (Some(f), Some(to)) => f.foresee(to, carried).or_else(fatal),
            _ => Ok(()),
        }
    }

    /// A request from the current step to the source `kind`/`name` (a file, a web URL).
    pub(crate) fn fw_access(&mut self, kind: &str, name: &str) -> Res<()> {
        if self.firewall.is_none() {
            return Ok(());
        }
        let to = self.fw_target(kind, name);
        let carried = self.fw_carried();
        self.fw_request(to.as_ref(), carried)
    }

    /// The current step uses data `to` gave earlier (a remote table read before).
    pub(crate) fn fw_reuse(&mut self, from: Option<&Rc<Target>>) -> Res<()> {
        match (self.firewall.as_mut(), from) {
            (Some(f), Some(from)) => f.read(from).or_else(fatal),
            _ => Ok(()),
        }
    }
}

/// The kind and name of the source a connector function call reaches.
pub(crate) fn connector_source(
    connector: &str,
    function: &str,
    first_text: Option<&str>,
) -> (String, String) {
    let ns = function.split('.').next().unwrap_or(function);
    let kind = match ns {
        "Web"
        | "OData"
        | "SharePoint"
        | "Cds"
        | "Dynamics365BusinessCentral"
        | "DynamicsNav"
        | "Dynamics365BusinessCentralOnPremises"
        | "IntuneV2"
        | "Cognite"
        | "MicrosoftGraphCalendar"
        // `SDMX.Contents` reads its data query URL anonymously: a web source
        | "SDMX" => "web",
        "Sql" => "sqlserver",
        _ => connector,
    };
    // `GoogleBigQuery.Database` names no server: one source, as Desktop keeps one BigQuery
    // connection (Learn); Business Central's API is one service, whatever the environment
    let name = match ns {
        "GoogleBigQuery" => "GoogleBigQuery",
        // its Microsoft Entra sibling: one source too, whatever the billing project
        "GoogleBigQueryAad" => "GoogleBigQueryAad",
        // `AmazonS3.Storage` without a URL lists the access key's buckets: one source
        "AmazonS3" => first_text.unwrap_or("AmazonS3"),
        // `AzureResourceGraph.Query` names no server either (its first argument is the query)
        "AzureResourceGraph" => "AzureResourceGraph",
        // `AzureCostManagement.Tables` too (its first arguments are a scope kind and its value): one
        // source, like Resource Graph, whose token it shares
        "AzureCostManagement" => "AzureCostManagement",
        // `GoogleAnalytics.Accounts` names no account either: the accounts the credential reaches
        "GoogleAnalytics" => "GoogleAnalytics",
        // `SmartsheetGlobal.Contents` names a region, not a server: one source per session, whose
        // token serves both regions
        "SmartsheetGlobal" => "Smartsheet",
        "Dynamics365BusinessCentral" => super::sources::BUSINESS_CENTRAL,
        // Outlook Calendar's call names no URL: Microsoft Graph
        "MicrosoftGraphCalendar" => super::sources::MICROSOFT_GRAPH,
        // a Salesforce call without a login URL reaches production's (Learn)
        "Salesforce" => first_text.unwrap_or(super::sources::SALESFORCE_LOGIN),
        // the Warehouse, Lakehouse, SQL database and SQL analytics endpoint entries reach the
        // account's Fabric workspaces (the last one's first argument is a workspace id)
        "Fabric" | "Lakehouse" | "FabricSql" => super::sources::FABRIC_API,
        "OneLake" if function == "OneLake.SqlAnalytics" => super::sources::FABRIC_API,
        // OneLake Files' path names no server: OneLake's Data Lake Storage endpoint
        "OneLake" if function == "OneLake.Contents" => super::sources::ONELAKE,
        // `Synapse.Contents` names no server: the workspaces Azure Resource Manager lists, one
        // source as Learn's data source kind `Synapse` is
        "Synapse" => super::sources::SYNAPSE,
        _ => first_text.unwrap_or(""),
    };
    (kind.to_string(), name.to_string())
}
