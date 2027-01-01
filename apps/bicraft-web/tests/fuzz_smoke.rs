//! Fuzz smoke test: what a server, an embedding page or an agent sends the app (snapshots,
//! answers of commands, files and sessions, the event stream, relayed control requests, a new
//! embed token) must be read or refused, never a panic or a hang. The browser app, the desktop's
//! remote mode and its control channel read them with the same functions. Mirrors the
//! `viewer_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

use bicraft_ui::{control, remote};
use bicraft_web::protocol as p;
use serde_json::Value;

/// A site allowed to embed a report.
const ORIGIN: &str = "https://portal.example.com";

/// `{"ws":"sales","file":"a.pbix"}` as an embed token (its signature is the server's business).
const TOKEN: &str = "bce_eyJ3cyI6InNhbGVzIiwiZmlsZSI6ImEucGJpeCJ9.c2ln";

/// The first byte cuts the event stream into chunks; the rest is an answer, a request or a
/// stream (shared logic with the fuzz target).
fn exercise(data: &[u8]) {
    let (cut, body) = data
        .split_first()
        .map_or((1, data), |(c, b)| (usize::from(*c), b));
    let text = String::from_utf8_lossy(body);
    for status in [200, 400, 404, 503] {
        let _ = p::read_state(status, body).map(|snap| {
            let _ = (p::role(&snap), p::views_per_user(&snap), p::offered(&snap));
            assert!(remote::asset_ids(&snap).iter().all(|id| id.len() <= 64));
        });
        let _ = p::read_interaction(status, body).map(|r| p::offered(&r));
        let _ = p::opened(status, body);
        if let Ok(v) = p::read_session(status, body) {
            let _ = (p::close_url("/", &v.cfg), p::url("/", &p::Route::State, &v.cfg));
        }
        let _ = remote::command_answer(status, body);
        let _ = remote::embed_answer(status, body);
    }
    for f in remote::read_files(body).unwrap_or_default() {
        assert!(
            p::file_url("ws", &f.path).is_some(),
            "a listed file has a URL: {}",
            f.path
        );
    }
    let _ = p::inline_snapshot(&text);
    if let Ok((seq, request, _)) = p::control_event(&text) {
        let _ = p::control_reply(seq, &control::ok(&request.id, Value::Null));
    }
    let _ = control::parse(body);
    let _ = bicraft_env::encode::unbase64(&text);
    let _ = p::embed_token(&text).as_deref().map(p::embed_scope);
    let _ = p::workspace_of(&text);
    let _ = p::file_url("ws", &text);
    let _ = p::renewal(
        ORIGIN,
        &text,
        &p::embed_origins(&format!("{ORIGIN} {text}")),
        Some(TOKEN),
    );
    // the same events, however the network cuts the stream
    let whole = p::EventReader::default().push(body);
    let mut reader = p::EventReader::default();
    let cut: Vec<_> = body.chunks(cut.max(1)).flat_map(|c| reader.push(c)).collect();
    assert_eq!(cut, whole);
}

#[test]
fn viewer_answers() {
    let id = "0123456789abcdef0123456789abcdef";
    let json = [
        serde_json::json!({"rev": 3, "view": {"role": "reader", "limits": {"views_per_user": 4}},
            "report": {"pages": [{"name": "p", "image": {"id": id, "mime": "image/png"}}]}}),
        serde_json::json!({"ok": true, "result": {"download": format!("api/download/{id}"), "name": "a/Sales.csv"}}),
        serde_json::json!({"ok": true, "path": "reports/a.pbip", "unsaved": true}),
        serde_json::json!({"view": id, "token": id, "access": "editor"}),
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {"isError": true,
            "structuredContent": {"error": "no such page"}}}),
        serde_json::json!({"error": {"code": -31002, "message": "no such workspace"}}),
        serde_json::json!({"entries": [{"path": "a/b.pbix", "type": "file", "size": 3, "modified": "2026-12-23"}]}),
        serde_json::json!({"rev": 2, "snapshot": {"rev": 2}}),
        serde_json::json!({"seq": 7, "request": {"id": 1, "method": "ui.set", "params": {"page": "p"}}, "doc": "a.pbix"}),
        serde_json::json!({"id": "a", "method": "ui.inspect", "token": id}),
        serde_json::json!({"type": p::RENEW_MESSAGE, "token": TOKEN}),
    ];
    let mut seeds: Vec<Vec<u8>> = json.iter().map(|v| format!("\u{40}{v}").into_bytes()).collect();
    seeds.push(b"\x05: hello\n\nevent: snapshot\ndata: {\"rev\": 1}\n\ndata: a\r\ndata: b\n\n".to_vec());
    seeds.push(b"\x01/w/sales/view/app/".to_vec());
    seeds.push(format!("\u{1}#a=1&token={TOKEN}").into_bytes());
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"\n\n"[..],
        b"event: ",
        b"data: ",
        b"\"error\"",
        b"\"seq\"",
        b"\"params\"",
        b"../",
        b"bce_",
    ]);
    smoke::run("viewer_answers", &seeds, &dict, 20_000, exercise);
}

/// A stream of many small events, and one event that comes byte by byte: each once took the
/// square of its size.
#[test]
fn long_event_streams() {
    let with_cut = |cut: u8, body: Vec<u8>| [vec![cut], body].concat();
    let inputs = [
        ("many small events", with_cut(255, b"data:a\n\n".repeat(200_000))),
        ("an event byte by byte", {
            let mut one = b"data: ".to_vec();
            one.extend(std::iter::repeat_n(b'a', 400_000));
            one.extend(b"\n\n");
            with_cut(1, one)
        }),
    ];
    smoke::long("viewer_answers", &inputs, exercise);
}
