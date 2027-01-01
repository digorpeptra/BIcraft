//! L0: compiles a custom visual's TypeScript to JavaScript and bundles its modules into one
//! script, with the swc crates from crates.io (Apache-2.0) and no Node (ROADMAP M11.30,
//! docs/formats/pbiviz.md "Visual projects").
//!
//! The sources come in memory, as a map of project-relative paths (`src/visual.ts`) to text, so
//! the bundler never touches the file system: a relative import resolves only to another entry
//! of the map, never outside the project. Each module is parsed (TypeScript for `.ts`, ES for
//! `.js`), its types are stripped by swc's TypeScript pass (type-only imports such as
//! `powerbi-visuals-api` go with them), and swc's bundler joins the modules from `entry` into
//! one script wrapped in a function (IIFE). A bare package import that survives the strip (an npm
//! package) is refused: there is no `node_modules` to bundle from.
//!
//! [`bundle_with`] can also put plain scripts before the bundle (`externalJS`), make the script
//! smaller (`minify.rs`) and say where each piece of it comes from (`srcmap.rs`).
//!
//! The input is hostile (a project folder anyone may hand over): sizes are capped, every error
//! is a `String` naming the file and line, and a panic inside swc becomes an error.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};

use swc_bundler::{Bundler, Config, Hook, Load, ModuleData, ModuleRecord, ModuleType, Resolve};
use swc_common::comments::{Comments, SingleThreadedComments};
use swc_common::sync::Lrc;
use swc_common::{BytePos, FileName, GLOBALS, Globals, LineCol, Mark, SourceMap, Span, Spanned};
use swc_ecma_ast::{
    AssignTarget, CallExpr, Callee, Decl, EsVersion, Expr, KeyValueProp, Lit, Module, ModuleDecl, ModuleItem,
    Program, Script, SimpleAssignTarget, Stmt,
};
use swc_ecma_codegen::Emitter;
use swc_ecma_codegen::text_writer::JsWriter;
use swc_ecma_parser::error::SyntaxError;
use swc_ecma_parser::{EsSyntax, Parser, StringInput, Syntax, TsSyntax};
use swc_ecma_transforms_base::fixer::fixer;
use swc_ecma_transforms_base::helpers::Helpers;
use swc_ecma_transforms_base::resolver;
use swc_ecma_transforms_typescript::strip;
use swc_ecma_visit::{Visit, VisitWith};

use srcmap::{Piece, Point, Sources};

/// Most source files a build reads.
pub const MAX_FILES: usize = 512;
/// Most bytes of one source file.
pub const MAX_FILE_BYTES: usize = 4 << 20;
/// Most bytes of all the sources together.
pub const MAX_TOTAL_BYTES: usize = 16 << 20;

/// The extensions a module may have, in the order an extensionless import tries them.
pub const EXTENSIONS: &[&str] = &[".ts", ".js"];

mod css;
mod minify;
mod nesting;
mod srcmap;

pub use css::minify_css;

/// What [`bundle_with`] does besides joining the modules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// The global variable the bundle's exports go to (`var <global> = …`): a JavaScript name.
    pub global: Option<String>,
    /// Plain scripts written before the bundle, in this order, as a page's `<script>` elements
    /// would run them: (project path, text). Their global names are the page's.
    pub externals: Vec<(String, String)>,
    /// Shorten local names and drop comments and spaces.
    pub minify: bool,
    /// Make [`Output::source_map`].
    pub source_map: bool,
}

/// What [`bundle`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// The script: the plain scripts asked for, then every module reached from the entry, in one
    /// function.
    pub js: String,
    /// The modules it holds (project paths), sorted.
    pub modules: Vec<String>,
    /// Its source map (JSON, version 3), when asked for: the project files with their text.
    pub source_map: Option<String>,
}

/// Whether `path` names a source file the bundler compiles (`.ts` or `.js`, not a `.d.ts`).
pub fn is_source(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !lower.ends_with(".d.ts") && EXTENSIONS.iter().any(|e| lower.ends_with(e))
}

