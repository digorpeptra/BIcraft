//! Trusted identity headers, API tokens, the ACL, mixed modes, challenges and the configuration
//! file.

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::collections::HashMap;
use std::net::IpAddr;

use bicraft_auth::acl::{Subject, Workspaces};
use bicraft_auth::tokens::{self, entry_json};
use bicraft_auth::{
    Access, AuthConfig, Authenticator, Cidr, Denial, Grant, Identity, IssuerConfig, ProxyConfig, Source,
};
use serde_json::json;
use tempdir::TempDir;

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn run(a: &Authenticator, peer: &str, headers: &[(&str, &str)]) -> Result<Identity, Denial> {
    let map: HashMap<String, String> = headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), (*v).to_string()))
        .collect();
    a.authenticate(
        ip(peer),
        |n| map.get(&n.to_ascii_lowercase()).map(String::as_str),
        &[],
    )
}

fn grants(list: &[&str]) -> bicraft_auth::Acl {
    bicraft_auth::Acl {
        grants: list.iter().map(|g| Grant::parse_text(g).unwrap()).collect(),
    }
}

fn proxy_auth() -> Authenticator {
    let mut p = ProxyConfig::new(vec![
        Cidr::parse("10.0.0.0/8").unwrap(),
        Cidr::parse("::1").unwrap(),
    ]);
    p.groups_separator = ",".into();
    Authenticator::new(AuthConfig {
        proxy: Some(p),
        acl: grants(&["group:bi-team=*", "email:ana@example.com=sales"]),
        ..AuthConfig::default()
    })
    .unwrap()
}

#[test]
fn trusted_header_only_from_trusted_peers() {
    let a = proxy_auth();
    let h = [
        ("X-Forwarded-User", "ana"),
        ("X-Forwarded-Email", "Ana@Example.com"),
        ("X-Forwarded-Groups", "bi-team, finance ,"),
    ];
    let id = run(&a, "10.1.2.3", &h).unwrap();
    assert_eq!(id.source, Source::Proxy);
    assert_eq!(id.subject, "ana");
    assert_eq!(id.groups, ["bi-team", "finance"]);
    assert_eq!(a.access(&id, "anything"), Some(Access::Editor));
    // IPv4-mapped peers of a dual-stack socket and the IPv6 loopback
    run(&a, "::ffff:10.9.9.9", &h).unwrap();
    run(&a, "::1", &h).unwrap();
    // anyone else sending the header is refused, not ignored
    for peer in ["192.168.1.1", "11.0.0.1", "::2"] {
        assert_eq!(
            run(&a, peer, &h),
            Err(Denial::InvalidRequest(
                "identity header from an untrusted address"
            )),
            "{peer}"
        );
    }
    // empty or control characters
    assert!(matches!(
        run(&a, "10.0.0.1", &[("X-Forwarded-User", " ")]),
        Err(Denial::InvalidRequest(_))
    ));
    assert!(matches!(
        run(&a, "10.0.0.1", &[("X-Forwarded-User", "a\u{1}b")]),
        Err(Denial::InvalidRequest(_))
    ));
    // a trusted proxy without the header: no credentials
    assert_eq!(run(&a, "10.0.0.1", &[]), Err(Denial::Missing));
    // the e-mail grant (case-insensitive) opens one workspace only
    let ana = run(
        &a,
        "10.0.0.1",
        &[
            ("X-Forwarded-User", "ana"),
            ("X-Forwarded-Email", "ANA@example.com"),
        ],
    )
    .unwrap();
    assert_eq!(a.access(&ana, "sales"), Some(Access::Editor));
    assert_eq!(a.access(&ana, "hr"), None);
}

#[test]
fn api_tokens() {
    let t1 = tokens::generate().unwrap();
    let t2 = tokens::generate().unwrap();
    let mut c = AuthConfig {
        acl: grants(&["token:ci=sales", "role:admin=*"]),
        ..AuthConfig::default()
    };
    let doc = json!({"tokens": [
        entry_json("ci", &tokens::hash_token(&t1).unwrap(), &[], &[]),
        entry_json("ops", &tokens::hash_token(&t2).unwrap(), &["admin".into()], &[]),
    ]});
    c.add_tokens(tokens::parse(&doc).unwrap()).unwrap();
    let a = Authenticator::new(c).unwrap();
    let bearer = |t: &str| format!("Bearer {t}");
    let ci = run(&a, "198.51.100.1", &[("Authorization", &bearer(&t1))]).unwrap();
    assert_eq!((ci.source.clone(), ci.subject.as_str()), (Source::Token, "ci"));
    assert_eq!(a.access(&ci, "sales"), Some(Access::Editor));
    assert_eq!(a.access(&ci, "hr"), None);
    let ops = run(&a, "198.51.100.1", &[("Authorization", &bearer(&t2))]).unwrap();
    assert_eq!(a.access(&ops, "hr"), Some(Access::Editor));
    // one character off, a prefix, a longer token, another scheme
    let mut wrong = t1.clone();
    wrong.pop();
    wrong.push(if t1.ends_with('A') { 'B' } else { 'A' });
    for bad in [wrong.as_str(), &t1[..20], &format!("{t1}x"), "bct_"] {
        assert_eq!(
            run(&a, "198.51.100.1", &[("Authorization", &bearer(bad))]),
            Err(Denial::InvalidToken("unknown token"))
        );
    }
    assert_eq!(
        run(&a, "198.51.100.1", &[("Authorization", &format!("Basic {t1}"))]),
        Err(Denial::Missing)
    );
    assert_eq!(run(&a, "198.51.100.1", &[]), Err(Denial::Missing));
    // a `user:ci` grant does not match the token named ci, and `token:` does not match users
    let users_only = grants(&["user:ci=*"]);
    assert_eq!(users_only.access(&ci, "sales"), None);
}

