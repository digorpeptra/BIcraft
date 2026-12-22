//! The few DER fields of X.509 certificates (RFC 5280) that the OCSP check of client certificates
//! reads, and the signatures it verifies with aws-lc-rs: a bounded reader over hostile bytes.
//! Role: parse token (server)
//!
//! Only what [`crate::ocsp`] needs: the signed part, the serial number, the issuer and subject
//! names as encoded, the validity dates, the public key, the OCSP responders of the Authority
//! Information Access extension and whether the extended key usage allows OCSP signing. The
//! reader never recurses on input-controlled depth and refuses lengths past the input.

use aws_lc_rs::signature;

/// Why bytes are not the DER expected.
pub(crate) type Bad = &'static str;

pub(crate) const BOOLEAN: u8 = 0x01;
pub(crate) const INTEGER: u8 = 0x02;
pub(crate) const BIT_STRING: u8 = 0x03;
pub(crate) const OCTET_STRING: u8 = 0x04;
pub(crate) const NULL: u8 = 0x05;
pub(crate) const OID: u8 = 0x06;
pub(crate) const ENUMERATED: u8 = 0x0a;
pub(crate) const SEQUENCE: u8 = 0x30;
pub(crate) const UTC_TIME: u8 = 0x17;
pub(crate) const GENERALIZED_TIME: u8 = 0x18;

/// The tag of a constructed context-specific element `[n]` (an explicit tag).
pub(crate) const fn context(n: u8) -> u8 {
    0xa0 | n
}

// object identifiers, as their DER contents
pub(crate) const OID_SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
pub(crate) const OID_SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
pub(crate) const OID_SHA384: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02];
pub(crate) const OID_SHA512: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03];
/// id-pkix-ocsp-basic (RFC 6960 §4.2.1)
pub(crate) const OID_OCSP_BASIC: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x01];
/// id-pkix-ocsp-nonce (RFC 6960 §4.4.1)
pub(crate) const OID_OCSP_NONCE: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x02];
/// id-ad-ocsp, an access method of the Authority Information Access extension
const OID_AD_OCSP: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01];
/// id-pe-authorityInfoAccess (RFC 5280 §4.2.2.1)
const OID_AIA: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x01];
/// id-ce-extKeyUsage
const OID_EKU: &[u8] = &[0x55, 0x1d, 0x25];
/// id-kp-OCSPSigning
const OID_KP_OCSP_SIGNING: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x09];
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_P384: &[u8] = &[0x2b, 0x81, 0x04, 0x00, 0x22];
const OID_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const OID_RSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
const OID_RSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c];
const OID_RSA_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d];
const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_ECDSA_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03];
const OID_ED25519: &[u8] = &[0x2b, 0x65, 0x70];

/// The most OCSP responders kept from one certificate.
const MAX_RESPONDERS: usize = 8;

/// One DER element: its tag, its contents, and its whole encoding (tag and length included).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tlv<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    pub whole: &'a [u8],
}

/// Reads the elements of a DER sequence's contents one after the other.
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { rest: bytes }
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// The next element: one-byte tags only, definite lengths of at most four bytes.
    pub fn next(&mut self) -> Result<Tlv<'a>, Bad> {
        let all = self.rest;
        let (&tag, rest) = all.split_first().ok_or("truncated DER")?;
        if tag & 0x1f == 0x1f {
            return Err("a DER tag past 30");
        }
        let (&first, mut rest) = rest.split_first().ok_or("truncated DER")?;
        let len = if first < 0x80 {
            usize::from(first)
        } else {
            let n = usize::from(first & 0x7f);
            if n == 0 || n > 4 {
                return Err("an unsupported DER length");
            }
            let (bytes, after) = rest.split_at_checked(n).ok_or("truncated DER")?;
            rest = after;
            bytes.iter().try_fold(0usize, |len, b| {
                len.checked_mul(256)
                    .and_then(|l| l.checked_add(usize::from(*b)))
                    .ok_or("a DER length past memory")
            })?
        };
        let (body, after) = rest.split_at_checked(len).ok_or("truncated DER")?;
        let used = all.len().checked_sub(after.len()).ok_or("truncated DER")?;
        let whole = all.get(..used).ok_or("truncated DER")?;
        self.rest = after;
        Ok(Tlv { tag, body, whole })
    }

    /// The next element, which must have tag `tag`.
    pub fn expect(&mut self, tag: u8) -> Result<Tlv<'a>, Bad> {
        let t = self.next()?;
        if t.tag != tag {
            return Err("an unexpected DER element");
        }
        Ok(t)
    }

    /// The next element when it has tag `tag`, else nothing read.
    pub fn optional(&mut self, tag: u8) -> Result<Option<Tlv<'a>>, Bad> {
        if self.rest.first() == Some(&tag) {
            self.expect(tag).map(Some)
        } else {
            Ok(None)
        }
    }
}

