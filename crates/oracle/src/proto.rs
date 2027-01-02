//! Oracle's network protocol as BIcraft speaks it (docs/formats/oracle.md): TNS packets (an
//! 8-byte header, then a connect, accept, refuse, redirect, resend, marker, control or data
//! packet), and inside data packets the TTC messages, whose integers are "universal" (a length
//! byte, then that many big-endian bytes) and whose byte strings are short (a length byte) or
//! chunked (254, then chunks each with its length, then 0).
//!
//! Every read is bounded: a packet by the negotiated size, a byte string by the caller's cap, a
//! chunked one by the sum of its chunks; a hostile answer gives an error, never a panic.
//!
//! Role: parse connector

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

/// The connector in messages.
pub const PRODUCT: &str = "Oracle";

/// TNS packet types.
pub mod packet {
    pub const CONNECT: u8 = 1;
    pub const ACCEPT: u8 = 2;
    pub const REFUSE: u8 = 4;
    pub const REDIRECT: u8 = 5;
    pub const DATA: u8 = 6;
    pub const RESEND: u8 = 11;
    pub const MARKER: u8 = 12;
    pub const CONTROL: u8 = 14;
    /// Packet flags.
    pub const FLAG_REDIRECT: u8 = 0x04;
    pub const FLAG_TLS_RENEG: u8 = 0x08;
    /// Data flags.
    pub const DATA_EOF: u16 = 0x0040;
    /// Marker types.
    pub const MARKER_BREAK: u8 = 1;
    pub const MARKER_RESET: u8 = 2;
}

/// TTC message types.
pub mod msg {
    pub const PROTOCOL: u8 = 1;
    pub const DATA_TYPES: u8 = 2;
    pub const FUNCTION: u8 = 3;
    pub const ERROR: u8 = 4;
    pub const ROW_HEADER: u8 = 6;
    pub const ROW_DATA: u8 = 7;
    pub const PARAMETER: u8 = 8;
    pub const STATUS: u8 = 9;
    pub const IO_VECTOR: u8 = 11;
    pub const WARNING: u8 = 15;
    pub const DESCRIBE_INFO: u8 = 16;
    pub const PIGGYBACK: u8 = 17;
    pub const BIT_VECTOR: u8 = 21;
    pub const SERVER_SIDE_PIGGYBACK: u8 = 23;
    pub const IMPLICIT_RESULTSET: u8 = 27;
    pub const RENEGOTIATE: u8 = 28;
    pub const END_OF_RESPONSE: u8 = 29;
    pub const TOKEN: u8 = 33;
}

/// TTC function codes.
pub mod func {
    pub const FETCH: u8 = 5;
    pub const LOGOFF: u8 = 9;
    pub const EXECUTE: u8 = 94;
    pub const CLOSE_CURSORS: u8 = 105;
    pub const AUTH_PHASE_TWO: u8 = 115;
    pub const AUTH_PHASE_ONE: u8 = 118;
}

/// Execute options.
pub mod exec {
    pub const PARSE: u32 = 0x01;
    /// The columns' types are given anew: those the client reads the values in.
    pub const DEFINE: u32 = 0x10;
    pub const EXECUTE: u32 = 0x20;
    pub const FETCH: u32 = 0x40;
    pub const NOT_PLSQL: u32 = 0x8000;
    /// The execute flag clients send with a statement's text.
    pub const FLAG_IMPLICIT_RESULTSET: u32 = 0x8000;
}

/// A defined column's flag: its nulls are said.
pub const USE_INDICATORS: u8 = 1;
/// The largest value of a column defined as `LONG` or `LONG RAW`.
pub const MAX_LONG: u32 = 0x7fff_ffff;

/// The TNS protocol versions: the one asked for, the oldest offered, the oldest accepted (12.1).
pub const VERSION_DESIRED: u16 = 319;
pub const VERSION_MINIMUM: u16 = 300;
pub const VERSION_MIN_ACCEPTED: u16 = 315;
pub const VERSION_MIN_OOB_CHECK: u16 = 318;
/// The session data unit BIcraft asks for, and the largest it takes.
pub const SDU: u32 = 8192;
pub const MAX_SDU: u32 = 2 << 20;
/// Connect data longer than this goes in a data packet of its own.
pub const MAX_CONNECT_DATA: usize = 230;
/// The fixed part of a connect packet's body is at this offset from the packet start.
pub const CONNECT_DATA_OFFSET: u16 = 74;

/// The accept flags and the connect's network-services flags.
pub const NSI_NA_REQUIRED: u8 = 0x10;
pub const NSI_NA_DISABLED: u8 = 0x04;
pub const NSI_SUPPORT_SECURITY_RENEG: u8 = 0x80;
pub const GSO_DONT_CARE: u16 = 0x0001;
pub const PROTOCOL_CHARACTERISTICS: u16 = 0x4f98;

