//! What `cargo xtask map` reads from one Rust source file with `syn`: public items, functions
//! with their normalised bodies, paths and `use` aliases, test regions and identifier counts.
//! Role: parse rust-source (map)

use std::collections::{BTreeSet, HashMap};

use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use syn::spanned::Spanned;
use syn::visit::Visit;

use super::norm;

/// Statements per window of the repeated-block search.
pub const WINDOW: usize = 8;
/// Smallest window kept, in normalised tokens.
pub const WINDOW_MIN_TOKENS: usize = 40;

/// A run of [`WINDOW`] consecutive statements of one block.
#[derive(Debug, Clone)]
pub struct Window {
    pub hash: u64,
    pub start: usize,
    pub end: usize,
}

/// One function or method with a body.
#[derive(Debug, Clone, Default)]
pub struct FnFact {
    pub name: String,
    /// `Type::name` for a method, `name` otherwise.
    pub qual: String,
    pub line: usize,
    pub end: usize,
    pub stmts: usize,
    pub depth: usize,
    /// A top-level `pub fn` or a `pub` method of an inherent impl.
    pub is_pub: bool,
    pub in_test: bool,
    /// In an `impl Trait for` block or a trait's default body.
    pub trait_item: bool,
    /// `#[test]`, `#[no_mangle]`, `main` and the like: reached without a call by name.
    pub entry: bool,
    pub tokens: Vec<u64>,
    pub windows: Vec<Window>,
    /// Parameter and return types, names left out: `(&str, f64) -> Option<String>`.
    pub sig: String,
    /// Typed (non-receiver) parameters.
    pub params: usize,
    /// First line of its `///` doc.
    pub doc: String,
    /// The `Role:` line of its `///` doc, as written.
    pub role: Option<String>,
    /// String literals of 4+ characters and distinctive numbers of its body.
    pub literals: Vec<String>,
    /// Identifiers its body names (sorted, unique).
    pub idents: Vec<String>,
    /// Its body is one `match` whose arms give constants: a lookup table, not logic.
    pub table: bool,
}

/// A top-level `pub` item (functions included).
#[derive(Debug, Clone)]
pub struct PubItem {
    pub name: String,
    pub kind: &'static str,
    pub line: usize,
}

#[derive(Debug, Default)]
pub struct FileFacts {
    pub parse_error: Option<String>,
    /// 1-based inclusive line ranges of `#[cfg(test)]` and `#[test]` items.
    pub test_ranges: Vec<(usize, usize)>,
    pub pub_items: Vec<PubItem>,
    /// `pub` methods of inherent impls, as `Type::name`.
    pub pub_methods: Vec<String>,
    /// Paths of the non-test code: `use` paths expanded, and expression and type paths with two
    /// or more segments or starting with `crate`, `super` or `self` (first four segments).
    pub paths: BTreeSet<Vec<String>>,
    /// `use` aliases: name in scope -> full path.
    pub use_map: Vec<(String, Vec<String>)>,
    /// Top-level functions and the path they forward to when their body is one call.
    pub delegates: Vec<(String, Option<Vec<String>>)>,
    pub fns: Vec<FnFact>,
    /// Identifier occurrences, words of string literals included.
    pub idents: HashMap<String, u32>,
    /// `(id, run path)` of a `static COMMANDS: &[Command]` table (the engine's).
    pub commands: Vec<(String, Vec<String>)>,
}

/// Parses one file; `whole_test` marks a file that is test code as a whole.
pub fn scan(src: &str, whole_test: bool, deep: bool) -> FileFacts {
    let mut facts = FileFacts::default();
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let ts: TokenStream = match src.parse() {
        Ok(ts) => ts,
        Err(e) => {
            facts.parse_error = Some(format!("lex: {e}"));
            return facts;
        }
    };
    if deep {
        count_idents(ts.clone(), &mut facts.idents);
    }
    let file: syn::File = match syn::parse2(ts) {
        Ok(f) => f,
        Err(e) => {
            facts.parse_error = Some(format!("parse: {e}"));
            return facts;
        }
    };
    let ctx = Ctx {
        test: whole_test,
        top: true,
        self_ty: None,
        trait_item: false,
        deep,
    };
    items(&file.items, &ctx, &mut facts);
    facts
}