#[test]
fn constant_time_comparison_checks_every_byte() {
    // functional guarantees of the comparison used for token hashes (timing itself is not
    // measurable reliably in a unit test; the loop has no early exit by construction)
    let a = [7u8; 32];
    for i in 0..32 {
        let mut b = a;
        b[i] ^= 1;
        assert!(!tokens::constant_time_eq(&a, &b), "{i}");
    }
    assert!(tokens::constant_time_eq(&a, &a));
    assert!(!tokens::constant_time_eq(&a, &a[..31]));
}

#[test]
fn acl_subjects_and_parsing() {
    let id = Identity {
        source: Source::Oidc {
            issuer: "https://idp.example".into(),
        },
        subject: "u1".into(),
        email: Some("ana@example.com".into()),
        groups: vec!["cn=bi,ou=groups".into()],
        roles: vec!["editor".into()],
        scopes: vec![],
        scope: None,
    };
    let acl = grants(&[
        "user:u1=a",
        "group:cn=bi,ou=groups=b,c",
        "role:editor=d",
        "issuer:https://idp.example=e",
        "email:ANA@example.com=f",
        "user:other=g",
    ]);
    for ws in ["a", "b", "c", "d", "e", "f"] {
        assert_eq!(acl.access(&id, ws), Some(Access::Editor), "{ws}");
    }
    assert_eq!(acl.access(&id, "g"), None);
    assert_eq!(acl.access(&id, "z"), None);
    assert_eq!(grants(&["*=*"]).access(&id, "z"), Some(Access::Editor));
    for bad in [
        "nobody",
        "group:x=",
        "x:y=*",
        "user:=*",
        "group:x=../a",
        "group:x=.h",
    ] {
        assert!(Grant::parse_text(bad).is_err(), "{bad}");
    }
    let r = Grant::parse_json(&json!({"subject": "group:x", "workspaces": "*", "access": "reader"})).unwrap();
    assert_eq!(r.access, Access::Reader);
    assert!(
        Grant::parse_json(&json!({"subject": "group:x", "workspaces": "*", "access": "admin"}))
            .unwrap_err()
            .contains("reader, editor, owner")
    );
    // precedence: the highest access among the matching grants, whatever their order or kind
    let mut mixed = grants(&["role:editor=d"]);
    for (text, access) in [
        ("*=*", Access::Reader),
        ("email:ana@example.com=d,h", Access::Reader),
    ] {
        mixed
            .grants
            .insert(0, Grant::parse_text_as(text, access).unwrap());
    }
    assert_eq!(mixed.access(&id, "d"), Some(Access::Editor));
    assert_eq!(mixed.access(&id, "h"), Some(Access::Reader));
    assert_eq!(mixed.access(&id, "z"), Some(Access::Reader));
    let reader_only = bicraft_auth::Acl {
        grants: vec![Grant::parse_text_as("user:u1=a", Access::Reader).unwrap()],
    };
    assert_eq!(reader_only.access(&id, "a"), Some(Access::Reader));
    assert_eq!(reader_only.access(&id, "b"), None);
    assert!(Grant::parse_text_as("nobody", Access::Reader).is_err());
    assert!(Grant::parse_json(&json!({"subject": "group:x", "workspaces": ["a"], "role": "x"})).is_err());
    let g = Grant::parse_json(&json!({"subject": "group:x", "workspaces": ["a", "b"]})).unwrap();
    assert_eq!(g.access, Access::Editor);
}