/// Compiles `entry` and every module it imports from `files` into one script.
///
/// `files` maps project paths (`/`-separated, relative, no `.` or `..` parts) to their text (a
/// `.tsx` or `.jsx` file is there for its name only: an import of it is refused as JSX);
/// `entry` is one of them. A relative import (`./util`, `../shared/colors.ts`) resolves against
/// the importing file to an entry of `files` (tried as written, then with `.ts`, `.js`, then as a
/// folder's `index.ts` / `index.js`).
pub fn bundle(files: &BTreeMap<String, String>, entry: &str) -> Result<Output, String> {
    bundle_with(files, entry, &Options::default())
}

/// The visual a [`plugin_module`] registers.
#[derive(Debug, Clone, Copy)]
pub struct Plugin<'a> {
    /// The module that exports its class, and the class.
    pub entry: &'a str,
    pub class: &'a str,
    pub guid: &'a str,
    pub display_name: &'a str,
    pub api_version: &'a str,
}

/// The registration module: imports the visual's class and registers a plugin for it with the
/// host page's `powerbi.visuals.plugins`, under the visual's guid (the plugin object's fields
/// are those of `IVisualPlugin` in the MIT powerbi-visuals-api), and exports it as `default`.
pub fn plugin_module(p: &Plugin<'_>) -> String {
    let import = p
        .entry
        .strip_suffix(".ts")
        .or_else(|| p.entry.strip_suffix(".js"))
        .unwrap_or(p.entry);
    let q = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    let class = p.class;
    format!(
        "import {{ {class} }} from {import};\n\
         var host = typeof window !== \"undefined\" ? window[\"powerbi\"] : undefined;\n\
         var plugin = {{\n\
         \x20   name: {guid},\n\
         \x20   displayName: {display},\n\
         \x20   class: {class_q},\n\
         \x20   apiVersion: {api},\n\
         \x20   create: function (options) {{ return new {class}(options); }},\n\
         \x20   custom: true\n\
         }};\n\
         if (host) {{\n\
         \x20   host.visuals = host.visuals || {{}};\n\
         \x20   host.visuals.plugins = host.visuals.plugins || {{}};\n\
         \x20   host.visuals.plugins[{guid}] = plugin;\n\
         }}\n\
         export default plugin;\n",
        import = q(&format!("./{import}")),
        guid = q(p.guid),
        display = q(p.display_name),
        class_q = q(class),
        api = q(p.api_version),
    )
}

/// [`bundle`], with `options`.
pub fn bundle_with(
    files: &BTreeMap<String, String>,
    entry: &str,
    options: &Options,
) -> Result<Output, String> {
    check_sizes(files, &options.externals)?;
    if !files.contains_key(entry) {
        return Err(format!("the entry `{entry}` is not among the sources"));
    }
    let files = files.clone();
    let entry = entry.to_string();
    let options = options.clone();
    // swc recurses over the syntax tree and asserts its own invariants: it runs on a thread of
    // its own with a large stack, and a panic there becomes an error.
    let worker = std::thread::Builder::new()
        .name("bicraft-tsbuild".into())
        .stack_size(STACK_BYTES)
        .spawn(move || catch_unwind(AssertUnwindSafe(|| bundle_inner(&files, &entry, &options))));
    let failed = || "the TypeScript compiler (swc) failed on these sources".to_string();
    match worker {
        Ok(handle) => match handle.join() {
            Ok(Ok(r)) => r,
            _ => Err(failed()),
        },
        Err(e) => Err(format!("cannot start the compiler's thread: {e}")),
    }
}

/// The compiler thread's stack.
const STACK_BYTES: usize = 64 << 20;
/// Deepest bracket nesting a source may have (`nesting.rs` bounds what nests without brackets).
pub const MAX_NESTING: usize = 500;

fn check_sizes(files: &BTreeMap<String, String>, externals: &[(String, String)]) -> Result<(), String> {
    let count = files.len().saturating_add(externals.len());
    if count > MAX_FILES {
        return Err(format!("{count} source files: at most {MAX_FILES} are compiled"));
    }
    let mut total = 0usize;
    for (path, text) in files.iter().chain(externals.iter().map(|(p, t)| (p, t))) {
        if !valid_path(path) {
            return Err(format!("`{path}` is not a plain relative path"));
        }
        if text.len() > MAX_FILE_BYTES {
            return Err(format!(
                "{path}: {} bytes, at most {MAX_FILE_BYTES} per file",
                text.len()
            ));
        }
        total = total.saturating_add(text.len());
        nesting::check(text).map_err(|e| format!("{path}: {e}"))?;
    }
    if total > MAX_TOTAL_BYTES {
        return Err(format!(
            "{total} bytes of sources: at most {MAX_TOTAL_BYTES} in all"
        ));
    }
    Ok(())
}