#[derive(Clone)]
struct Ctx {
    test: bool,
    top: bool,
    self_ty: Option<String>,
    trait_item: bool,
    /// Normalised bodies, windows, literals and identifiers too (`--dupes`).
    deep: bool,
}

fn lines_of(s: proc_macro2::Span) -> (usize, usize) {
    (s.start().line, s.end().line)
}

pub fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        if !a.path().is_ident("cfg") {
            return false;
        }
        let s: String = a
            .meta
            .to_token_stream()
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        s == "cfg(test)" || s.starts_with("cfg(all(test")
    })
}

fn is_test_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "test" || s.ident == "bench")
    })
}

fn is_entry_attr(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        let p = a.path();
        if p.is_ident("unsafe") {
            return true;
        }
        p.segments.last().is_some_and(|s| {
            matches!(
                s.ident.to_string().as_str(),
                "test"
                    | "bench"
                    | "no_mangle"
                    | "export_name"
                    | "wasm_bindgen"
                    | "proc_macro"
                    | "proc_macro_derive"
                    | "proc_macro_attribute"
                    | "main"
            )
        })
    })
}

/// The doc lines of an item's `///` comments.
fn doc_lines(attrs: &[syn::Attribute]) -> Vec<String> {
    let mut out = Vec::new();
    for a in attrs {
        if !a.path().is_ident("doc") {
            continue;
        }
        if let syn::Meta::NameValue(nv) = &a.meta
            && let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(s),
                ..
            }) = &nv.value
        {
            for l in s.value().lines() {
                out.push(l.trim().to_string());
            }
        }
    }
    out
}

fn first_doc_line(lines: &[String]) -> String {
    lines.iter().find(|l| !l.is_empty()).cloned().unwrap_or_default()
}

fn role_line(lines: &[String]) -> Option<String> {
    lines.iter().find_map(|l| {
        l.strip_prefix("Role:")
            .map(str::trim)
            .filter(|r| super::modules::is_role_tag(r))
            .map(str::to_string)
    })
}

fn is_pub(v: &syn::Visibility) -> bool {
    matches!(v, syn::Visibility::Public(_))
}

fn items(list: &[syn::Item], ctx: &Ctx, facts: &mut FileFacts) {
    for item in list {
        item_(item, ctx, facts);
    }
}

