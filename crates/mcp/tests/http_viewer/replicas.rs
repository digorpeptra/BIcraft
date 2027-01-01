//! Replicas of a server that share `--viewer-logins-dir`: who signed in at one is known at the others,
//! and who signed out too (docs/dev/auth.md, "Logins kept across restarts"; G162).

use super::*;
use rights::{Stream, login_link};

const PAGE: &str = "/w/a/view/?ui=html";

/// Two servers of the same files and one folder of logins.
fn two(t: &Tokens, dir: &TempDir, keep: &TempDir) -> (HttpServer, HttpServer) {
    let kept = || {
        let mut auth = auth(t, false);
        auth.acl
            .grants
            .push(Grant::parse_text_as("token:ed=a", Access::Owner).unwrap());
        HttpConfig {
            auth: Some(Arc::new(Authenticator::new(auth).unwrap())),
            logins_dir: Some(keep.path().to_path_buf()),
            ..HttpConfig::default()
        }
    };
    (start(dir, kept()), start(dir, kept()))
}

fn opens(a: SocketAddr, who: &str) -> u16 {
    request(a, "GET", PAGE, who, b"").status
}

/// Within a few seconds, as the other replica looks once a second.
fn ends(a: SocketAddr, who: &str) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed().as_secs() < 15 {
        if opens(a, who) == 401 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn a_login_made_at_one_replica_is_good_at_the_other_and_ends_at_both() {
    let t = tokens();
    let (dir, keep) = (workspace("replicas-logins"), TempDir::new("replicas-logins-keep"));
    let (first, second) = two(&t, &dir, &keep);
    let (one, two) = (first.addr(), second.addr());
    let reader = bearer(&t.reader);
    // the link is asked at one, the browser sent to the other: once
    let link = login_link(one, &reader);
    let r = request(two, "GET", &link, "", b"");
    assert_eq!(r.status, 303, "{}", r.text());
    let set = r.header("set-cookie").unwrap();
    let cookie = format!("Cookie: {}\r\n", set.split(';').next().unwrap());
    for a in [one, two] {
        assert_eq!(
            request(a, "GET", &link, "", b"").status,
            404,
            "a link opened twice"
        );
        assert_eq!(opens(a, &cookie), 200);
    }
    // each keeps what the other wrote
    let (at_one, at_two) = (login_cookie(one, &reader), login_cookie(two, &reader));
    for a in [one, two] {
        for who in [&cookie, &at_one, &at_two] {
            assert_eq!(opens(a, who), 200);
        }
    }
    // a sign-out at one ends the page left open at the other
    let mut open = Stream::open(two, &cookie, "events", &page(two, &cookie).vid);
    let p = page(one, &cookie);
    assert_eq!(logout(one, &cookie, &p, b"").json()["ended"], 1);
    assert!(open.ends_within(15), "the stream outlives the sign-out");
    assert_eq!(opens(two, &cookie), 401);
    assert_eq!((opens(two, &at_one), opens(one, &at_two)), (200, 200));
    // and it stays ended when both start again
    drop((first, second));
    let (first, second) = self::two(&t, &dir, &keep);
    for a in [first.addr(), second.addr()] {
        assert_eq!(opens(a, &cookie), 401);
        assert_eq!((opens(a, &at_one), opens(a, &at_two)), (200, 200));
    }
}

#[test]
fn an_owner_ends_the_logins_and_the_links_of_every_replica() {
    let t = tokens();
    let (dir, keep) = (workspace("replicas-all"), TempDir::new("replicas-all-keep"));
    let (first, second) = two(&t, &dir, &keep);
    let (one, two) = (first.addr(), second.addr());
    let reader = bearer(&t.reader);
    let (cookie, link) = (login_cookie(two, &reader), login_link(two, &reader));
    let ed = bearer(&t.editor);
    let p = page(one, &ed);
    let r = logout(one, &ed, &p, br#"{"all": true}"#);
    assert_eq!(r.json()["ended"], 1, "{}", r.text());
    assert!(ends(two, &cookie));
    assert_eq!(request(two, "GET", &link, "", b"").status, 404);
}

/// Replicas that write at the same moment lose none of each other's logins.
#[test]
fn logins_begun_at_the_same_moment_are_all_kept() {
    let t = tokens();
    let (dir, keep) = (workspace("replicas-race"), TempDir::new("replicas-race-keep"));
    let (first, second) = two(&t, &dir, &keep);
    let (one, two) = (first.addr(), second.addr());
    let reader = bearer(&t.reader);
    let cookies: Vec<String> = std::thread::scope(|s| {
        let made: Vec<_> = [one, two, one, two]
            .into_iter()
            .map(|a| {
                let reader = &reader;
                s.spawn(move || (0..4).map(|_| login_cookie(a, reader)).collect::<Vec<_>>())
            })
            .collect();
        made.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    for a in [one, two] {
        for c in &cookies {
            assert_eq!(opens(a, c), 200);
        }
    }
}