/// A `/`-separated relative path without empty, `.` or `..` parts.
fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

/// One module compiled to JavaScript, with the project files it imports, each with the place of
/// its import (`file:line:column: `).
struct Compiled {
    js: String,
    deps: Vec<(String, String)>,
}

/// The name swc's source map gives the JavaScript written for module `name`.
fn compiled_name(name: &str) -> String {
    format!("{name} (compiled)")
}

fn bundle_inner(files: &BTreeMap<String, String>, entry: &str, options: &Options) -> Result<Output, String> {
    let globals = Globals::new();
    let cm: Lrc<SourceMap> = Lrc::default();
    let mut sources = options.source_map.then(Sources::default);
    GLOBALS.set(&globals, || {
        // (the modules are joined without their comments: what states a licence is put back above them)
        let said = SingleThreadedComments::default();
        let compiled = compile_all(&cm, files, entry, &mut sources, &said)?;
        check_cycles(&compiled, entry)?;
        let js: BTreeMap<String, String> = compiled.iter().map(|(k, c)| (k.clone(), c.js.clone())).collect();
        let loader = Loader {
            cm: cm.clone(),
            js: &js,
        };
        let resolver = Resolver { files: &js };
        let mut bundler = Bundler::new(
            &globals,
            cm.clone(),
            &loader,
            &resolver,
            Config {
                module: ModuleType::Iife,
                ..Default::default()
            },
            Box::new(NoHook),
        );
        let mut entries = HashMap::new();
        entries.insert("main".to_string(), FileName::Custom(entry.to_string()));
        let bundles = bundler.bundle(entries).map_err(|e| {
            e.chain()
                .last()
                .map_or_else(|| "the bundler failed".into(), |c| c.to_string())
        })?;
        let module = match bundles.into_iter().next() {
            Some(b) => b.module,
            None => return Err("the bundler wrote nothing".into()),
        };
        let mut bundle = emit(&cm, &Program::Module(module), false, sources.as_ref())?;
        if let Some(global) = &options.global {
            let head = format!("var {global} = ");
            let width = u32::try_from(head.encode_utf16().count()).unwrap_or(u32::MAX);
            for p in bundle.points.iter_mut().take_while(|p| p.line == 0) {
                p.col = p.col.saturating_add(width);
            }
            bundle.text.insert_str(0, &head);
        }
        if options.minify {
            if let Some(s) = &mut sources {
                s.written(BUNDLE, std::mem::take(&mut bundle.points));
            }
            let comments = SingleThreadedComments::default();
            let script = parse_script(&cm, BUNDLE, &bundle.text, &comments)?;
            bundle = minify::minify(&cm, script, comments, sources.as_ref())?;
        }
        minify::under(&mut bundle, &minify::licences(said));
        let mut pieces = Vec::with_capacity(options.externals.len().saturating_add(1));
        for (name, text) in &options.externals {
            pieces.push(external(&cm, name, text, options.minify, &mut sources)?);
        }
        pieces.push(bundle);
        let all = join(pieces);
        Ok(Output {
            js: all.text,
            modules: compiled.into_keys().collect(),
            source_map: sources.map(|s| s.json(&all.points)),
        })
    })
}

/// Whether a comment states a licence, which a smaller file must keep: the marks minifiers go by
/// (`/*!`, `@license`, `@preserve`) or a copyright line.
fn states_licence(comment: &str) -> bool {
    comment.starts_with('!')
        || comment.contains("@license")
        || comment.contains("@preserve")
        || comment.to_ascii_lowercase().contains("copyright")
}

/// The name of the joined modules in swc's source map (no project file has it).
const BUNDLE: &str = "the bundle";