fn item_(item: &syn::Item, ctx: &Ctx, facts: &mut FileFacts) {
    let attrs: &[syn::Attribute] = match item {
        syn::Item::Fn(i) => &i.attrs,
        syn::Item::Mod(i) => &i.attrs,
        syn::Item::Impl(i) => &i.attrs,
        syn::Item::Use(i) => &i.attrs,
        syn::Item::Struct(i) => &i.attrs,
        syn::Item::Enum(i) => &i.attrs,
        syn::Item::Trait(i) => &i.attrs,
        syn::Item::Const(i) => &i.attrs,
        syn::Item::Static(i) => &i.attrs,
        syn::Item::Type(i) => &i.attrs,
        syn::Item::Macro(i) => &i.attrs,
        _ => &[],
    };
    let test_here = is_cfg_test(attrs) || is_test_attr(attrs);
    if test_here && !ctx.test {
        facts.test_ranges.push(lines_of(item.span()));
    }
    let mut ctx = ctx.clone();
    ctx.test |= test_here;
    if !ctx.test {
        let mut pv = PathVisitor {
            out: &mut facts.paths,
        };
        match item {
            syn::Item::Use(_) => {}
            other => pv.visit_item(other),
        }
    }
    let line = item.span().start().line;
    let mut public = |name: String, kind: &'static str, vis: &syn::Visibility| {
        if ctx.top && !ctx.test && is_pub(vis) {
            facts.pub_items.push(PubItem { name, kind, line });
        }
    };
    match item {
        syn::Item::Fn(f) => {
            public(f.sig.ident.to_string(), "fn", &f.vis);
            if ctx.top && !ctx.test {
                facts
                    .delegates
                    .push((f.sig.ident.to_string(), delegate(&f.block)));
            }
            let mut fact = fn_fact(&f.attrs, &f.sig, &f.block, &ctx, item.span());
            fact.is_pub = ctx.top && is_pub(&f.vis);
            facts.fns.push(fact);
        }
        syn::Item::Mod(m) => {
            if let Some((_, content)) = &m.content {
                let mut inner = ctx.clone();
                inner.top = false;
                items(content, &inner, facts);
            }
        }
        syn::Item::Impl(im) => {
            let ty = type_name(&im.self_ty);
            for it in &im.items {
                if let syn::ImplItem::Fn(f) = it {
                    let mut inner = ctx.clone();
                    inner.self_ty = Some(ty.clone());
                    inner.trait_item = im.trait_.is_some();
                    inner.test |= is_cfg_test(&f.attrs) || is_test_attr(&f.attrs);
                    let mut fact = fn_fact(&f.attrs, &f.sig, &f.block, &inner, f.span());
                    fact.is_pub = im.trait_.is_none() && is_pub(&f.vis);
                    if fact.is_pub && !inner.test && ctx.top {
                        facts.pub_methods.push(fact.qual.clone());
                    }
                    facts.fns.push(fact);
                }
            }
        }
        syn::Item::Trait(t) => {
            public(t.ident.to_string(), "trait", &t.vis);
            for it in &t.items {
                if let syn::TraitItem::Fn(f) = it
                    && let Some(block) = &f.default
                {
                    let mut inner = ctx.clone();
                    inner.self_ty = Some(t.ident.to_string());
                    inner.trait_item = true;
                    facts.fns.push(fn_fact(&f.attrs, &f.sig, block, &inner, f.span()));
                }
            }
        }
        syn::Item::Use(u) => {
            if !ctx.test {
                let mut out = Vec::new();
                use_tree(&u.tree, &mut Vec::new(), &mut out);
                for (alias, path) in out {
                    facts.paths.insert(path.iter().take(4).cloned().collect());
                    if alias != "*" && ctx.top {
                        facts.use_map.push((alias, path));
                    }
                }
            }
        }
        syn::Item::Struct(s) => public(s.ident.to_string(), "struct", &s.vis),
        syn::Item::Enum(e) => public(e.ident.to_string(), "enum", &e.vis),
        syn::Item::Type(t) => public(t.ident.to_string(), "type", &t.vis),
        syn::Item::Union(u) => public(u.ident.to_string(), "union", &u.vis),
        syn::Item::Const(c) => public(c.ident.to_string(), "const", &c.vis),
        syn::Item::Static(s) => {
            public(s.ident.to_string(), "static", &s.vis);
            if s.ident == "COMMANDS" {
                commands_table(&s.expr, &mut facts.commands);
            }
        }
        syn::Item::Macro(m) => {
            let exported = m.attrs.iter().any(|a| a.path().is_ident("macro_export"));
            if let Some(id) = &m.ident
                && exported
                && ctx.top
                && !ctx.test
            {
                facts.pub_items.push(PubItem {
                    name: id.to_string(),
                    kind: "macro",
                    line,
                });
            }
        }
        _ => {}
    }
}

fn type_name(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(p) => p
            .path
            .segments
            .last()
            .map(|s| s.ident.to_string())
            .unwrap_or_default(),
        syn::Type::Reference(r) => type_name(&r.elem),
        other => clean_tokens(other.to_token_stream()),
    }
}

/// A function whose body is one call to a path: that path.
fn delegate(block: &syn::Block) -> Option<Vec<String>> {
    let [syn::Stmt::Expr(e, None)] = block.stmts.as_slice() else {
        return None;
    };
    call_path(e)
}

fn call_path(e: &syn::Expr) -> Option<Vec<String>> {
    match e {
        syn::Expr::Call(c) => match &*c.func {
            syn::Expr::Path(p) => Some(path_segments(&p.path)),
            _ => None,
        },
        syn::Expr::Path(p) => Some(path_segments(&p.path)),
        syn::Expr::Block(b) => delegate(&b.block),
        syn::Expr::Paren(p) => call_path(&p.expr),
        _ => None,
    }
}

fn path_segments(p: &syn::Path) -> Vec<String> {
    p.segments.iter().map(|s| s.ident.to_string()).collect()
}

