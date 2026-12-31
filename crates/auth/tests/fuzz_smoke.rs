//! Fuzz smoke test: what a caller, an identity provider or a settings file hands the server's
//! authentication (embed tokens, JWTs, key sets, access lists, token files, proxy ranges) must be
//! read or refused, never a panic or a hang. The payload of an embed token is signed again after
//! its mutation, so that mutations reach what is read behind the signature. Mirrors the
//! `auth_tokens` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

use bicraft_auth::{acl, b64, embed, jwk, jwt, proxy, scope, signin, tokens};
use serde_json::Value;

const SECRET: &[u8] = b"an embed secret of the fuzz tests, not a real one";
const NOW: u64 = 1_800_000_000;

/// Shared logic with the fuzz target.
fn exercise(key: &embed::EmbedKey, data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = embed::verify_at(key, &text, "ws", NOW);
    let _ = embed::valid_id(&text);
    if let Ok(p) = jwt::parse(&text) {
        let _ = jwt::algorithm(&p, &[jwk::Alg::RS256, jwk::Alg::ES256]);
        let _ = jwt::check_times(&p.claims, NOW as i64, 60);
    }
    let _ = b64::decode(&text);
    let _ = b64::unhex(&text);
    let _ = scope::GatewayScope::decode(&text);
    let _ = signin::decode(&text);
    let _ = signin::pairs(&text);
    let _ = acl::Subject::parse(&text);
    let _ = acl::Grant::parse_text(&text);
    let _ = proxy::Cidr::parse(&text);
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let _ = embed::verify_at(key, &embed::sign_payload(key, &v), "ws", NOW);
    let _ = embed::RevokedIds::from_json(&v, NOW).map(|r| r.to_json());
    let _ = acl::Grant::parse_json(&v);
    let _ = tokens::parse(&v);
    for k in jwk::parse_set(&v) {
        for alg in [jwk::Alg::RS256, jwk::Alg::ES256] {
            if k.fits(alg) {
                let _ = k.verify(alg, b"message", &[1; 64]);
            }
        }
    }
    if let Some(claims) = v.as_object() {
        let _ = jwt::audiences(claims);
        let _ = jwt::scopes(claims);
        let _ = jwt::claim_strings(claims, "a.b", true);
        let _ = jwt::check_times(claims, NOW as i64, 60);
    }
}

#[test]
fn auth_tokens() {
    let key = embed::EmbedKey::new(SECRET).unwrap();
    let payload = serde_json::json!({
        "v": 1, "ws": "ws", "file": "Sales/Report.pbix", "access": "reader", "iat": NOW - 10, "exp": NOW + 600,
        "roles": ["Readers"], "user": "someone@example.com", "custom_data": "x", "export": [], "jti": "0123456789abcdef0123456789abcdef",
    });
    let n = b64::encode(&[0xC5; 256]);
    let part = |v: &Value| b64::encode(v.to_string().as_bytes());
    let jwt = format!(
        "{}.{}.{}",
        part(&serde_json::json!({"alg": "RS256", "kid": "k", "typ": "JWT"})),
        part(
            &serde_json::json!({"iss": "https://idp.example", "aud": ["a"], "exp": NOW + 5, "nbf": NOW - 5, "scp": "a b", "a": {"b": ["g"]}})
        ),
        b64::encode(&[7; 256])
    );
    let seeds: Vec<Vec<u8>> = vec![
        payload.to_string().into_bytes(),
        embed::sign_payload(&key, &payload).into_bytes(),
        jwt.into_bytes(),
        serde_json::json!({"keys": [
            {"kty": "RSA", "kid": "k", "alg": "RS256", "use": "sig", "n": n, "e": "AQAB"},
            {"kty": "EC", "crv": "P-256", "kid": "e", "x": b64::encode(&[1; 32]), "y": b64::encode(&[2; 32])},
        ]})
        .to_string()
        .into_bytes(),
        serde_json::json!({"tokens": [{"name": "ci", "sha256": "ab".repeat(32), "roles": ["r"], "groups": []}]})
            .to_string()
            .into_bytes(),
        b"group:Sales=editor".to_vec(),
        b"10.0.0.0/8".to_vec(),
        b"code=a%20b&state=%C3%A9&x".to_vec(),
    ];
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"."[..],
        b"bce_",
        b"=",
        b"%",
        b"-",
        b"_",
        b"18446744073709551615",
        b"/129",
        b"::",
    ]);
    smoke::run("auth_tokens", &seeds, &dict, 30_000, |d| exercise(&key, d));
}
