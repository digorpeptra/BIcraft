//! Per-call state that lives on the calling thread instead of in the [`Session`], so that
//! several read-only commands can run on one shared `&Session` at once
//! ([`Session::execute_shared`], `docs/dev/web-deployment.md` "Concurrency"):
//!
//! - the call's **cancel flag**, seen by [`Session::is_cancelled`] next to the session's own;
//! - the **view overrides** of `report.render {ui_language, culture, as_of}`: the render draws
//!   under them without writing them into the session (it used to swap the session's fields and
//!   put them back, which needs `&mut Session`);
//! - the **reader's language**: the language a server's reader sees the report's words in
//!   ([`reader_language`], `docs/dev/server-mode.md` "The reader's language"), under a render's own;
//! - the **served roles**: the model roles a server gives the caller ([`ServedRoles`],
//!   `docs/dev/auth.md` "How roles reach the engine"), which every evaluation of the call applies and View as can
//!   only narrow ([`Session::security_now`]);
//! - the **scripts run**: what each Python or R script the command started left
//!   ([`scripts_kept`]), so that its evaluations start a script once (`scripting.rs`);
//! - what the databases read live **told** of their tables while one question is answered ([`question`]), so that its
//!   evaluations do not ask for the same description again (`preview_dq.rs`);
//! - the **author**: which of a shared session's editors makes the call ([`author`]), whose own
//!   steps `edit.undo` takes back (`history.rs`).
//!
//! They are read only on the thread that runs the command (the DAX evaluator checks the cancel
//! flag where it checks its time budget, on that thread, and hands its loops what stops them,
//! [`Session::stop_at`]; the clock and the UI language are read
//! before any worker starts). Each setter returns a guard that restores the previous value, so
//! scopes nest and a panic unwinding through a command leaves nothing behind.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use bicraft_data::told::Told;
use bicraft_scan::pool::Stop;
use bicraft_scripts::run::Runs;

use crate::{Session, UiLanguage};

#[derive(Default, Clone)]
struct Scope {
    cancel: Option<Arc<AtomicBool>>,
    /// A second one, of whoever runs the call ([`stop_with`]).
    stop: Option<Arc<AtomicBool>>,
    ui_language: Option<UiLanguage>,
    /// The language of the reader a server answers ([`reader_language`]).
    reader_language: Option<UiLanguage>,
    /// `Some(x)`: the display culture is `x` for this call (`Some(None)`: the stored names).
    display_culture: Option<Option<String>>,
    as_of: Option<f64>,
    /// `report.render {key_influencers}`: `Some(true)` draws the BIcraft estimate.
    key_influencers: Option<bool>,
    /// `Some(x)`: the View as state of this call is `x` (a viewer's own state over a shared
    /// session, `Session::snapshot_view`); `None`: the session's.
    view_as: Option<Option<crate::interact::ViewAs>>,
    /// The session's `dax.cancel` epoch when this call's `dax.evaluate` started
    /// (`dax_queries.rs`).
    dax_epoch: Option<u64>,
    /// The model roles a server gives this call's caller ([`served_roles`]).
    served: Option<ServedRoles>,
    /// Who makes this call's edits ([`author`]).
    author: Option<Arc<str>>,
    /// The scripts the running command started, and when it began ([`scripts_kept`]).
    scripts: Option<(Arc<Runs>, i64)>,
    /// What the sources told of their tables since the question began ([`question`]).
    told: Option<Told>,
    /// A connector made now reads a live table ([`live_table`]).
    live: bool,
}

/// The model roles a server gives a signed-in reader (`docs/dev/auth.md`, "How roles reach the engine"), and the
/// user `USERPRINCIPALNAME()` and `USERNAME()` return for it. Every evaluation of a call made
/// under them ([`served_roles`]) reads the data through those roles' row filters and object
/// security, as View as does; View as can only narrow them, and cannot change the user.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ServedRoles {
    /// The roles' names (at least one), as the server's configuration spells them.
    pub roles: Vec<String>,
    /// The signed-in identity's name.
    pub user: String,
    /// What `CUSTOMDATA()` returns for the caller (`None`: blank).
    pub custom_data: Option<String>,
}

/// Restores the served roles it replaced when dropped ([`served_roles`]).
pub struct ServedScope {
    _guard: Guard,
}