fn commands_table(expr: &syn::Expr, out: &mut Vec<(String, Vec<String>)>) {
    let expr = match expr {
        syn::Expr::Reference(r) => &*r.expr,
        other => other,
    };
    let syn::Expr::Array(arr) = expr else {
        return;
    };
    for el in &arr.elems {
        let syn::Expr::Struct(st) = el else { continue };
        let mut id = None;
        let mut run = Vec::new();
        for f in &st.fields {
            let syn::Member::Named(name) = &f.member else {
                continue;
            };
            if name == "id" {
                if let syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(s),
                    ..
                }) = &f.expr
                {
                    id = Some(s.value());
                }
            } else if name == "run" {
                run = match &f.expr {
                    syn::Expr::Closure(c) => call_path(&c.body).unwrap_or_default(),
                    other => call_path(other).unwrap_or_default(),
                };
            }
        }
        if let Some(id) = id {
            out.push((id, run));
        }
    }
}

fn use_tree(t: &syn::UseTree, prefix: &mut Vec<String>, out: &mut Vec<(String, Vec<String>)>) {
    match t {
        syn::UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            use_tree(&p.tree, prefix, out);
            prefix.pop();
        }
        syn::UseTree::Name(n) => {
            if n.ident == "self" {
                if let Some(last) = prefix.last() {
                    out.push((last.clone(), prefix.clone()));
                }
            } else {
                let mut full = prefix.clone();
                full.push(n.ident.to_string());
                out.push((n.ident.to_string(), full));
            }
        }
        syn::UseTree::Rename(r) => {
            let mut full = prefix.clone();
            if r.ident != "self" {
                full.push(r.ident.to_string());
            }
            out.push((r.rename.to_string(), full));
        }
        syn::UseTree::Glob(_) => out.push(("*".to_string(), prefix.clone())),
        syn::UseTree::Group(g) => {
            for t in &g.items {
                use_tree(t, prefix, out);
            }
        }
    }
}

struct PathVisitor<'a> {
    out: &'a mut BTreeSet<Vec<String>>,
}

impl<'ast> Visit<'ast> for PathVisitor<'_> {
    fn visit_path(&mut self, p: &'ast syn::Path) {
        let segs = path_segments(p);
        let anchored = segs
            .first()
            .is_some_and(|s| s == "crate" || s == "super" || s == "self");
        if segs.len() >= 2 || anchored {
            self.out.insert(segs.into_iter().take(4).collect());
        }
        syn::visit::visit_path(self, p);
    }
}

fn fn_fact(
    attrs: &[syn::Attribute],
    sig: &syn::Signature,
    block: &syn::Block,
    ctx: &Ctx,
    span: proc_macro2::Span,
) -> FnFact {
    let (line, end) = lines_of(span);
    let name = sig.ident.to_string();
    let qual = match &ctx.self_ty {
        Some(t) => format!("{t}::{name}"),
        None => name.clone(),
    };
    let docs = doc_lines(attrs);
    let mut d = Depth::default();
    d.visit_block(block);
    let mut windows = Vec::new();
    let mut literals = BTreeSet::new();
    let mut idents = BTreeSet::new();
    let mut tokens = Vec::new();
    if ctx.deep {
        let body = block.to_token_stream();
        WindowVisitor { out: &mut windows }.visit_block(block);
        body_words(body.clone(), &mut literals, &mut idents);
        tokens = norm::normalise(body);
    }
    let (sig_text, params) = signature(sig);
    FnFact {
        entry: name == "main" || is_entry_attr(attrs),
        in_test: ctx.test || is_test_attr(attrs) || is_cfg_test(attrs),
        trait_item: ctx.trait_item,
        name,
        qual,
        line,
        end,
        stmts: count_stmts(block),
        depth: d.max,
        is_pub: false,
        tokens,
        windows,
        sig: sig_text,
        params,
        doc: first_doc_line(&docs),
        role: role_line(&docs),
        literals: literals.into_iter().collect(),
        idents: idents.into_iter().collect(),
        table: is_table(block),
    }
}

