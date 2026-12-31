//! The scope a gateway gives a reader (docs/server/kubernetes.md, "The gateway"; gap G162): the model
//! roles, user name and `CUSTOMDATA()` text it computed from its own grants, sent to the
//! workspace's server beside the identity headers.
//! Role: authorize role (server)
//!
//! The header's value is a JSON object in unpadded base64url (role names and custom data hold any
//! character, a header only visible ASCII):
//!
//! | Field | Meaning |
//! |---|---|
//! | `v` | 1 |
//! | `ws` | the workspace it is for |
//! | `roles` | the model roles; an empty list: a reader held by none |
//! | `user` | with roles only: what `USERPRINCIPALNAME()` returns |
//! | `custom_data` | with roles only, optional: what `CUSTOMDATA()` returns |
//!
//! It is not signed: the server reads it from the gateway's address only, as the identity itself
//! ([`crate::ProxyConfig::scope_header`]). A value that is not exactly this is refused whole, never
//! read as "no roles".

use serde_json::{Value, json};

use crate::acl::{MAX_ROLE_NAME, valid_custom_data};
use crate::b64;

/// The longest header value, in bytes (a workspace's server takes 16 KiB of request head).
pub const MAX_SCOPE_HEADER: usize = 8 * 1024;
/// The longest user name, in bytes.
const MAX_USER: usize = 4096;
/// The header of `/readyz` in which a server says it applies gateway scopes, and its value (the
/// version of the header it reads). A server too old to know them does not send it.
pub const ENFORCES_HEADER: &str = "X-Bicraft-Enforces";
pub const ENFORCES_SCOPE: &str = "gateway-scope-1";

/// What a gateway says of a reader of one workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayScope {
    pub workspace: String,
    /// Empty: a reader held by no model role.
    pub roles: Vec<String>,
    /// The name `USERPRINCIPALNAME()` returns (empty without roles).
    pub user: String,
    pub custom_data: Option<String>,
}

impl GatewayScope {
    /// Whether every field can be what a gateway sends: one spelling of each fact, so a value that
    /// is wrong anywhere is refused.
    fn valid(&self) -> bool {
        let role_ok = |r: &String| {
            !r.is_empty()
                && r.trim() == r
                && r.chars().count() <= MAX_ROLE_NAME
                && !r.chars().any(char::is_control)
        };
        let user_ok =
            !self.user.is_empty() && self.user.len() <= MAX_USER && !self.user.chars().any(char::is_control);
        !self.workspace.is_empty()
            && self.roles.iter().all(role_ok)
            && if self.roles.is_empty() {
                self.user.is_empty() && self.custom_data.is_none()
            } else {
                user_ok && self.custom_data.as_deref().is_none_or(valid_custom_data)
            }
    }

    /// The header's value; `None` when it cannot be sent whole (a value no server would take, or
    /// longer than [`MAX_SCOPE_HEADER`]): the reader is then refused, never sent without it.
    pub fn encode(&self) -> Option<String> {
        if !self.valid() {
            return None;
        }
        let mut doc = json!({"v": 1, "ws": self.workspace, "roles": self.roles});
        if !self.roles.is_empty() {
            doc["user"] = json!(self.user);
        }
        if let Some(d) = &self.custom_data {
            doc["custom_data"] = json!(d);
        }
        let text = b64::encode(doc.to_string().as_bytes());
        (text.len() <= MAX_SCOPE_HEADER).then_some(text)
    }

    /// Reads a header's value; `None` for anything [`GatewayScope::encode`] does not write.
    pub fn decode(value: &str) -> Option<GatewayScope> {
        if value.len() > MAX_SCOPE_HEADER {
            return None;
        }
        let doc: Value = serde_json::from_slice(&b64::decode(value)?).ok()?;
        let o = doc.as_object()?;
        if o.keys()
            .any(|k| !matches!(k.as_str(), "v" | "ws" | "roles" | "user" | "custom_data"))
            || o.get("v")?.as_u64() != Some(1)
        {
            return None;
        }
        let text = |k: &str| match o.get(k) {
            None => Some(None),
            Some(v) => v.as_str().map(|s| Some(s.to_string())),
        };
        let scope = GatewayScope {
            workspace: text("ws")??,
            roles: o
                .get("roles")?
                .as_array()?
                .iter()
                .map(|r| r.as_str().map(str::to_string))
                .collect::<Option<_>>()?,
            user: text("user")?.unwrap_or_default(),
            custom_data: text("custom_data")?,
        };
        scope.valid().then_some(scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn west() -> GatewayScope {
        GatewayScope {
            workspace: "sales".into(),
            roles: vec!["Nord, Est".into(), "Été;=%".into()],
            user: "ana@example.com".into(),
            custom_data: Some("région 7".into()),
        }
    }

    #[test]
    fn a_scope_reads_back_and_anything_else_is_refused() {
        let s = west();
        let text = s.encode().unwrap();
        assert!(text.bytes().all(|b| b.is_ascii_graphic()));
        assert_eq!(GatewayScope::decode(&text), Some(s));
        let none = GatewayScope {
            roles: vec![],
            user: String::new(),
            custom_data: None,
            ..west()
        };
        assert_eq!(GatewayScope::decode(&none.encode().unwrap()), Some(none));

        let enc = |v: Value| b64::encode(v.to_string().as_bytes());
        assert!(
            GatewayScope::decode(&enc(json!({"v": 1, "ws": "a", "roles": ["W"], "user": "u"}))).is_some()
        );
        for bad in [
            json!({"ws": "a", "roles": ["W"], "user": "u"}),
            json!({"v": 2, "ws": "a", "roles": ["W"], "user": "u"}),
            json!({"v": 1, "roles": ["W"], "user": "u"}),
            json!({"v": 1, "ws": "a", "user": "u"}),
            json!({"v": 1, "ws": "a", "roles": "W", "user": "u"}),
            json!({"v": 1, "ws": "a", "roles": ["W", 1], "user": "u"}),
            json!({"v": 1, "ws": "a", "roles": [""], "user": "u"}),
            json!({"v": 1, "ws": "a", "roles": ["W"]}),
            json!({"v": 1, "ws": "a", "roles": ["W"], "user": "u", "custom_data": ""}),
            json!({"v": 1, "ws": "a", "roles": ["W"], "user": "u", "custom_data": 7}),
            // custom data or a user without roles would be dropped: a conflict, not "no roles"
            json!({"v": 1, "ws": "a", "roles": [], "custom_data": "t"}),
            json!({"v": 1, "ws": "a", "roles": [], "user": "u"}),
            json!({"v": 1, "ws": "a", "roles": ["W"], "user": "u", "access": "editor"}),
            json!(["W"]),
        ] {
            assert_eq!(GatewayScope::decode(&enc(bad.clone())), None, "{bad}");
        }
        for bad in ["", "West", "%%%", "e30", &"A".repeat(MAX_SCOPE_HEADER + 1)] {
            assert_eq!(GatewayScope::decode(bad), None);
        }
    }

    #[test]
    fn a_scope_that_cannot_be_sent_whole_is_not_sent() {
        let mut long = west();
        long.roles = (0..100).map(|i| format!("{i}{}", "r".repeat(200))).collect();
        assert_eq!(long.encode(), None);
        let mut no_user = west();
        no_user.user = String::new();
        assert_eq!(no_user.encode(), None);
    }
}