/// One plain script of [`Options::externals`], checked and, for `minify`, made smaller.
fn external(
    cm: &Lrc<SourceMap>,
    name: &str,
    text: &str,
    minify: bool,
    sources: &mut Option<Sources>,
) -> Result<Piece, String> {
    let src = sources.as_mut().map(|s| s.add(name, text));
    let comments = SingleThreadedComments::default();
    let script = parse_script(cm, name, text, &comments)?;
    for statement in &script.body {
        if let Some((span, what)) = common_js(statement) {
            return Err(at(
                cm,
                span,
                &format!(
                    "`{what}` makes this a CommonJS module, for Node: `externalJS` takes scripts a web page \
                     can load as they are"
                ),
            ));
        }
    }
    let text = without_map(text);
    if minify {
        let small = minify::minify(cm, script, comments, sources.as_ref())?;
        // a library is often written small already
        if small.text.len() < text.len() {
            return Ok(small);
        }
    }
    Ok(Piece {
        points: src.map(|n| srcmap::line_by_line(text, n)).unwrap_or_default(),
        text: text.to_string(),
    })
}

/// `text` without a last line that names its own source map, which would be read as the map of
/// the whole script.
fn without_map(text: &str) -> &str {
    let end = text.trim_end();
    let start = end.rfind(['\n', '\r']).map_or(0, |i| i.saturating_add(1));
    match end.split_at_checked(start) {
        Some((before, last)) if last.trim_start().starts_with("//# sourceMappingURL=") => before,
        _ => text,
    }
}

/// The pieces one after the other. Between two of them, and before the first of several, stands
/// a `;`: a script need not end its last statement, and a first line of `"use strict"` would
/// hold for all of them.
fn join(pieces: Vec<Piece>) -> Piece {
    if pieces.len() < 2 {
        return pieces.into_iter().next().unwrap_or_default();
    }
    let mut out = Piece::default();
    for piece in pieces {
        if !out.text.is_empty() {
            out.text.push('\n');
        }
        out.text.push_str(";\n");
        let lines = srcmap::line_ends(&out.text);
        out.points.extend(piece.points.into_iter().map(|p| Point {
            line: p.line.saturating_add(lines),
            ..p
        }));
        out.text.push_str(&piece.text);
    }
    out
}

fn ts_syntax() -> Syntax {
    Syntax::Typescript(TsSyntax {
        decorators: true,
        ..Default::default()
    })
}

/// Parses `text` as a plain script named `name`, its comments put in `comments`; the first error
/// names its file and line.
fn parse_script(
    cm: &Lrc<SourceMap>,
    name: &str,
    text: &str,
    comments: &SingleThreadedComments,
) -> Result<Script, String> {
    let fm = cm.new_source_file(Lrc::new(FileName::Custom(name.to_string())), text.to_string());
    let comments: &dyn Comments = comments;
    let syntax = Syntax::Es(EsSyntax::default());
    let mut parser = Parser::new(syntax, StringInput::from(&*fm), Some(comments));
    let error = |e: swc_ecma_parser::error::Error| match e.kind() {
        SyntaxError::ImportExportInScript | SyntaxError::ImportMetaInScript => at(
            cm,
            e.span(),
            "`import` and `export` make this a module: `externalJS` takes plain scripts; import a module \
             from a file under src/ instead",
        ),
        kind => at(cm, e.span(), &kind.msg()),
    };
    let script = parser.parse_script().map_err(error)?;
    match parser.take_errors().into_iter().next() {
        Some(e) => Err(error(e)),
        None => Ok(script),
    }
}

/// Parses `text` as a module named `name`; the first error names its file and line.
fn parse(
    cm: &Lrc<SourceMap>,
    name: &str,
    text: &str,
    syntax: Syntax,
    comments: Option<&dyn Comments>,
) -> Result<Module, String> {
    let fm = cm.new_source_file(Lrc::new(FileName::Custom(name.to_string())), text.to_string());
    let mut parser = Parser::new(syntax, StringInput::from(&*fm), comments);
    let module = parser
        .parse_module()
        .map_err(|e| at(cm, e.span(), &e.kind().msg()))?;
    if let Some(e) = parser.take_errors().into_iter().next() {
        return Err(at(cm, e.span(), &e.kind().msg()));
    }
    Ok(module)
}

