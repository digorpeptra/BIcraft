//! Identity → workspace authorization.
//!
//! A list of grants, each naming a subject, the workspaces it opens and an access level. With no
//! matching grant, a workspace is closed (and answered as missing, so its existence is not
//! revealed). Readers, editors and owners are told apart by [`Access`]: the highest level among
//! the matching grants wins (there are no deny rules). What a reader may run is declared by each engine
//! command (`bicraft_engine::Effect`, docs/server/auth.md "Roles"). A reader grant may also name model
//! roles (`model_roles`): a reader matched by such a grant sees the data through those roles' row
//! filters and object security ([`Acl::model_roles`], docs/server/auth.md "Model roles").

use serde_json::Value;

use crate::{Identity, Source};

/// Who a grant applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    /// `*`: any authenticated identity.
    Any,
    /// `user:<subject>`: an OIDC subject claim or the proxy's user header.
    User(String),
    /// `email:<address>` (ASCII case-insensitive).
    Email(String),
    /// `group:<name>`: an OIDC groups claim value, a proxy group or a token's group.
    Group(String),
    /// `role:<name>`: a mapped OIDC role or a token's role.
    Role(String),
    /// `token:<name>`: one API token.
    Token(String),
    /// `issuer:<url>`: every identity from one OIDC issuer.
    Issuer(String),
}

impl Subject {
    pub fn parse(s: &str) -> Result<Subject, String> {
        let s = s.trim();
        if s == "*" {
            return Ok(Subject::Any);
        }
        let (kind, value) = s.split_once(':').ok_or(format!(
            "`{s}`: a subject is `*` or kind:value (user, email, group, role, token, issuer)"
        ))?;
        if value.is_empty() {
            return Err(format!("`{s}`: empty subject value"));
        }
        let v = value.to_string();
        Ok(match kind {
            "user" => Subject::User(v),
            "email" => Subject::Email(v),
            "group" => Subject::Group(v),
            "role" => Subject::Role(v),
            "token" => Subject::Token(v),
            "issuer" => Subject::Issuer(v),
            other => return Err(format!("`{s}`: unknown subject kind `{other}`")),
        })
    }

    fn matches(&self, id: &Identity) -> bool {
        match self {
            Subject::Any => true,
            Subject::User(u) => !matches!(id.source, Source::Token) && id.subject == *u,
            Subject::Email(e) => id.email.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(e)),
            Subject::Group(g) => id.groups.iter().any(|x| x == g),
            Subject::Role(r) => id.roles.iter().any(|x| x == r),
            Subject::Token(t) => matches!(id.source, Source::Token) && id.subject == *t,
            Subject::Issuer(i) => matches!(&id.source, Source::Oidc { issuer } if issuer == i),
        }
    }
}

/// Access level on a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    /// Read-only: inspect, validate, evaluate, render without writing; no edit, save, upload,
    /// deletion, refresh or network (docs/server/auth.md "Roles").
    Reader,
    /// Every command allowed in server mode.
    Editor,
    /// An editor who also manages the workspace's browser logins: ends every viewer login of the
    /// workspace at once (docs/server/auth.md "Roles"). The order is the precedence.
    Owner,
}

/// Which workspaces a grant opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Workspaces {
    All,
    List(Vec<String>),
}