/// `SUBJECT=WORKSPACES:ROLES`: a reader grant's text names model roles as the file's
/// `model_roles` does; every text without them reads as before, and a text that means to name
/// roles never gives a grant without them.
#[test]
fn a_reader_grants_text_names_model_roles() {
    let reader = |s: &str| Grant::parse_text_as(s, Access::Reader);
    let g = reader("group:cn=west,ou=bi=sales,hr:West,North%20West,west,A%2CB%25%3D%C3%A9:x").unwrap();
    assert_eq!(g.subject, Subject::Group("cn=west,ou=bi".into()));
    assert_eq!(g.workspaces, Workspaces::List(vec!["sales".into(), "hr".into()]));
    assert_eq!(g.model_roles, ["West", "North West", "A,B%=é:x"]);
    // the same grant as the file's
    let file = Grant::parse_json(&json!({"subject": "issuer:https://id.example", "workspaces": "*",
        "access": "reader", "model_roles": ["West"]}));
    assert_eq!(reader("issuer:https://id.example=*:West"), file);
    // without roles, as before
    let plain = reader("issuer:https://id.example=*").unwrap();
    assert!(plain.model_roles.is_empty() && plain.workspaces == Workspaces::All);
    for bad in [
        "group:g=sales:",
        "group:g=sales: ",
        "group:g=sales:West,",
        "group:g=sales:,West",
        "group:g=sales:%",
        "group:g=sales:We%2",
        "group:g=sales:%FF",
        "group:g=sales:%+1",
        "group:g=:West",
    ] {
        assert!(reader(bad).is_err(), "{bad}");
    }
    // roles do not hold for whoever can edit the model
    for access in [Access::Editor, Access::Owner] {
        assert!(Grant::parse_text_as("group:g=sales:West", access).is_err());
    }
}

/// A grant's `custom_data` needs model roles, is capped, and two grants of one reader that give
/// different texts give none: the reader is refused, never given one of them.
#[test]
fn a_grants_custom_data_is_checked_and_never_chosen_between_two() {
    let entry = |subject: &str, data: serde_json::Value| {
        Grant::parse_json(
            &json!({"subject": subject, "workspaces": ["a"], "access": "reader",
            "model_roles": ["Tenant"], "custom_data": data}),
        )
    };
    let long = "x".repeat(bicraft_auth::acl::MAX_CUSTOM_DATA + 1);
    for bad in [json!(""), json!(7), json!(null), json!("a\nb"), json!(long)] {
        assert!(entry("*", bad.clone()).is_err(), "{bad}");
    }
    for (access, roles) in [("reader", None), ("editor", Some(json!(["Tenant"])))] {
        let mut g = json!({"subject": "*", "workspaces": "*", "access": access, "custom_data": "t"});
        if let Some(r) = roles {
            g["model_roles"] = r;
        }
        assert!(Grant::parse_json(&g).is_err(), "{g}");
    }
    let id = |groups: &[&str]| Identity {
        groups: groups.iter().map(|g| (*g).to_string()).collect(),
        source: Source::Proxy,
        subject: "ana".into(),
        email: None,
        roles: vec![],
        scopes: vec![],
        scope: None,
    };
    let acl = bicraft_auth::acl::Acl {
        grants: vec![
            entry("group:one", json!("t1")).unwrap(),
            entry("group:uno", json!("t1")).unwrap(),
            entry("group:two", json!("t2")).unwrap(),
            Grant::parse_text_as("group:all=a:Tenant", Access::Reader).unwrap(),
            Grant::parse_text("group:ed=a").unwrap(),
        ],
    };
    assert_eq!(acl.custom_data(&id(&["all"]), "a"), Ok(None));
    assert_eq!(
        acl.custom_data(&id(&["one", "uno", "all"]), "a"),
        Ok(Some("t1".into()))
    );
    assert_eq!(acl.custom_data(&id(&["one"]), "b"), Ok(None));
    assert!(acl.custom_data(&id(&["one", "two"]), "a").is_err());
    // an editor is held by no roles, so by no text
    assert_eq!(acl.custom_data(&id(&["one", "two", "ed"]), "a"), Ok(None));
}

