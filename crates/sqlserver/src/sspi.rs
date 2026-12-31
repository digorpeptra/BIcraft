//! Windows authentication's tokens ([MS-TDS] 2.2.6.4 `SSPI`, 2.2.7.22 the `SSPI` token, and the
//! SSPI message 2.2.6.8): NTLM ([MS-NLMP]) through the `winauth` crate.
//!
//! - As the signed-in Windows user: Windows' own SSPI (the `NTLM` package) produces the tokens,
//!   so no password is handled by bicraft (Windows only).
//! - With a domain account's name and password: winauth's NTLMv2 client, in Rust, on any OS.
//!
//! Kerberos is not offered: Windows' SSPI is asked for NTLM, which SQL Server accepts when its
//! SPN is not registered or the client is outside the domain; a server that refuses NTLM refuses
//! the login (docs/formats/tds.md, *Credentials*). Calls into winauth run under `catch_unwind`, so
//! a panic there becomes a login error.

use std::panic::{AssertUnwindSafe, catch_unwind};

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use winauth::NextBytes;

/// One side of an NTLM exchange.
pub struct Context(Box<dyn NextBytes>);

fn failed(why: &str) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Credentials,
        format!("SQL Server: Windows authentication failed ({why})"),
    )
}

impl Context {
    /// As the signed-in Windows user (Windows' SSPI).
    #[cfg(windows)]
    pub fn current_user(spn: &str) -> Result<Self, ConnectError> {
        let spn = spn.to_string();
        let built = catch_unwind(move || {
            winauth::windows::NtlmSspiBuilder::new()
                .outbound()
                .target_spn(&spn)
                .build()
        })
        .map_err(|_| failed("the Windows security support provider panicked"))?;
        let ctx = built.map_err(|e| failed(&format!("Windows refused to start it: {e}")))?;
        Ok(Self(Box::new(ctx)))
    }

    /// As the signed-in Windows user: Windows only.
    #[cfg(not(windows))]
    pub fn current_user(_spn: &str) -> Result<Self, ConnectError> {
        Err(ConnectError::new(
            ConnectErrorKind::Credentials,
            "SQL Server: signing in as the current Windows user needs Windows; give a domain account's \
             user name and password instead",
        ))
    }

    /// With a domain account's name and password (NTLMv2).
    pub fn account(spn: &str, domain: Option<&str>, user: &str, password: &str) -> Self {
        let client = winauth::NtlmV2ClientBuilder::new()
            .target_spn(spn.to_string())
            .build(domain.map(str::to_string), user.to_string(), password.to_string());
        Self(Box::new(client))
    }

    /// The next token to send (`input`: the server's last one; `None` at the start), or `None`
    /// when the exchange is complete.
    pub fn next(&mut self, input: Option<&[u8]>) -> Result<Option<Vec<u8>>, ConnectError> {
        // (where a server says its parts are is checked before the crate that reads them makes room for them)
        if input.is_some_and(|t| !bicraft_env::authority::ntlm_challenge_is_sound(t)) {
            return Err(failed("the server's NTLM answer is not readable"));
        }
        let inner = &mut self.0;
        match catch_unwind(AssertUnwindSafe(|| inner.next_bytes(input))) {
            Ok(Ok(out)) => Ok(out),
            // winauth's messages name the protocol step, never a secret
            Ok(Err(e)) => Err(failed(&e.to_string())),
            Err(_) => Err(failed("the NTLM client panicked")),
        }
    }
}

/// The service principal name of a SQL Server instance: `MSSQLSvc/host:port`.
pub fn spn(host: &str, port: u16) -> String {
    format!("MSSQLSvc/{host}:{port}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_starts_with_ntlm_negotiate() {
        let mut c = Context::account(&spn("db.example", 1433), Some("CONTOSO"), "ada", "pw");
        let first = c.next(None).unwrap().unwrap();
        assert_eq!(&first[..8], b"NTLMSSP\0");
        assert_eq!(first[8], 1);
        // a malformed challenge is an error, not a panic
        assert!(c.next(Some(b"garbage")).is_err());
        // so is one whose target name would be four gigabytes further
        let mut far = b"NTLMSSP\0\x02\0\0\0\x06\0\x06\0\xf0\xff\xff\xff\x35\x82\x8a\xe2".to_vec();
        far.resize(80, 0);
        let e = c.next(Some(&far)).unwrap_err();
        assert!(e.to_string().contains("not readable"), "{e}");
    }
}
