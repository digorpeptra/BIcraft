//! The model behind an opened file: the `*.SemanticModel` folder around it (or the one
//! `--model` names), read from its `definition/` TMDL files or its `model.bim`, the editor's
//! open buffers in place of the saved files, held in an engine session for the checks, with the
//! line of every table, column, measure and function for go to definition. Only that folder is read; a
//! file the client opens is never read from disk.
//! Role: load model pbip (cli)

use std::path::{Path, PathBuf};

use bicraft_engine::Session;

use crate::bim;

/// Most folders walked up from an opened file to find its project.
const MAX_UP: usize = 8;

/// Where an object is declared: its file (relative to `definition/`, `/` separators; a
/// `model.bim`'s own name) and the 1-based line of its declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub kind: Kind,
    pub table: String,
    pub name: String,
    pub file: String,
    pub line: usize,
    /// UTF-16 columns of the declaration's first non-blank character and of its line's end.
    pub start: usize,
    pub end: usize,
}

/// What a [`Place`] declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Table,
    Column,
    Measure,
    /// A user-defined function (its `table` is empty).
    Function,
}

/// Where the model's text lives.
enum Store {
    /// A `definition/` folder: its path and its saved files.
    Tmdl {
        definition: PathBuf,
        disk: Vec<(String, String)>,
    },
    /// A `model.bim`: its path and its saved text.
    Bim { file: PathBuf, disk: Option<String> },
    /// Nothing readable: why.
    Missing(String),
}

/// One semantic model and the session its checks run on.
pub struct Project {
    store: Store,
    /// The model with the open buffers in place, or the last error reading it.
    pub session: Session,
    pub error: Option<String>,
    /// The TMDL texts the model was read from (relative path, text): the saved files with the
    /// open buffers in place. None for a `model.bim`.
    pub docs: Vec<(String, String)>,
    /// The tables, columns, measures and functions with their lines, from the texts the model was read from.
    pub places: Vec<Place>,
}

fn ends_with_ignore_case(name: &str, suffix: &str) -> bool {
    name.len() > suffix.len()
        && name
            .get(name.len().saturating_sub(suffix.len())..)
            .is_some_and(|t| t.eq_ignore_ascii_case(suffix))
}

/// The `*.SemanticModel` folder that holds `file`, if any.
pub fn enclosing_model(file: &Path) -> Option<PathBuf> {
    file.ancestors().skip(1).take(MAX_UP).find_map(|a| {
        let name = a.file_name()?.to_str()?;
        ends_with_ignore_case(name, ".SemanticModel").then(|| a.to_path_buf())
    })
}

/// The project's semantic model folder for a file outside any: the first folder walked up from
/// it (staying inside `roots`, the client's workspace folders, when it gave any) that holds a
/// project.
pub fn project_model(file: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    for a in file.ancestors().skip(1).take(MAX_UP) {
        if !roots.is_empty() && !roots.iter().any(|r| a.starts_with(r)) {
            return None;
        }
        let found = bicraft_pbip::locate(a);
        tell_finished();
        if let Ok(p) = found
            && let Some(m) = p.semantic_model
        {
            return Some(m);
        }
    }
    None
}

/// Says in the log what became of a save that was interrupted in the project found (standard error: an editor
/// shows it as the server's output).
fn tell_finished() {
    for (root, done) in bicraft_pbip::finished_meanwhile() {
        eprintln!(
            "bicraft: {}: the last save of this project was interrupted; {}",
            root.display(),
            done.became()
        );
    }
}

/// The model folder (or `model.bim`) that `--model PATH` names: a `*.SemanticModel` folder, a
/// `model.bim`, a `.pbip` file or a project folder.
pub fn model_arg(path: &Path) -> Result<PathBuf, String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if ends_with_ignore_case(name, ".SemanticModel") || ends_with_ignore_case(name, ".bim") {
        return Ok(path.to_path_buf());
    }
    let p = bicraft_pbip::locate(path).map_err(|e| format!("--model {}: {e}", path.display()))?;
    tell_finished();
    p.semantic_model
        .ok_or_else(|| format!("--model {}: no `*.SemanticModel` folder there", path.display()))
}