/// A body that is one `match` (or `if`-less expression) whose every arm is a literal, a path or a
/// call of a path on literals and paths (`Self::A => "a"`, `"x" => Some(Kind::X)`).
fn is_table(block: &syn::Block) -> bool {
    fn constant(e: &syn::Expr) -> bool {
        match e {
            syn::Expr::Lit(_) | syn::Expr::Path(_) => true,
            syn::Expr::Reference(r) => constant(&r.expr),
            syn::Expr::Paren(p) => constant(&p.expr),
            syn::Expr::Group(g) => constant(&g.expr),
            syn::Expr::Call(c) => matches!(&*c.func, syn::Expr::Path(_)) && c.args.iter().all(constant),
            syn::Expr::Tuple(t) => t.elems.iter().all(constant),
            syn::Expr::Block(b) => match b.block.stmts.as_slice() {
                [syn::Stmt::Expr(e, None)] => constant(e),
                _ => false,
            },
            _ => false,
        }
    }
    match block.stmts.as_slice() {
        [syn::Stmt::Expr(syn::Expr::Match(m), None)] => m.arms.iter().all(|a| constant(&a.body)),
        _ => false,
    }
}

/// Every statement of a block, nested blocks included.
pub fn count_stmts(block: &syn::Block) -> usize {
    struct C(usize);
    impl<'ast> Visit<'ast> for C {
        fn visit_stmt(&mut self, s: &'ast syn::Stmt) {
            self.0 += 1;
            syn::visit::visit_stmt(self, s);
        }
    }
    let mut c = C(0);
    c.visit_block(block);
    c.0
}

/// Nesting of control structures (`if`, `match`, loops, closures, blocks).
#[derive(Default)]
struct Depth {
    cur: usize,
    max: usize,
}

impl Depth {
    fn enter(&mut self) {
        self.cur += 1;
        self.max = self.max.max(self.cur);
    }
}

macro_rules! nest {
    ($name:ident, $ty:ty, $walk:path) => {
        fn $name(&mut self, e: &'ast $ty) {
            self.enter();
            $walk(self, e);
            self.cur = self.cur.saturating_sub(1);
        }
    };
}

impl<'ast> Visit<'ast> for Depth {
    nest!(visit_expr_if, syn::ExprIf, syn::visit::visit_expr_if);
    nest!(visit_expr_match, syn::ExprMatch, syn::visit::visit_expr_match);
    nest!(
        visit_expr_for_loop,
        syn::ExprForLoop,
        syn::visit::visit_expr_for_loop
    );
    nest!(visit_expr_while, syn::ExprWhile, syn::visit::visit_expr_while);
    nest!(visit_expr_loop, syn::ExprLoop, syn::visit::visit_expr_loop);
    nest!(
        visit_expr_closure,
        syn::ExprClosure,
        syn::visit::visit_expr_closure
    );
}

struct WindowVisitor<'a> {
    out: &'a mut Vec<Window>,
}

impl<'ast> Visit<'ast> for WindowVisitor<'_> {
    fn visit_block(&mut self, b: &'ast syn::Block) {
        if b.stmts.len() >= WINDOW {
            let per: Vec<(u64, usize, usize, usize)> = b
                .stmts
                .iter()
                .map(|s| {
                    let toks = norm::normalise(s.to_token_stream());
                    let (l, e) = lines_of(s.span());
                    (norm::hash_ids(&toks), toks.len(), l, e)
                })
                .collect();
            for w in per.windows(WINDOW) {
                let tokens: usize = w.iter().map(|x| x.1).sum();
                if tokens < WINDOW_MIN_TOKENS {
                    continue;
                }
                let ids: Vec<u64> = w.iter().map(|x| x.0).collect();
                if let (Some(first), Some(last)) = (w.first(), w.last()) {
                    self.out.push(Window {
                        hash: norm::hash_ids(&ids),
                        start: first.2,
                        end: last.3,
                    });
                }
            }
        }
        syn::visit::visit_block(self, b);
    }
}

/// Type tokens as text, lifetimes dropped and spacing tightened.
fn clean_tokens(ts: TokenStream) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut skip_ident = false;
    flatten(ts, &mut |tt: &str, is_lifetime_tick: bool| {
        if is_lifetime_tick {
            skip_ident = true;
            return;
        }
        if skip_ident {
            skip_ident = false;
            return;
        }
        parts.push(tt.to_string());
    });
    let mut s = parts.join(" ");
    for (a, b) in [
        (" :: ", "::"),
        (":: ", "::"),
        ("& ", "&"),
        (" ,", ","),
        ("< ", "<"),
        (" <", "<"),
        (" >", ">"),
        ("[ ", "["),
        (" ]", "]"),
        ("( ", "("),
        (" )", ")"),
        ("&mut", "&mut "),
        (", ,", ","),
        ("<,", "<"),
        ("< >", "<>"),
        (" : : ", "::"),
        (": : ", "::"),
        (": :", "::"),
        ("<>", ""),
    ] {
        s = s.replace(a, b);
    }
    s.replace("&mut  ", "&mut ").trim().to_string()
}