/// Character sets.
pub const CHARSET_AL32UTF8: u16 = 873;
pub const CHARSET_UTF8: u16 = 871;
pub const CHARSET_AL16UTF16: u16 = 2000;

/// ORA errors with a meaning here.
pub const ERR_NO_DATA_FOUND: u32 = 1403;
pub const ERR_INVALID_SERVICE_NAME: u32 = 12514;
pub const ERR_INVALID_SID: u32 = 12505;

/// The compile-time capabilities (indexes and values).
pub mod ccap {
    pub const SQL_VERSION: usize = 0;
    pub const LOGON_TYPES: usize = 4;
    pub const FEATURE_BACKPORT: usize = 5;
    pub const FIELD_VERSION: usize = 7;
    pub const SERVER_DEFINE_CONV: usize = 8;
    pub const DEQUEUE_WITH_SELECTOR: usize = 9;
    pub const TTC1: usize = 15;
    pub const OCI1: usize = 16;
    pub const TDS_VERSION: usize = 17;
    pub const RPC_VERSION: usize = 18;
    pub const RPC_SIG: usize = 19;
    pub const DBF_VERSION: usize = 21;
    pub const LOB: usize = 23;
    pub const TTC2: usize = 26;
    pub const UB2_DTY: usize = 27;
    pub const OCI2: usize = 31;
    pub const CLIENT_FN: usize = 34;
    pub const TTC3: usize = 37;
    pub const SESS_SIGNATURE_VERSION: usize = 39;
    pub const TTC4: usize = 40;
    pub const LOB2: usize = 42;
    pub const MAX: usize = 55;

    /// TTC field versions: what each message holds depends on the lower of the client's and the
    /// server's.
    pub const FIELD_VERSION_12_2: u8 = 8;
    pub const FIELD_VERSION_12_2_EXT1: u8 = 9;
    pub const FIELD_VERSION_18_1_EXT_1: u8 = 11;
    pub const FIELD_VERSION_19_1_EXT_1: u8 = 13;
    pub const FIELD_VERSION_20_1: u8 = 14;
    pub const FIELD_VERSION_23_1: u8 = 17;
    pub const FIELD_VERSION_23_1_EXT_1: u8 = 18;
    pub const FIELD_VERSION_23_1_EXT_3: u8 = 20;
    pub const FIELD_VERSION_23_4: u8 = 24;
    pub const FIELD_VERSION_MAX: u8 = 24;
}

/// The runtime capabilities (indexes).
pub mod rcap {
    pub const COMPAT: usize = 0;
    pub const TTC: usize = 6;
    pub const MAX: usize = 13;
}

/// The compile-time capabilities BIcraft sends: the logon types of O5LOGON, the TTC versions of
/// a 23ai client, LOB sizes in 8 bytes, end-of-call status; no pipelining, tokens, vectors,
/// sessionless transactions or security contexts (BIcraft sends none of their messages).
pub fn compile_caps(field_version: u8) -> Vec<u8> {
    let mut c = vec![0u8; ccap::MAX];
    let mut set = |i: usize, v: u8| {
        if let Some(b) = c.get_mut(i) {
            *b = v;
        }
    };
    set(ccap::SQL_VERSION, 6);
    // O5LOGON, O5LOGON_NP, O7LOGON, O8LOGON_LONG_IDENTIFIER, O9LOGON_LONG_PASSWORD
    set(ccap::LOGON_TYPES, 8 | 2 | 32 | 64 | 0x80);
    // implicit pooling, OAuth message on error
    set(ccap::FEATURE_BACKPORT, 0x08 | 0x10);
    set(ccap::FIELD_VERSION, field_version);
    set(ccap::SERVER_DEFINE_CONV, 1);
    set(ccap::DEQUEUE_WITH_SELECTOR, 1);
    // fast bit vectors, end-of-call status, indicator records
    set(ccap::TTC1, 0x20 | 0x01 | 0x08);
    // fast session propagation, application context piggyback
    set(ccap::OCI1, 0x10 | 0x80);
    set(ccap::TDS_VERSION, 3);
    set(ccap::RPC_VERSION, 7);
    set(ccap::RPC_SIG, 3);
    set(ccap::DBF_VERSION, 1);
    // LOB sizes in 8 bytes, encodings, prefetch length, temporary sizes, 12c LOBs, prefetch data
    set(ccap::LOB, 0x01 | 0x02 | 0x40 | 0x08 | 0x80 | 0x04);
    set(ccap::UB2_DTY, 1);
    // quasi LOBs, 2 GB prefetch
    set(ccap::LOB2, 0x01 | 0x04);
    // implicit results, big chunk clear, keep out order, LTXID
    set(ccap::TTC3, 0x10 | 0x20 | 0x80 | 0x08);
    // zero-length NULL pieces
    set(ccap::TTC2, 0x04);
    // DRCP
    set(ccap::OCI2, 0x10);
    set(ccap::CLIENT_FN, 12);
    set(ccap::SESS_SIGNATURE_VERSION, ccap::FIELD_VERSION_12_2);
    // in-band notifications, explicit boundaries, fast renegotiation
    set(ccap::TTC4, 0x04 | 0x40 | 0x02);
    c
}