impl Project {
    /// Reads the model at `dir` (a `*.SemanticModel` folder or a `model.bim`) from disk.
    pub fn load(dir: &Path) -> Project {
        let definition = dir.join("definition");
        let mut unread = None;
        let store = if definition.is_dir() {
            match bicraft_tmdl::read_folder_documents(&definition) {
                Ok(disk) => Store::Tmdl { definition, disk },
                Err(e) => Store::Missing(e.to_string()),
            }
        } else {
            let file = if dir.is_file() || dir.extension().is_some_and(|e| e.eq_ignore_ascii_case("bim")) {
                dir.to_path_buf()
            } else {
                dir.join("model.bim")
            };
            let file = std::path::absolute(&file).unwrap_or(file);
            let disk = bicraft_pbip::read_bim_text(&file)
                .map_err(|e| unread = Some(e.to_string()))
                .ok();
            Store::Bim { file, disk }
        };
        let mut p = Project {
            store,
            session: Session::new(),
            error: None,
            docs: Vec::new(),
            places: Vec::new(),
        };
        match &p.store {
            Store::Missing(e) => p.error = Some(e.clone()),
            Store::Tmdl { .. } | Store::Bim { .. } => p.rebuild(&[]),
        }
        p.error = p.error.or(unread);
        p
    }

    /// The `definition/` folder, for a TMDL model.
    pub fn definition(&self) -> Option<&Path> {
        match &self.store {
            Store::Tmdl { definition, .. } => Some(definition),
            _ => None,
        }
    }

    /// `path` relative to `definition/`, with `/` separators, when it is a TMDL file of it.
    pub fn relative(&self, path: &Path) -> Option<String> {
        let rest = path.strip_prefix(self.definition()?).ok()?;
        let parts: Vec<String> = rest
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        (!parts.is_empty()).then(|| parts.join("/"))
    }

    /// The `model.bim`, for a TMSL model.
    pub fn bim(&self) -> Option<&Path> {
        match &self.store {
            Store::Bim { file, .. } => Some(file),
            _ => None,
        }
    }

    /// Whether `path` is this model's `model.bim`.
    pub fn is_bim(&self, path: &Path) -> bool {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.bim().is_some_and(|f| {
            f == path
                || (cfg!(windows)
                    && f.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase())
        })
    }

    /// The file a [`Place`] of this model is in.
    pub fn place_path(&self, place: &Place) -> Option<PathBuf> {
        match &self.store {
            Store::Tmdl { definition, .. } => {
                Some(definition.join(place.file.replace('/', std::path::MAIN_SEPARATOR_STR)))
            }
            Store::Bim { file, .. } => Some(file.clone()),
            Store::Missing(_) => None,
        }
    }

    /// Reads the saved files again (after a save).
    pub fn reload(&mut self, overlays: &[(String, String)]) {
        let mut unread = None;
        match &mut self.store {
            Store::Tmdl { definition, disk } => match bicraft_tmdl::read_folder_documents(definition) {
                Ok(d) => *disk = d,
                Err(e) => unread = Some(e.to_string()),
            },
            Store::Bim { file, disk } => match bicraft_pbip::read_bim_text(file) {
                Ok(d) => *disk = Some(d),
                Err(e) => unread = Some(e.to_string()),
            },
            Store::Missing(_) => {}
        }
        self.rebuild(overlays);
        self.error = self.error.take().or(unread);
    }

