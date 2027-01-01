//! A sign-out at the identity provider ends the browser logins made with its tokens (OpenID Connect
//! Back-Channel Logout; docs/dev/auth.md, "A sign-out at the provider"; G435).

use super::*;
use crate::idp::{Idp, Key, now};
use bicraft_auth::IssuerConfig;

const LOGOUT: &str = "/oidc/backchannel-logout";

fn served(idp: &Idp, clients: &[&str], logins: Option<&TempDir>) -> HttpConfig {
    let mut issuer = IssuerConfig::new(idp.issuer.clone());
    issuer.audiences = vec!["bicraft".into()];
    issuer.logout_clients = clients.iter().map(|c| c.to_string()).collect();
    let mut c = AuthConfig {
        issuers: vec![issuer],
        ..AuthConfig::default()
    };
    c.acl
        .grants
        .push(Grant::parse_text_as("group:bi-team=a", Access::Reader).unwrap());
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        logins_dir: logins.map(|d| d.path().to_path_buf()),
        ..HttpConfig::default()
    }
}

/// An access token of the session `sid`.
fn access(idp: &Idp, key: &Key, sid: &str) -> String {
    let mut c = idp.claims("bicraft");
    c["sid"] = json!(sid);
    bearer(&key.token(&c))
}

fn send_logout(a: SocketAddr, idp: &Idp, key: &Key, sid: &str) -> Response {
    let claims = json!({"iss": idp.issuer, "aud": "app", "iat": now(), "exp": now() + 60, "jti": "j",
        "sub": "user-1", "sid": sid,
        "events": {"http://schemas.openid.net/event/backchannel-logout": {}}});
    let body = format!("logout_token={}", key.token(&claims));
    let form = "Content-Type: application/x-www-form-urlencoded\r\n";
    request(a, "POST", LOGOUT, form, body.as_bytes())
}

#[test]
fn a_sign_out_at_the_provider_ends_the_viewers_logins_of_that_session() {
    let (key, forger) = (Key::ec("k"), Key::ec("k"));
    let idp = Idp::start(&[&key]);
    let dir = workspace("signed-out");
    let kept = TempDir::new("signed-out-logins");
    let server = start(&dir, served(&idp, &["app"], Some(&kept)));
    let a = server.addr();
    let (one, two) = (access(&idp, &key, "s1"), access(&idp, &key, "s2"));
    let (gone, stays) = (login_cookie(a, &one), login_cookie(a, &two));
    let link = rights::login_link(a, &one);
    let (p, q) = (page(a, &gone), page(a, &stays));
    let mut ends = rights::Stream::open(a, &gone, "events", &p.vid);
    let mut lasts = rights::Stream::open(a, &stays, "events", &q.vid);
    let opens = |who: &str| request(a, "GET", "/w/a/view/?ui=html", who, b"").status;

    // a forged one ends nothing
    let r = send_logout(a, &idp, &forger, "s1");
    assert_eq!((r.status, opens(&gone)), (400, 200), "{}", r.text());
    assert_eq!(request(a, "GET", LOGOUT, "", b"").status, 405);

    let r = send_logout(a, &idp, &key, "s1");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert!(ends.ends_within(15), "the stream outlives the session");
    assert!(!lasts.ends_within(1), "another session's stream ended");
    assert_eq!((opens(&gone), opens(&stays)), (401, 200));
    // nor does the session's token, still in its time, open a new one
    assert_eq!(
        request(a, "GET", &link, "", b"").status,
        404,
        "a link asked before"
    );
    assert_eq!(request(a, "POST", "/w/a/view/login", &one, b"").status, 401);

    // a restart takes back the other session's login, which still ends with it
    drop(server);
    let server = start(&dir, served(&idp, &["app"], Some(&kept)));
    let a = server.addr();
    let opens = |who: &str| request(a, "GET", "/w/a/view/?ui=html", who, b"").status;
    assert_eq!((opens(&gone), opens(&stays)), (401, 200));
    assert_eq!(send_logout(a, &idp, &key, "s2").status, 200);
    assert_eq!(opens(&stays), 401);
}

/// The provider tells one process. A restart does not forget the session, and the replica that has the
/// same folder hears of it: neither takes its access token again.
#[test]
fn a_session_that_ended_stays_ended_after_a_restart_and_at_the_other_replica() {
    let key = Key::ec("k");
    let idp = Idp::start(&[&key]);
    let dir = workspace("signed-out-replicas");
    let kept = TempDir::new("signed-out-replicas-logins");
    let one = start(&dir, served(&idp, &["app"], Some(&kept)));
    let two = start(&dir, served(&idp, &["app"], Some(&kept)));
    let (gone, stays) = (access(&idp, &key, "s1"), access(&idp, &key, "s2"));
    let asks = |a: SocketAddr, who: &str| request(a, "GET", "/w/a/view/?ui=html", who, b"").status;
    let cookie = login_cookie(two.addr(), &gone);
    let mut open = rights::Stream::open(two.addr(), &cookie, "events", &page(two.addr(), &cookie).vid);
    assert_eq!(asks(two.addr(), &gone), 200);

    assert_eq!(send_logout(one.addr(), &idp, &key, "s1").status, 200);
    assert!(open.ends_within(15), "the other replica's stream goes on");
    assert_eq!((asks(two.addr(), &cookie), asks(two.addr(), &gone)), (401, 401));
    assert_eq!(asks(two.addr(), &stays), 200, "another session");
    // a second one told to the other replica: neither forgets the first
    let third = access(&idp, &key, "s3");
    assert_eq!(send_logout(two.addr(), &idp, &key, "s3").status, 200);

    drop((one, two));
    let again = start(&dir, served(&idp, &["app"], Some(&kept)));
    let a = again.addr();
    assert_eq!(
        (asks(a, &gone), asks(a, &third), asks(a, &stays)),
        (401, 401, 200)
    );
}

#[test]
fn a_server_that_takes_no_logout_has_no_route_for_it() {
    let key = Key::ec("k");
    let idp = Idp::start(&[&key]);
    let dir = workspace("signed-out-off");
    let server = start(&dir, served(&idp, &[], None));
    assert_eq!(send_logout(server.addr(), &idp, &key, "s1").status, 404);
}