#[test]
fn model_roles_unite_on_reader_grants_only() {
    let id = Identity {
        source: Source::Proxy,
        subject: "ana".into(),
        email: Some("ana@example.com".into()),
        groups: vec!["west".into(), "north".into()],
        roles: vec![],
        scopes: vec![],
        scope: None,
    };
    let g = |v| Grant::parse_json(&v).unwrap();
    let acl = bicraft_auth::Acl {
        grants: vec![
            g(
                json!({"subject": "group:west", "workspaces": "*", "access": "reader", "model_roles": ["West"]}),
            ),
            g(
                json!({"subject": "group:north", "workspaces": ["a"], "access": "reader", "model_roles": ["north", "WEST"]}),
            ),
            // a grant without roles never lifts the roles another grant names
            g(json!({"subject": "*", "workspaces": "*", "access": "reader"})),
            g(json!({"subject": "email:ana@example.com", "workspaces": ["ed"], "access": "editor"})),
        ],
    };
    assert_eq!(acl.model_roles(&id, "a"), ["West", "north"]);
    assert_eq!(acl.model_roles(&id, "b"), ["West"]);
    // an editor is not held by roles
    assert_eq!(acl.access(&id, "ed"), Some(Access::Editor));
    assert!(acl.model_roles(&id, "ed").is_empty());
    let other = Identity {
        groups: vec![],
        ..id.clone()
    };
    assert!(acl.model_roles(&other, "a").is_empty());
    assert_eq!(id.user_name(), "ana@example.com");
    assert_eq!(Identity { email: None, ..id }.user_name(), "ana");
    for (bad, why) in [
        (
            json!({"subject": "*", "workspaces": "*", "access": "editor", "model_roles": ["x"]}),
            "reader grants",
        ),
        (
            json!({"subject": "*", "workspaces": "*", "model_roles": ["x"]}),
            "reader grants",
        ),
        (
            json!({"subject": "*", "workspaces": "*", "access": "reader", "model_roles": []}),
            "1 to",
        ),
        (
            json!({"subject": "*", "workspaces": "*", "access": "reader", "model_roles": "x"}),
            "list",
        ),
        (
            json!({"subject": "*", "workspaces": "*", "access": "reader", "model_roles": [" "]}),
            "characters",
        ),
    ] {
        let e = Grant::parse_json(&bad).unwrap_err();
        assert!(e.contains(why), "{bad}: {e}");
    }
}

#[test]
fn configuration_errors() {
    // no mode, no grant
    assert!(
        Authenticator::new(AuthConfig::default())
            .unwrap_err()
            .contains("no authentication")
    );
    let tokens_only = |acl| AuthConfig {
        tokens: tokens::parse(&json!([entry_json("ci", &"0".repeat(64), &[], &[])])).unwrap(),
        acl,
        ..AuthConfig::default()
    };
    assert!(
        Authenticator::new(tokens_only(grants(&[])))
            .unwrap_err()
            .contains("no ACL grant")
    );
    let mut c = tokens_only(grants(&["*=*"]));
    c.public_url = Some("https://bi.example.com/mcp".into());
    assert!(Authenticator::new(c).unwrap_err().contains("no path"));
    // http issuers only on loopback
    let mut c = tokens_only(grants(&["*=*"]));
    c.issuers.push(IssuerConfig::new("http://idp.example.com"));
    assert!(Authenticator::new(c).unwrap_err().contains("https"));
    // a proxy needs trusted addresses and sane header names
    let mut c = tokens_only(grants(&["*=*"]));
    c.proxy = Some(ProxyConfig::new(vec![]));
    assert!(Authenticator::new(c).is_err());
    let mut c = tokens_only(grants(&["*=*"]));
    let mut p = ProxyConfig::new(vec![Cidr::parse("10.0.0.1").unwrap()]);
    p.user_header = "Authorization".into();
    c.proxy = Some(p);
    assert!(Authenticator::new(c).is_err());
}

#[test]
fn challenges_follow_rfc_6750_and_9728() {
    let mut c = AuthConfig {
        public_url: Some("https://bi.example.com".into()),
        scopes_supported: vec!["bicraft".into()],
        acl: grants(&["*=*"]),
        ..AuthConfig::default()
    };
    c.issuers
        .push(IssuerConfig::new("https://login.example.com/tenant/v2.0"));
    let a = Authenticator::new(c).unwrap();
    let md = "https://bi.example.com/.well-known/oauth-protected-resource/w/a/mcp";
    assert_eq!(
        a.challenge(&Denial::Missing, Some(md)),
        (
            401,
            format!("Bearer resource_metadata=\"{md}\", scope=\"bicraft\"")
        )
    );
    assert_eq!(
        a.challenge(&Denial::InvalidToken("token expired"), Some(md)),
        (
            401,
            format!(
                "Bearer resource_metadata=\"{md}\", error=\"invalid_token\", error_description=\"token expired\", scope=\"bicraft\""
            )
        )
    );
    let (status, h) = a.challenge(
        &Denial::InsufficientScope(vec!["bicraft".into(), "x".into()]),
        Some(md),
    );
    assert_eq!(status, 403);
    assert!(h.starts_with(&format!(
        "Bearer resource_metadata=\"{md}\", error=\"insufficient_scope\", scope=\"bicraft x\""
    )));
    assert_eq!(
        a.challenge(
            &Denial::InvalidRequest("malformed Authorization header"),
            Some(md)
        )
        .0,
        400
    );
    let doc = a.resource_metadata("https://bi.example.com/w/a/mcp").unwrap();
    assert_eq!(doc["resource"], "https://bi.example.com/w/a/mcp");
    assert_eq!(
        doc["authorization_servers"],
        json!(["https://login.example.com/tenant/v2.0"])
    );
    assert_eq!(doc["scopes_supported"], json!(["bicraft"]));
    assert_eq!(doc["bearer_methods_supported"], json!(["header"]));
    // without OIDC: a plain realm, no metadata
    let t = Authenticator::new(AuthConfig {
        tokens: tokens::parse(&json!([entry_json("ci", &"0".repeat(64), &[], &[])])).unwrap(),
        acl: grants(&["*=*"]),
        ..AuthConfig::default()
    })
    .unwrap();
    assert_eq!(
        t.challenge(&Denial::Missing, Some(md)),
        (401, "Bearer realm=\"bicraft\"".into())
    );
    assert!(t.resource_metadata("https://x").is_none());
}

