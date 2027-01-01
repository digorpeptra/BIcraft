//! The proxy the network needs, as the user chose it (docs/dev/proxy.md; G636): `source.proxy`, and the choice
//! read again when the app or the command line starts ([`follow_saved`]). A server's is its operator's
//! (`bicraft-cli serve --proxy`).
//!
//! Role: edit connector
//!
//! The address, the hosts reached without the proxy, the user name and the password are one record of the
//! user's credential store, where sign-ins are kept (`bicraft_auth::signin_store`). The password is never in
//! an answer, a journal, a log or an error.

use bicraft_auth::signin_store::{self, TokenStore};
use bicraft_env::proxy::{self, Login, Proxy, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};

/// The setting's name in messages.
const HERE: &str = "the proxy of File > Options > Network";
/// Longest address and longest list of hosts (bytes).
const MAX_ADDRESS: usize = 2048;
const MAX_EXCEPT: usize = 32 * 1024;

fn record() -> String {
    signin_store::record_name("network", "proxy")
}

/// What the user chose.
#[derive(Clone)]
struct Choice {
    /// `None`: no proxy, whatever the variables say.
    proxy: Option<Proxy>,
    except: String,
}

impl Choice {
    fn new(address: Option<&str>, except: &str, login: Option<Login>) -> Result<Choice, String> {
        let proxy = match address {
            None => None,
            Some(a) => {
                let mut p = Proxy::parse(a, HERE)?;
                if p.login.is_some() {
                    return Err("`address` holds a user name: give `user` and `password` apart".into());
                }
                p.login = login;
                Some(p)
            }
        };
        let except = except.to_string();
        Ok(Choice { proxy, except })
    }

    fn settings(&self) -> Settings {
        Settings::new(self.proxy.clone(), &self.except)
    }

    fn to_bytes(&self) -> Vec<u8> {
        let login = self.proxy.as_ref().and_then(|p| p.login.as_ref());
        json!({
            "v": 1,
            "address": self.proxy.as_ref().map(Proxy::address),
            "except": self.except,
            "user": login.map(|l| &l.user),
            "password": login.map(|l| &l.password),
        })
        .to_string()
        .into_bytes()
    }

    fn from_bytes(b: &[u8]) -> Option<Choice> {
        let v: Value = serde_json::from_slice(b).ok()?;
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        let login = text("user").map(|user| Login {
            user: user.to_string(),
            password: text("password").unwrap_or_default().to_string(),
        });
        v.get("v")?;
        Choice::new(text("address"), text("except").unwrap_or_default(), login).ok()
    }
}

fn saved(store: &dyn TokenStore) -> Result<Option<Choice>, String> {
    let Some(bytes) = store.load_bytes(&record())? else {
        return Ok(None);
    };
    Choice::from_bytes(&bytes)
        .map(Some)
        .ok_or_else(|| "the proxy saved in File > Options > Network cannot be read: set it again".to_string())
}

/// Every request of this process follows the choice the user saved, read when the first is made: the
/// start of the app and of the command line.
pub fn follow_saved() {
    bicraft_env::system_proxy::follow();
    proxy::load_with(|| Ok(saved(signin_store::os_store().as_ref())?.map(|c| c.settings())));
}

/// `source.proxy`.
pub(crate) fn source_proxy(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["mode", "address", "except", "user", "password", "remember"])?;
    let store = s.sign_ins.store();
    let mode = opt_str(p, "mode")?.map(str::to_ascii_lowercase);
    let address = opt_str(p, "address")?.map(str::trim).filter(|a| !a.is_empty());
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let mode = match (mode.as_deref(), address) {
        (None, Some(_)) => "address",
        (None, None) if ["except", "user", "password", "remember"].into_iter().any(given) => {
            return Err("give the proxy's `address` (http://host:port) with these".into());
        }
        (None, None) => return state(store.as_ref()),
        (Some(m @ ("environment" | "none")), None) => m,
        (Some("address"), Some(_)) => "address",
        (Some("address"), None) => return Err("mode address needs `address` (http://host:port)".into()),
        (Some("environment" | "none"), Some(_)) => {
            return Err("`address` goes with mode address".into());
        }
        (Some(_), _) => return Err("`mode` is environment, none or address".into()),
    };
    let remember = opt_bool(p, "remember")?.unwrap_or(true);
    if mode == "environment" {
        store.delete(&record())?;
        proxy::set(None);
        return state(store.as_ref());
    }
    let except = opt_str(p, "except")?.unwrap_or_default();
    if address.is_some_and(|a| a.len() > MAX_ADDRESS) || except.len() > MAX_EXCEPT {
        return Err("the address or the list of hosts is too long".into());
    }
    let choice = match (mode, address) {
        ("address", Some(address)) => {
            let bare = Choice::new(Some(address), except, None)?;
            let login = login(p, bare.proxy.as_ref(), store.as_ref())?;
            Choice::new(Some(address), except, login)?
        }
        _ => Choice::new(None, "", None)?,
    };
    if remember {
        store.save_bytes(&record(), &choice.to_bytes())?;
    } else {
        store.delete(&record())?;
    }
    proxy::set(Some(choice.settings()));
    state(store.as_ref())
}

/// The sign-in of a new choice. Without `password`, that of the same user on the same proxy stays: never
/// sent to another one.
fn login(p: &Value, to: Option<&Proxy>, store: &dyn TokenStore) -> Result<Option<Login>, String> {
    let password = opt_str(p, "password")?;
    let Some(user) = opt_str(p, "user")?.map(str::trim).filter(|u| !u.is_empty()) else {
        return match password.filter(|p| !p.is_empty()) {
            Some(_) => Err("`password` needs `user`".into()),
            None => Ok(None),
        };
    };
    let password = match password.filter(|p| !p.is_empty()) {
        Some(new) => new.to_string(),
        None => {
            let now = proxy::current().ok();
            let used = now.as_ref().and_then(|s| s.proxies().first().copied().cloned());
            let kept = saved(store).ok().flatten().and_then(|c| c.proxy);
            [used, kept]
                .into_iter()
                .flatten()
                .filter(|old| to.is_some_and(|to| old.address() == to.address()))
                .filter_map(|old| old.login)
                .find(|l| l.user == user)
                .map(|l| l.password)
                .unwrap_or_default()
        }
    };
    let l = Login {
        user: user.to_string(),
        password,
    };
    proxy::check_login(&l)?;
    Ok(Some(l))
}

/// What requests follow now, without the password.
fn state(store: &dyn TokenStore) -> Result<Value, String> {
    let kept = saved(store);
    let now = proxy::current()?;
    let proxies: Vec<Value> = now
        .proxies()
        .into_iter()
        .map(|p| {
            json!({
                "address": p.address(),
                "named_by": p.setting,
                "user": p.login.as_ref().map(|l| &l.user),
                "password_set": p.login.as_ref().is_some_and(|l| !l.password.is_empty()),
            })
        })
        .collect();
    let mode = match (proxy::is_set(), proxies.is_empty()) {
        (false, _) => "environment",
        (true, true) => "none",
        (true, false) => "address",
    };
    Ok(json!({
        "mode": mode,
        "proxies": proxies,
        "except": now.list(),
        "remembered": matches!(&kept, Ok(Some(_))),
        "kept_in": store.describe(),
        "problem": kept.err(),
    }))
}