/// Compiles every module reached from `entry` to JavaScript (TypeScript stripped of its types)
/// and resolves its imports.
fn compile_all(
    cm: &Lrc<SourceMap>,
    files: &BTreeMap<String, String>,
    entry: &str,
    sources: &mut Option<Sources>,
    comments: &SingleThreadedComments,
) -> Result<BTreeMap<String, Compiled>, String> {
    let mut out: BTreeMap<String, Compiled> = BTreeMap::new();
    let mut todo = vec![entry.to_string()];
    while let Some(name) = todo.pop() {
        if out.contains_key(&name) {
            continue;
        }
        let text = files
            .get(&name)
            .ok_or_else(|| format!("{name}: no such source file"))?;
        let ts = name.to_ascii_lowercase().ends_with(".ts");
        let syntax = if ts {
            ts_syntax()
        } else {
            Syntax::Es(EsSyntax::default())
        };
        if let Some(s) = sources {
            s.add(&name, text);
        }
        let mut module = parse(cm, &name, text, syntax, Some(comments))?;
        if ts {
            // types, interfaces and type-only imports go
            let unresolved = Mark::new();
            let top_level = Mark::new();
            let program = Program::Module(module)
                .apply(resolver(unresolved, top_level, true))
                .apply(strip(unresolved, top_level))
                .apply(fixer(None));
            module = match program {
                Program::Module(m) => m,
                Program::Script(_) => return Err(format!("{name}: not a module")),
            };
        }
        let mut deps: Vec<(String, String)> = Vec::new();
        for (span, spec) in import_sources(&module) {
            let to = resolve_spec(files, &name, &spec).map_err(|e| at(cm, span, &e))?;
            if !deps.iter().any(|(d, _)| *d == to) {
                deps.push((to.clone(), at(cm, span, "")));
            }
            todo.push(to);
        }
        refuse_loaders(cm, &module)?;
        // written out and read again by the bundler as plain JavaScript: fresh marks
        let copy = compiled_name(&name);
        let js = if ts {
            let piece = emit(cm, &Program::Module(module), false, sources.as_ref())?;
            if let Some(s) = sources {
                s.written(&copy, piece.points);
            }
            piece.text
        } else {
            if let Some(s) = sources {
                s.copied(&copy, &name);
            }
            text.clone()
        };
        out.insert(name, Compiled { js, deps });
    }
    Ok(out)
}

/// The sources of a module's `import … from`, `export … from` and `export * from`, each with its
/// place.
fn import_sources(module: &Module) -> Vec<(Span, String)> {
    module
        .body
        .iter()
        .filter_map(|item| {
            let (span, src) = match item {
                ModuleItem::ModuleDecl(ModuleDecl::Import(i)) => (i.span, &i.src),
                ModuleItem::ModuleDecl(ModuleDecl::ExportAll(e)) => (e.span, &e.src),
                ModuleItem::ModuleDecl(ModuleDecl::ExportNamed(e)) => (e.span, e.src.as_ref()?),
                _ => return None,
            };
            Some((span, src.value.to_string_lossy().to_string()))
        })
        .collect()
}

/// Refuses what would look for another file at run time, where a package holds one script: a
/// `const x = require("…")` of the module itself, and `import("…")` of a file or a package.
fn refuse_loaders(cm: &SourceMap, module: &Module) -> Result<(), String> {
    for item in &module.body {
        if let ModuleItem::Stmt(statement) = item
            && let Some((span, what)) = required(statement)
        {
            return Err(at(
                cm,
                span,
                &format!(
                    "`{what}` loads a module at run time, which a visual cannot do: write an `import` of a \
                     file of the project (npm packages are not bundled)"
                ),
            ));
        }
    }
    struct Dynamic(Option<(Span, String)>);
    impl Visit for Dynamic {
        fn visit_call_expr(&mut self, call: &CallExpr) {
            if self.0.is_none()
                && matches!(call.callee, Callee::Import(_))
                && let Some(Expr::Lit(Lit::Str(s))) = call.args.first().map(|a| &*a.expr)
            {
                let spec = s.value.to_string_lossy().to_string();
                if !spec.contains("://") && !spec.starts_with("data:") && !spec.starts_with("blob:") {
                    self.0 = Some((call.span, spec));
                    return;
                }
            }
            call.visit_children_with(self);
        }
    }
    let mut found = Dynamic(None);
    module.visit_with(&mut found);
    match found.0 {
        Some((span, spec)) => Err(at(
            cm,
            span,
            &format!(
                "`import(\"{spec}\")` loads a file at run time, which a visual cannot do: write \
                 `import … from \"{spec}\"` at the top of the file"
            ),
        )),
        None => Ok(()),
    }
}