fn flatten(ts: TokenStream, f: &mut dyn FnMut(&str, bool)) {
    for tt in ts {
        match tt {
            TokenTree::Group(g) => {
                let (o, c) = match g.delimiter() {
                    proc_macro2::Delimiter::Parenthesis => ("(", ")"),
                    proc_macro2::Delimiter::Bracket => ("[", "]"),
                    proc_macro2::Delimiter::Brace => ("{", "}"),
                    proc_macro2::Delimiter::None => ("", ""),
                };
                if !o.is_empty() {
                    f(o, false);
                }
                flatten(g.stream(), f);
                if !c.is_empty() {
                    f(c, false);
                }
            }
            TokenTree::Punct(p) if p.as_char() == '\'' => f("'", true),
            other => f(&other.to_string(), false),
        }
    }
}

fn signature(sig: &syn::Signature) -> (String, usize) {
    let mut params = Vec::new();
    for input in &sig.inputs {
        if let syn::FnArg::Typed(t) = input {
            params.push(clean_tokens(t.ty.to_token_stream()));
        }
    }
    let ret = match &sig.output {
        syn::ReturnType::Default => String::new(),
        syn::ReturnType::Type(_, ty) => format!(" -> {}", clean_tokens(ty.to_token_stream())),
    };
    (format!("({}){ret}", params.join(", ")), params.len())
}

fn literal_text(l: &proc_macro2::Literal) -> String {
    l.to_string()
}

/// String literals (4+ characters) and distinctive numbers, and identifiers, of a body.
fn body_words(ts: TokenStream, lits: &mut BTreeSet<String>, idents: &mut BTreeSet<String>) {
    for tt in ts {
        match tt {
            TokenTree::Group(g) => body_words(g.stream(), lits, idents),
            TokenTree::Ident(i) => {
                idents.insert(i.to_string());
            }
            TokenTree::Literal(l) => {
                let s = literal_text(&l);
                if let Some(inner) = s.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
                    if inner.chars().filter(|c| !c.is_whitespace()).count() >= 4 {
                        lits.insert(s.clone());
                    }
                } else if distinctive_number(&s) {
                    lits.insert(s);
                }
            }
            TokenTree::Punct(_) => {}
        }
    }
}

/// A number worth comparing across functions: three or more significant digits, not a round
/// power of ten or two.
pub fn distinctive_number(s: &str) -> bool {
    if !s.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    if let Some(hex) = s.strip_prefix("0x") {
        return hex.chars().filter(char::is_ascii_hexdigit).count() >= 3;
    }
    let mut body = s;
    for suffix in [
        "usize", "isize", "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16", "u8", "i8", "f64", "f32",
    ] {
        if let Some(b) = body.strip_suffix(suffix) {
            body = b;
            break;
        }
    }
    let digits: String = body.chars().filter(char::is_ascii_digit).collect();
    let significant = digits.trim_matches('0');
    significant.len() >= 3
        && !matches!(
            significant,
            "256" | "512" | "1024" | "2048" | "4096" | "8192" | "65536" | "65535" | "255"
        )
}

fn count_idents(ts: TokenStream, out: &mut HashMap<String, u32>) {
    for tt in ts {
        match tt {
            TokenTree::Group(g) => count_idents(g.stream(), out),
            TokenTree::Ident(i) => {
                let s = i.to_string();
                let s = s.strip_prefix("r#").map(str::to_string).unwrap_or(s);
                *out.entry(s).or_insert(0) += 1;
            }
            TokenTree::Literal(l) => {
                let s = l.to_string();
                if s.starts_with('"') || s.starts_with('r') {
                    for w in s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                        if w.chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                        {
                            *out.entry(w.to_string()).or_insert(0) += 1;
                        }
                    }
                }
            }
            TokenTree::Punct(_) => {}
        }
    }
}
