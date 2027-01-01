//! A connection through a SOCKS version 5 proxy (RFC 1928), with or without a user name and a password
//! (RFC 1929); the proxy then only passes bytes.
//!
//! Role: connect connector

use std::io::{Error, ErrorKind, Read, Write};
use std::net::IpAddr;

use crate::proxy::Login;

const NO_SIGN_IN: u8 = 0;
const PASSWORD: u8 = 2;

fn said(why: &str) -> Error {
    Error::new(ErrorKind::InvalidData, why)
}

fn take<const N: usize>(io: &mut impl Read) -> Result<[u8; N], Error> {
    let mut b = [0u8; N];
    io.read_exact(&mut b)?;
    Ok(b)
}

/// A text with its length before it, in one byte.
fn sized(out: &mut Vec<u8>, text: &str, what: &str) -> Result<(), Error> {
    let n = u8::try_from(text.len()).map_err(|_| said(&format!("{what} is longer than 255 bytes")))?;
    out.push(n);
    out.extend_from_slice(text.as_bytes());
    Ok(())
}

/// Asks for a connection to `host` (an address, or a name the proxy finds) at `port`. An error says what the
/// proxy answered, never the password; [`ErrorKind::HostUnreachable`] when another address may do.
pub(super) fn connect(
    io: &mut (impl Read + Write),
    login: Option<&Login>,
    host: &str,
    port: u16,
) -> Result<(), Error> {
    let methods: &[u8] = match login {
        Some(_) => &[5, 2, NO_SIGN_IN, PASSWORD],
        None => &[5, 1, NO_SIGN_IN],
    };
    io.write_all(methods)?;
    let [version, method] = take(io)?;
    if version != 5 {
        return Err(said("it does not answer as a SOCKS 5 proxy does"));
    }
    match (method, login) {
        (NO_SIGN_IN, _) => {}
        (PASSWORD, Some(l)) => {
            let mut ask = vec![1];
            sized(&mut ask, &l.user, "the user name")?;
            sized(&mut ask, &l.password, "the password")?;
            io.write_all(&ask)?;
            let [_, status] = take(io)?;
            if status != 0 {
                return Err(said("it did not accept the user name and password"));
            }
        }
        (0xff, None) => return Err(said("it asks for a user name and a password")),
        _ => return Err(said("it asks for a sign-in BIcraft does not have")),
    }
    let mut ask = vec![5, 1, 0];
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    match bare.parse() {
        Ok(IpAddr::V4(ip)) => {
            ask.push(1);
            ask.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            ask.push(4);
            ask.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            ask.push(3);
            sized(&mut ask, bare, "the host's name")?;
        }
    }
    ask.extend_from_slice(&port.to_be_bytes());
    io.write_all(&ask)?;
    let [version, reply, _, kind] = take(io)?;
    if version != 5 {
        return Err(said("it does not answer as a SOCKS 5 proxy does"));
    }
    match reply {
        0 => {}
        2 => return Err(said("its rules refuse this connection")),
        3..=6 => return Err(Error::new(ErrorKind::HostUnreachable, "it could not reach it")),
        n => return Err(said(&format!("its answer is {n}"))),
    }
    // the address it connected from, of no use here
    let length = match kind {
        1 => 4,
        4 => 16,
        3 => usize::from(take::<1>(io)?[0]),
        _ => return Err(said("it does not answer as a SOCKS 5 proxy does")),
    };
    let mut rest = vec![0u8; length.saturating_add(2)];
    io.read_exact(&mut rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The proxy's side of a conversation, and what it was sent.
    struct Said(std::io::Cursor<Vec<u8>>, Vec<u8>);

    impl Read for Said {
        fn read(&mut self, b: &mut [u8]) -> Result<usize, Error> {
            self.0.read(b)
        }
    }
    impl Write for Said {
        fn write(&mut self, b: &[u8]) -> Result<usize, Error> {
            self.1.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }

    #[test]
    fn whatever_a_proxy_answers_is_an_answer() {
        let l = Login {
            user: "j".into(),
            password: "hunter2".into(),
        };
        // every start of a good conversation, and each byte of it changed
        let good = [5u8, 2, 1, 0, 5, 0, 0, 3, 2, b'a', b'b', 0, 80];
        for n in 0..good.len() {
            for change in 0..=255u8 {
                let mut bytes = good.to_vec();
                bytes[n] = change;
                for bytes in [&bytes[..], &bytes[..n]] {
                    let mut io = Said(std::io::Cursor::new(bytes.to_vec()), Vec::new());
                    if let Err(e) = connect(&mut io, Some(&l), "a.example", 443) {
                        assert!(!e.to_string().contains("hunter2"));
                    }
                }
            }
        }
        let mut io = Said(std::io::Cursor::new(good.to_vec()), Vec::new());
        connect(&mut io, Some(&l), "[2001:db8::1]", 443).unwrap();
        assert!(io.1.windows(4).any(|w| w == [0x20, 0x01, 0x0d, 0xb8]));
    }
}