/// The `require("…")` that a variable of `statement` is given, with its place.
fn required(statement: &Stmt) -> Option<(Span, String)> {
    let Stmt::Decl(Decl::Var(vars)) = statement else {
        return None;
    };
    vars.decls.iter().find_map(|v| match v.init.as_deref() {
        Some(Expr::Call(CallExpr {
            callee: Callee::Expr(callee),
            args,
            ..
        })) if callee.is_ident_ref_to("require") => match args.first().map(|a| &*a.expr) {
            // the call that TypeScript's `import x = require("…")` becomes has no place of its own
            Some(Expr::Lit(Lit::Str(s))) => {
                Some((s.span, format!("require(\"{}\")", s.value.to_string_lossy())))
            }
            _ => None,
        },
        _ => None,
    })
}

/// What makes `statement` of a script need Node's modules: `x = require("…")`, `module.exports =`
/// or `exports.x =`, outside any function, with its place.
fn common_js(statement: &Stmt) -> Option<(Span, String)> {
    if let Some(found) = required(statement) {
        return Some(found);
    }
    let Stmt::Expr(e) = statement else { return None };
    let Expr::Assign(assign) = &*e.expr else {
        return None;
    };
    let AssignTarget::Simple(SimpleAssignTarget::Member(to)) = &assign.left else {
        return None;
    };
    let name = to.prop.as_ident().map(|p| p.sym.to_string())?;
    if to.obj.is_ident_ref_to("exports") || (to.obj.is_ident_ref_to("module") && name == "exports") {
        let object = to.obj.as_ident().map(|o| o.sym.to_string())?;
        return Some((assign.span, format!("{object}.{name}")));
    }
    None
}

/// Resolves import `spec` of `from` to a project file, or says why it cannot be bundled (the
/// caller names the place).
fn resolve_spec(files: &BTreeMap<String, String>, from: &str, spec: &str) -> Result<String, String> {
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return Err(format!(
            "imports `{spec}`, a package: only the project's own files are bundled \
             (no node_modules); `powerbi-visuals-api` may be imported for its types only"
        ));
    }
    resolve_in(files, from, spec).ok_or_else(|| {
        let lower = spec.to_ascii_lowercase();
        let jsx = ["", ".tsx", ".jsx", "/index.tsx", "/index.jsx"]
            .iter()
            .any(|end| {
                base_of(from, spec).is_some_and(|base| {
                    let path = format!("{base}{end}");
                    files.contains_key(&path) && !is_source(&path)
                })
            });
        let why = if jsx || lower.ends_with(".tsx") || lower.ends_with(".jsx") {
            "JSX, which is not compiled: write the elements with document.createElement in a .ts file"
        } else if lower.ends_with(".less") || lower.ends_with(".scss") || lower.ends_with(".sass") {
            "a style sheet that would need compiling: name a .css file in pbiviz.json `style` instead"
        } else if lower.ends_with(".css") {
            "a style sheet: name it in pbiviz.json `style` instead"
        } else {
            "which is not a .ts or .js file of the project"
        };
        format!("imports `{spec}`, {why}")
    })
}

/// Refuses an import cycle (the bundler does not order one), naming it.
fn check_cycles(compiled: &BTreeMap<String, Compiled>, entry: &str) -> Result<(), String> {
    // iterative depth-first search: (module, next dependency index); `path` is the open chain
    let mut done: Vec<&str> = Vec::new();
    let mut path: Vec<(&str, usize)> = vec![(entry, 0)];
    while let Some((name, i)) = path.last().copied() {
        let deps = compiled.get(name).map(|c| c.deps.as_slice()).unwrap_or_default();
        match deps.get(i) {
            None => {
                done.push(name);
                path.pop();
            }
            Some((dep, place)) => {
                if let Some(top) = path.last_mut() {
                    top.1 += 1;
                }
                if let Some(start) = path.iter().position(|(n, _)| n == dep) {
                    let mut chain: Vec<&str> = path.iter().skip(start).map(|(n, _)| *n).collect();
                    chain.push(dep);
                    return Err(format!(
                        "{place}import cycle {}: modules that import each other are not bundled",
                        chain.join(" → ")
                    ));
                }
                if !done.contains(&dep.as_str()) {
                    path.push((dep, 0));
                }
            }
        }
    }
    Ok(())
}