impl Workspaces {
    fn contains(&self, ws: &str) -> bool {
        match self {
            Workspaces::All => true,
            Workspaces::List(l) => l.iter().any(|w| w == ws),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub subject: Subject,
    pub workspaces: Workspaces,
    pub access: Access,
    /// The semantic model's roles this grant gives a reader (`model_roles`; empty: none). Only
    /// on reader grants: an editor can change the model's roles, so roles would not hold for one.
    pub model_roles: Vec<String>,
    /// What `CUSTOMDATA()` returns for this grant's readers under those roles (`custom_data` in
    /// the configuration file; needs `model_roles`).
    pub custom_data: Option<String>,
}

/// Most model roles one grant names, and the longest role name.
const MAX_MODEL_ROLES: usize = 64;
pub(crate) const MAX_ROLE_NAME: usize = 256;
/// The longest `CUSTOMDATA()` text of a grant or an embed token, in characters.
pub const MAX_CUSTOM_DATA: usize = 1024;

/// Whether `s` can be a `CUSTOMDATA()` text: 1 to [`MAX_CUSTOM_DATA`] characters, no control one.
pub fn valid_custom_data(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_CUSTOM_DATA && !s.chars().any(char::is_control)
}

fn parse_model_roles(v: &Value) -> Result<Vec<String>, String> {
    let list = v
        .as_array()
        .ok_or("ACL entry: `model_roles` is a list of the model's role names")?;
    if list.is_empty() || list.len() > MAX_MODEL_ROLES {
        return Err(format!(
            "ACL entry: `model_roles` names 1 to {MAX_MODEL_ROLES} roles"
        ));
    }
    let mut out: Vec<String> = Vec::with_capacity(list.len());
    for r in list {
        let name = r
            .as_str()
            .map(str::trim)
            .ok_or("ACL entry: `model_roles` is a list of the model's role names")?;
        if name.is_empty() || name.chars().count() > MAX_ROLE_NAME {
            return Err(format!(
                "ACL entry: a model role name has 1 to {MAX_ROLE_NAME} characters"
            ));
        }
        if !out.iter().any(|x| x.eq_ignore_ascii_case(name)) {
            out.push(name.to_string());
        }
    }
    Ok(out)
}

/// The model roles of a grant's text: names separated by commas, each percent-encoded where it
/// holds a separator (`%20` a space, `%2C` a comma, `%3B` a semicolon, `%3D` an equals sign, `%25`
/// a percent sign). Checked as the file's `model_roles`: an empty list or name is an error, never
/// a grant without roles.
fn role_names(text: &str) -> Result<Vec<String>, String> {
    let names = text
        .split(',')
        .map(|n| percent_decode(n).map(Value::String))
        .collect::<Option<Vec<_>>>()
        .ok_or("a model role name has a broken `%` escape (`%25` is a percent sign)")?;
    parse_model_roles(&Value::Array(names))
}

/// `%XX` decoded; `None` for a broken escape or text that is not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let mut parts = s.split('%');
    let mut out = parts.next()?.as_bytes().to_vec();
    for p in parts {
        let hex = p.get(..2).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        out.push(u8::from_str_radix(hex, 16).ok()?);
        out.extend_from_slice(p.get(2..)?.as_bytes());
    }
    String::from_utf8(out).ok()
}

fn parse_access(s: &str) -> Result<Access, String> {
    match s {
        "owner" => Ok(Access::Owner),
        "editor" => Ok(Access::Editor),
        "reader" => Ok(Access::Reader),
        other => Err(format!("unknown access `{other}` (reader, editor, owner)")),
    }
}

fn parse_workspaces(list: &[&str]) -> Result<Workspaces, String> {
    if list.contains(&"*") {
        return Ok(Workspaces::All);
    }
    if list.is_empty() {
        return Err("a grant names at least one workspace (or `*`)".into());
    }
    for w in list {
        if w.is_empty()
            || w.len() > 64
            || w.starts_with('.')
            || !w
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(format!("`{w}` is not a workspace id"));
        }
    }
    Ok(Workspaces::List(list.iter().map(|w| (*w).to_string()).collect()))
}

impl Grant {
    /// `SUBJECT=WORKSPACES`, e.g. `group:bi-team=*` or `email:ana@example.com=sales,hr`. The
    /// last `=` separates (LDAP group names contain `=`).
    pub fn parse_text(s: &str) -> Result<Grant, String> {
        Self::parse_text_as(s, Access::Editor)
    }

    /// [`Grant::parse_text`] with an explicit access level (`--reader-grant`,
    /// `BICRAFT_AUTH_READER_GRANTS`). A reader grant may name the model's roles after its
    /// workspaces, `SUBJECT=WORKSPACES:ROLES` (`group:west=sales:West,North%20West`): no workspace
    /// id holds a `:`, so a grant without roles reads as it always did.
    pub fn parse_text_as(s: &str, access: Access) -> Result<Grant, String> {
        let (subject, rest) = s.rsplit_once('=').ok_or(format!(
            "`{s}`: a grant is SUBJECT=WORKSPACES (e.g. group:bi-team=*)"
        ))?;
        let (ws, model_roles) = match rest.split_once(':') {
            None => (rest, Vec::new()),
            Some(_) if access != Access::Reader => {
                return Err(format!("`{s}`: only a reader grant names model roles"));
            }
            Some((ws, roles)) => (ws, role_names(roles).map_err(|e| format!("`{s}`: {e}"))?),
        };
        let list: Vec<&str> = ws.split(',').map(str::trim).filter(|w| !w.is_empty()).collect();
        Ok(Grant {
            subject: Subject::parse(subject)?,
            workspaces: parse_workspaces(&list)?,
            access,
            model_roles,
            custom_data: None,
        })
    }

