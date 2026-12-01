//! The messages a client sends: `PRELOGIN` ([MS-TDS] 2.2.6.5), `LOGIN7` (2.2.6.4) with SQL
//! Server authentication, an SSPI token (Windows authentication) or a federated authentication
//! token (Microsoft Entra: the `FEDAUTH` feature extension of 2.2.6.4), and `SQLBatch`
//! (2.2.6.7), and the server's `PRELOGIN` answer.

use bicraft_data::connect::ConnectError;

use crate::wire::{protocol, to_utf16};

/// TDS 7.4.
pub const TDS_74: u32 = 0x7400_0004;

/// `PRELOGIN` encryption values.
pub const ENCRYPT_OFF: u8 = 0x00;
pub const ENCRYPT_ON: u8 = 0x01;
pub const ENCRYPT_NOT_SUP: u8 = 0x02;
pub const ENCRYPT_REQ: u8 = 0x03;

/// `PRELOGIN` option tokens.
pub const PL_ENCRYPTION: u8 = 0x01;
pub const PL_FEDAUTHREQUIRED: u8 = 0x06;
pub const PL_NONCEOPT: u8 = 0x07;

/// `LOGIN7` feature extension ids.
pub const FEATURE_FEDAUTH: u8 = 0x02;
pub const FEATURE_TERMINATOR: u8 = 0xFF;
/// `bFedAuthLibrary` of a token the client obtained itself (`SecurityToken`).
pub const FEDAUTH_LIBRARY_SECURITY_TOKEN: u8 = 0x01;
/// `OptionFlags2.fIntSecurity`: Windows (SSPI) authentication.
pub const INT_SECURITY: u8 = 0x80;
/// `OptionFlags3.fExtension`: the login carries a feature extension block.
pub const EXTENSION: u8 = 0x10;

/// A `PRELOGIN` asking for an encrypted connection; `fedauth` says the client will log in with
/// a federated authentication token (`FEDAUTHREQUIRED`).
pub fn prelogin(fedauth: bool) -> Vec<u8> {
    // VERSION, ENCRYPTION, INSTOPT, THREADID, MARS, [FEDAUTHREQUIRED], then the terminator
    let mut data: Vec<(u8, &[u8])> = vec![
        (0, &[0, 1, 0, 0, 0, 0]),
        (PL_ENCRYPTION, &[ENCRYPT_ON]),
        (2, &[0]),
        (3, &[0, 0, 0, 0]),
        (4, &[0]),
    ];
    if fedauth {
        data.push((PL_FEDAUTHREQUIRED, &[0x01]));
    }
    let mut head = Vec::new();
    let mut body = Vec::new();
    let mut offset = (data.len() * 5 + 1) as u16;
    for (token, d) in &data {
        let len = d.len() as u16;
        head.push(*token);
        head.extend_from_slice(&offset.to_be_bytes());
        head.extend_from_slice(&len.to_be_bytes());
        body.extend_from_slice(d);
        offset += len;
    }
    head.push(0xFF);
    head.extend_from_slice(&body);
    head
}

/// The value of option `option` of a `PRELOGIN` message (`None`: absent).
pub fn prelogin_option(answer: &[u8], option: u8) -> Result<Option<&[u8]>, ConnectError> {
    let bad = || protocol("the server's PRELOGIN answer is malformed");
    let mut at = 0usize;
    for _ in 0..64 {
        let token = *answer.get(at).ok_or_else(bad)?;
        if token == 0xFF {
            return Ok(None);
        }
        let field = |i: usize| -> Option<u16> {
            Some(u16::from_be_bytes([
                *answer.get(at + i)?,
                *answer.get(at + i + 1)?,
            ]))
        };
        let (offset, len) = (
            usize::from(field(1).ok_or_else(bad)?),
            usize::from(field(3).ok_or_else(bad)?),
        );
        let value = answer.get(offset..offset + len).ok_or_else(bad)?;
        if token == option {
            return Ok(Some(value));
        }
        at += 5;
    }
    Err(bad())
}

/// The encryption option of the server's `PRELOGIN` answer.
pub fn prelogin_encryption(answer: &[u8]) -> Result<u8, ConnectError> {
    prelogin_option(answer, PL_ENCRYPTION)?
        .and_then(|v| v.first().copied())
        .ok_or_else(|| protocol("the server's PRELOGIN answer has no encryption option"))
}

/// How a `LOGIN7` authenticates.
pub enum LoginAuth<'a> {
    /// SQL Server authentication.
    Sql { user: &'a str, password: &'a str },
    /// Windows authentication: the first SSPI token (NTLM `NEGOTIATE`).
    Sspi(&'a [u8]),
    /// A Microsoft Entra access token (`FEDAUTH`, `SecurityToken` library): `echo` repeats the
    /// server's `FEDAUTHREQUIRED`, `nonce` the server's `NONCEOPT`.
    FedAuth {
        token: &'a str,
        echo: bool,
        nonce: Option<&'a [u8]>,
    },
}

