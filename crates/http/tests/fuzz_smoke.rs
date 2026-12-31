//! Fuzz smoke test: mutated OCSP answers, client certificates and issuer certificates, checked
//! together as the server checks a responder's answer, must give a status or an error, never a
//! panic, a hang or an unbounded allocation. The seeds are signed answers of a test PKI made at
//! run time (testsupport/ocsp_pki.rs): good, revoked, unknown, from a delegated responder, with a
//! nonce. Mirrors the `ocsp_answer` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/ocsp_pki.rs"]
mod ocsp_pki;

use ocsp_pki::{Answer, Key, Spec, Status, answer};

/// The nonce of the request the answers are checked against, and the time of the check
/// (2026-12-13): the same in the fuzz target.
const NONCE: &[u8] = b"bicraft fuzz ocsp";
const NOW: i64 = 1_797_120_000;

/// The answer, the client certificate and its issuer, as three frames. Shared logic with the
/// fuzz target.
fn exercise(data: &[u8]) {
    let f = smoke::frames(data, 3);
    let _ = bicraft_http::check_answer(f[0], f[1], f[2], NONCE, NOW);
}

fn seeds() -> Vec<Vec<u8>> {
    let (ca, ca_der) = ocsp_pki::ca();
    let key = Key::new();
    let leaf = ocsp_pki::cert(&Spec::client(
        7,
        "client",
        &key,
        &ca,
        Some("http://127.0.0.1:9/ocsp"),
    ));
    let delegate = Key::new();
    let responder = ocsp_pki::cert(&Spec {
        subject: "bicraft ocsp test responder",
        usages: &[ocsp_pki::KP_OCSP_SIGNING],
        ..Spec::client(8, "", &delegate, &ca, None)
    });
    let mut answers = vec![
        answer(&Answer::by_ca(Status::Good, 7, &ca)),
        answer(&Answer::by_ca(Status::Revoked, 7, &ca)),
        answer(&Answer::by_ca(Status::Unknown, 7, &ca)),
    ];
    let mut a = Answer::by_ca(Status::Good, 7, &ca);
    a.nonce = Some(NONCE);
    a.next_update = None;
    answers.push(answer(&a));
    let mut a = Answer::by_ca(Status::Good, 7, &ca);
    a.responder = "bicraft ocsp test responder";
    a.signer = &delegate;
    a.certs = vec![responder];
    answers.push(answer(&a));
    answers
        .iter()
        .map(|a| smoke::frame(&[a, &leaf, &ca_der]))
        .collect()
}

#[test]
fn the_seeds_check_out() {
    let want = [
        bicraft_http::CertStatus::Good,
        bicraft_http::CertStatus::Revoked,
        bicraft_http::CertStatus::Unknown,
        bicraft_http::CertStatus::Good,
        bicraft_http::CertStatus::Good,
    ];
    for (seed, want) in seeds().iter().zip(want) {
        let f = smoke::frames(seed, 3);
        assert_eq!(bicraft_http::check_answer(f[0], f[1], f[2], NONCE, NOW), Ok(want));
    }
}

#[test]
fn ocsp_answer() {
    let dict: &[&[u8]] = &[
        b"\x30\x84\xff\xff\xff\xff",
        b"\x30\x80",
        b"\x02\x01\x00",
        b"\x80\x00",
        b"\xa1\x00",
        b"\x82\x00",
        b"\x18\x0f99991231235959Z",
        b"\x17\x0d491231235959Z",
        b"\x1f\x81",
        b"\x06\x09\x2b\x06\x01\x05\x05\x07\x30\x01\x02",
    ];
    smoke::run("ocsp_answer", &seeds(), dict, 20000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
