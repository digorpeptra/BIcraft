//! Signing in to Snowflake with a key pair, as services do (Snowflake's documentation: *Key-pair authentication and
//! key-pair rotation*; *Authenticating to the server*, "Using key-pair authentication", of the SQL API): a JSON Web
//! Token that says the account and the user, signed RS256 with the user's private key.
//!
//! Role: authenticate connector token
//!
//! The key stays in memory as the signature's library holds it, and no message, log or `Debug` text shows it. A
//! token is made for an hour at most and made again before its end.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::encoding::{AsDer, PublicKeyX509Der};
use aws_lc_rs::signature::{KeyPair as _, RSA_PKCS1_SHA256};
use aws_lc_rs::{digest, rand, rsa};
use bicraft_env::encode::{base64, unbase64};
use serde_json::json;

/// Largest key file read.
const MAX_FILE: u64 = 64 * 1024;
/// Longest user name.
const MAX_USER: usize = 255;
/// How long a token says it holds (Snowflake takes an hour at most), and how long it is used.
const HOLDS: Duration = Duration::from_secs(59 * 60);
const USED: Duration = Duration::from_secs(50 * 60);

/// A user and their private key.
#[derive(Clone)]
pub(crate) struct KeyPair(Arc<Inner>);

struct Inner {
    user: String,
    key: rsa::KeyPair,
    /// `SHA256:` and the digest of the public key, by which Snowflake knows it.
    fingerprint: String,
    /// The last token made, for which account and when.
    made: Mutex<Option<(String, SystemTime, String)>>,
}

impl KeyPair {
    /// `user` with the private key of `pem` (`BEGIN PRIVATE KEY` or `BEGIN RSA PRIVATE KEY`).
    pub(crate) fn new(user: &str, pem: &str) -> Result<Self, String> {
        let user = user.trim();
        if user.is_empty() || user.len() > MAX_USER || user.chars().any(char::is_control) {
            return Err(format!(
                "the Snowflake user of a key must be a name of 1 to {MAX_USER} bytes"
            ));
        }
        let key = read(pem)?;
        let public: PublicKeyX509Der<'_> = key
            .public_key()
            .as_der()
            .map_err(|_| "the public half of the private key cannot be written".to_string())?;
        let fingerprint = digest::digest(&digest::SHA256, public.as_ref());
        Ok(Self(Arc::new(Inner {
            user: user.to_uppercase(),
            key,
            fingerprint: format!("SHA256:{}", base64(fingerprint.as_ref())),
            made: Mutex::new(None),
        })))
    }

    /// [`KeyPair::new`] with the key in the file at `path`.
    pub(crate) fn from_file(user: &str, path: &Path) -> Result<Self, String> {
        use std::io::Read as _;
        let mut text = String::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX_FILE).read_to_string(&mut text))
            .map_err(|e| format!("the Snowflake private key file cannot be read ({})", e.kind()))?;
        Self::new(user, &text)
    }

    /// The token for the account at `host`.
    pub(crate) fn token(&self, host: &str) -> Result<String, String> {
        self.token_at(host, SystemTime::now())
    }

    fn token_at(&self, host: &str, now: SystemTime) -> Result<String, String> {
        let account = account(host);
        let mut made = self.0.made.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((of, at, token)) = made.as_ref()
            && *of == account
            // (a clock set back makes another)
            && now.duration_since(*at).is_ok_and(|age| age < USED)
        {
            return Ok(token.clone());
        }
        let from = now
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "the computer's clock is before 1970".to_string())?
            .as_secs();
        let Inner {
            user,
            key,
            fingerprint,
            ..
        } = &*self.0;
        let claims = json!({
            "iss": format!("{account}.{user}.{fingerprint}"),
            "sub": format!("{account}.{user}"),
            "iat": from,
            "exp": from.saturating_add(HOLDS.as_secs()),
        });
        let head = json!({"alg": "RS256", "typ": "JWT"});
        let text = format!(
            "{}.{}",
            url64(head.to_string().as_bytes()),
            url64(claims.to_string().as_bytes())
        );
        let mut signature = vec![0u8; key.public_modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &rand::SystemRandom::new(),
            text.as_bytes(),
            &mut signature,
        )
        .map_err(|_| "the Snowflake private key cannot sign".to_string())?;
        let token = format!("{text}.{}", url64(&signature));
        *made = Some((account, now, token.clone()));
        Ok(token)
    }

    /// The user and the key, whatever the token of the moment.
    pub(crate) fn whose(&self) -> String {
        format!("{}.{}", self.0.user, self.0.fingerprint)
    }

    /// The last token made, so that no message shows it.
    pub(crate) fn last(&self) -> Option<String> {
        let made = self.0.made.lock().unwrap_or_else(PoisonError::into_inner);
        made.as_ref().map(|(_, _, token)| token.clone())
    }
}

