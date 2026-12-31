//! The page a frame shows while its workspace sleeps (docs/server/embedding.md, "Behind the workspace
//! controller"): the gateway answers the embed page of a workspace that is not running with it, so
//! asking for that page without credentials wakes nothing.
//! Role: serve page (server)
//!
//! The embed token is in the address's fragment, which no browser sends: only a script on the page
//! can show it to the gateway. This one asks for the view's state with it, a request the gateway
//! checks and holds until the workspace runs, then loads the address again, now answered by the
//! workspace. A token the gateway or the workspace refuses ends with the same words as in the app.
//! The page is the same for every workspace name, one that does not exist included.

use std::net::TcpStream;

use bicraft_http::{Status, respond_status, write_response};

const PAGE: &str = include_str!("waiting.html");

/// The page's policy: its own script by `nonce`, requests to this origin only, framed by `origins`
/// (checked with the configuration) as the embed page is.
fn policy(nonce: &str, origins: &[String]) -> String {
    let ancestors = if origins.is_empty() {
        "'none'".to_string()
    } else {
        origins.join(" ")
    };
    format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; connect-src 'self'; \
         base-uri 'none'; form-action 'none'; frame-ancestors {ancestors}"
    )
}

/// Answers `GET /w/<ws>/<tail>`, an embed page or one of its files, for a workspace that is not
/// running.
pub(crate) fn answer(stream: &mut TcpStream, method: &str, ws: &str, tail: &str, origins: &[String]) {
    if method != "GET" {
        return respond_status(stream, Status::MethodNotAllowed, &[("Allow", "GET")]);
    }
    match tail {
        "view/embed" => {
            let location = format!("/w/{ws}/view/embed/");
            respond_status(stream, Status::PermanentRedirect, &[("Location", &location)]);
        }
        "view/embed/" | "view/embed/index.html" => {
            let Ok(nonce) = bicraft_auth::tokens::random_hex(16) else {
                return respond_status(stream, Status::InternalError, &[]);
            };
            let page = PAGE.replacen("<script>", &format!("<script nonce=\"{nonce}\">"), 1);
            let _ = write_response(
                stream,
                Status::Ok,
                "text/html; charset=utf-8",
                &[
                    ("Cache-Control", "no-store"),
                    ("Content-Security-Policy", &policy(&nonce, origins)),
                ],
                page.as_bytes(),
            );
        }
        // a file of the app: the page that asks for it came from a workspace that ran a moment ago
        _ => respond_status(stream, Status::Unavailable, &[("Retry-After", "10")]),
    }
}
