//! DRDA's data stream structures (DSS) and DDM objects (The Open Group, *DRDA Version 5*, Volume
//! 1 *DRDA*, "Data Stream Structures", and Volume 3 *DDM*): every request, reply and object
//! travels in a DSS, a 6-byte header (its length, `0xD0`, a format byte, a request correlation
//! number) and one or more DDM objects, each a 2-byte length `LL`, a 2-byte code point `CP` and
//! its parameters, themselves `LL CP data`. A DSS longer than 32 767 bytes continues in segments
//! of a 2-byte header each (the length's high bit says another segment follows); a DDM object
//! longer than 32 763 bytes has an extended length (`LL` = `0x8000` + 4 + the byte count of the
//! extended length, which follows the code point and counts the object's data only). Every
//! number of this layer is big-endian.
//!
//! Role: parse connector

use std::io::Read;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use bicraft_data::wire;

/// The connector in errors.
pub const PRODUCT: &str = "Db2";

/// DDM code points (DRDA Volume 3; the values as Apache Derby's Apache-2.0 network client also
/// lists them).
pub mod cp {
    pub const EXCSAT: u16 = 0x1041;
    pub const EXCSATRD: u16 = 0x1443;
    pub const EXTNAM: u16 = 0x115E;
    pub const SRVNAM: u16 = 0x116D;
    pub const SRVRLSLV: u16 = 0x115A;
    pub const SRVCLSNM: u16 = 0x1147;
    pub const MGRLVLLS: u16 = 0x1404;
    pub const AGENT: u16 = 0x1403;
    pub const SQLAM: u16 = 0x2407;
    pub const RDB: u16 = 0x240F;
    pub const SECMGR: u16 = 0x1440;
    pub const CMNTCPIP: u16 = 0x1474;
    pub const UNICODEMGR: u16 = 0x1C08;
    pub const ACCSEC: u16 = 0x106D;
    pub const ACCSECRD: u16 = 0x14AC;
    pub const SECMEC: u16 = 0x11A2;
    pub const SECCHK: u16 = 0x106E;
    pub const SECCHKRM: u16 = 0x1219;
    pub const SECCHKCD: u16 = 0x11A4;
    pub const USRID: u16 = 0x11A0;
    pub const PASSWORD: u16 = 0x11A1;
    pub const SVRCOD: u16 = 0x1149;
    pub const RDBNAM: u16 = 0x2110;
    pub const ACCRDB: u16 = 0x2001;
    pub const ACCRDBRM: u16 = 0x2201;
    pub const PRDID: u16 = 0x112E;
    pub const TYPDEFNAM: u16 = 0x002F;
    pub const TYPDEFOVR: u16 = 0x0035;
    pub const CCSIDSBC: u16 = 0x119C;
    pub const CCSIDDBC: u16 = 0x119D;
    pub const CCSIDMBC: u16 = 0x119E;
    pub const RDBACCCL: u16 = 0x210F;
    pub const PRPSQLSTT: u16 = 0x200D;
    pub const OPNQRY: u16 = 0x200C;
    pub const CNTQRY: u16 = 0x2006;
    pub const CLSQRY: u16 = 0x2005;
    pub const RDBCMM: u16 = 0x200E;
    pub const RDBRLLBCK: u16 = 0x200F;
    pub const PKGNAMCSN: u16 = 0x2113;
    pub const QRYBLKSZ: u16 = 0x2114;
    pub const MAXBLKEXT: u16 = 0x2141;
    pub const QRYCLSIMP: u16 = 0x215D;
    pub const RTNSQLDA: u16 = 0x2116;
    pub const TYPSQLDA: u16 = 0x2146;
    pub const SQLSTT: u16 = 0x2414;
    pub const SQLDARD: u16 = 0x2411;
    pub const SQLCARD: u16 = 0x2408;
    pub const QRYDSC: u16 = 0x241A;
    pub const QRYDTA: u16 = 0x241B;
    pub const EXTDTA: u16 = 0x146C;
    pub const RTNEXTDTA: u16 = 0x2148;
    pub const OPNQRYRM: u16 = 0x2205;
    pub const ENDQRYRM: u16 = 0x220B;
    pub const ENDUOWRM: u16 = 0x220C;
    pub const RDBUPDRM: u16 = 0x2218;
    pub const QRYPRCTYP: u16 = 0x2102;
    pub const QRYINSID: u16 = 0x215B;
    pub const SQLERRRM: u16 = 0x2213;
    pub const OPNQFLRM: u16 = 0x2212;
    pub const RDBNFNRM: u16 = 0x2211;
    pub const RDBNACRM: u16 = 0x2204;
    pub const RDBATHRM: u16 = 0x22CB;
    pub const RDBAFLRM: u16 = 0x221A;
    pub const RDBACCRM: u16 = 0x2207;
    pub const CMDCHKRM: u16 = 0x1254;
    pub const CMDNSPRM: u16 = 0x1250;
    pub const PRCCNVRM: u16 = 0x1245;
    pub const SYNTAXRM: u16 = 0x124C;
    pub const VALNSPRM: u16 = 0x1252;
    pub const MGRLVLRM: u16 = 0x1210;
    pub const OBJNSPRM: u16 = 0x1253;
    pub const QRYNOPRM: u16 = 0x2202;
    pub const QRYPOPRM: u16 = 0x220F;
    pub const LMTBLKPRC: u16 = 0x2417;
}