/// The runtime capabilities BIcraft sends (8.1 compatibility, zero copy, 32 KB strings).
pub fn runtime_caps() -> Vec<u8> {
    let mut c = vec![0u8; rcap::MAX];
    if let Some(b) = c.get_mut(rcap::COMPAT) {
        *b = 2;
    }
    if let Some(b) = c.get_mut(rcap::TTC) {
        *b = 0x01 | 0x04;
    }
    c
}

// The data types a client declares in its data-types message: (type, the type it converts to,
// representation: 0 native, 1 universal, 10 Oracle). These are interoperability constants
// (python-oracledb, src/oracledb/impl/thin/messages/data_types.pyx, DATA_TYPES, at commit
// 91355e451d771dc6783a477256fe2a69be6dbd51, UPL-1.0 OR Apache-2.0; THIRD_PARTY_NOTICES.md):
// the numbers only, resolved from that file's named constants; no code is copied.
#[rustfmt::skip]
pub const DATA_TYPES: &[(u16, u16, u16)] = &[
    (1, 1, 1), (2, 2, 10), (8, 8, 1), (12, 12, 10), (23, 23, 1), (24, 24, 1),
    (25, 25, 1), (26, 26, 1), (27, 27, 10), (28, 28, 1), (29, 29, 1), (30, 30, 1),
    (31, 31, 1), (32, 32, 1), (33, 33, 1), (10, 10, 1), (11, 11, 1), (40, 40, 1),
    (41, 41, 1), (117, 117, 1), (120, 120, 1), (290, 290, 1), (291, 291, 1), (292, 292, 1),
    (293, 293, 1), (294, 294, 1), (298, 298, 1), (299, 299, 1), (300, 300, 1), (301, 301, 1),
    (302, 302, 1), (303, 303, 1), (304, 304, 1), (305, 305, 1), (306, 306, 1), (307, 307, 1),
    (308, 308, 1), (309, 309, 1), (310, 310, 1), (311, 311, 1), (312, 312, 1), (313, 313, 1),
    (315, 315, 1), (316, 316, 1), (317, 317, 1), (318, 318, 1), (319, 319, 1), (320, 320, 1),
    (321, 321, 1), (322, 322, 1), (323, 323, 1), (327, 327, 1), (328, 328, 1), (329, 329, 1),
    (331, 331, 1), (333, 333, 1), (334, 334, 1), (335, 335, 1), (336, 336, 1), (337, 337, 1),
    (338, 338, 1), (339, 339, 1), (340, 340, 1), (341, 341, 1), (342, 342, 1), (343, 343, 1),
    (344, 344, 1), (345, 345, 1), (346, 346, 1), (348, 348, 1), (349, 349, 1), (354, 354, 1),
    (355, 355, 1), (359, 359, 1), (363, 363, 1), (380, 380, 1), (381, 381, 1), (382, 382, 1),
    (383, 383, 1), (384, 384, 1), (385, 385, 1), (386, 386, 1), (387, 387, 1), (388, 388, 1),
    (389, 389, 1), (390, 390, 1), (391, 391, 1), (393, 393, 1), (394, 394, 1), (395, 395, 1),
    (396, 396, 1), (397, 397, 1), (398, 398, 1), (399, 399, 1), (400, 400, 1), (401, 401, 1),
    (404, 404, 1), (405, 405, 1), (406, 406, 1), (407, 407, 1), (413, 413, 1), (414, 414, 1),
    (415, 415, 1), (416, 416, 1), (417, 417, 1), (418, 418, 1), (419, 419, 1), (420, 420, 1),
    (421, 421, 1), (422, 422, 1), (423, 423, 1), (424, 424, 1), (425, 425, 1), (426, 426, 1),
    (427, 427, 1), (429, 429, 1), (430, 430, 1), (431, 431, 1), (432, 432, 1), (433, 433, 1),
    (449, 449, 1), (450, 450, 1), (454, 454, 1), (455, 455, 1), (456, 456, 1), (457, 457, 1),
    (458, 458, 1), (459, 459, 1), (460, 460, 1), (461, 461, 1), (462, 462, 1), (463, 463, 1),
    (466, 466, 1), (467, 467, 1), (468, 468, 1), (469, 469, 1), (470, 470, 1), (471, 471, 1),
    (472, 472, 1), (473, 473, 1), (474, 474, 1), (475, 475, 1), (476, 476, 1), (477, 477, 1),
    (478, 478, 1), (479, 479, 1), (480, 480, 1), (481, 481, 1), (482, 482, 1), (483, 483, 1),
    (484, 484, 1), (485, 485, 1), (486, 486, 1), (490, 490, 1), (491, 491, 1), (492, 492, 1),
    (493, 493, 1), (494, 494, 1), (495, 495, 1), (496, 496, 1), (498, 498, 1), (499, 499, 1),
    (500, 500, 1), (501, 501, 1), (502, 502, 1), (509, 509, 1), (510, 510, 1), (513, 513, 1),
    (514, 514, 1), (516, 516, 1), (517, 517, 1), (518, 518, 1), (519, 519, 1), (520, 520, 1),
    (521, 521, 1), (522, 522, 1), (523, 523, 1), (524, 524, 1), (525, 525, 1), (526, 526, 1),
    (527, 527, 1), (528, 528, 1), (529, 529, 1), (530, 530, 1), (531, 531, 1), (532, 532, 1),
    (533, 533, 1), (534, 534, 1), (535, 535, 1), (536, 536, 1), (537, 537, 1), (538, 538, 1),
    (539, 539, 1), (540, 540, 1), (541, 541, 1), (542, 542, 1), (543, 543, 1), (560, 560, 1),
    (565, 565, 1), (572, 572, 1), (573, 573, 1), (574, 574, 1), (575, 575, 1), (576, 576, 1),
    (578, 578, 1), (563, 563, 1), (564, 564, 1), (579, 579, 1), (580, 580, 1), (581, 581, 1),
    (582, 582, 1), (583, 583, 1), (584, 584, 1), (585, 585, 1), (3, 2, 10), (4, 2, 10),
    (5, 1, 1), (6, 2, 10), (7, 2, 10), (9, 1, 1), (15, 1, 1), (39, 39, 1),
    (68, 2, 10), (91, 2, 10), (94, 1, 1), (95, 23, 1), (96, 96, 1), (97, 96, 1),
    (100, 100, 1), (101, 101, 1), (102, 102, 1), (104, 11, 1), (106, 106, 1), (108, 109, 1),
    (109, 109, 1), (110, 111, 1), (111, 111, 1), (112, 112, 1), (113, 113, 1), (114, 114, 1),
    (115, 115, 1), (116, 102, 1), (119, 119, 1), (198, 198, 1), (146, 146, 1), (152, 2, 10),
    (153, 2, 10), (154, 2, 10), (155, 1, 1), (156, 12, 10), (172, 2, 10), (178, 178, 1),
    (179, 179, 1), (180, 180, 1), (181, 181, 1), (182, 182, 1), (183, 183, 1), (184, 12, 10),
    (185, 185, 1), (186, 186, 1), (187, 187, 1), (188, 188, 1), (189, 189, 1), (190, 190, 1),
    (195, 112, 1), (196, 113, 1), (197, 114, 1), (208, 208, 1), (231, 231, 1), (232, 231, 1),
    (233, 233, 1), (241, 109, 1), (252, 252, 1), (590, 590, 1), (591, 591, 1), (592, 592, 1),
    (613, 613, 1), (614, 614, 1), (615, 615, 1), (616, 616, 1), (611, 611, 1), (612, 612, 1),
    (593, 593, 1), (594, 594, 1), (595, 595, 1), (596, 596, 1), (597, 597, 1), (598, 598, 1),
    (599, 599, 1), (600, 600, 1), (601, 601, 1), (602, 602, 1), (603, 603, 1), (604, 604, 1),
    (605, 605, 1), (622, 622, 1), (623, 623, 1), (624, 624, 1), (625, 625, 1), (626, 626, 1),
    (627, 627, 1), (628, 628, 1), (629, 629, 1), (630, 630, 1), (631, 631, 1), (632, 632, 1),
    (637, 637, 1), (638, 638, 1), (636, 636, 1), (639, 639, 1), (663, 663, 1), (640, 640, 1),
    (652, 652, 1), (646, 646, 1), (647, 647, 1), (127, 127, 1), (660, 660, 1), (661, 661, 1),
    (665, 665, 1), (668, 668, 1), (669, 669, 1), (670, 670, 1),
];

