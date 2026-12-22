//! The master-key authorization token of the Azure Cosmos DB REST API (Microsoft Learn, *Access
//! control in the Azure Cosmos DB SQL API*): the string to sign of a request, its HMAC-SHA256
//! under the decoded account key in base64, and the token `type=master&ver=1.0&sig=…`
//! URL-encoded as the `Authorization` header carries it.
//!
//! The string to sign is the verb and the resource type in lower case (`get`, `post`; `dbs`,
//! `colls`, `docs`), the resource link as the ids are written (`dbs/<db>`; the parent's link for
//! a listing or a query, empty for the account's databases) and the `x-ms-date` value in lower
//! case, each followed by a line feed, then one more line feed.
//!
//! Role: authorize request

use base64::Engine as _;

/// `"{verb}\n{resource type}\n{resource link}\n{date}\n\n"`, verb, type and date in lower case.
pub fn string_to_sign(verb: &str, resource_type: &str, resource_link: &str, date: &str) -> String {
    format!(
        "{}\n{}\n{resource_link}\n{}\n\n",
        verb.to_ascii_lowercase(),
        resource_type.to_ascii_lowercase(),
        date.to_ascii_lowercase()
    )
}

/// `Base64(HMAC-SHA256(key, string_to_sign))`.
pub fn signature(key: &[u8], string_to_sign: &str) -> String {
    let k = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, key);
    let tag = aws_lc_rs::hmac::sign(&k, string_to_sign.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(tag.as_ref())
}

/// The `Authorization` header of a request: `type=master&ver=1.0&sig=<signature>`, URL-encoded
/// (every byte but letters, digits, `-`, `_`, `.` and `~` as `%xx`, lower-case hex).
pub fn token(key: &[u8], verb: &str, resource_type: &str, resource_link: &str, date: &str) -> String {
    let sig = signature(key, &string_to_sign(verb, resource_type, resource_link, date));
    url_encode(&format!("type=master&ver=1.0&sig={sig}"))
}

fn url_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02x}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worked_example_of_learn() {
        // Learn's encoding example: GET, dbs, dbs/ToDoList, Thu, 27 Apr 2017 00:51:12 GMT, its
        // example master key; the token the page gives
        let key = base64::engine::general_purpose::STANDARD
            .decode(
                "dsZQi3KtZmCv1ljt3VNWNm7sQUF1y5rJfC6kv5JiwvW0EndXdDku/dkKBp8/ufDToSxLzR4y+O/0H/t4bQtVNw==",
            )
            .unwrap();
        assert_eq!(
            token(
                &key,
                "GET",
                "dbs",
                "dbs/ToDoList",
                "Thu, 27 Apr 2017 00:51:12 GMT"
            ),
            "type%3dmaster%26ver%3d1.0%26sig%3dc09PEVJrgp2uQRkr934kFbTqhByc7TVr3OHyqlu%2bc%2bc%3d"
        );
    }

    #[test]
    fn layout() {
        assert_eq!(
            string_to_sign(
                "POST",
                "docs",
                "dbs/Sales/colls/Orders",
                "Tue, 15 Dec 2026 08:00:00 GMT"
            ),
            "post\ndocs\ndbs/Sales/colls/Orders\ntue, 15 dec 2026 08:00:00 gmt\n\n"
        );
        // the account's databases: an empty link
        assert_eq!(string_to_sign("GET", "dbs", "", "D"), "get\ndbs\n\nd\n\n");
    }
}