#[test]
fn configuration_file() {
    let dir = TempDir::new("auth-config");
    let token = tokens::generate().unwrap();
    let tokens_doc =
        json!({"tokens": [entry_json("ci", &tokens::hash_token(&token).unwrap(), &["agent".into()], &[])]});
    std::fs::write(dir.path().join("tokens.json"), tokens_doc.to_string()).unwrap();
    std::fs::write(dir.path().join("hs.key"), "0123456789abcdef0123456789abcdef\n").unwrap();
    let doc = json!({
        "public_url": "https://bi.example.com",
        "oidc": [
            {"issuer": "https://login.microsoftonline.com/tid/v2.0", "audiences": ["api://bicraft"],
             "subject_claim": "oid", "email_claim": "preferred_username", "roles_claim": "roles",
             "role_map": {"BIcraft.Editor": ["editor"]}, "required_scopes": ["bicraft.use"],
             "required_claims": {"tid": "tid"}},
            {"issuer": "http://127.0.0.1:8080/realms/bi", "roles_claim": "realm_access.roles",
             "groups_claim": null, "algorithms": ["HS256"], "hmac_secret_file": "hs.key", "advertise": false}
        ],
        "proxy": {"trusted": ["10.0.0.0/8"], "user_header": "Remote-User", "groups_header": "Remote-Groups",
                  "email_header": null},
        "tokens_file": "tokens.json",
        "acl": [{"subject": "role:editor", "workspaces": "*"}, {"subject": "token:ci", "workspaces": ["sales"]}]
    });
    let path = dir.path().join("auth.json");
    std::fs::write(&path, doc.to_string()).unwrap();
    let c = AuthConfig::from_file(&path).unwrap();
    assert_eq!(c.issuers.len(), 2);
    assert_eq!(c.issuers[0].subject_claim, "oid");
    assert_eq!(c.issuers[1].groups_claim, None);
    assert_eq!(c.issuers[1].hmac_secret.as_ref().unwrap().0.len(), 32);
    assert_eq!(c.proxy.as_ref().unwrap().email_header, None);
    assert_eq!(c.tokens.len(), 1);
    assert_eq!(c.acl.grants.len(), 2);
    let a = Authenticator::new(c).unwrap();
    assert!(a.summary().contains("1 API token(s)"));
    assert!(!a.summary().contains(&token));
    // only advertised issuers are listed in the metadata
    assert_eq!(
        a.resource_metadata("https://bi.example.com").unwrap()["authorization_servers"],
        json!(["https://login.microsoftonline.com/tid/v2.0"])
    );
    let id = run(
        &a,
        "203.0.113.1",
        &[("Authorization", &format!("Bearer {token}"))],
    )
    .unwrap();
    assert_eq!(id.roles, ["agent"]);
    // unknown fields are errors (a typo in a security setting must not pass silently)
    for bad in [
        json!({"oidc": [{"issuer": "https://x.example", "audience": "a"}]}),
        json!({"acls": []}),
        json!({"proxy": {"trusted": ["10.0.0.1"], "user": "x"}}),
        json!({"oidc": [{"issuer": "https://x.example", "algorithms": ["none"]}]}),
    ] {
        let mut c = AuthConfig::default();
        assert!(c.merge_json(&bad, dir.path()).is_err(), "{bad}");
    }
}

#[test]
fn owner_grants_rank_above_editors() {
    let owner =
        Grant::parse_json(&json!({"subject": "group:leads", "workspaces": "*", "access": "owner"})).unwrap();
    assert_eq!(owner.access, Access::Owner);
    assert!(Access::Owner > Access::Editor && Access::Editor > Access::Reader);
    let mut acl = grants(&["group:bi=*"]);
    acl.grants.push(owner);
    acl.grants
        .push(Grant::parse_text_as("group:leads=sales", Access::Reader).unwrap());
    let lead = Identity {
        source: Source::Proxy,
        subject: "lea".into(),
        email: None,
        groups: vec!["bi".into(), "leads".into()],
        roles: Vec::new(),
        scopes: Vec::new(),
        scope: None,
    };
    // the highest matching grant wins, whatever the order
    assert_eq!(acl.access(&lead, "sales"), Some(Access::Owner));
}