/// What stopped a read: a marker packet in the middle of an answer (the caller resets the
/// connection and reads the error that follows), or an error.
#[derive(Debug)]
pub enum Fault {
    Marker,
    Error(ConnectError),
}

impl From<ConnectError> for Fault {
    fn from(e: ConnectError) -> Self {
        Fault::Error(e)
    }
}

impl Fault {
    /// The error, a marker being one where none may come.
    pub fn into_error(self) -> ConnectError {
        match self {
            Fault::Error(e) => e,
            Fault::Marker => protocol("an unexpected marker packet"),
        }
    }
}

/// A protocol error (a malformed or truncated message): the connection is not reused.
pub fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
pub fn stopped(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped(PRODUCT, message)
}

/// A protocol fault.
pub fn bad(message: impl Into<String>) -> Fault {
    Fault::Error(protocol(message))
}

/// An I/O error of the connection.
pub fn io_error(e: &std::io::Error) -> ConnectError {
    bicraft_data::wire::io_error(PRODUCT, e)
}

/// A feature BIcraft does not support.
pub fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message.into())
}

/// The length byte of a null byte string.
pub const NULL_LENGTH: u8 = 255;
/// The length byte of a chunked byte string.
pub const LONG_LENGTH: u8 = 254;
/// The longest byte string sent in one piece.
pub const MAX_SHORT_LENGTH: usize = 252;
/// The chunks a long byte string is sent in.
pub const CHUNK_SIZE: usize = 32767;