/// The project path `spec` names in file `from`, which may lack its extension.
fn base_of(from: &str, spec: &str) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for seg in spec.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    let base = parts.join("/");
    (!base.is_empty()).then_some(base)
}

/// Resolves `spec` imported by `from` to a key of `files`.
fn resolve_in<T>(files: &BTreeMap<String, T>, from: &str, spec: &str) -> Option<String> {
    let base = base_of(from, spec)?;
    let mut candidates = vec![base.clone()];
    candidates.extend(EXTENSIONS.iter().map(|e| format!("{base}{e}")));
    candidates.extend(EXTENSIONS.iter().map(|e| format!("{base}/index{e}")));
    candidates
        .into_iter()
        .find(|c| files.contains_key(c) && is_source(c))
}

/// Writes `program` as text, small for `minify`; with the points of `sources`, when given.
fn emit(
    cm: &Lrc<SourceMap>,
    program: &Program,
    minify: bool,
    sources: Option<&Sources>,
) -> Result<Piece, String> {
    let mut buf = Vec::new();
    let mut marks: Vec<(BytePos, LineCol)> = Vec::new();
    {
        let mut emitter = Emitter {
            cfg: swc_ecma_codegen::Config::default()
                .with_target(EsVersion::Es2020)
                .with_minify(minify),
            cm: cm.clone(),
            comments: None,
            wr: JsWriter::new(cm.clone(), "\n", &mut buf, sources.map(|_| &mut marks)),
        };
        match program {
            Program::Module(m) => emitter.emit_module(m),
            Program::Script(s) => emitter.emit_script(s),
        }
        .map_err(|e| format!("can't write the JavaScript: {e}"))?;
    }
    let text = String::from_utf8(buf).map_err(|_| "the JavaScript written is not UTF-8")?;
    Ok(Piece {
        text,
        points: sources.map(|s| s.trace(cm, &marks)).unwrap_or_default(),
    })
}

/// `file:line:column: message` for a span of `cm`; the message alone for a span swc made up.
fn at(cm: &SourceMap, span: Span, msg: &str) -> String {
    if span.is_dummy() {
        return msg.to_string();
    }
    let loc = cm.lookup_char_pos(span.lo);
    format!(
        "{}:{}:{}: {msg}",
        loc.file.name,
        loc.line,
        loc.col_display.saturating_add(1)
    )
}

/// Hands the bundler the compiled JavaScript of a module.
struct Loader<'a> {
    cm: Lrc<SourceMap>,
    js: &'a BTreeMap<String, String>,
}

impl Load for Loader<'_> {
    fn load(&self, file: &FileName) -> Result<ModuleData, anyhow::Error> {
        let name = match file {
            FileName::Custom(n) => n,
            other => return Err(anyhow::Error::msg(format!("{other}: not a project file"))),
        };
        let text = self
            .js
            .get(name)
            .ok_or_else(|| anyhow::Error::msg(format!("{name}: no such source file")))?;
        let js_name = compiled_name(name);
        let module = parse(&self.cm, &js_name, text, Syntax::Es(EsSyntax::default()), None)
            .map_err(anyhow::Error::msg)?;
        let fm = self
            .cm
            .new_source_file(Lrc::new(FileName::Custom(js_name)), text.clone());
        Ok(ModuleData {
            fm,
            module,
            helpers: Helpers::new(false),
        })
    }
}

/// The same resolution as [`compile_all`]'s, over the compiled modules.
struct Resolver<'a> {
    files: &'a BTreeMap<String, String>,
}

impl Resolve for Resolver<'_> {
    fn resolve(
        &self,
        base: &FileName,
        spec: &str,
    ) -> Result<swc_ecma_loader::resolve::Resolution, anyhow::Error> {
        let from = match base {
            FileName::Custom(n) => n,
            other => return Err(anyhow::Error::msg(format!("{other}: not a project file"))),
        };
        let to =
            resolve_spec(self.files, from, spec).map_err(|e| anyhow::Error::msg(format!("{from}: {e}")))?;
        Ok(swc_ecma_loader::resolve::Resolution {
            filename: FileName::Custom(to),
            slug: None,
        })
    }
}

struct NoHook;

impl Hook for NoHook {
    fn get_import_meta_props(
        &self,
        _span: Span,
        _module_record: &ModuleRecord,
    ) -> Result<Vec<KeyValueProp>, anyhow::Error> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests;