thread_local! {
    static SCOPE: RefCell<Scope> = RefCell::new(Scope::default());
}

/// The scope of a call, for the threads that work for it.
#[derive(Clone)]
pub(crate) struct Carried(Scope);

/// The scope of this thread's call.
pub(crate) fn here() -> Carried {
    Carried(SCOPE.with(|s| s.borrow().clone()))
}

/// Until the guard is dropped, this thread works for the call of `of`.
pub(crate) fn within(of: &Carried) -> Guard {
    Guard(Some(SCOPE.with(|s| s.replace(of.0.clone()))))
}

/// Restores the scope it replaced when dropped.
pub(crate) struct Guard(Option<Scope>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(prev) = self.0.take() {
            SCOPE.with(|s| *s.borrow_mut() = prev);
        }
    }
}

fn change(f: impl FnOnce(&mut Scope)) -> Guard {
    SCOPE.with(|s| {
        let mut s = s.borrow_mut();
        let prev = s.clone();
        f(&mut s);
        Guard(Some(prev))
    })
}

/// Puts back the cancel flag it replaced when dropped ([`cancel_with`]).
pub struct CancelScope {
    _guard: Guard,
}

/// The snapshots, interactions and exports run on this thread for the guard's lifetime stop once
/// `flag` is raised (their reader left): what they had computed is kept, what they answer is not to
/// be shown.
pub fn cancel_with(flag: Arc<AtomicBool>) -> CancelScope {
    CancelScope {
        _guard: cancel(Some(flag)),
    }
}

/// What runs on this thread for the guard's lifetime stops once `flag` is raised as well: its server
/// wants the session it reads, and asks again elsewhere. The caller's own flag is another.
pub fn stop_with(flag: Arc<AtomicBool>) -> CancelScope {
    CancelScope {
        _guard: change(|s| s.stop = Some(flag)),
    }
}

/// The call's cancel flag for the guard's lifetime.
pub(crate) fn cancel(flag: Option<Arc<AtomicBool>>) -> Guard {
    change(|s| s.cancel = flag)
}

/// The view overrides of one render for the guard's lifetime (each `None`: the session's).
pub(crate) fn view(
    ui_language: Option<UiLanguage>,
    display_culture: Option<Option<String>>,
    as_of: Option<f64>,
) -> Guard {
    change(|s| {
        if ui_language.is_some() {
            s.ui_language = ui_language;
        }
        if display_culture.is_some() {
            s.display_culture = display_culture;
        }
        if as_of.is_some() {
            s.as_of = as_of;
        }
    })
}

/// The scripts a command runs are kept for the guard's lifetime; those of the command it is part
/// of, when one runs already.
pub(crate) fn scripts_kept() -> Guard {
    change(|s| {
        s.scripts
            .get_or_insert_with(|| (Arc::default(), crate::refresh::now().0));
    })
}

/// A question of its own begins, for the guard's lifetime: the sources are asked again what they told another.
pub(crate) fn question() -> Guard {
    change(|s| s.told = Some(Told::default()))
}

/// What is asked for the guard's lifetime is part of the question under way, or is one.
pub(crate) fn part_of_question() -> Guard {
    change(|s| {
        s.told.get_or_insert_default();
    })
}

/// The connectors made for the guard's lifetime read a live table for the question under way.
pub(crate) fn live_table() -> Guard {
    change(|s| s.live = true)
}

/// What the sources told since the question began, for a connector that reads a live table: a refresh, or the editor of
/// queries, asks for itself.
pub(crate) fn told_now() -> Option<Told> {
    SCOPE.with(|s| {
        let s = s.borrow();
        s.told.clone().filter(|_| s.live)
    })
}

/// The time the clock functions of a query read: when the running command began, so that each of
/// its evaluations has the same values (a script given them is not run again).
pub(crate) fn began() -> i64 {
    SCOPE
        .with(|s| s.borrow().scripts.as_ref().map(|(_, at)| *at))
        .unwrap_or_else(|| crate::refresh::now().0)
}

/// The scripts the running command started (none known outside a command).
pub(crate) fn scripts_now() -> Arc<Runs> {
    SCOPE
        .with(|s| s.borrow().scripts.as_ref().map(|(runs, _)| Arc::clone(runs)))
        .unwrap_or_default()
}