/// A source of TTC bytes: the packets of an answer as they arrive, or a slice.
pub trait Ttc {
    fn u8(&mut self) -> Result<u8, Fault>;
    /// The next `n` bytes, appended to `out`.
    fn take_into(&mut self, n: usize, out: &mut Vec<u8>) -> Result<(), Fault>;

    fn take(&mut self, n: usize) -> Result<Vec<u8>, Fault> {
        let mut v = Vec::with_capacity(n.min(1 << 16));
        self.take_into(n, &mut v)?;
        Ok(v)
    }

    fn skip(&mut self, n: usize) -> Result<(), Fault> {
        for _ in 0..n {
            self.u8()?;
        }
        Ok(())
    }

    fn u16be(&mut self) -> Result<u16, Fault> {
        Ok(u16::from_be_bytes([self.u8()?, self.u8()?]))
    }

    fn u16le(&mut self) -> Result<u16, Fault> {
        Ok(u16::from_le_bytes([self.u8()?, self.u8()?]))
    }

    fn u32be(&mut self) -> Result<u32, Fault> {
        Ok(u32::from_be_bytes([
            self.u8()?,
            self.u8()?,
            self.u8()?,
            self.u8()?,
        ]))
    }

    /// A universal integer of at most `max` bytes, its sign (a negative one only when `signed`).
    fn universal(&mut self, max: u8, signed: bool) -> Result<(u64, bool), Fault> {
        let first = self.u8()?;
        let negative = first & 0x80 != 0;
        if negative && !signed {
            return Err(bad("a negative unsigned integer"));
        }
        let len = first & 0x7f;
        if len > max {
            return Err(bad(format!("an integer of {len} bytes where {max} at most fit")));
        }
        let mut v = 0u64;
        for _ in 0..len {
            v = (v << 8) | u64::from(self.u8()?);
        }
        Ok((v, negative))
    }

    fn ub2(&mut self) -> Result<u16, Fault> {
        let (v, _) = self.universal(2, false)?;
        u16::try_from(v).map_err(|_| bad("a 2-byte integer out of range"))
    }

    fn ub4(&mut self) -> Result<u32, Fault> {
        let (v, _) = self.universal(4, false)?;
        u32::try_from(v).map_err(|_| bad("a 4-byte integer out of range"))
    }

    fn ub8(&mut self) -> Result<u64, Fault> {
        Ok(self.universal(8, false)?.0)
    }

    fn sb2(&mut self) -> Result<i64, Fault> {
        self.signed(2)
    }

    fn sb4(&mut self) -> Result<i64, Fault> {
        self.signed(4)
    }

    fn signed(&mut self, max: u8) -> Result<i64, Fault> {
        let (v, negative) = self.universal(max, true)?;
        let v = i64::try_from(v).map_err(|_| bad("a signed integer out of range"))?;
        Ok(if negative { -v } else { v })
    }

    /// A byte string: a length byte (0 or 255: null), its bytes, or chunks (254); at most `max`
    /// bytes in all.
    fn bytes(&mut self, max: usize) -> Result<Option<Vec<u8>>, Fault> {
        let len = self.u8()?;
        match len {
            0 | NULL_LENGTH => Ok(None),
            LONG_LENGTH => {
                let mut out = Vec::new();
                loop {
                    let n = usize::try_from(self.ub4()?).map_err(|_| bad("a chunk too long"))?;
                    if n == 0 {
                        return Ok(Some(out));
                    }
                    if out.len().saturating_add(n) > max {
                        return Err(Fault::Error(ConnectError::new(
                            ConnectErrorKind::Limit,
                            format!("{PRODUCT}: a value longer than {max} bytes"),
                        )));
                    }
                    self.take_into(n, &mut out)?;
                }
            }
            n => {
                let n = usize::from(n);
                if n > max {
                    return Err(bad(format!("a value longer than {max} bytes")));
                }
                self.take(n).map(Some)
            }
        }
    }