    /// Reads the model from the saved files with `overlays` (open buffers: relative path, text)
    /// in place. When the TMDL buffers make it unreadable, the saved files alone are read and the
    /// error kept; the places come from the buffers either way. A `model.bim` buffer that does not
    /// read keeps the model and the places last read, and the error.
    pub fn rebuild(&mut self, overlays: &[(String, String)]) {
        let disk = match &self.store {
            Store::Tmdl { disk, .. } => disk,
            Store::Bim { disk, .. } => {
                let Some(text) = overlays.first().map(|o| o.1.as_str()).or(disk.as_deref()) else {
                    return;
                };
                match bicraft_tmsl::read(text) {
                    Ok(m) => {
                        self.places = bim::places(text);
                        self.session.model = Some(m);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
                return;
            }
            Store::Missing(_) => return,
        };
        let mut docs = disk.clone();
        for (file, text) in overlays {
            match docs.iter_mut().find(|(f, _)| f == file) {
                Some(d) => d.1.clone_from(text),
                None => docs.push((file.clone(), text.clone())),
            }
        }
        docs.sort_by(|a, b| a.0.cmp(&b.0));
        self.places = places(&docs);
        match bicraft_tmdl::read_documents(&docs) {
            Ok(m) => {
                self.session.model = Some(m);
                self.error = None;
            }
            Err(e) => {
                self.error = Some(e.to_string());
                if !overlays.is_empty()
                    && let Ok(m) = bicraft_tmdl::read_documents(disk)
                {
                    self.session.model = Some(m);
                }
            }
        }
        self.docs = docs;
    }

    /// Where the table, column, measure or function of that kind and name (in `table`, when
    /// given) is declared; names compared ignoring case.
    pub fn find(&self, kind: Kind, table: Option<&str>, name: &str) -> Option<&Place> {
        self.places.iter().find(|p| {
            p.kind == kind
                && p.name.eq_ignore_ascii_case(name)
                && table.is_none_or(|t| p.table.eq_ignore_ascii_case(t))
        })
    }

    /// The table whose declaration in `file` comes last at or before `line` (1-based).
    pub fn table_at(&self, file: &str, line: usize) -> Option<&str> {
        self.places
            .iter()
            .filter(|p| p.kind == Kind::Table && p.file == file && p.line <= line)
            .max_by_key(|p| p.line)
            .map(|p| p.table.as_str())
    }
}

/// The tables, columns, measures and functions the documents declare, with their lines. A document that does
/// not parse adds nothing.
fn places(docs: &[(String, String)]) -> Vec<Place> {
    let mut out = Vec::new();
    for (file, text) in docs {
        let Ok(doc) = bicraft_tmdl::parse(file, text) else {
            continue;
        };
        let columns = |line: usize| {
            let l = crate::position::line_text(text, line.saturating_sub(1));
            let lead: usize = l
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(char::len_utf16)
                .sum();
            (lead, l.chars().map(char::len_utf16).sum::<usize>())
        };
        for &root in &doc.roots {
            let Some(t) = doc.node(root) else { continue };
            let kind = match t.kind.as_str() {
                "table" => Kind::Table,
                "function" => Kind::Function,
                _ => continue,
            };
            if t.is_ref {
                continue;
            }
            let Some(name) = t.name.clone() else { continue };
            let table = if kind == Kind::Table {
                name.clone()
            } else {
                String::new()
            };
            let (start, end) = columns(t.line);
            out.push(Place {
                kind,
                table: table.clone(),
                name,
                file: file.clone(),
                line: t.line,
                start,
                end,
            });
            for &child in &t.children {
                let Some(c) = doc.node(child) else { continue };
                let kind = match c.kind.as_str() {
                    "column" => Kind::Column,
                    "measure" => Kind::Measure,
                    _ => continue,
                };
                if let Some(name) = c.name.clone() {
                    let (start, end) = columns(c.line);
                    out.push(Place {
                        kind,
                        table: table.clone(),
                        name,
                        file: file.clone(),
                        line: c.line,
                        start,
                        end,
                    });
                }
            }
        }
    }
    out
}