#[test]
fn tokens_files_are_read_again_when_they_change() {
    let dir = TempDir::new("auth-reload");
    let file = dir.path().join("tokens.json");
    let write = |entries: &[(&str, &str)]| {
        let list: Vec<_> = entries
            .iter()
            .map(|(name, t)| entry_json(name, &tokens::hash_token(t).unwrap(), &[], &[]))
            .collect();
        std::fs::write(&file, json!({ "tokens": list }).to_string()).unwrap();
    };
    let (old, new, fixed) = (
        tokens::generate().unwrap(),
        tokens::generate().unwrap(),
        tokens::generate().unwrap(),
    );
    write(&[("ci", &old)]);
    let mut c = AuthConfig {
        acl: grants(&["*=*"]),
        ..AuthConfig::default()
    };
    // a token of the configuration itself stays whatever the file says
    c.add_tokens(
        tokens::parse(&json!([entry_json(
            "fixed",
            &tokens::hash_token(&fixed).unwrap(),
            &[],
            &[]
        )]))
        .unwrap(),
    )
    .unwrap();
    c.add_tokens_file(&file).unwrap();
    let a = Authenticator::new(c).unwrap();
    assert!(a.has_tokens_files());
    let who =
        |t: &str| run(&a, "198.51.100.1", &[("Authorization", &format!("Bearer {t}"))]).map(|i| i.subject);
    assert_eq!(who(&old).as_deref(), Ok("ci"));
    assert_eq!(a.reload_tokens(), Ok(None), "nothing changed");
    // rotation: the new entry replaces the old one without a restart
    write(&[("ci-2", &new)]);
    assert_eq!(a.reload_tokens(), Ok(Some(2)));
    assert_eq!(who(&new).as_deref(), Ok("ci-2"));
    assert_eq!(who(&old), Err(Denial::InvalidToken("unknown token")));
    assert_eq!(who(&fixed).as_deref(), Ok("fixed"));
    // a broken file keeps the tokens in use, and is reported once
    std::fs::write(&file, "{\"tokens\": [").unwrap();
    assert!(a.reload_tokens().unwrap_err().contains("not JSON"));
    assert_eq!(a.reload_tokens(), Ok(None));
    assert_eq!(who(&new).as_deref(), Ok("ci-2"));
    write(&[("ci-2", &new), ("fixed", &old)]);
    assert!(a.reload_tokens().unwrap_err().contains("twice"));
    assert_eq!(who(&old), Err(Denial::InvalidToken("unknown token")));
    std::fs::remove_file(&file).unwrap();
    assert!(a.reload_tokens().is_err());
    assert_eq!(a.reload_tokens(), Ok(None));
    assert_eq!(who(&new).as_deref(), Ok("ci-2"));
}