    /// A 4-byte length, then (when not zero) a byte string.
    fn bytes_with_length(&mut self, max: usize) -> Result<Option<Vec<u8>>, Fault> {
        if self.ub4()? == 0 {
            return Ok(None);
        }
        self.bytes(max)
    }

    /// [`Ttc::bytes_with_length`] as UTF-8 text (invalid sequences replaced).
    fn str_with_length(&mut self, max: usize) -> Result<Option<String>, Fault> {
        Ok(self
            .bytes_with_length(max)?
            .map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    /// Bytes up to and including a NUL, at most `max` before it.
    fn until_nul(&mut self, max: usize) -> Result<Vec<u8>, Fault> {
        let mut out = Vec::new();
        loop {
            match self.u8()? {
                0 => return Ok(out),
                b if out.len() < max => out.push(b),
                _ => return Err(bad("a text without its end")),
            }
        }
    }
}

/// TTC bytes from a slice (tests, the fake server, and fuzzing).
#[derive(Debug, Clone)]
pub struct Rd<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.pos)
    }

    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }
}

impl Ttc for Rd<'_> {
    fn u8(&mut self) -> Result<u8, Fault> {
        let v = *self
            .b
            .get(self.pos)
            .ok_or_else(|| bad("the message ended early"))?;
        self.pos += 1;
        Ok(v)
    }

    fn take_into(&mut self, n: usize, out: &mut Vec<u8>) -> Result<(), Fault> {
        let end = self.pos.checked_add(n).ok_or_else(|| bad("a length too large"))?;
        let s = self
            .b
            .get(self.pos..end)
            .ok_or_else(|| bad("the message ended early"))?;
        out.extend_from_slice(s);
        self.pos = end;
        Ok(())
    }

    fn skip(&mut self, n: usize) -> Result<(), Fault> {
        let end = self.pos.checked_add(n).ok_or_else(|| bad("a length too large"))?;
        if end > self.b.len() {
            return Err(bad("the message ended early"));
        }
        self.pos = end;
        Ok(())
    }
}

/// A TTC message being written.
#[derive(Debug, Default, Clone)]
pub struct Wr(pub Vec<u8>);

impl Wr {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }

    pub fn raw(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }

    pub fn u16be(&mut self, v: u16) -> &mut Self {
        self.raw(&v.to_be_bytes())
    }

    pub fn u16le(&mut self, v: u16) -> &mut Self {
        self.raw(&v.to_le_bytes())
    }

    pub fn u32be(&mut self, v: u32) -> &mut Self {
        self.raw(&v.to_be_bytes())
    }

    /// A universal unsigned integer.
    pub fn ub8(&mut self, v: u64) -> &mut Self {
        let bytes = v.to_be_bytes();
        let skip = bytes.iter().take_while(|b| **b == 0).count();
        let len = bytes.len() - skip;
        // the shortest length of 1, 2, 4 or 8 bytes that holds it
        let width = match len {
            0 => 0,
            1 => 1,
            2 => 2,
            3 | 4 => 4,
            _ => 8,
        };
        self.u8(width as u8);
        let start = bytes.len() - width;
        self.raw(bytes.get(start..).unwrap_or(&[]))
    }

    pub fn ub4(&mut self, v: u32) -> &mut Self {
        self.ub8(u64::from(v))
    }

    pub fn ub2(&mut self, v: u16) -> &mut Self {
        self.ub8(u64::from(v))
    }

    /// A signed universal integer.
    pub fn sb8(&mut self, v: i64) -> &mut Self {
        let start = self.0.len();
        self.ub8(v.unsigned_abs());
        if v < 0
            && let Some(b) = self.0.get_mut(start)
        {
            *b |= 0x80;
        }
        self
    }

    /// A byte string: short, or in chunks.
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        if b.len() <= MAX_SHORT_LENGTH {
            self.u8(b.len() as u8);
            return self.raw(b);
        }
        self.u8(LONG_LENGTH);
        for chunk in b.chunks(CHUNK_SIZE) {
            self.ub4(chunk.len() as u32);
            self.raw(chunk);
        }
        self.ub4(0)
    }

    /// A 4-byte length, then the byte string (nothing more for none).
    pub fn bytes_with_two_lengths(&mut self, b: Option<&[u8]>) -> &mut Self {
        match b {
            None => self.ub4(0),
            Some(b) => {
                self.ub4(u32::try_from(b.len()).unwrap_or(u32::MAX));
                if !b.is_empty() {
                    self.bytes(b);
                }
                self
            }
        }
    }

    /// A key, its value and its flags (the sign-in's pairs).
    pub fn key_value(&mut self, key: &str, value: &str, flags: u32) -> &mut Self {
        self.bytes_with_two_lengths(Some(key.as_bytes()));
        self.bytes_with_two_lengths(Some(value.as_bytes()));
        self.ub4(flags)
    }
}