/// The security mechanism of a user id and a password (`SECMEC` `USRIDPWD`).
pub const USRIDPWD: u16 = 3;

/// DDM's logical values (`F1`/`F0` in EBCDIC).
pub const TRUE: u8 = 0xF1;

/// A DSS's type, the low half of its format byte.
pub mod dss {
    pub const REQUEST: u8 = 1;
    pub const REPLY: u8 = 2;
    pub const OBJECT: u8 = 3;
    /// Another DSS follows in the same chain.
    pub const CHAINED: u8 = 0x40;
    /// The next DSS of the chain carries the same correlation number.
    pub const SAME_CORRELATOR: u8 = 0x10;
    /// Largest DSS segment, header included.
    pub const MAX: usize = 32767;
}

/// A protocol error (a malformed or truncated message): the connection is not reused.
pub fn protocol(message: impl Into<String>) -> ConnectError {
    wire::protocol(PRODUCT, message)
}

/// An I/O error of the connection.
pub fn io_error(e: &std::io::Error) -> ConnectError {
    wire::io_error(PRODUCT, e)
}

/// A DDM object or parameter being written: its code point and its data.
#[derive(Debug, Clone)]
pub struct Ddm {
    pub cp: u16,
    pub data: Vec<u8>,
}

impl Ddm {
    pub fn new(cp: u16) -> Self {
        Self { cp, data: Vec::new() }
    }

    /// A parameter of `cp` holding `data`.
    #[must_use]
    pub fn bytes(mut self, cp: u16, data: &[u8]) -> Self {
        put_object(&mut self.data, cp, data);
        self
    }

    #[must_use]
    pub fn u8(self, cp: u16, v: u8) -> Self {
        self.bytes(cp, &[v])
    }

    #[must_use]
    pub fn u16(self, cp: u16, v: u16) -> Self {
        self.bytes(cp, &v.to_be_bytes())
    }

    #[must_use]
    pub fn u32(self, cp: u16, v: u32) -> Self {
        self.bytes(cp, &v.to_be_bytes())
    }

    /// A nested object.
    #[must_use]
    pub fn object(self, o: &Ddm) -> Self {
        self.bytes(o.cp, &o.data)
    }

    /// `LL CP data`.
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(self.data.len() + 12);
        put_object(&mut v, self.cp, &self.data);
        v
    }
}

/// Appends `LL CP data`, with an extended length past 32 763 bytes of data.
pub fn put_object(out: &mut Vec<u8>, cp: u16, data: &[u8]) {
    match u16::try_from(data.len() + 4).ok().filter(|n| *n <= 0x7FFF) {
        Some(n) => {
            out.extend_from_slice(&n.to_be_bytes());
            out.extend_from_slice(&cp.to_be_bytes());
        }
        None => {
            // four bytes of extended length: no reply or request bicraft builds reaches 4 GiB
            out.extend_from_slice(&(0x8000u16 | 8).to_be_bytes());
            out.extend_from_slice(&cp.to_be_bytes());
            out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(u32::MAX).to_be_bytes());
        }
    }
    out.extend_from_slice(data);
}