/// What `LOGIN7` carries.
pub struct Login<'a> {
    pub host_name: &'a str,
    pub auth: LoginAuth<'a>,
    pub app_name: &'a str,
    pub server_name: &'a str,
    pub database: &'a str,
    pub packet_size: u32,
}

/// The `FEDAUTH` feature extension block, terminator included.
fn fedauth_extension(token: &str, echo: bool, nonce: Option<&[u8]>) -> Result<Vec<u8>, ConnectError> {
    let token = to_utf16(token);
    let nonce = nonce.unwrap_or_default();
    let too_long = || protocol("the access token is too long for LOGIN7");
    let token_len = u32::try_from(token.len()).map_err(|_| too_long())?;
    let data_len = u32::try_from(1 + 4 + token.len() + nonce.len()).map_err(|_| too_long())?;
    let mut out = Vec::with_capacity(token.len() + 16);
    out.push(FEATURE_FEDAUTH);
    out.extend_from_slice(&data_len.to_le_bytes());
    out.push((FEDAUTH_LIBRARY_SECURITY_TOKEN << 1) | u8::from(echo));
    out.extend_from_slice(&token_len.to_le_bytes());
    out.extend_from_slice(&token);
    out.extend_from_slice(nonce);
    out.push(FEATURE_TERMINATOR);
    Ok(out)
}

/// `LOGIN7`.
pub fn login7(l: &Login<'_>) -> Result<Vec<u8>, ConnectError> {
    const FIXED: usize = 94;
    let (user, password) = match l.auth {
        LoginAuth::Sql { user, password } => (user, password),
        _ => ("", ""),
    };
    for (what, s) in [("login", user), ("password", password), ("database", l.database)] {
        if s.encode_utf16().count() > 128 {
            return Err(ConnectError::new(
                bicraft_data::connect::ConnectErrorKind::Unsupported,
                format!("the {what} is longer than 128 characters"),
            ));
        }
    }
    let (sspi, extension): (&[u8], Option<Vec<u8>>) = match &l.auth {
        LoginAuth::Sql { .. } => (&[], None),
        LoginAuth::Sspi(first) => (first, None),
        LoginAuth::FedAuth { token, echo, nonce } => (&[], Some(fedauth_extension(token, *echo, *nonce)?)),
    };
    let clip = |s: &str| s.chars().take(128).collect::<String>();
    let password: Vec<u8> = to_utf16(password)
        .into_iter()
        .map(|b| b.rotate_right(4) ^ 0xA5)
        .collect();
    // host, user, password, app, server, extension (a DWORD holding the offset of the feature
    // block, patched below), library, language, database
    let fields: [(Vec<u8>, bool); 9] = [
        (to_utf16(&clip(l.host_name)), true),
        (to_utf16(user), true),
        (password, true),
        (to_utf16(&clip(l.app_name)), true),
        (to_utf16(&clip(l.server_name)), true),
        (
            if extension.is_some() {
                vec![0; 4]
            } else {
                Vec::new()
            },
            false,
        ),
        (to_utf16("bicraft"), true),
        (Vec::new(), true),
        (to_utf16(l.database), true),
    ];
    let mut head = Vec::with_capacity(FIXED);
    let mut data = Vec::new();
    head.extend_from_slice(&0u32.to_le_bytes()); // total length, set below
    head.extend_from_slice(&TDS_74.to_le_bytes());
    head.extend_from_slice(&l.packet_size.to_le_bytes());
    head.extend_from_slice(&1u32.to_le_bytes()); // client program version
    head.extend_from_slice(&std::process::id().to_le_bytes());
    head.extend_from_slice(&0u32.to_le_bytes()); // connection id
    // OptionFlags1: USE DB and INIT DB fatal, SET LANG on; OptionFlags2: INIT LANG fatal, ODBC
    // (the ANSI session options), Windows authentication; TypeFlags; OptionFlags3: extension
    let int_security = if sspi.is_empty() { 0 } else { INT_SECURITY };
    let ext = if extension.is_some() { EXTENSION } else { 0 };
    head.extend_from_slice(&[0xE0, 0x03 | int_security, 0x00, ext]);
    head.extend_from_slice(&0i32.to_le_bytes()); // time zone
    head.extend_from_slice(&0x0409u32.to_le_bytes()); // LCID
    let mut offset = FIXED;
    let mut extension_at = None;
    for (i, (bytes, chars)) in fields.iter().enumerate() {
        let off = u16::try_from(offset).map_err(|_| protocol("LOGIN7 too long"))?;
        let n = if *chars { bytes.len() / 2 } else { bytes.len() };
        head.extend_from_slice(&off.to_le_bytes());
        head.extend_from_slice(
            &u16::try_from(n)
                .map_err(|_| protocol("LOGIN7 too long"))?
                .to_le_bytes(),
        );
        if i == 5 && !bytes.is_empty() {
            extension_at = Some(data.len());
        }
        data.extend_from_slice(bytes);
        offset += bytes.len();
    }
    head.extend_from_slice(&[0; 6]); // client id
    // SSPI (its length in 16 bits, or 0xFFFF and the long length at the end), then attach file
    // and change password, empty
    let sspi_off = u16::try_from(offset).map_err(|_| protocol("LOGIN7 too long"))?;
    let sspi_long = sspi.len() >= usize::from(u16::MAX);
    head.extend_from_slice(&sspi_off.to_le_bytes());
    let short = if sspi_long {
        u16::MAX
    } else {
        u16::try_from(sspi.len()).map_err(|_| protocol("LOGIN7 too long"))?
    };
    head.extend_from_slice(&short.to_le_bytes());
    data.extend_from_slice(sspi);
    offset += sspi.len();
    let off = u16::try_from(offset).map_err(|_| protocol("LOGIN7 too long"))?;
    for _ in 0..2 {
        head.extend_from_slice(&off.to_le_bytes());
        head.extend_from_slice(&0u16.to_le_bytes());
    }
    let long = if sspi_long {
        u32::try_from(sspi.len()).map_err(|_| protocol("LOGIN7 too long"))?
    } else {
        0
    };
    head.extend_from_slice(&long.to_le_bytes());
    if let (Some(at), Some(ext)) = (extension_at, &extension) {
        // the feature block follows the variable data; ibExtension's DWORD holds its offset
        let block = u32::try_from(FIXED + data.len()).map_err(|_| protocol("LOGIN7 too long"))?;
        if let Some(dword) = data.get_mut(at..at + 4) {
            dword.copy_from_slice(&block.to_le_bytes());
        }
        data.extend_from_slice(ext);
    }
    head.extend_from_slice(&data);
    let total = u32::try_from(head.len()).map_err(|_| protocol("LOGIN7 too long"))?;
    if let Some(first) = head.get_mut(..4) {
        first.copy_from_slice(&total.to_le_bytes());
    }
    Ok(head)
}