/// A packet header: the length (4 bytes once the connection is accepted, else 2 bytes and a
/// zero checksum), the type, the flags, a zero header checksum.
pub fn header(len: usize, ptype: u8, flags: u8, large: bool) -> Result<[u8; 8], ConnectError> {
    let mut h = [0u8; 8];
    if large {
        let l = u32::try_from(len).map_err(|_| stopped("a packet too large"))?;
        h[..4].copy_from_slice(&l.to_be_bytes());
    } else {
        let l = u16::try_from(len).map_err(|_| stopped("a packet too large"))?;
        h[..2].copy_from_slice(&l.to_be_bytes());
    }
    h[4] = ptype;
    h[5] = flags;
    Ok(h)
}

/// The length a packet header gives (`large`: 4 bytes, else 2), checked against `max`.
pub fn packet_len(h: &[u8; 8], large: bool, max: usize) -> Result<usize, ConnectError> {
    let len = if large {
        usize::try_from(u32::from_be_bytes([h[0], h[1], h[2], h[3]])).unwrap_or(usize::MAX)
    } else {
        usize::from(u16::from_be_bytes([h[0], h[1]]))
    };
    if len < 8 {
        return Err(protocol(format!("a packet of {len} bytes")));
    }
    if len > max {
        return Err(protocol(format!(
            "a packet of {len} bytes, more than the {max} agreed"
        )));
    }
    Ok(len)
}

/// A whole packet: header and body.
pub fn packet(ptype: u8, flags: u8, body: &[u8], large: bool) -> Result<Vec<u8>, ConnectError> {
    let len = body
        .len()
        .checked_add(8)
        .ok_or_else(|| stopped("a packet too large"))?;
    let mut p = Vec::with_capacity(len);
    p.extend_from_slice(&header(len, ptype, flags, large)?);
    p.extend_from_slice(body);
    Ok(p)
}

/// The body of a connect packet for `connect_data` (written after it when it fits, else sent
/// in a data packet of its own: [`MAX_CONNECT_DATA`]).
pub fn connect_body(connect_data: &[u8], sdu: u32) -> Result<Vec<u8>, ConnectError> {
    let len = u16::try_from(connect_data.len()).map_err(|_| stopped("connect data too long"))?;
    let sdu16 = u16::try_from(sdu.min(u32::from(u16::MAX))).unwrap_or(u16::MAX);
    let nsi = NSI_SUPPORT_SECURITY_RENEG | NSI_NA_DISABLED;
    let mut w = Wr::new();
    w.u16be(VERSION_DESIRED)
        .u16be(VERSION_MINIMUM)
        .u16be(GSO_DONT_CARE)
        .u16be(sdu16)
        .u16be(sdu16)
        .u16be(PROTOCOL_CHARACTERISTICS)
        .u16be(0)
        .u16be(1)
        .u16be(len)
        .u16be(CONNECT_DATA_OFFSET)
        .u32be(0)
        .u8(nsi)
        .u8(nsi)
        .raw(&[0u8; 24])
        .u32be(sdu)
        .u32be(sdu)
        .u32be(0)
        .u32be(0);
    if connect_data.len() <= MAX_CONNECT_DATA {
        w.raw(connect_data);
    }
    Ok(w.0)
}

/// What an accept packet says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accept {
    pub version: u16,
    pub options: u16,
    pub sdu: u32,
    /// Native network encryption is required (BIcraft does not speak it).
    pub needs_nna: bool,
}

/// Parses an accept packet's body.
pub fn accept(body: &[u8]) -> Result<Accept, ConnectError> {
    let mut r = Rd::new(body);
    let f = |e: Fault| e.into_error();
    let version = r.u16be().map_err(f)?;
    let options = r.u16be().map_err(f)?;
    r.skip(10).map_err(f)?;
    let flags1 = r.u8().map_err(f)?;
    r.skip(9).map_err(f)?;
    let sdu = r.u32be().map_err(f)?;
    Ok(Accept {
        version,
        options,
        sdu,
        needs_nna: flags1 & NSI_NA_REQUIRED != 0,
    })
}

