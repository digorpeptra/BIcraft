//! The HTTP side of `cargo xtask idp-check`: one request over ureq (a client certificate when
//! asked), and a small browser that keeps cookies, follows redirects and fills in the providers'
//! sign-in forms.
//!
//! Role: load page (test)

use std::time::Duration;

use bicraft_env::encode::url_part;
use serde_json::Value;
use ureq::tls::{Certificate, ClientCert, PrivateKey, RootCerts, TlsConfig};

pub struct Reply {
    pub status: u16,
    headers: Vec<(String, String)>,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

/// The certificates of an HTTPS request: the CA trusted, the client's chain and key.
#[derive(Clone)]
pub struct Tls {
    ca: Certificate<'static>,
    client: Option<ClientCert>,
}

impl Tls {
    pub fn new(ca_pem: &[u8], client: Option<(&[u8], &[u8])>) -> Result<Tls, String> {
        let cert = |pem: &[u8]| Certificate::from_pem(pem).map_err(|e| e.to_string());
        Ok(Tls {
            ca: cert(ca_pem)?,
            client: match client {
                None => None,
                Some((chain, key)) => Some(ClientCert::new_with_certs(
                    &[cert(chain)?],
                    PrivateKey::from_pem(key).map_err(|e| e.to_string())?,
                )),
            },
        })
    }
}

/// One request; redirects are not followed. Errors name the address, never what was sent.
pub fn send(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &str,
    tls: Option<&Tls>,
) -> Result<Reply, String> {
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(60)));
    if let Some(t) = tls {
        config = config.tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::from([t.ca.clone()].into_iter()))
                .client_cert(t.client.clone())
                .build(),
        );
    }
    let agent: ureq::Agent = config.build().into();
    let mut b = ureq::http::Request::builder().method(method).uri(url);
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let place = url.split('?').next().unwrap_or(url);
    let request = b.body(body.to_owned()).map_err(|e| format!("{place}: {e}"))?;
    let mut resp = agent.run(request).map_err(|e| format!("{place}: {e}"))?;
    Ok(Reply {
        status: resp.status().as_u16(),
        headers: resp
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
            .collect(),
        body: resp
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("{place}: {e}"))?,
    })
}

pub const FORM: (&str, &str) = ("Content-Type", "application/x-www-form-urlencoded");
pub const JSON: (&str, &str) = ("Content-Type", "application/json");

pub fn form(fields: &[(&str, &str)]) -> String {
    let pairs: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("{}={}", url_part(k), url_part(v)))
        .collect();
    pairs.join("&")
}

/// Cookies are kept by name for every loopback address, `Secure` ones too, as browsers treat
/// loopback.
#[derive(Default)]
pub struct Browser {
    cookies: Vec<(String, String)>,
}

/// A page the browser stopped on.
pub struct Page {
    pub url: String,
    pub status: u16,
    pub body: String,
}

impl Browser {
    pub fn cookie_header(&self) -> String {
        let all: Vec<String> = self.cookies.iter().map(|(k, v)| format!("{k}={v}")).collect();
        all.join("; ")
    }

    /// Sends one request and follows its redirects.
    pub fn go(&mut self, method: &str, url: &str, body: &str) -> Result<Page, String> {
        let (mut method, mut url, mut body) = (method.to_owned(), url.to_owned(), body.to_owned());
        for _ in 0..12 {
            let cookies = self.cookie_header();
            let mut headers = vec![("Accept", "text/html")];
            if !cookies.is_empty() {
                headers.push(("Cookie", &cookies));
            }
            if method == "POST" {
                headers.push(FORM);
            }
            let r = send(&method, &url, &headers, &body, None)?;
            for (_, v) in r
                .headers
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
            {
                self.keep(v);
            }
            match r.header("location") {
                Some(to) if (300..400).contains(&r.status) => {
                    url = absolute(&url, to);
                    method = "GET".into();
                    body.clear();
                }
                _ => {
                    return Ok(Page {
                        url,
                        status: r.status,
                        body: r.body,
                    });
                }
            }
        }
        Err("too many redirects".into())
    }

    fn keep(&mut self, set_cookie: &str) {
        let Some((name, value)) = set_cookie.split(';').next().and_then(|c| c.split_once('=')) else {
            return;
        };
        let (name, value) = (name.trim().to_owned(), value.trim().to_owned());
        self.cookies.retain(|(k, _)| *k != name);
        if !value.is_empty() && !set_cookie.to_ascii_lowercase().contains("max-age=0") {
            self.cookies.push((name, value));
        }
    }

    /// Fills in the page's first form (its hidden fields kept) and sends it.
    pub fn submit(&mut self, page: &Page, fields: &[(&str, &str)]) -> Result<Page, String> {
        let start = page
            .body
            .find("<form")
            .ok_or_else(|| format!("no form on a page answering {}", page.status))?;
        let form_text = page.body.get(start..).unwrap_or_default();
        let form_text = form_text.split("</form>").next().unwrap_or_default();
        let action = form_text
            .split('>')
            .next()
            .and_then(|tag| attribute(tag, "action"))
            .unwrap_or_default();
        let mut all: Vec<(String, String)> = form_text
            .split("<input")
            .skip(1)
            .filter_map(|i| i.split('>').next())
            .filter(|i| attribute(i, "type").as_deref() == Some("hidden"))
            .filter_map(|i| Some((attribute(i, "name")?, attribute(i, "value").unwrap_or_default())))
            .filter(|(n, _)| !fields.iter().any(|(k, _)| k == n))
            .collect();
        all.extend(fields.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
        let pairs: Vec<(&str, &str)> = all.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        self.go("POST", &absolute(&page.url, &action), &form(&pairs))
    }
}

/// The value of `name="…"` in a tag, its character references decoded.
pub fn attribute(tag: &str, name: &str) -> Option<String> {
    let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    let value = tag.get(at..)?.split('"').next()?;
    Some(
        value
            .replace("&#x2F;", "/")
            .replace("&#x3D;", "=")
            .replace("&#43;", "+")
            .replace("&amp;", "&"),
    )
}

/// `to` as seen from the page `from`.
fn absolute(from: &str, to: &str) -> String {
    if to.contains("://") {
        return to.to_owned();
    }
    let from = from.split('?').next().unwrap_or(from);
    let host_end = from
        .find("://")
        .and_then(|i| from.get(i + 3..)?.find('/').map(|j| i + 3 + j))
        .unwrap_or(from.len());
    if to.starts_with('/') {
        format!("{}{to}", from.get(..host_end).unwrap_or_default())
    } else if to.is_empty() || to.starts_with('?') {
        format!("{from}{to}")
    } else {
        format!("{}/{to}", from.rsplit_once('/').map_or(from, |(dir, _)| dir))
    }
}