/// The password of a `LOGIN7` (for the fake server's checks): the scrambling undone.
#[cfg(any(test, feature = "fake-server"))]
pub fn unscramble(b: &[u8]) -> Vec<u8> {
    b.iter()
        .map(|&x| {
            let y = x ^ 0xA5;
            y.rotate_right(4)
        })
        .collect()
}

/// A `SQLBatch` payload: `ALL_HEADERS` with the transaction descriptor (auto-commit), then the
/// text.
pub fn batch(sql: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(22 + sql.len() * 2);
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(&18u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&to_utf16(sql));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prelogin_round_trip() {
        let p = prelogin(false);
        assert_eq!(&p[..5], &[0, 0, 26, 0, 6]);
        assert_eq!(p[25], 0xFF);
        assert_eq!(prelogin_encryption(&p).unwrap(), ENCRYPT_ON);
        assert!(prelogin_encryption(&[1, 0, 200, 0, 1, 0xFF]).is_err());
        assert!(prelogin_encryption(&[0xFF]).is_err());
        assert!(prelogin_encryption(&[]).is_err());
    }

    #[test]
    fn login7_layout() {
        let l = login7(&Login {
            host_name: "pc",
            auth: LoginAuth::Sql {
                user: "sa",
                password: "pw",
            },
            app_name: "BIcraft",
            server_name: "db.example",
            database: "Sales",
            packet_size: 4096,
        })
        .unwrap();
        assert_eq!(u32::from_le_bytes(l[..4].try_into().unwrap()) as usize, l.len());
        assert_eq!(&l[4..8], &TDS_74.to_le_bytes());
        // the user name field: offset 94 + 4 (host "pc"), 2 characters
        assert_eq!(&l[40..44], &[98, 0, 2, 0]);
        let pw_off = usize::from(u16::from_le_bytes([l[44], l[45]]));
        assert_eq!(unscramble(&l[pw_off..pw_off + 4]), to_utf16("pw"));
        assert!(
            login7(&Login {
                host_name: "",
                auth: LoginAuth::Sql {
                    user: &"u".repeat(129),
                    password: "",
                },
                app_name: "",
                server_name: "",
                database: "",
                packet_size: 4096,
            })
            .is_err()
        );
    }
}