/// The ORA/TNS error number of a refuse packet's text (`…(ERR=12514)…`), 0 when none.
pub fn refuse_code(body: &[u8]) -> (u32, String) {
    let mut r = Rd::new(body);
    let text = (|| -> Result<String, Fault> {
        r.skip(2)?;
        let n = usize::from(r.u16be()?);
        let t = r.take(n.min(r.remaining()))?;
        Ok(String::from_utf8_lossy(&t).into_owned())
    })()
    .unwrap_or_default();
    let code = text
        .find("(ERR=")
        .and_then(|i| text.get(i + 5..))
        .and_then(|rest| rest.split(')').next())
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0);
    (code, text)
}

/// The address and the new connect data of a redirect packet's body (its first two bytes give
/// the length of the data, which may follow in a data packet).
pub fn redirect_target(data: &[u8]) -> Result<(String, u16, String), ConnectError> {
    let text = String::from_utf8_lossy(data);
    let (address, connect) = text
        .split_once('\0')
        .ok_or_else(|| protocol("a redirect without its connect data"))?;
    let find = |key: &str| -> Option<String> {
        let upper = address.to_ascii_uppercase();
        let i = upper.find(&format!("({key}="))?;
        let rest = address.get(i + key.len() + 2..)?;
        Some(rest.split(')').next()?.trim().to_string())
    };
    let host = find("HOST").ok_or_else(|| protocol("a redirect without a host"))?;
    let port = find("PORT")
        .and_then(|p| p.parse::<u16>().ok())
        .filter(|p| *p > 0)
        .ok_or_else(|| protocol("a redirect without a port"))?;
    if host.is_empty() || host.len() > 253 {
        return Err(protocol("a redirect to a host name that is not one"));
    }
    Ok((host, port, connect.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn universal_integers_round_trip() {
        for v in [0u64, 1, 255, 256, 65_535, 65_536, u64::from(u32::MAX), u64::MAX] {
            let mut w = Wr::new();
            w.ub8(v);
            let mut r = Rd::new(&w.0);
            assert_eq!(r.ub8().unwrap(), v);
            assert!(r.is_empty());
        }
        let mut w = Wr::new();
        w.sb8(-300);
        assert_eq!(Rd::new(&w.0).sb4().unwrap(), -300);
        // an unsigned integer is never negative, and a 2-byte one holds 2 bytes at most
        assert!(Rd::new(&[0x81, 1]).ub4().is_err());
        assert!(Rd::new(&[3, 1, 2, 3]).ub2().is_err());
    }

    #[test]
    fn byte_strings_short_and_chunked() {
        let long = vec![7u8; 70_000];
        let mut w = Wr::new();
        w.bytes(b"abc").bytes(&long).u8(0);
        let mut r = Rd::new(&w.0);
        assert_eq!(r.bytes(10).unwrap().as_deref(), Some(&b"abc"[..]));
        assert_eq!(r.bytes(100_000).unwrap().unwrap().len(), 70_000);
        assert_eq!(r.bytes(10).unwrap(), None);
        // the cap holds for a chunked value too
        let mut r = Rd::new(&w.0);
        r.bytes(10).unwrap();
        assert!(r.bytes(1000).is_err());
    }

    #[test]
    fn packets_and_their_bounds() {
        let p = packet(packet::DATA, 0, &[1, 2, 3], true).unwrap();
        let h: [u8; 8] = p[..8].try_into().unwrap();
        assert_eq!(packet_len(&h, true, 100).unwrap(), 11);
        assert!(packet_len(&h, true, 10).is_err());
        assert!(packet_len(&[0, 0, 0, 3, 6, 0, 0, 0], true, 100).is_err());
        let c = connect_body(b"(DESCRIPTION=)", SDU).unwrap();
        assert_eq!(usize::from(CONNECT_DATA_OFFSET), c.len() - 14 + 8);
        assert_eq!(compile_caps(13)[ccap::FIELD_VERSION], 13);
        assert_eq!(DATA_TYPES.len(), 322);
    }

    #[test]
    fn refuse_and_redirect_texts() {
        let text = b"(DESCRIPTION=(ERR=12514)(VSNNUM=0))";
        let mut body = vec![0u8, 0];
        body.extend_from_slice(&(text.len() as u16).to_be_bytes());
        body.extend_from_slice(text);
        assert_eq!(refuse_code(&body).0, 12514);
        assert_eq!(refuse_code(&[1]).0, 0);
        let (h, p, c) =
            redirect_target(b"(ADDRESS=(PROTOCOL=tcp)(HOST=db2.example.com)(PORT=1522))\0(DESCRIPTION=(x))")
                .unwrap();
        assert_eq!(
            (h.as_str(), p, c.as_str()),
            ("db2.example.com", 1522, "(DESCRIPTION=(x))")
        );
        assert!(redirect_target(b"(ADDRESS=(HOST=h)(PORT=0))\0x").is_err());
        assert!(redirect_target(b"no nul").is_err());
    }
}
