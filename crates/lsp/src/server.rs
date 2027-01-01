//! The server's state and its answer to each JSON-RPC message: the lifecycle (initialize,
//! shutdown, exit), the open documents kept in sync with the client (whole or incremental
//! changes), the project of each document, and the requests routed to [`crate::features`].
//! After every change the diagnostics of the open documents of that project are published again,
//! so an unsaved TMDL change is seen by the `.dax` files that use it.
//! Role: serve dax-expression m-expression tmdl (cli)

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::actions;
use crate::bim;
use crate::features::{self, Doc, Functions, Lang, Named};
use crate::function_params;
use crate::functions;
use crate::outline;
use crate::position::{self, Pos, range};
use crate::project::{self, Project};
use crate::refs;
use crate::rename;

/// Error codes of the protocol.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const NOT_INITIALIZED: i64 = -32002;
const REQUEST_FAILED: i64 = -32803;

/// Most documents kept open at once; a `didOpen` past it is ignored.
const MAX_DOCS: usize = 10_000;

/// How the server is started.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The model of every file outside a `*.SemanticModel` folder (`--model`): a
    /// `*.SemanticModel` folder, a `model.bim`, a `.pbip` file or a project folder.
    pub model: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Starting,
    Running,
    ShutDown,
}

struct Open {
    lang: Lang,
    text: String,
    /// The model folder it belongs to.
    project: Option<PathBuf>,
    path: Option<PathBuf>,
}

/// A language server: feed it message bodies with [`Server::handle`], send what it returns.
pub struct Server {
    options: Options,
    state: State,
    exit: Option<bool>,
    roots: Vec<PathBuf>,
    docs: BTreeMap<String, Open>,
    projects: HashMap<PathBuf, Project>,
    /// The session of documents without a model (syntax checks, M and DAX services).
    blank: Session,
    funcs: Option<Functions>,
    /// The client lets the server register for changes to files (`workspace/didChangeWatchedFiles`).
    watch: bool,
    /// Lines for the log, taken by [`Server::take_log`].
    log: Vec<String>,
}

/// A `file:` URI's path (percent-decoded); `None` for any other URI.
pub fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("file://"))
        .and(uri.get(7..))?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let b = rest.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while let Some(&c) = b.get(i) {
        let hex = |k: usize| b.get(k).and_then(|h| (*h as char).to_digit(16));
        match (c, hex(i.saturating_add(1)), hex(i.saturating_add(2))) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h.saturating_mul(16).saturating_add(l)).ok()?);
                i = i.saturating_add(3);
            }
            _ => {
                out.push(c);
                i = i.saturating_add(1);
            }
        }
    }
    let path = String::from_utf8(out).ok()?;
    if path.contains('\0') {
        return None;
    }
    // `/c:/x` is the Windows path `C:/x`
    let mut chars = path.chars();
    let windows = matches!((chars.next(), chars.next(), chars.next()), (Some('/'), Some(d), Some(':')) if d.is_ascii_alphabetic());
    if windows && cfg!(windows) {
        let drive = path.get(1..2)?.to_ascii_uppercase();
        return Some(PathBuf::from(format!("{drive}{}", path.get(2..)?)));
    }
    Some(PathBuf::from(path))
}