/// A loopback introspection endpoint (RFC 7662): `good` is active, `gone` is not, `foreign` is
/// active for another audience, `bound` is active and bound to the certificate whose thumbprint
/// is [`BOUND_X5T`], anything else gets a 500. It records the Basic credentials and
/// counts the calls.
fn introspection_endpoint() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/introspect", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = std::sync::Arc::clone(&seen);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            let (mut length, mut basic) = (0usize, String::new());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
                if lower.starts_with("authorization:") {
                    basic = line["authorization:".len()..].trim().to_string();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            log.lock().unwrap().push(basic);
            let exp = tokens_now() + 600;
            let (status, answer) = if body.contains("token=good&") {
                (
                    "200 OK",
                    json!({"active": true, "sub": "u-1", "aud": "bicraft", "exp": exp,
                                  "scope": "bicraft.use", "groups": ["bi"]}),
                )
            } else if body.contains("token=bound&") {
                (
                    "200 OK",
                    json!({"active": true, "sub": "u-3", "aud": "bicraft", "exp": exp,
                           "scope": "bicraft.use", "groups": ["bi"], "cnf": {"x5t#S256": BOUND_X5T}}),
                )
            } else if body.contains("token=gone&") {
                ("200 OK", json!({"active": false}))
            } else if body.contains("token=foreign&") {
                (
                    "200 OK",
                    json!({"active": true, "sub": "u-2", "aud": "someone-else", "exp": exp}),
                )
            } else {
                ("500 Internal Server Error", json!({}))
            };
            let text = answer.to_string();
            let _ = write!(
                conn,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (url, seen)
}

/// The thumbprint the introspection endpoint's `bound` token is bound to: 32 bytes of 7.
const BOUND_X5T: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";

fn tokens_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[test]
fn opaque_tokens_are_introspected() {
    let (endpoint, seen) = introspection_endpoint();
    let dir = TempDir::new("auth-introspect");
    std::fs::write(dir.path().join("client.secret"), "s3cr+t value\n").unwrap();
    let issuer = "http://127.0.0.1:9/realms/bi";
    let doc = json!({
        "oidc": [{"issuer": issuer, "audiences": ["bicraft"], "required_scopes": ["bicraft.use"],
                  "introspection": {"endpoint": endpoint, "client_id": "bicraft-rs",
                                    "client_secret_file": "client.secret", "cache_secs": 30}}],
        "acl": [{"subject": "group:bi", "workspaces": "*"}]
    });
    let path = dir.path().join("auth.json");
    std::fs::write(&path, doc.to_string()).unwrap();
    let c = AuthConfig::from_file(&path).unwrap();
    assert!(
        !format!("{c:?}").contains("s3cr+t"),
        "the secret is never printed"
    );
    let a = Authenticator::new(c).unwrap();
    assert!(
        a.prefetch().is_empty(),
        "an introspecting issuer needs no keys at start"
    );
    let bearer = |t: &str| run(&a, "198.51.100.1", &[("Authorization", &format!("Bearer {t}"))]);
    let id = bearer("good").unwrap();
    assert_eq!(
        id.source,
        Source::Oidc {
            issuer: issuer.into()
        }
    );
    assert_eq!(
        (id.subject.as_str(), id.groups.as_slice()),
        ("u-1", ["bi".to_string()].as_slice())
    );
    assert_eq!(a.access(&id, "sales"), Some(Access::Editor));
    // client_secret_basic: id and secret form-encoded, then base64
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls, ["Basic YmljcmFmdC1yczpzM2NyJTJCdCUyMHZhbHVl"]);
    // a second use within cache_secs asks nothing
    assert_eq!(bearer("good").unwrap().subject, "u-1");
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(bearer("gone"), Err(Denial::InvalidToken("token not active")));
    assert_eq!(
        bearer("foreign"),
        Err(Denial::InvalidToken("token not issued for this resource"))
    );
    assert_eq!(
        bearer("broken"),
        Err(Denial::InvalidToken("token introspection failed"))
    );
    // a failed call is not cached: it is asked again
    let before = seen.lock().unwrap().len();
    assert!(bearer("broken").is_err());
    assert_eq!(seen.lock().unwrap().len(), before + 1);
    // the secret comes from a file or a variable only
    for bad in [
        json!({"endpoint": endpoint, "client_id": "x", "client_secret": "inline"}),
        json!({"endpoint": endpoint, "client_id": "x"}),
        json!({"endpoint": "http://idp.example.com/i", "client_id": "x", "client_secret_file": "client.secret"}),
        json!({"endpoint": endpoint, "client_id": "x", "client_secret_file": "client.secret", "cache_secs": 3600}),
        json!({"endpoint": endpoint, "client_id": "x", "client_secret_file": "client.secret", "jwt": "yes"}),
    ] {
        let doc = json!({"oidc": [{"issuer": issuer, "introspection": bad}], "acl": [{"subject": "*", "workspaces": "*"}]});
        std::fs::write(&path, doc.to_string()).unwrap();
        let r = AuthConfig::from_file(&path).and_then(Authenticator::new);
        assert!(r.is_err(), "{bad}");
    }
}