/// The one element `bytes` holds, with tag `tag` and nothing after it.
pub(crate) fn single(bytes: &[u8], tag: u8) -> Result<Tlv<'_>, Bad> {
    let mut r = Reader::new(bytes);
    let t = r.expect(tag)?;
    if !r.is_empty() {
        return Err("bytes after the DER element");
    }
    Ok(t)
}

/// The OID of an AlgorithmIdentifier (its parameters are not read).
pub(crate) fn algorithm(seq: Tlv<'_>) -> Result<&[u8], Bad> {
    Ok(Reader::new(seq.body).expect(OID)?.body)
}

/// The bits of a BIT STRING with no unused bit.
pub(crate) fn bits(t: Tlv<'_>) -> Result<&[u8], Bad> {
    match t.body.split_first() {
        Some((0, bits)) => Ok(bits),
        _ => Err("a BIT STRING with unused bits"),
    }
}

/// A subject public key: its algorithm, the named curve of an EC key, and the key bits.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PublicKey<'a> {
    pub alg: &'a [u8],
    pub curve: Option<&'a [u8]>,
    pub bits: &'a [u8],
}

/// The fields of a certificate the OCSP check reads.
#[derive(Debug)]
pub(crate) struct Cert<'a> {
    /// The signed part, whole.
    pub tbs: &'a [u8],
    pub sig_alg: &'a [u8],
    pub signature: &'a [u8],
    /// The serial number's INTEGER contents.
    pub serial: &'a [u8],
    /// The issuer and subject names, whole.
    pub issuer: &'a [u8],
    pub subject: &'a [u8],
    /// Unix seconds.
    pub not_before: i64,
    pub not_after: i64,
    pub key: PublicKey<'a>,
    /// The `http` and other URIs of the OCSP responders the certificate names.
    pub ocsp_urls: Vec<&'a str>,
    /// The extended key usage includes id-kp-OCSPSigning.
    pub ocsp_signing: bool,
}

/// The fields of the DER certificate `der`.
pub(crate) fn parse_cert(der: &[u8]) -> Result<Cert<'_>, Bad> {
    let cert = single(der, SEQUENCE)?;
    let mut c = Reader::new(cert.body);
    let tbs = c.expect(SEQUENCE)?;
    let sig_alg = algorithm(c.expect(SEQUENCE)?)?;
    let signature = bits(c.expect(BIT_STRING)?)?;
    let mut t = Reader::new(tbs.body);
    t.optional(context(0))?;
    let serial = t.expect(INTEGER)?.body;
    t.expect(SEQUENCE)?;
    let issuer = t.expect(SEQUENCE)?.whole;
    let mut validity = Reader::new(t.expect(SEQUENCE)?.body);
    let not_before = time(validity.next()?)?;
    let not_after = time(validity.next()?)?;
    let subject = t.expect(SEQUENCE)?.whole;
    let mut spki = Reader::new(t.expect(SEQUENCE)?.body);
    let mut key_alg = Reader::new(spki.expect(SEQUENCE)?.body);
    let alg = key_alg.expect(OID)?.body;
    let curve = key_alg.optional(OID)?.map(|o| o.body);
    let key = PublicKey {
        alg,
        curve,
        bits: bits(spki.expect(BIT_STRING)?)?,
    };
    let mut cert = Cert {
        tbs: tbs.whole,
        sig_alg,
        signature,
        serial,
        issuer,
        subject,
        not_before,
        not_after,
        key,
        ocsp_urls: Vec::new(),
        ocsp_signing: false,
    };
    // issuerUniqueID [1] and subjectUniqueID [2] (implicit, primitive), then extensions [3]
    t.optional(0x81)?;
    t.optional(0x82)?;
    if let Some(exts) = t.optional(context(3))? {
        let mut list = Reader::new(single(exts.body, SEQUENCE)?.body);
        while !list.is_empty() {
            let mut ext = Reader::new(list.expect(SEQUENCE)?.body);
            let id = ext.expect(OID)?.body;
            ext.optional(BOOLEAN)?;
            let value = ext.expect(OCTET_STRING)?.body;
            if id == OID_AIA {
                let mut access = Reader::new(single(value, SEQUENCE)?.body);
                while !access.is_empty() {
                    let mut desc = Reader::new(access.expect(SEQUENCE)?.body);
                    let method = desc.expect(OID)?.body;
                    let location = desc.next()?;
                    // uniformResourceIdentifier [6] IA5String
                    if method == OID_AD_OCSP && location.tag == 0x86 && cert.ocsp_urls.len() < MAX_RESPONDERS
                    {
                        let url =
                            std::str::from_utf8(location.body).map_err(|_| "a responder URI not ASCII")?;
                        cert.ocsp_urls.push(url);
                    }
                }
            } else if id == OID_EKU {
                let mut usages = Reader::new(single(value, SEQUENCE)?.body);
                while !usages.is_empty() {
                    if usages.expect(OID)?.body == OID_KP_OCSP_SIGNING {
                        cert.ocsp_signing = true;
                    }
                }
            }
        }
    }
    Ok(cert)
}