/// One DSS's bytes, segmented when longer than 32 767 bytes: `kind` its type, `flags` its chain
/// bits, `corr` its correlation number, `data` its DDM objects.
pub fn frame(kind: u8, flags: u8, corr: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 6 + 2 * (data.len() / dss::MAX));
    let first = data.len().min(dss::MAX - 6);
    let more = data.len() > first;
    let len = (first + 6) as u16 | if more { 0x8000 } else { 0 };
    out.extend_from_slice(&len.to_be_bytes());
    out.push(0xD0);
    out.push(kind | flags);
    out.extend_from_slice(&corr.to_be_bytes());
    out.extend_from_slice(data.get(..first).unwrap_or_default());
    let mut rest = data.get(first..).unwrap_or_default();
    while !rest.is_empty() {
        let n = rest.len().min(dss::MAX - 2);
        let more = rest.len() > n;
        let len = (n + 2) as u16 | if more { 0x8000 } else { 0 };
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(rest.get(..n).unwrap_or_default());
        rest = rest.get(n..).unwrap_or_default();
    }
    out
}

/// A DSS read whole: its type, whether another DSS follows in the chain, its correlation number
/// and its data (the segments joined).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dss {
    pub kind: u8,
    pub chained: bool,
    pub corr: u16,
    pub data: Vec<u8>,
}

fn read_exact(r: &mut dyn Read, buf: &mut [u8]) -> Result<(), ConnectError> {
    r.read_exact(buf).map_err(|e| io_error(&e))
}

/// Reads one DSS, at most `max` bytes of data in all its segments.
pub fn read_dss(r: &mut dyn Read, max: usize) -> Result<Dss, ConnectError> {
    let mut h = [0u8; 6];
    read_exact(r, &mut h)?;
    let len = u16::from_be_bytes([h[0], h[1]]);
    if h[2] != 0xD0 {
        return Err(protocol("a data stream structure without its 0xD0 marker"));
    }
    let size = usize::from(len & 0x7FFF);
    if size < 6 {
        return Err(protocol("a data stream structure shorter than its header"));
    }
    let kind = h[3] & 0x0F;
    if !(1..=5).contains(&kind) {
        return Err(protocol(format!(
            "a data stream structure of unknown type {kind}"
        )));
    }
    let mut data = vec![0u8; size - 6];
    read_exact(r, &mut data)?;
    let mut more = len & 0x8000 != 0;
    while more {
        let mut c = [0u8; 2];
        read_exact(r, &mut c)?;
        let l = u16::from_be_bytes(c);
        more = l & 0x8000 != 0;
        let n = usize::from(l & 0x7FFF);
        if n <= 2 {
            return Err(protocol("an empty continuation of a data stream structure"));
        }
        let start = data.len();
        if start + n - 2 > max {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("{PRODUCT}: an answer larger than {max} bytes"),
            ));
        }
        data.resize(start + n - 2, 0);
        read_exact(r, data.get_mut(start..).unwrap_or_default())?;
    }
    Ok(Dss {
        kind,
        chained: h[3] & dss::CHAINED != 0,
        corr: u16::from_be_bytes([h[4], h[5]]),
        data,
    })
}

/// A big-endian reader over DDM data.
#[derive(Debug, Clone)]
pub struct Rd<'a>(pub &'a [u8]);