#[test]
fn introspected_tokens_honour_their_certificate_binding() {
    let (endpoint, seen) = introspection_endpoint();
    let dir = TempDir::new("auth-introspect-bound");
    std::fs::write(dir.path().join("client.secret"), "secret").unwrap();
    let doc = json!({
        "oidc": [{"issuer": "http://127.0.0.1:9/realms/bi", "audiences": ["bicraft"],
                  "introspection": {"endpoint": endpoint, "client_id": "bicraft-rs",
                                    "client_secret_file": "client.secret", "cache_secs": 30}}],
        "proxy": {"trusted": ["10.0.0.0/8"]},
        "acl": [{"subject": "group:bi", "workspaces": "*"}]
    });
    let mut c = AuthConfig::default();
    c.merge_json(&doc, dir.path()).unwrap();
    let a = Authenticator::new(c).unwrap();
    let call = |peer: &str, token: &str, cert: Option<&str>| {
        let auth = format!("Bearer {token}");
        let mut h = vec![("Authorization", auth.as_str())];
        h.extend(cert.map(|c| ("X-Client-Cert-S256", c)));
        run(&a, peer, &h)
    };
    assert_eq!(call("10.0.0.5", "bound", Some(BOUND_X5T)).unwrap().subject, "u-3");
    assert_eq!(seen.lock().unwrap().len(), 1);
    // the cached answer is checked again on each use: another certificate, none, or the header
    // from an untrusted address are refused without asking the endpoint
    let other = "CAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg";
    assert_eq!(
        call("10.0.0.5", "bound", Some(other)),
        Err(Denial::InvalidToken("token bound to another client certificate"))
    );
    assert_eq!(
        call("10.0.0.5", "bound", None),
        Err(Denial::InvalidToken("token needs a client certificate"))
    );
    assert_eq!(
        call("192.0.2.1", "bound", Some(BOUND_X5T)),
        Err(Denial::InvalidToken("token needs a client certificate"))
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
    // an unbound answer still passes without a certificate
    assert_eq!(call("192.0.2.1", "good", None).unwrap().subject, "u-1");
    // a renamed or disabled header, from the configuration file
    let renamed = json!({"trusted": ["10.0.0.0/8"], "cert_header": "X-Ssl-Client-Sha256"});
    let disabled = json!({"trusted": ["10.0.0.0/8"], "cert_header": null});
    for (proxy, header) in [(renamed, Some("X-Ssl-Client-Sha256")), (disabled, None)] {
        let mut c = AuthConfig::default();
        c.merge_json(&json!({"proxy": proxy}), std::path::Path::new("."))
            .unwrap();
        assert_eq!(c.proxy.unwrap().cert_header.as_deref(), header);
    }
}

/// Behind BIcraft's gateway a reader's roles come from its scope alone, and whatever is missing,
/// for another workspace or at odds with this server's grants closes the workspace.
#[test]
fn a_gateway_scope_opens_a_reader_or_nothing() {
    use bicraft_auth::GatewayScope;
    let auth = |grants: &[(&str, Access)], scope_header: Option<&str>| {
        let mut p = bicraft_auth::ProxyConfig::new(vec![bicraft_auth::Cidr::parse("10.0.0.7").unwrap()]);
        p.scope_header = scope_header.map(str::to_string);
        Authenticator::new(AuthConfig {
            proxy: Some(p),
            acl: bicraft_auth::Acl {
                grants: grants
                    .iter()
                    .map(|(g, a)| Grant::parse_text_as(g, *a).unwrap())
                    .collect(),
            },
            ..AuthConfig::default()
        })
        .unwrap()
    };
    let west = GatewayScope {
        workspace: "a".into(),
        roles: vec!["West".into()],
        user: "ana@example.com".into(),
        custom_data: Some("t7".into()),
    };
    let free = GatewayScope {
        roles: vec![],
        user: String::new(),
        custom_data: None,
        ..west.clone()
    };
    let id = |group: &str, scope: Option<&GatewayScope>| Identity {
        source: Source::Proxy,
        subject: "token:ana".into(),
        email: None,
        groups: vec![group.into()],
        roles: vec![],
        scopes: vec![],
        scope: scope.cloned(),
    };
    let pod = auth(
        &[("group:ed=a", Access::Editor), ("group:rd=a,b", Access::Reader)],
        Some("X-Scope"),
    );
    // a scope with roles is the reader's grant, and says the user and the custom data
    let ana = id("none", Some(&west));
    assert_eq!(pod.access(&ana, "a"), Some(Access::Reader));
    assert_eq!(pod.model_roles(&ana, "a"), ["West"]);
    assert_eq!(pod.custom_data(&ana, "a"), Ok(Some("t7".into())));
    assert_eq!(ana.user_name(), "ana@example.com");
    // a scope without roles adds nothing to the grants
    assert_eq!(pod.access(&id("rd", Some(&free)), "a"), Some(Access::Reader));
    assert_eq!(pod.access(&id("none", Some(&free)), "a"), None);
    assert_eq!(pod.access(&id("ed", None), "a"), Some(Access::Editor));
    for (why, closed, ws) in [
        ("a reader without a scope", id("rd", None), "a"),
        ("another workspace's scope", id("rd", Some(&west)), "b"),
        ("an editor given roles", id("ed", Some(&west)), "a"),
        ("an editor given a reader's scope", id("ed", Some(&free)), "a"),
    ] {
        assert_eq!(pod.access(&closed, ws), None, "{why}");
    }
    // grants of this server's own naming roles: neither set can be chosen
    let own = auth(&[("group:rd=a:East", Access::Reader)], Some("X-Scope"));
    assert_eq!(own.access(&id("rd", Some(&west)), "a"), None);
    // a server that does not read the scope opens nothing to a reader held by roles
    let old = auth(&[("group:rd=a", Access::Reader)], None);
    assert_eq!(old.access(&id("none", None), "a"), None);

    // the header is read from the gateway only, and only beside the identity
    let value = west.encode().unwrap();
    let ask = |peer: &str, user: Option<&'static str>, scope: &str| {
        pod.authenticate(
            peer.parse().unwrap(),
            |n| match n {
                "X-Forwarded-User" => user,
                "X-Scope" => Some(scope),
                _ => None,
            },
            &[],
        )
    };
    assert_eq!(ask("10.0.0.7", Some("ana"), &value).unwrap().scope, Some(west));
    for r in [
        ask("10.0.0.8", Some("ana"), &value),
        ask("10.0.0.7", None, &value),
        ask("10.0.0.7", Some("ana"), "West"),
        ask("10.0.0.7", Some("ana"), ""),
    ] {
        assert!(matches!(r, Err(bicraft_auth::Denial::InvalidRequest(_))), "{r:?}");
    }
    assert!(pod.unique_headers().contains(&"x-scope".to_string()));
}