    /// `{"subject": "group:bi-team", "workspaces": "*" | ["sales"], "access": "editor",
    /// "model_roles": ["West"], "custom_data": "tenant-7"}` (`model_roles` on a reader grant only,
    /// `custom_data` with `model_roles` only).
    pub fn parse_json(v: &Value) -> Result<Grant, String> {
        let o = v.as_object().ok_or("an ACL entry is an object")?;
        for k in o.keys() {
            if !matches!(
                k.as_str(),
                "subject" | "workspaces" | "access" | "model_roles" | "custom_data" | "comment"
            ) {
                return Err(format!("ACL entry: unknown field `{k}`"));
            }
        }
        let subject = o
            .get("subject")
            .and_then(Value::as_str)
            .ok_or("ACL entry: `subject` is required")?;
        let list: Vec<&str> = match o.get("workspaces") {
            Some(Value::String(s)) => vec![s.as_str()],
            Some(Value::Array(a)) => a
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .ok_or("ACL entry: `workspaces` is `*` or a list of ids")?,
            _ => return Err("ACL entry: `workspaces` is `*` or a list of ids".into()),
        };
        let access = match o.get("access") {
            None => Access::Editor,
            Some(Value::String(a)) => parse_access(a)?,
            Some(_) => return Err("ACL entry: `access` is a string".into()),
        };
        let model_roles = match o.get("model_roles") {
            None => Vec::new(),
            Some(r) => parse_model_roles(r)?,
        };
        if !model_roles.is_empty() && access != Access::Reader {
            return Err(
                "ACL entry: `model_roles` is for reader grants (an editor or an owner can change \
                 the model's roles, so they would not hold)"
                    .into(),
            );
        }
        let custom_data = match o.get("custom_data") {
            None => None,
            Some(Value::String(s)) if valid_custom_data(s) => Some(s.clone()),
            Some(_) => {
                return Err(format!(
                    "ACL entry: `custom_data` is a text of 1 to {MAX_CUSTOM_DATA} characters, no control character"
                ));
            }
        };
        if custom_data.is_some() && model_roles.is_empty() {
            return Err("ACL entry: `custom_data` needs `model_roles`, which apply it".into());
        }
        Ok(Grant {
            subject: Subject::parse(subject)?,
            workspaces: parse_workspaces(&list)?,
            access,
            model_roles,
            custom_data,
        })
    }
}

/// The grants.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Acl {
    pub grants: Vec<Grant>,
}

impl Acl {
    /// The highest access `id` has on `workspace`, `None` when closed.
    pub fn access(&self, id: &Identity, workspace: &str) -> Option<Access> {
        self.grants
            .iter()
            .filter(|g| g.workspaces.contains(workspace) && g.subject.matches(id))
            .map(|g| g.access)
            .max()
    }

    /// The model roles `id` reads `workspace` through: those every matching grant names, united
    /// (as a viewer in several roles of a published model). Empty when no matching grant names
    /// any, or when `id` is an editor or an owner there (roles hold for readers only).
    pub fn model_roles(&self, id: &Identity, workspace: &str) -> Vec<String> {
        if self.access(id, workspace) != Some(Access::Reader) {
            return Vec::new();
        }
        let mut out: Vec<String> = Vec::new();
        for g in self
            .grants
            .iter()
            .filter(|g| g.workspaces.contains(workspace) && g.subject.matches(id))
        {
            for r in &g.model_roles {
                if !out.iter().any(|x| x.eq_ignore_ascii_case(r)) {
                    out.push(r.clone());
                }
            }
        }
        out
    }

    /// The model roles each grant on `workspace` names, each list once.
    pub fn role_lists(&self, workspace: &str) -> Vec<&[String]> {
        let mut out: Vec<&[String]> = Vec::new();
        for g in self.grants.iter().filter(|g| g.workspaces.contains(workspace)) {
            let roles = g.model_roles.as_slice();
            if !roles.is_empty() && !out.contains(&roles) {
                out.push(roles);
            }
        }
        out
    }

    /// The text `CUSTOMDATA()` returns for `id` on `workspace` under [`Acl::model_roles`]: the one
    /// the matching grants give (`None`: none does, it is blank). `Err` when two of them give
    /// different texts: neither may be chosen for the reader, so nothing is shown.
    pub fn custom_data(&self, id: &Identity, workspace: &str) -> Result<Option<String>, CustomDataConflict> {
        if self.access(id, workspace) != Some(Access::Reader) {
            return Ok(None);
        }
        let mut found: Option<&String> = None;
        for d in self
            .grants
            .iter()
            .filter(|g| g.workspaces.contains(workspace) && g.subject.matches(id))
            .filter_map(|g| g.custom_data.as_ref())
        {
            if found.is_some_and(|f| f != d) {
                return Err(CustomDataConflict);
            }
            found = Some(d);
        }
        Ok(found.cloned())
    }
}

/// Two grants of one reader give different `CUSTOMDATA()` texts ([`Acl::custom_data`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CustomDataConflict;