/// The `dax.cancel` epoch a `dax.evaluate` started at, for the guard's lifetime.
pub(crate) fn dax_epoch(epoch: u64) -> Guard {
    change(|s| s.dax_epoch = Some(epoch))
}

/// The epoch the running `dax.evaluate` started at (`None`: no evaluation on this thread).
pub(crate) fn dax_epoch_now() -> Option<u64> {
    SCOPE.with(|s| s.borrow().dax_epoch)
}

/// The call's cancel flags.
pub(crate) fn cancel_flags() -> Vec<Arc<AtomicBool>> {
    SCOPE.with(|s| {
        let s = s.borrow();
        s.cancel.iter().chain(&s.stop).cloned().collect()
    })
}

/// The call's cancel flag is raised, or its work is to end ([`bicraft_env::deadline`]).
pub(crate) fn cancelled() -> bool {
    bicraft_env::deadline::passed()
        || SCOPE.with(|s| {
            let s = s.borrow();
            let mut flags = s.cancel.iter().chain(&s.stop);
            flags.any(|f| f.load(Ordering::Relaxed))
        })
}

impl Session {
    /// What stops the loops of the evaluation run on this thread, asked from any thread: whatever makes
    /// [`Session::is_cancelled`] true here, or `until`.
    pub(crate) fn stop_at(&self, until: Option<Instant>) -> Stop {
        let flags = self.cancel_flags();
        let ends = [until, bicraft_env::deadline::until()]
            .into_iter()
            .flatten()
            .min();
        let dax = dax_epoch_now().map(|e| (self.dax_cancel.epoch(), e));
        Stop::when(move || {
            flags.iter().any(|f| f.load(Ordering::Relaxed))
                || dax
                    .as_ref()
                    .is_some_and(|(now, e)| now.load(Ordering::Relaxed) != *e)
                || ends.is_some_and(|at| Instant::now() >= at)
        })
    }

    /// The UI language the current call draws in: a render's override, else the reader's
    /// ([`reader_language`]), else the session's.
    pub(crate) fn ui_language_now(&self) -> UiLanguage {
        SCOPE
            .with(|s| {
                let s = s.borrow();
                s.ui_language.as_ref().or(s.reader_language.as_ref()).cloned()
            })
            .unwrap_or_else(|| self.ui_language.clone())
    }

    /// The display culture of the current call: a render's override, else the session's.
    pub(crate) fn display_culture_now(&self) -> Option<String> {
        SCOPE
            .with(|s| s.borrow().display_culture.clone())
            .unwrap_or_else(|| self.display_culture.clone())
    }

    /// The `as_of` of the current call: a render's override, else the session's.
    pub(crate) fn as_of_now(&self) -> Option<f64> {
        SCOPE.with(|s| s.borrow().as_of).or(self.as_of)
    }

    /// The View as state of the current call: a viewer's (snapshot) override, else the
    /// session's (`view.interact {action: "view_as"}`).
    pub(crate) fn view_as_now(&self) -> Option<crate::interact::ViewAs> {
        SCOPE
            .with(|s| s.borrow().view_as.clone())
            .unwrap_or_else(|| self.interactions.view_as().cloned())
    }

    /// The roles and the user every evaluation of the current call applies (`None`: the data as
    /// stored): View as alone; the served roles alone ([`served_roles`]); or both, View as then
    /// keeping only roles the server gives (never more), with the server's user. `Err` (nothing
    /// is shown) when a served role is not in the model, or View as names a role the server does
    /// not give.
    pub(crate) fn security_now(&self) -> Option<Result<crate::interact::ViewAs, String>> {
        let view = self.view_as_now();
        let Some(served) = served_now() else {
            return view.map(Ok);
        };
        Some(effective_roles(self, &served, view.as_ref()))
    }
}