/// The account as a token names it: in capitals, without the region and the cloud that follow an account's locator,
/// and with a hyphen between an organization and its account.
fn account(host: &str) -> String {
    let name = [".snowflakecomputing.com", ".snowflakecomputing.cn"]
        .iter()
        .find_map(|d| host.strip_suffix(d))
        .unwrap_or(host);
    name.split('.').next().unwrap_or_default().to_ascii_uppercase()
}

fn url64(bytes: &[u8]) -> String {
    base64(bytes)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

/// The RSA key of a PEM text.
fn read(pem: &str) -> Result<rsa::KeyPair, String> {
    let of = |label: &str| {
        let (_, after) = pem.split_once(&format!("-----BEGIN {label}-----"))?;
        let (body, _) = after.split_once(&format!("-----END {label}-----"))?;
        let body: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        unbase64(&body)
    };
    if pem.contains("BEGIN ENCRYPTED PRIVATE KEY") || pem.contains("Proc-Type: 4,ENCRYPTED") {
        return Err(
            "the Snowflake private key is encrypted with a passphrase, which BIcraft does not read: give it a key \
             without one, in a file that only this user can read"
                .into(),
        );
    }
    let key = if let Some(der) = of("PRIVATE KEY") {
        rsa::KeyPair::from_pkcs8(&der)
    } else if let Some(der) = of("RSA PRIVATE KEY") {
        rsa::KeyPair::from_der(&der)
    } else {
        return Err("the file holds no private key in PEM form (BEGIN PRIVATE KEY)".into());
    };
    key.map_err(|_| "the private key is no RSA key of 2048 bits or more that BIcraft reads".into())
}

#[cfg(test)]
pub(crate) mod tests {
    use aws_lc_rs::encoding::Pkcs8V1Der;
    use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
    use serde_json::Value;

    use super::*;

    /// A key made for the test, as `openssl genrsa` and `pkcs8 -topk8 -nocrypt` write one.
    pub(crate) fn pem() -> String {
        let key = rsa::KeyPair::generate(rsa::KeySize::Rsa2048).unwrap();
        let der: Pkcs8V1Der<'_> = key.as_der().unwrap();
        let body = base64(der.as_ref());
        let lines: Vec<&str> = body
            .as_bytes()
            .chunks(64)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            lines.join("\n")
        )
    }

    fn part(token: &str, n: usize) -> Vec<u8> {
        let text = token
            .split('.')
            .nth(n)
            .unwrap()
            .replace('-', "+")
            .replace('_', "/");
        unbase64(&format!("{text}{}", "=".repeat((4 - text.len() % 4) % 4))).unwrap()
    }

    /// What the account checks: the names, the key's own fingerprint, the times and the signature.
    #[test]
    fn a_token_says_who_signs_in_and_is_signed_by_the_key() {
        let pair = KeyPair::new("etl_user", &pem()).unwrap();
        let now = SystemTime::now();
        let token = pair.token_at("myorg-acct.snowflakecomputing.com", now).unwrap();
        let claims: Value = serde_json::from_slice(&part(&token, 1)).unwrap();
        assert_eq!(claims["sub"], "MYORG-ACCT.ETL_USER");
        let public = pair.0.key.public_key();
        let der: PublicKeyX509Der<'_> = public.as_der().unwrap();
        let own = base64(digest::digest(&digest::SHA256, der.as_ref()).as_ref());
        assert_eq!(claims["iss"], format!("MYORG-ACCT.ETL_USER.SHA256:{own}"));
        let lasts = claims["exp"].as_u64().unwrap() - claims["iat"].as_u64().unwrap();
        assert!(lasts > USED.as_secs() && lasts <= 3600);
        let (signed, _) = token.rsplit_once('.').unwrap();
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public.as_ref())
            .verify(signed.as_bytes(), &part(&token, 2))
            .unwrap();
        // the same one until it is nearly over, another for another account
        let again = |host: &str, after: u64| pair.token_at(host, now + Duration::from_secs(after)).unwrap();
        assert_eq!(again("myorg-acct.snowflakecomputing.com", 60), token);
        assert_ne!(again("myorg-acct.snowflakecomputing.com", 3300), token);
        let other = again("ab12345.eu-west-1.aws.snowflakecomputing.com", 60);
        let claims: Value = serde_json::from_slice(&part(&other, 1)).unwrap();
        assert_eq!(claims["sub"], "AB12345.ETL_USER");
    }

    #[test]
    fn what_is_no_key_is_said_without_showing_it() {
        let encrypted =
            "-----BEGIN ENCRYPTED PRIVATE KEY-----\nc2VjcmV0\n-----END ENCRYPTED PRIVATE KEY-----";
        for (text, says) in [
            ("", "no private key"),
            (encrypted, "passphrase"),
            (
                "-----BEGIN PRIVATE KEY-----\nc2VjcmV0\n-----END PRIVATE KEY-----",
                "no RSA key",
            ),
        ] {
            let e = KeyPair::new("u", text).map(|_| ()).unwrap_err();
            assert!(e.contains(says) && !e.contains("c2VjcmV0"), "{e}");
        }
        assert!(KeyPair::new(" ", &pem()).is_err());
    }
}