impl<'a> Rd<'a> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], ConnectError> {
        if n > self.0.len() {
            return Err(protocol("a message ended early"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    pub fn u16(&mut self) -> Result<u16, ConnectError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    /// The next `LL CP data` object: its code point and data.
    pub fn object(&mut self) -> Result<(u16, &'a [u8]), ConnectError> {
        let ll = self.u16()?;
        let cp = self.u16()?;
        let n = if ll & 0x8000 != 0 {
            let count = usize::from(ll & 0x7FFF)
                .checked_sub(4)
                .filter(|c| matches!(c, 4 | 6 | 8))
                .ok_or_else(|| protocol("an object with an invalid extended length"))?;
            let ext = self.take(count)?;
            let n = ext.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
            usize::try_from(n).map_err(|_| protocol("an object larger than memory"))?
        } else {
            usize::from(ll)
                .checked_sub(4)
                .ok_or_else(|| protocol("an object shorter than its header"))?
        };
        Ok((cp, self.take(n)?))
    }
}

/// The objects of `data`, in order.
pub fn objects(data: &[u8]) -> Result<Vec<(u16, &[u8])>, ConnectError> {
    let mut r = Rd(data);
    let mut out = Vec::new();
    while !r.is_empty() {
        out.push(r.object()?);
    }
    Ok(out)
}

/// The data of the first parameter `cp` of an object's data, if any.
pub fn param(data: &[u8], cp: u16) -> Result<Option<&[u8]>, ConnectError> {
    Ok(objects(data)?.into_iter().find(|(c, _)| *c == cp).map(|(_, d)| d))
}

/// A 2-byte parameter.
pub fn param_u16(data: &[u8], cp: u16) -> Result<Option<u16>, ConnectError> {
    Ok(match param(data, cp)? {
        Some([a, b]) => Some(u16::from_be_bytes([*a, *b])),
        Some(_) => return Err(protocol(format!("parameter 0x{cp:04X} is not 2 bytes"))),
        None => None,
    })
}

/// The name of a reply message, for errors.
pub fn reply_name(code: u16) -> &'static str {
    match code {
        cp::ACCRDBRM => "ACCRDBRM",
        cp::SECCHKRM => "SECCHKRM",
        cp::SQLERRRM => "SQLERRRM (SQL error)",
        cp::OPNQFLRM => "OPNQFLRM (the query could not be opened)",
        cp::RDBNFNRM => "RDBNFNRM (the database was not found)",
        cp::RDBNACRM => "RDBNACRM (the database is not accessed)",
        cp::RDBATHRM => "RDBATHRM (not authorized to the database)",
        cp::RDBAFLRM => "RDBAFLRM (the access to the database failed)",
        cp::RDBACCRM => "RDBACCRM (the database is already accessed)",
        cp::CMDCHKRM => "CMDCHKRM (command check)",
        cp::CMDNSPRM => "CMDNSPRM (command not supported)",
        cp::PRCCNVRM => "PRCCNVRM (conversational protocol error)",
        cp::SYNTAXRM => "SYNTAXRM (data stream syntax error)",
        cp::VALNSPRM => "VALNSPRM (parameter value not supported)",
        cp::MGRLVLRM => "MGRLVLRM (manager level conflict)",
        cp::OBJNSPRM => "OBJNSPRM (object not supported)",
        cp::QRYNOPRM => "QRYNOPRM (query not open)",
        cp::QRYPOPRM => "QRYPOPRM (query already open)",
        _ => "an error reply",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_objects_and_structures_round_trip() {
        let big = vec![7u8; 70_000];
        let o = Ddm::new(cp::SQLSTT).bytes(cp::QRYDTA, &big);
        let bytes = o.encode();
        // the nested parameter and the object both carry extended lengths
        assert_eq!(bytes[0] & 0x80, 0x80);
        let (c, d) = Rd(&bytes).object().unwrap();
        assert_eq!(c, cp::SQLSTT);
        assert_eq!(param(d, cp::QRYDTA).unwrap().map(<[u8]>::len), Some(70_000));
        let f = frame(dss::OBJECT, dss::CHAINED, 9, &bytes);
        assert!(f.len() > bytes.len() + 6);
        let got = read_dss(&mut &f[..], 1 << 20).unwrap();
        assert_eq!((got.kind, got.chained, got.corr), (dss::OBJECT, true, 9));
        assert_eq!(got.data, bytes);
        // a short one is a single segment
        let small = Ddm::new(cp::EXCSAT).u16(cp::SECMEC, 3).encode();
        let f = frame(dss::REQUEST, 0, 1, &small);
        assert_eq!(f.len(), small.len() + 6);
        assert!(read_dss(&mut &f[..], 10).is_ok());
        assert!(read_dss(&mut &f[..3], 10).is_err());
    }
}