/// A UTCTime (`YYMMDDHHMMSSZ`, years 1950 to 2049) or GeneralizedTime (`YYYYMMDDHHMMSSZ`, an
/// optional fraction of a second ignored) as Unix seconds.
pub(crate) fn time(t: Tlv<'_>) -> Result<i64, Bad> {
    const BAD: Bad = "a malformed time";
    let text = t.body;
    let (year, rest) = match t.tag {
        UTC_TIME => {
            let (yy, rest) = text.split_at_checked(2).ok_or(BAD)?;
            let yy = digits(yy).ok_or(BAD)?;
            (if yy < 50 { 2000 + yy } else { 1900 + yy }, rest)
        }
        GENERALIZED_TIME => {
            let (yyyy, rest) = text.split_at_checked(4).ok_or(BAD)?;
            (digits(yyyy).ok_or(BAD)?, rest)
        }
        _ => return Err(BAD),
    };
    let (fields, zone) = rest.split_at_checked(10).ok_or(BAD)?;
    let field = |i: usize| fields.get(i..i + 2).and_then(digits).ok_or(BAD);
    let zone = match zone {
        [b'.', frac @ .., b'Z']
            if t.tag == GENERALIZED_TIME && !frac.is_empty() && frac.iter().all(u8::is_ascii_digit) =>
        {
            b"Z".as_slice()
        }
        z => z,
    };
    if zone != b"Z" {
        return Err(BAD);
    }
    let small = |v: i32| i8::try_from(v).map_err(|_| BAD);
    let dt = jiff::civil::DateTime::new(
        i16::try_from(year).map_err(|_| BAD)?,
        small(field(0)?)?,
        small(field(2)?)?,
        small(field(4)?)?,
        small(field(6)?)?,
        small(field(8)?)?,
        0,
    )
    .map_err(|_| BAD)?;
    let ts = jiff::tz::TimeZone::UTC.to_timestamp(dt).map_err(|_| BAD)?;
    Ok(ts.as_second())
}

/// ASCII digits as a number.
fn digits(b: &[u8]) -> Option<i32> {
    b.iter().try_fold(0i32, |n, d| {
        d.is_ascii_digit()
            .then(|| n.checked_mul(10)?.checked_add(i32::from(d - b'0')))
            .flatten()
    })
}

/// Checks that `key` signed `message` with `signature` under the signature algorithm `alg` (an
/// OID): ECDSA P-256 or P-384 with SHA-256 or SHA-384, RSA PKCS#1 v1.5 with SHA-256, SHA-384 or
/// SHA-512 (2048 to 8192 bits), or Ed25519; aws-lc-rs verifies.
pub(crate) fn verify(key: &PublicKey<'_>, alg: &[u8], message: &[u8], signature: &[u8]) -> Result<(), Bad> {
    let ring_alg: &dyn signature::VerificationAlgorithm = match (key.alg, key.curve, alg) {
        (OID_EC_PUBLIC_KEY, Some(OID_P256), OID_ECDSA_SHA256) => &signature::ECDSA_P256_SHA256_ASN1,
        (OID_EC_PUBLIC_KEY, Some(OID_P256), OID_ECDSA_SHA384) => &signature::ECDSA_P256_SHA384_ASN1,
        (OID_EC_PUBLIC_KEY, Some(OID_P384), OID_ECDSA_SHA256) => &signature::ECDSA_P384_SHA256_ASN1,
        (OID_EC_PUBLIC_KEY, Some(OID_P384), OID_ECDSA_SHA384) => &signature::ECDSA_P384_SHA384_ASN1,
        (OID_RSA, _, OID_RSA_SHA256) => &signature::RSA_PKCS1_2048_8192_SHA256,
        (OID_RSA, _, OID_RSA_SHA384) => &signature::RSA_PKCS1_2048_8192_SHA384,
        (OID_RSA, _, OID_RSA_SHA512) => &signature::RSA_PKCS1_2048_8192_SHA512,
        (OID_ED25519, None, OID_ED25519) => &signature::ED25519,
        _ => return Err("an unsupported signature algorithm or key"),
    };
    signature::UnparsedPublicKey::new(ring_alg, key.bits)
        .verify(message, signature)
        .map_err(|_| "a signature that does not verify")
}