/// [`Session::security_now`] under served roles.
fn effective_roles(
    s: &Session,
    served: &ServedRoles,
    view: Option<&crate::interact::ViewAs>,
) -> Result<crate::interact::ViewAs, String> {
    let model = s
        .model
        .as_ref()
        .ok_or("model roles: no model is open, so nothing is shown")?;
    let mut roles = Vec::with_capacity(served.roles.len());
    for name in &served.roles {
        let role = model
            .roles
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                format!(
                    "model roles: the server gives you role `{name}`, which this model does not \
                     have, so nothing is shown"
                )
            })?;
        if !roles.contains(&role.name) {
            roles.push(role.name.clone());
        }
    }
    if let Some(v) = view.filter(|v| !v.roles.is_empty()) {
        let mut narrowed = Vec::with_capacity(v.roles.len());
        for name in &v.roles {
            let Some(r) = roles.iter().find(|r| r.eq_ignore_ascii_case(name)) else {
                return Err(format!(
                    "View as: role `{name}` is not one of the model roles the server gives you"
                ));
            };
            if !narrowed.contains(r) {
                narrowed.push(r.clone());
            }
        }
        roles = narrowed;
    }
    Ok(crate::interact::ViewAs {
        roles,
        user: Some(served.user.clone()),
        custom_data: served.custom_data.clone(),
    })
}

/// The model roles a server gives the caller of the commands, snapshots and exports run on this
/// thread for the guard's lifetime (`None`: none, the data as stored unless View as is on). A
/// role list that is empty counts as none.
pub fn served_roles(roles: Option<ServedRoles>) -> ServedScope {
    let roles = roles.filter(|r| !r.roles.is_empty());
    ServedScope {
        _guard: change(|s| s.served = roles),
    }
}

/// The served roles of the current call ([`served_roles`]).
pub fn served_now() -> Option<ServedRoles> {
    SCOPE.with(|s| s.borrow().served.clone())
}

/// Restores the reader's language it replaced when dropped ([`reader_language`]).
pub struct LanguageScope {
    _guard: Guard,
}

/// The language of the words BIcraft writes in the snapshots, interactions, commands and exports run
/// on this thread for the guard's lifetime (`None`: the session's): that of the reader a server
/// answers. The session keeps its own. Whoever keeps an answer made under it keeps the language with
/// it: [`Session::snapshot_stamp`] does not hold it.
pub fn reader_language(language: Option<UiLanguage>) -> LanguageScope {
    LanguageScope {
        _guard: change(|s| s.reader_language = language),
    }
}

/// The current call answers a server's reader in their own language.
pub(crate) fn has_reader_language() -> bool {
    SCOPE.with(|s| s.borrow().reader_language.is_some())
}

/// Restores the author it replaced when dropped ([`author`]).
pub struct AuthorScope {
    _guard: Guard,
}

/// Who makes the edits run on this thread for the guard's lifetime, where several people edit one
/// session: `identity` is a server's user key, kept as a hash only. `None`: nobody in particular,
/// as in a session of one person.
pub fn author(identity: Option<&str>) -> AuthorScope {
    AuthorScope {
        _guard: author_key(identity.map(|i| crate::recovery::identity_key(i).into())),
    }
}

/// [`author`] by the hash a history step or a journal line holds.
pub(crate) fn author_key(key: Option<Arc<str>>) -> Guard {
    change(|s| s.author = key)
}

/// The author of the current call's edits.
pub(crate) fn author_now() -> Option<Arc<str>> {
    SCOPE.with(|s| s.borrow().author.clone())
}

/// The View as state of one view for the guard's lifetime (`None`: no View as, whatever the
/// session's).
pub(crate) fn view_as(state: Option<crate::interact::ViewAs>) -> Guard {
    change(|s| s.view_as = Some(state))
}

/// `report.render {key_influencers}` for the guard's lifetime (`None`: the viewer's state).
pub(crate) fn key_influencers(estimate: Option<bool>) -> Guard {
    change(|s| {
        if estimate.is_some() {
            s.key_influencers = estimate;
        }
    })
}

/// The current call's key influencers override, if any.
pub(crate) fn key_influencers_now() -> Option<bool> {
    SCOPE.with(|s| s.borrow().key_influencers)
}

/// The current call overrides what a snapshot shows: a render's language, culture, time or key
/// influencers ([`crate::Session::snapshot_stamp`]).
pub(crate) fn overridden() -> bool {
    SCOPE.with(|s| {
        let s = s.borrow();
        s.ui_language.is_some()
            || s.display_culture.is_some()
            || s.as_of.is_some()
            || s.key_influencers.is_some()
    })
}