/// The `file:` URI of a path.
pub fn path_uri(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !s.starts_with('/') {
        out.push('/');
    }
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn response(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn notification(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

/// The document a request names (`textDocument.uri`).
fn doc_uri(params: &Value) -> Option<&str> {
    params.pointer("/textDocument/uri").and_then(Value::as_str)
}

impl Server {
    pub fn new(options: Options) -> Server {
        Server {
            options,
            state: State::Starting,
            exit: None,
            roots: Vec::new(),
            docs: BTreeMap::new(),
            projects: HashMap::new(),
            blank: Session::new(),
            funcs: None,
            watch: false,
            log: Vec::new(),
        }
    }

    /// What the server has to say to the log since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// `Some(clean)` once `exit` came: `clean` when `shutdown` came before it.
    pub fn exited(&self) -> Option<bool> {
        self.exit
    }

    /// Answers one message body: the responses and notifications to send, in order.
    pub fn handle(&mut self, body: &[u8]) -> Vec<Value> {
        let msg: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => return vec![error(&Value::Null, PARSE_ERROR, &format!("not JSON: {e}"))],
        };
        let Some(obj) = msg.as_object() else {
            return vec![error(&Value::Null, INVALID_REQUEST, "a message is a JSON object")];
        };
        let id = obj.get("id").filter(|i| i.is_number() || i.is_string()).cloned();
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            // a response to a request of ours (none are sent), or nothing usable
            return match (id, obj.contains_key("result") || obj.contains_key("error")) {
                (Some(id), false) => vec![error(&id, INVALID_REQUEST, "a request has a `method`")],
                _ => Vec::new(),
            };
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        let mut out = Vec::new();
        match (self.state, method) {
            (_, "exit") => self.exit = Some(self.state == State::ShutDown),
            (State::Starting, "initialize") => {
                if let Some(id) = &id {
                    out.push(response(id, self.initialize(&params)));
                }
            }
            (State::Starting, _) => {
                if let Some(id) = &id {
                    out.push(error(id, NOT_INITIALIZED, "the server is not initialized"));
                }
            }
            (State::ShutDown, _) => {
                if let Some(id) = &id {
                    out.push(error(id, INVALID_REQUEST, "the server is shut down"));
                }
            }
            (State::Running, _) => match id {
                Some(id) => out.push(match self.request(method, &params) {
                    Ok(r) => response(&id, r),
                    Err((code, m)) => error(&id, code, &m),
                }),
                None => self.notify(method, &params, &mut out),
            },
        }
        out
    }

    fn initialize(&mut self, params: &Value) -> Value {
        self.state = State::Running;
        let mut roots: Vec<PathBuf> = params
            .get("workspaceFolders")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|f| f.get("uri").and_then(Value::as_str).and_then(uri_path))
                    .collect()
            })
            .unwrap_or_default();
        if roots.is_empty()
            && let Some(root) = params.get("rootUri").and_then(Value::as_str).and_then(uri_path)
        {
            roots.push(root);
        }
        self.roots = roots;
        self.watch = params
            .pointer("/capabilities/workspace/didChangeWatchedFiles/dynamicRegistration")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        json!({
            "capabilities": {
                "positionEncoding": "utf-16",
                "textDocumentSync": {"openClose": true, "change": 2, "save": {"includeText": false}},
                "completionProvider": {"triggerCharacters": ["[", "'", "."]},
                "hoverProvider": true,
                "signatureHelpProvider": {"triggerCharacters": ["(", ","], "retriggerCharacters": [","]},
                "definitionProvider": true,
                "documentFormattingProvider": true,
                "documentSymbolProvider": true,
                "referencesProvider": true,
                "renameProvider": true,
                "codeActionProvider": {"codeActionKinds": ["quickfix"]},
            },
            "serverInfo": {"name": "bicraft-lsp", "version": env!("CARGO_PKG_VERSION")},
        })
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        // a `model.bim` is only checked and read in place of the saved file
        if doc_uri(params).is_some_and(|u| self.docs.get(u).is_some_and(|d| d.lang == Lang::Bim)) {
            return match method {
                "textDocument/completion" => Ok(json!({"isIncomplete": false, "items": []})),
                "textDocument/hover"
                | "textDocument/signatureHelp"
                | "textDocument/definition"
                | "textDocument/references" => Ok(Value::Null),
                "textDocument/documentSymbol" | "textDocument/codeAction" | "textDocument/formatting" => {
                    Ok(json!([]))
                }
                "textDocument/rename" => Err((
                    REQUEST_FAILED,
                    "nothing is renamed in a model.bim here; rename it in BIcraft".to_string(),
                )),
                _ => Err((METHOD_NOT_FOUND, format!("`{method}` is not supported"))),
            };
        }
        match method {
            "shutdown" => {
                self.state = State::ShutDown;
                Ok(Value::Null)
            }
            "textDocument/completion" => {
                let (uri, pos) = self.at(params)?;
                let items = self.with_doc(&uri, |d, s, f, _, home| {
                    features::completion(d, s, f, pos, home(pos).as_deref())
                });
                Ok(json!({"isIncomplete": false, "items": items.unwrap_or_default()}))
            }
            "textDocument/hover" => {
                let (uri, pos) = self.at(params)?;
                Ok(self
                    .with_doc(&uri, |d, s, f, _, home| {
                        features::hover(d, s, f, pos, home(pos).as_deref())
                    })
                    .flatten()
                    .unwrap_or(Value::Null))
            }
            "textDocument/signatureHelp" => {
                let (uri, pos) = self.at(params)?;
                Ok(self
                    .with_doc(&uri, |d, s, f, _, _| features::signature_help(d, s, f, pos))
                    .flatten()
                    .unwrap_or(Value::Null))
            }
            "textDocument/definition" => {
                let (uri, pos) = self.at(params)?;
                Ok(self
                    .with_doc(&uri, |d, _, f, p, home| {
                        if let Some(parameter) = function_params::parameter_at(d, pos) {
                            return Some(parameter.declaration(&uri)?.location());
                        }
                        if let Some(name) = features::query_function_at(d, pos) {
                            let at = |b: usize| position::position(d.text, b);
                            let found = functions::declared_in_query(d.text, &name).into_iter().next()?;
                            return Some(json!({"uri": uri, "range": range(at(found.start), at(found.end))}));
                        }
                        let p = p?;
                        let place = features::definition(d, p, f, pos, home(pos).as_deref())?;
                        let path = p.place_path(place)?;
                        let line = place.line.saturating_sub(1);
                        Some(json!({
                            "uri": path_uri(&path),
                            "range": range(
                                Pos { line, character: place.start },
                                Pos { line, character: place.end },
                            ),
                        }))
                    })
                    .flatten()
                    .unwrap_or(Value::Null))
            }
            "textDocument/documentSymbol" => {
                let uri = doc_uri(params)
                    .ok_or((INVALID_PARAMS, "no textDocument.uri".to_string()))?
                    .to_string();
                Ok(self
                    .with_doc(&uri, |d, _, _, _, _| json!(outline::symbols(d)))
                    .unwrap_or(Value::Null))
            }
            "textDocument/references" => {
                let (uri, pos) = self.at(params)?;
                let declaration = params
                    .pointer("/context/includeDeclaration")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let open = self.open_dax(&uri);
                Ok(self
                    .with_doc(&uri, |d, _, f, p, home| {
                        let found = if let Some(parameter) = function_params::parameter_at(d, pos) {
                            parameter.references(&uri, declaration)
                        } else if let Some(name) = features::query_function_at(d, pos) {
                            functions::query_references(&uri, d.text, &name, declaration)
                        } else {
                            let p = p?;
                            match features::object_at(d, p, f, pos, home(pos).as_deref())? {
                                Named::Object(o) => refs::references(p, &o, &open, declaration),
                                Named::Function(name) => functions::references(p, &name, &open, declaration),
                            }
                        };
                        Some(json!(found.iter().map(refs::Found::location).collect::<Vec<_>>()))
                    })
                    .flatten()
                    .unwrap_or(Value::Null))
            }
            "textDocument/rename" => {
                let (uri, pos) = self.at(params)?;
                let new_name = params
                    .get("newName")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "no newName".to_string()))?
                    .to_string();
                let open = self.open_dax(&uri);
                let answer = self.with_doc(&uri, |d, _, f, p, home| {
                    if let Some(parameter) = function_params::parameter_at(d, pos) {
                        return parameter.rename(&uri, &new_name, p.and_then(|p| p.session.model.as_ref()));
                    }
                    if let Some(name) = features::query_function_at(d, pos) {
                        return functions::rename_in_query(&uri, d.text, &name, &new_name);
                    }
                    let p = p.ok_or("this file belongs to no model, so nothing in it can be renamed")?;
                    let target = features::object_at(d, p, f, pos, home(pos).as_deref())
                        .ok_or("no table, column, measure or function of the model here")?;
                    match target {
                        Named::Object(o) => rename::rename(p, &o, &new_name, &open),
                        Named::Function(name) => functions::rename(p, &name, &new_name, &open),
                    }
                });
                match answer {
                    Some(Ok(edit)) => Ok(edit),
                    Some(Err(e)) => Err((REQUEST_FAILED, e)),
                    None => Err((REQUEST_FAILED, "the document is not open".to_string())),
                }
            }
            "textDocument/codeAction" => {
                let uri = doc_uri(params)
                    .ok_or((INVALID_PARAMS, "no textDocument.uri".to_string()))?
                    .to_string();
                let line = |k: &str| Pos::from_json(params.pointer(&format!("/range/{k}"))).map(|p| p.line);
                let (Some(from), Some(to)) = (line("start"), line("end")) else {
                    return Err((INVALID_PARAMS, "no range".to_string()));
                };
                Ok(self
                    .with_doc(&uri, |d, _, _, p, _| {
                        p.map(|p| json!(actions::code_actions(d, p, from, to, &uri)))
                    })
                    .flatten()
                    .unwrap_or_else(|| json!([])))
            }
            "textDocument/formatting" => {
                let uri = doc_uri(params)
                    .ok_or((INVALID_PARAMS, "no textDocument.uri".to_string()))?
                    .to_string();
                let tmdl = self.docs.get(&uri).is_some_and(|d| d.lang == Lang::Tmdl);
                match self.with_doc(&uri, |d, s, _, _, _| features::formatting(d, s)) {
                    Some(Ok(edits)) => Ok(json!(edits)),
                    // a TMDL file that cannot be formatted as it stands is left alone
                    Some(Err(e)) if tmdl => {
                        self.log.push(format!("{uri} not formatted: {e}"));
                        Ok(json!([]))
                    }
                    Some(Err(e)) => Err((REQUEST_FAILED, e)),
                    None => Ok(Value::Null),
                }
            }
            _ => Err((METHOD_NOT_FOUND, format!("`{method}` is not supported"))),
        }
    }

    /// The open `.dax` documents (URI, text) of the project of the open document `uri`.
    fn open_dax(&self, uri: &str) -> Vec<(String, String)> {
        let Some(project) = self.docs.get(uri).and_then(|d| d.project.as_deref()) else {
            return Vec::new();
        };
        self.docs
            .iter()
            .filter(|(_, d)| d.lang == Lang::Dax && d.project.as_deref() == Some(project))
            .map(|(u, d)| (u.clone(), d.text.clone()))
            .collect()
    }

    /// The document and position of a request.
    fn at(&self, params: &Value) -> Result<(String, Pos), (i64, String)> {
        let uri = doc_uri(params).ok_or((INVALID_PARAMS, "no textDocument.uri".to_string()))?;
        let pos =
            Pos::from_json(params.get("position")).ok_or((INVALID_PARAMS, "no position".to_string()))?;
        Ok((uri.to_string(), pos))
    }

    /// Runs `f` on an open document with its session, the DAX functions, its project and the
    /// table its TMDL line at a position belongs to; `None` for a document that is not open.
    fn with_doc<T>(
        &mut self,
        uri: &str,
        f: impl FnOnce(&Doc, &Session, &Functions, Option<&Project>, &dyn Fn(Pos) -> Option<String>) -> T,
    ) -> Option<T> {
        if self.funcs.is_none() {
            self.funcs = Some(Functions::load(&self.blank));
        }
        let open = self.docs.get(uri)?;
        let project = open.project.as_ref().and_then(|p| self.projects.get(p));
        let file = project.and_then(|p| open.path.as_deref().and_then(|x| p.relative(x)));
        let session = project.map_or(&self.blank, |p| &p.session);
        let doc = Doc {
            lang: open.lang,
            text: &open.text,
            file: file.as_deref(),
        };
        let home = |pos: Pos| -> Option<String> {
            let file = doc.file?;
            project?
                .table_at(file, pos.line.saturating_add(1))
                .map(str::to_string)
        };
        let funcs = self.funcs.as_ref()?;
        Some(f(&doc, session, funcs, project, &home))
    }

    fn notify(&mut self, method: &str, params: &Value, out: &mut Vec<Value>) {
        let uri = doc_uri(params).map(str::to_string);
        match (method, uri) {
            ("textDocument/didOpen", Some(uri)) => {
                let text = params.pointer("/textDocument/text").and_then(Value::as_str);
                let path = uri_path(&uri);
                let lang = path
                    .as_deref()
                    .and_then(|p| p.to_str())
                    .and_then(Lang::of)
                    .or_else(
                        || match params.pointer("/textDocument/languageId").and_then(Value::as_str) {
                            Some("dax") => Some(Lang::Dax),
                            Some("powerquery" | "m") => Some(Lang::M),
                            Some("tmdl") => Some(Lang::Tmdl),
                            Some("bim") => Some(Lang::Bim),
                            _ => None,
                        },
                    );
                let (Some(text), Some(lang)) = (text, lang) else {
                    return;
                };
                if self.docs.len() >= MAX_DOCS && !self.docs.contains_key(&uri) {
                    return;
                }
                let project = path.as_deref().and_then(|p| match lang {
                    Lang::Bim => Some(self.project_of_bim(p)),
                    _ => self.project_of(p),
                });
                let open = Open {
                    lang,
                    text: text.to_string(),
                    project: project.clone(),
                    path,
                };
                self.docs.insert(uri.clone(), open);
                self.changed(&uri, project.as_deref(), false, out);
            }
            ("textDocument/didChange", Some(uri)) => {
                let Some(open) = self.docs.get_mut(&uri) else {
                    return;
                };
                for c in params
                    .get("contentChanges")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(t) = position::apply_change(&open.text, c) {
                        open.text = t;
                    }
                }
                let project = open.project.clone();
                self.changed(&uri, project.as_deref(), false, out);
            }
            ("textDocument/didSave", Some(uri)) => {
                let project = self.docs.get(&uri).and_then(|d| d.project.clone());
                self.changed(&uri, project.as_deref(), true, out);
            }
            ("textDocument/didClose", Some(uri)) => {
                let Some(open) = self.docs.remove(&uri) else {
                    return;
                };
                out.push(notification(
                    "textDocument/publishDiagnostics",
                    json!({"uri": uri, "diagnostics": []}),
                ));
                self.changed(&uri, open.project.as_deref(), false, out);
            }
            ("initialized", _) if self.watch => {
                // ask to be told when the model's files change outside the editor
                out.push(json!({
                    "jsonrpc": "2.0",
                    "id": "bicraft-watch",
                    "method": "client/registerCapability",
                    "params": {"registrations": [{
                        "id": "bicraft-watch",
                        "method": "workspace/didChangeWatchedFiles",
                        "registerOptions": {"watchers": [
                            {"globPattern": "**/*.tmdl"},
                            {"globPattern": "**/*.bim"},
                        ]},
                    }]},
                }));
            }
            ("workspace/didChangeWatchedFiles", _) => {
                let paths: Vec<PathBuf> = params
                    .get("changes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.get("uri").and_then(Value::as_str).and_then(uri_path))
                    .collect();
                let mut dirs: Vec<PathBuf> = self
                    .projects
                    .keys()
                    .filter(|d| paths.iter().any(|p| p.starts_with(d)))
                    .cloned()
                    .collect();
                dirs.sort();
                for dir in dirs {
                    // a `model.bim` is read again whole; a `definition/` folder with the open buffers
                    if self.projects.get(&dir).is_some_and(|p| p.definition().is_none()) {
                        self.projects.insert(dir.clone(), Project::load(&dir));
                    }
                    self.changed("", Some(&dir), true, out);
                }
            }
            // `$/cancelRequest`, `$/setTrace`, settings: nothing to do
            _ => {}
        }
    }

    /// The model folder of a file: the `*.SemanticModel` folder around it, else `--model`, else
    /// the project found walking up (inside the workspace folders); loaded on first use.
    fn project_of(&mut self, path: &Path) -> Option<PathBuf> {
        let dir = project::enclosing_model(path)
            .or_else(|| {
                self.options
                    .model
                    .as_deref()
                    .and_then(|m| project::model_arg(m).ok())
            })
            .or_else(|| project::project_model(path, &self.roots))?;
        if !self.projects.contains_key(&dir) {
            self.projects.insert(dir.clone(), Project::load(&dir));
        }
        Some(dir)
    }

    /// The project of an opened `model.bim`: the model it is the file of, else a model of its own.
    fn project_of_bim(&mut self, path: &Path) -> PathBuf {
        if let Some(dir) = self.project_of(path)
            && self.projects.get(&dir).is_some_and(|p| p.is_bim(path))
        {
            return dir;
        }
        let dir = path.to_path_buf();
        self.projects
            .entry(dir.clone())
            .or_insert_with(|| Project::load(&dir));
        dir
    }

    /// After a document of `project` changed (or was saved, `saved`): the model read again with
    /// the open TMDL or `model.bim` buffers in place, and the diagnostics of that project's open documents (and
    /// of `uri`) published.
    fn changed(&mut self, uri: &str, project: Option<&Path>, saved: bool, out: &mut Vec<Value>) {
        if let Some(dir) = project
            && let Some(p) = self.projects.get_mut(dir)
        {
            let overlays: Vec<(String, String)> = self
                .docs
                .values()
                .filter(|d| d.project.as_deref() == Some(dir))
                .filter_map(|d| {
                    let file = match d.lang {
                        Lang::Tmdl => p.relative(d.path.as_deref()?)?,
                        Lang::Bim => p.bim().map(|_| bim::FILE.to_string())?,
                        _ => return None,
                    };
                    Some((file, d.text.clone()))
                })
                .collect();
            if saved {
                p.reload(&overlays);
            } else {
                p.rebuild(&overlays);
            }
        }
        let uris: Vec<String> = self
            .docs
            .iter()
            .filter(|(u, d)| u.as_str() == uri || (project.is_some() && d.project.as_deref() == project))
            .map(|(u, _)| u.clone())
            .collect();
        for u in uris {
            let diagnostics = self
                .with_doc(&u, |d, s, _, p, _| features::diagnostics(d, s, p))
                .unwrap_or_default();
            out.push(notification(
                "textDocument/publishDiagnostics",
                json!({"uri": u, "diagnostics": diagnostics}),
            ));
        }
    }
}
