//! Shared Key authorization of the Blob and Data Lake services (Microsoft Learn, *Authorize with
//! Shared Key*, version 2009-09-19 and later): the string to sign of a request, then its
//! HMAC-SHA256 under the decoded account key, in base64.
//!
//! The string to sign is the verb, eleven standard header lines (`Content-Encoding`,
//! `Content-Language`, `Content-Length` empty when zero, `Content-MD5`, `Content-Type`, `Date`
//! empty when `x-ms-date` is sent, `If-Modified-Since`, `If-Match`, `If-None-Match`,
//! `If-Unmodified-Since`, `Range`), the canonicalized `x-ms-` headers (lower-case names, sorted,
//! `name:value\n`) and the canonicalized resource (`/<account><encoded path>`, then each query
//! parameter on its own line as `name:value`, names in lower case and sorted, several values
//! sorted and joined with commas). bicraft only sends GET requests without a body or
//! conditional headers, so those lines are empty.
//!
//! The Table service signs a shorter string, the same for all its versions: the verb,
//! `Content-MD5`, `Content-Type`, the date (the `x-ms-date` value when it is sent: the line is
//! never empty), then the canonicalized resource `/<account><encoded path>` with only a `comp`
//! parameter appended (`?comp=<value>`), no `x-ms-` header ([`table_string_to_sign`]).
//!
//! Role: authorize request

use base64::Engine as _;

/// The string to sign of a request without body or standard headers: `verb`, its `x-ms-`
/// headers, the account, the request path as sent (percent-encoded, account segment included in
/// path style) and its query parameters, decoded.
pub fn string_to_sign(
    verb: &str,
    ms_headers: &[(&str, &str)],
    account: &str,
    encoded_path: &str,
    query: &[(&str, &str)],
) -> String {
    let mut out = String::with_capacity(256);
    out.push_str(verb);
    out.push('\n');
    // Content-Encoding … Range: eleven empty lines
    out.push_str(&"\n".repeat(11));
    let mut headers: Vec<(String, String)> = ms_headers
        .iter()
        .map(|(n, v)| {
            (
                n.trim().to_ascii_lowercase(),
                v.split_whitespace().collect::<Vec<_>>().join(" "),
            )
        })
        .filter(|(n, _)| n.starts_with("x-ms-"))
        .collect();
    headers.sort();
    for (n, v) in &headers {
        out.push_str(n);
        out.push(':');
        out.push_str(v);
        out.push('\n');
    }
    out.push('/');
    out.push_str(account);
    out.push_str(if encoded_path.is_empty() {
        "/"
    } else {
        encoded_path
    });
    let mut params: Vec<(String, Vec<&str>)> = Vec::new();
    for (n, v) in query {
        let n = n.to_ascii_lowercase();
        match params.iter_mut().find(|(k, _)| *k == n) {
            Some((_, vs)) => vs.push(v),
            None => params.push((n, vec![v])),
        }
    }
    params.sort_by(|a, b| a.0.cmp(&b.0));
    for (n, mut vs) in params {
        vs.sort_unstable();
        out.push('\n');
        out.push_str(&n);
        out.push(':');
        out.push_str(&vs.join(","));
    }
    out
}

/// The Table service's string to sign of a request without body: `verb`, empty `Content-MD5`
/// and `Content-Type`, `date` (the `x-ms-date` sent), `/<account><encoded path>` and `?comp=`
/// when the request has a `comp` parameter (no other query parameter is signed).
pub fn table_string_to_sign(
    verb: &str,
    date: &str,
    account: &str,
    encoded_path: &str,
    comp: Option<&str>,
) -> String {
    let mut out = format!("{verb}\n\n\n{date}\n/{account}");
    out.push_str(if encoded_path.is_empty() {
        "/"
    } else {
        encoded_path
    });
    if let Some(c) = comp {
        out.push_str("?comp=");
        out.push_str(c);
    }
    out
}

/// `Base64(HMAC-SHA256(key, string_to_sign))`.
pub fn signature(key: &[u8], string_to_sign: &str) -> String {
    let k = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, key);
    let tag = aws_lc_rs::hmac::sign(&k, string_to_sign.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(tag.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_of_learn() {
        // Learn's example resource: /myaccount/mycontainer, comp and restype sorted
        let s = string_to_sign(
            "GET",
            &[
                ("x-ms-version", "2021-12-02"),
                ("X-MS-Date", "Fri, 26  Jun 2015 23:39:12 GMT"),
            ],
            "myaccount",
            "/mycontainer",
            &[("restype", "container"), ("comp", "metadata")],
        );
        assert_eq!(
            s,
            "GET\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:Fri, 26 Jun 2015 23:39:12 GMT\nx-ms-version:2021-12-02\n\
             /myaccount/mycontainer\ncomp:metadata\nrestype:container"
        );
        // repeated parameters: one line, values sorted; the service root is `/`
        let s = string_to_sign("GET", &[], "a", "", &[("Include", "b"), ("include", "a")]);
        assert!(s.ends_with("/a/\ninclude:a,b"), "{s}");
    }

    #[test]
    fn table_layout_of_learn() {
        // Learn's Table service layout: VERB, Content-MD5, Content-Type, Date (x-ms-date's value,
        // never empty), then the resource; no x-ms- headers, no query parameter but comp
        assert_eq!(
            table_string_to_sign(
                "GET",
                "Sun, 11 Oct 2009 19:52:39 GMT",
                "testaccount1",
                "/Tables",
                None
            ),
            "GET\n\n\nSun, 11 Oct 2009 19:52:39 GMT\n/testaccount1/Tables"
        );
        // the emulator's path style names the account twice
        assert_eq!(
            table_string_to_sign("GET", "d", "dev", "/dev/mytable()", Some("acl")),
            "GET\n\n\nd\n/dev/dev/mytable()?comp=acl"
        );
    }

    #[test]
    fn hmac_sha256() {
        // RFC 4231, test case 2 (5bdcc146…ec3843 in hex)
        assert_eq!(
            signature(b"Jefe", "what do ya want for nothing?"),
            "W9zBRr9gdU5qBCQmCJV1x1oAPwidJzmDnexYuWTsOEM="
        );
    }
}
