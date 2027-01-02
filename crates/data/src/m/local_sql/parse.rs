//! The parser of the local SQL subset: a `SELECT` statement, or a view's `CREATE VIEW`, into a
//! [`Query`], with each dialect's operator precedence; anything outside the subset is refused by
//! name (docs/formats/local-sql.md, *Syntax*).
//!
//! Role: parse sql

use std::rc::Rc;

use super::ast::{
    AggMods, BinOp, Cross, Cte, Expr, Frame, FrameBound, FrameExclude, FrameUnit, From, IntervalUnit, Item,
    Join, OrderItem, Query, Select, SetOp, TableRef, TypeName, Window,
};
use super::collate::Coll;
use super::lex::{Tok, Token, tokens};
use super::parts::Part;
use super::{Dialect, SqlError, refused};

/// The deepest nesting of expressions and parentheses.
pub const MAX_DEPTH: usize = 64;
/// The most expression nodes in one statement.
pub const MAX_NODES: usize = 20_000;
/// The deepest expression tree: a chain such as `a + b + …` nests one level per operator
/// without parentheses, and the evaluator walks the tree recursively.
pub const MAX_TREE_DEPTH: usize = 256;

/// Parses a `SELECT` statement (one trailing `;` allowed).
pub fn parse(sql: &str, dialect: Dialect) -> Result<Query, SqlError> {
    let mut p = Parser::new(sql, dialect)?;
    let q = p.query()?;
    p.end()?;
    Ok(q)
}

/// Parses a view's `CREATE VIEW` statement: its column names when it lists them, and its query.
pub fn parse_view(sql: &str, dialect: Dialect) -> Result<(Vec<String>, Query), SqlError> {
    let mut p = Parser::new(sql, dialect)?;
    p.view_path()?;
    let mut columns = Vec::new();
    if p.op_is("(") {
        p.pos += 1;
        loop {
            columns.push(p.name()?);
            if p.op_is(",") {
                p.pos += 1;
                continue;
            }
            p.expect_op(")")?;
            break;
        }
    }
    p.expect_word("AS")?;
    let q = p.query()?;
    p.end()?;
    Ok((columns, q))
}

/// The parts of the name a `CREATE VIEW` statement gives its view, as written; empty when the
/// statement does not start as one.
pub fn view_path(sql: &str, dialect: Dialect) -> Vec<String> {
    Parser::new(sql, dialect)
        .and_then(|mut p| p.view_path())
        .unwrap_or_default()
}

const RESERVED: &[&str] = &[
    "ALL",
    "AND",
    "AS",
    "ASC",
    "BETWEEN",
    "BY",
    "CASE",
    "CAST",
    "COLLATE",
    "CROSS",
    "DESC",
    "DISTINCT",
    "ELSE",
    "END",
    "ESCAPE",
    "EXCEPT",
    "EXISTS",
    "FROM",
    "FULL",
    "GLOB",
    "GROUP",
    "HAVING",
    "ILIKE",
    "IN",
    "INNER",
    "INTERSECT",
    "IS",
    "ISNULL",
    "JOIN",
    "LEFT",
    "LIKE",
    "LIMIT",
    "MATCH",
    "NATURAL",
    "NOT",
    "NOTNULL",
    "NULL",
    "NULLS",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "QUALIFY",
    "REGEXP",
    "RIGHT",
    "SELECT",
    "SIMILAR",
    "THEN",
    "UNION",
    "USING",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

fn reserved(w: &str) -> bool {
    RESERVED.iter().any(|r| r.eq_ignore_ascii_case(w))
}

/// An infix operator, as the precedence loop sees it.
enum Infix {
    Bin(BinOp),
    IsNull(bool),
    In(bool),
    Between(bool),
    Like(bool, bool),
    Cast,
    Collate,
}

struct Parser<'a> {
    sql: &'a str,
    toks: Vec<Token>,
    pos: usize,
    dialect: Dialect,
    depth: usize,
    nodes: usize,
    /// The `expr` calls under way: the outermost one checks its tree's depth.
    open: usize,
    /// The windows that the query being read names in its `WINDOW` clause.
    /// Beside each, how many nodes its expressions have.
    windows: Vec<(String, Window, usize)>,
}

impl<'a> Parser<'a> {
    fn new(sql: &'a str, dialect: Dialect) -> Result<Self, SqlError> {
        Ok(Parser {
            sql,
            toks: tokens(sql, dialect)?,
            pos: 0,
            dialect,
            depth: 0,
            nodes: 0,
            open: 0,
            windows: Vec::new(),
        })
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    fn peek_at(&self, k: usize) -> Option<&Tok> {
        self.toks.get(self.pos + k).map(|t| &t.tok)
    }

    fn word_at(&self, k: usize, w: &str) -> bool {
        matches!(self.peek_at(k), Some(Tok::Word(s)) if s.eq_ignore_ascii_case(w))
    }

    fn word_is(&self, w: &str) -> bool {
        self.word_at(0, w)
    }

    fn op_is(&self, op: &str) -> bool {
        matches!(self.peek(), Some(Tok::Op(o)) if *o == op)
    }

    /// The current token as written, for an error.
    fn shown(&self) -> String {
        match self.toks.get(self.pos) {
            Some(t) => format!("`{}`", self.sql.get(t.start..t.end).unwrap_or_default()),
            None => "the end of the statement".into(),
        }
    }

    fn unexpected<T>(&self) -> Result<T, SqlError> {
        let what = match self.peek() {
            Some(Tok::Word(w)) if reserved(w) || w.eq_ignore_ascii_case("WITH") => {
                format!("`{}` here", w.to_ascii_uppercase())
            }
            _ => format!("{} here", self.shown()),
        };
        Err(refused(what))
    }

    fn expect_word(&mut self, w: &str) -> Result<(), SqlError> {
        if self.word_is(w) {
            self.pos += 1;
            Ok(())
        } else {
            self.unexpected()
        }
    }

    fn expect_op(&mut self, op: &str) -> Result<(), SqlError> {
        if self.op_is(op) {
            self.pos += 1;
            Ok(())
        } else {
            self.unexpected()
        }
    }

    fn end(&mut self) -> Result<(), SqlError> {
        if self.op_is(";") {
            self.pos += 1;
        }
        match self.peek() {
            None => Ok(()),
            Some(_)
                if self
                    .toks
                    .get(self.pos.saturating_sub(1))
                    .is_some_and(|t| t.tok == Tok::Op(";")) =>
            {
                Err(refused("more than one statement"))
            }
            Some(_) => self.unexpected(),
        }
    }

    fn node(&mut self) -> Result<(), SqlError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(SqlError(format!(
                "a statement of more than {MAX_NODES} expression nodes"
            )));
        }
        Ok(())
    }

    /// A name: an unquoted word that is not a keyword, or a quoted name.
    fn name(&mut self) -> Result<String, SqlError> {
        match self.peek() {
            Some(Tok::Word(w)) if !reserved(w) => {
                let w = w.clone();
                self.pos += 1;
                Ok(w)
            }
            Some(Tok::Quoted(q)) => {
                let q = q.clone();
                self.pos += 1;
                Ok(q)
            }
            _ => self.unexpected(),
        }
    }

    /// `CREATE … VIEW name`, up to the name, whose parts are given: DuckDB records the statement
    /// as typed, `OR REPLACE` and the names of the database and schema included.
    fn view_path(&mut self) -> Result<Vec<String>, SqlError> {
        self.expect_word("CREATE")?;
        if self.dialect == Dialect::Duckdb && self.word_is("OR") {
            self.pos += 1;
            self.expect_word("REPLACE")?;
        }
        if self.word_is("TEMP") || self.word_is("TEMPORARY") {
            self.pos += 1;
        }
        self.expect_word("VIEW")?;
        if self.word_is("IF") {
            self.pos += 1;
            self.expect_word("NOT")?;
            self.expect_word("EXISTS")?;
        }
        let mut path = vec![self.name()?];
        while self.op_is(".") {
            self.pos += 1;
            path.push(self.name()?);
        }
        Ok(path)
    }

    fn query(&mut self) -> Result<Query, SqlError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(SqlError(format!("more than {MAX_DEPTH} nested levels")));
        }
        let ctes = if self.word_is("WITH") {
            self.pos += 1;
            self.with()?
        } else {
            Vec::new()
        };
        // (the last `SELECT`'s windows are those of the `ORDER BY` too)
        let outer = std::mem::take(&mut self.windows);
        let mut parts = vec![self.part()?];
        let mut ops = Vec::new();
        let mut by_name = Vec::new();
        while let Some(op) = [SetOp::Union, SetOp::Intersect, SetOp::Except]
            .into_iter()
            .find(|op| self.word_is(op.word()))
        {
            self.pos += 1;
            let all = self.word_is("ALL");
            if all && op != SetOp::Union && self.dialect == Dialect::Sqlite {
                return Err(refused(format!("{} ALL", op.word())));
            }
            if all || (self.word_is("DISTINCT") && self.dialect == Dialect::Duckdb) {
                self.pos += 1;
            }
            let named = self.word_is("BY");
            if named {
                if op != SetOp::Union || self.dialect != Dialect::Duckdb {
                    return Err(refused(format!("{} BY NAME", op.word())));
                }
                self.pos += 1;
                self.expect_word("NAME")?;
            }
            by_name.push(named);
            ops.push((op, all));
            parts.push(self.part()?);
        }
        let mut order = Vec::new();
        if self.word_is("ORDER") {
            self.pos += 1;
            self.expect_word("BY")?;
            if self.word_is("ALL") && self.dialect == Dialect::Duckdb {
                self.pos += 1;
                let asc = self.word_is("ASC");
                let (desc, nulls_first) = self.direction()?;
                order.push(OrderItem {
                    expr: Expr::Null,
                    desc,
                    asc,
                    nulls_first,
                    all: true,
                });
            } else {
                order = self.order_items()?;
            }
        }
        let (mut limit, mut offset) = (None, None);
        if self.word_is("LIMIT") {
            self.pos += 1;
            limit = Some(self.expr(0)?);
            if self.op_is(",") {
                // SQLite: `LIMIT a, b` is `LIMIT b OFFSET a`
                if self.dialect == Dialect::Duckdb {
                    return Err(refused("LIMIT with a comma (write LIMIT n OFFSET m)"));
                }
                self.pos += 1;
                offset = limit.replace(self.expr(0)?);
            }
        }
        if offset.is_none() && self.word_is("OFFSET") {
            self.pos += 1;
            offset = Some(self.expr(0)?);
        }
        self.windows = outer;
        self.depth -= 1;
        Ok(Query {
            ctes,
            parts,
            ops,
            by_name,
            order,
            limit,
            offset,
        })
    }

    /// `[ASC | DESC] [NULLS FIRST | LAST]`: whether it descends, and where NULLs go when said.
    fn direction(&mut self) -> Result<(bool, Option<bool>), SqlError> {
        let mut desc = false;
        if self.word_is("ASC") {
            self.pos += 1;
        } else if self.word_is("DESC") {
            self.pos += 1;
            desc = true;
        }
        let mut nulls_first = None;
        if self.word_is("NULLS") {
            self.pos += 1;
            if self.word_is("FIRST") {
                nulls_first = Some(true);
            } else if self.word_is("LAST") {
                nulls_first = Some(false);
            } else {
                return self.unexpected();
            }
            self.pos += 1;
        }
        Ok((desc, nulls_first))
    }

    /// The items of an `ORDER BY`, after `BY`.
    fn order_items(&mut self) -> Result<Vec<OrderItem>, SqlError> {
        let mut order = Vec::new();
        loop {
            let expr = self.expr(0)?;
            let asc = self.word_is("ASC");
            let (desc, nulls_first) = self.direction()?;
            order.push(OrderItem {
                expr,
                desc,
                asc,
                nulls_first,
                all: false,
            });
            if self.op_is(",") {
                self.pos += 1;
            } else {
                return Ok(order);
            }
        }
    }

    /// The queries of a `WITH`, after the word.
    fn with(&mut self) -> Result<Vec<Cte>, SqlError> {
        let recursive = self.word_is("RECURSIVE");
        if recursive {
            self.pos += 1;
        }
        let mut ctes: Vec<Cte> = Vec::new();
        loop {
            let name = self.name()?;
            if ctes.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
                return Err(refused(format!("two WITH queries named `{name}`")));
            }
            let mut columns = Vec::new();
            if self.op_is("(") {
                self.pos += 1;
                loop {
                    columns.push(self.name()?);
                    if self.op_is(",") {
                        self.pos += 1;
                        continue;
                    }
                    self.expect_op(")")?;
                    break;
                }
            }
            self.expect_word("AS")?;
            let mut materialized = None;
            if self.word_is("NOT") && self.word_at(1, "MATERIALIZED") {
                self.pos += 2;
                materialized = Some(false);
            } else if self.word_is("MATERIALIZED") {
                self.pos += 1;
                materialized = Some(true);
            }
            self.expect_op("(")?;
            let query = self.query()?;
            self.expect_op(")")?;
            ctes.push(Cte {
                name,
                columns,
                materialized,
                recursive: recursive || self.dialect == Dialect::Sqlite,
                query: Rc::new(query),
            });
            if self.op_is(",") {
                self.pos += 1;
            } else {
                return Ok(ctes);
            }
        }
    }

    /// A query in parentheses, the `(` read: `SELECT` or `WITH` next.
    fn starts_query(&self) -> bool {
        self.word_is("SELECT") || self.word_is("WITH") || (self.leads_with_from() && !self.word_at(1, "."))
    }

    /// DuckDB's `FROM t [SELECT …]`, a `SELECT` with its `FROM` first (`*` when it has no list).
    fn leads_with_from(&self) -> bool {
        self.dialect == Dialect::Duckdb && self.word_is("FROM")
    }

    /// `(query)`, the `(` read.
    fn subquery(&mut self) -> Result<Rc<Query>, SqlError> {
        let q = self.query()?;
        self.expect_op(")")?;
        Ok(Rc::new(q))
    }

    /// One `SELECT` of a query, or a parenthesized one (as DuckDB writes the parts of a union).
    fn part(&mut self) -> Result<Select, SqlError> {
        if self.op_is("(") {
            self.pos += 1;
            let q = self.query()?;
            self.expect_op(")")?;
            let plain = q.ctes.is_empty() && q.order.is_empty() && q.limit.is_none() && q.offset.is_none();
            if plain && q.parts.len() == 1 {
                return q
                    .parts
                    .into_iter()
                    .next()
                    .ok_or_else(|| refused("an empty query"));
            }
            // `(a UNION b) EXCEPT c`: the part is every row of the query in parentheses
            return Ok(Select {
                distinct: false,
                items: vec![Item::Star {
                    table: None,
                    exclude: Vec::new(),
                    replace: Vec::new(),
                    rename: Vec::new(),
                }],
                from: Some(From {
                    first: TableRef {
                        catalog: None,
                        schema: None,
                        name: String::new(),
                        alias: None,
                        query: Some(Rc::new(q)),
                    },
                    joins: Vec::new(),
                }),
                filter: None,
                group: Vec::new(),
                group_all: false,
                having: None,
                qualify: None,
            });
        }
        self.windows_ahead()?;
        let mut from = None;
        if self.leads_with_from() {
            self.pos += 1;
            from = Some(self.from()?);
        }
        let listed = self.word_is("SELECT");
        if !listed && from.is_none() {
            return match self.peek() {
                Some(Tok::Word(w)) => Err(refused(format!("{} statements", w.to_ascii_uppercase()))),
                _ => self.unexpected(),
            };
        }
        if listed {
            self.pos += 1;
        }
        let mut distinct = false;
        if listed && self.word_is("DISTINCT") {
            self.pos += 1;
            if self.word_is("ON") {
                return Err(refused("DISTINCT ON"));
            }
            distinct = true;
        } else if listed && self.word_is("ALL") {
            self.pos += 1;
        }
        let mut items = Vec::new();
        if !listed {
            items.push(Item::Star {
                table: None,
                exclude: Vec::new(),
                replace: Vec::new(),
                rename: Vec::new(),
            });
        } else {
            loop {
                items.push(self.item()?);
                if self.op_is(",") {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if from.is_none() && self.word_is("FROM") {
            self.pos += 1;
            from = Some(self.from()?);
        }
        let filter = if self.word_is("WHERE") {
            self.pos += 1;
            Some(self.expr(0)?)
        } else {
            None
        };
        let mut group = Vec::new();
        let mut group_all = false;
        if self.word_is("GROUP") {
            self.pos += 1;
            self.expect_word("BY")?;
            if self.word_is("ALL") {
                if self.dialect != Dialect::Duckdb {
                    return Err(refused("GROUP BY ALL"));
                }
                self.pos += 1;
                group_all = true;
            } else {
                loop {
                    group.push(self.expr(0)?);
                    if self.op_is(",") {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
            }
        }
        let having = if self.word_is("HAVING") {
            self.pos += 1;
            Some(self.expr(0)?)
        } else {
            None
        };
        if self.word_is("WINDOW") {
            // (read already, as the windows are named before)
            self.pos += 1;
            self.named_windows()?;
        }
        let qualify = if self.dialect == Dialect::Duckdb && self.word_is("QUALIFY") {
            self.pos += 1;
            Some(self.expr(0)?)
        } else {
            None
        };
        Ok(Select {
            distinct,
            items,
            from,
            filter,
            group,
            group_all,
            having,
            qualify,
        })
    }

    /// What follows `*` or `t.*`: DuckDB's `EXCLUDE`, `REPLACE` and `RENAME`, in this order, each of one item or of a list in
    /// parentheses.
    fn star(&mut self, table: Option<String>) -> Result<Item, SqlError> {
        let mut exclude: Vec<String> = Vec::new();
        let mut replace: Vec<(Expr, String)> = Vec::new();
        let mut rename: Vec<(String, String)> = Vec::new();
        if self.dialect == Dialect::Duckdb {
            for w in ["LIKE", "ILIKE", "SIMILAR"] {
                if self.word_is(w) {
                    return Err(refused(format!("* {w}")));
                }
            }
            self.listed("EXCLUDE", |p| {
                let name = p.named("EXCLUDE")?;
                exclude.push(name);
                Ok(())
            })?;
            self.listed("REPLACE", |p| {
                let expr = p.expr(0)?;
                p.expect_word("AS")?;
                let name = p.named("REPLACE")?;
                replace.push((expr, name));
                Ok(())
            })?;
            self.listed("RENAME", |p| {
                let name = p.named("RENAME")?;
                p.expect_word("AS")?;
                let to = p.name()?;
                rename.push((name, to));
                Ok(())
            })?;
            let mut all: Vec<&String> = exclude.iter().collect();
            all.extend(replace.iter().map(|(_, n)| n));
            all.extend(rename.iter().map(|(n, _)| n));
            for (i, name) in all.iter().enumerate() {
                if all.iter().take(i).any(|x| x.eq_ignore_ascii_case(name)) {
                    return Err(SqlError(format!(
                        "`{name}` is named twice after * (EXCLUDE, REPLACE, RENAME)"
                    )));
                }
            }
        }
        Ok(Item::Star {
            table,
            exclude,
            replace,
            rename,
        })
    }

    /// A column named in a `word` list.
    fn named(&mut self, word: &str) -> Result<String, SqlError> {
        let name = self.name()?;
        if self.op_is(".") {
            return Err(refused(format!("{word} of a column named with its table")));
        }
        Ok(name)
    }

    /// `word item` or `word (item, …)`, when `word` is next.
    fn listed(
        &mut self,
        word: &str,
        mut item: impl FnMut(&mut Self) -> Result<(), SqlError>,
    ) -> Result<(), SqlError> {
        if !self.word_is(word) {
            return Ok(());
        }
        self.pos += 1;
        let listed = self.op_is("(");
        if listed {
            self.pos += 1;
        }
        loop {
            item(self)?;
            if !listed {
                return Ok(());
            }
            if self.op_is(",") {
                self.pos += 1;
                continue;
            }
            return self.expect_op(")");
        }
    }

    fn item(&mut self) -> Result<Item, SqlError> {
        if self.op_is("*") {
            self.pos += 1;
            return self.star(None);
        }
        if matches!(self.peek(), Some(Tok::Word(_) | Tok::Quoted(_)))
            && matches!(self.peek_at(1), Some(Tok::Op(".")))
            && matches!(self.peek_at(2), Some(Tok::Op("*")))
        {
            let q = self.name()?;
            self.pos += 2;
            return self.star(Some(q));
        }
        let start = self.toks.get(self.pos).map_or(self.sql.len(), |t| t.start);
        let expr = self.expr(0)?;
        let end = self.toks.get(self.pos.saturating_sub(1)).map_or(start, |t| t.end);
        let text = self.sql.get(start..end).unwrap_or_default().to_string();
        let alias = self.alias()?;
        Ok(Item::Expr { expr, alias, text })
    }

    /// `AS name`, or a name that is not a keyword.
    fn alias(&mut self) -> Result<Option<String>, SqlError> {
        if self.word_is("AS") {
            self.pos += 1;
            return self.name().map(Some);
        }
        // DuckDB's joins of these names, which are no alias there
        let joins = ["SEMI", "ANTI", "ASOF", "POSITIONAL"];
        if self.dialect == Dialect::Duckdb && joins.iter().any(|w| self.word_is(w)) {
            return Ok(None);
        }
        match self.peek() {
            Some(Tok::Word(w)) if !reserved(w) => self.name().map(Some),
            Some(Tok::Quoted(_)) => self.name().map(Some),
            _ => Ok(None),
        }
    }

    fn from(&mut self) -> Result<From, SqlError> {
        let first = self.table_ref()?;
        let mut joins = Vec::new();
        loop {
            // every row of one side with every row of the other; what they match on is in WHERE
            let comma = self.op_is(",");
            if comma || (self.word_is("CROSS") && self.word_at(1, "JOIN")) {
                self.pos += if comma { 1 } else { 2 };
                let table = self.table_ref()?;
                if self.word_is("ON") || self.word_is("USING") {
                    return Err(refused("a comma or CROSS join with ON or USING"));
                }
                joins.push(Join {
                    left: false,
                    right: false,
                    natural: false,
                    cross: Some(if comma { Cross::Comma } else { Cross::Join }),
                    table,
                    on: Expr::Bool(true),
                    using: Vec::new(),
                });
                continue;
            }
            let natural = self.word_is("NATURAL");
            self.pos += usize::from(natural);
            let kinds = [
                ("LEFT", (true, false)),
                ("RIGHT", (false, true)),
                ("FULL", (true, true)),
            ];
            let (left, right) = if let Some((_, kind)) = kinds.into_iter().find(|(w, _)| self.word_is(w)) {
                self.pos += 1;
                if self.word_is("OUTER") {
                    self.pos += 1;
                }
                kind
            } else if self.word_is("INNER") {
                self.pos += 1;
                (false, false)
            } else if self.word_is("JOIN") {
                (false, false)
            } else {
                for w in ["CROSS", "SEMI", "ANTI", "ASOF", "POSITIONAL"] {
                    if self.word_is(w) {
                        return Err(refused(format!("{w} JOIN")));
                    }
                }
                if natural {
                    return self.unexpected();
                }
                break;
            };
            self.expect_word("JOIN")?;
            let table = self.table_ref()?;
            let mut using: Vec<String> = Vec::new();
            let on = if natural {
                Expr::Bool(true)
            } else if self.word_is("USING") {
                self.pos += 1;
                self.expect_op("(")?;
                loop {
                    let name = self.name()?;
                    if !using.iter().any(|u| u.eq_ignore_ascii_case(&name)) {
                        using.push(name);
                    }
                    if !self.op_is(",") {
                        break;
                    }
                    self.pos += 1;
                }
                self.expect_op(")")?;
                Expr::Bool(true)
            } else {
                self.expect_word("ON")?;
                self.expr(0)?
            };
            joins.push(Join {
                left,
                right,
                natural,
                cross: None,
                table,
                on,
                using,
            });
        }
        Ok(From { first, joins })
    }

    fn table_ref(&mut self) -> Result<TableRef, SqlError> {
        if self.word_is("LATERAL") {
            return Err(refused("LATERAL"));
        }
        if self.op_is("(") {
            self.pos += 1;
            if !self.starts_query() {
                return Err(refused("a parenthesized join or list in FROM"));
            }
            let query = Some(self.subquery()?);
            let alias = self.alias()?;
            return Ok(TableRef {
                catalog: None,
                schema: None,
                name: String::new(),
                alias,
                query,
            });
        }
        let mut name = self.name()?;
        let (mut catalog, mut schema) = (None, None);
        if self.op_is(".") {
            self.pos += 1;
            schema = Some(name);
            name = self.name()?;
            if self.op_is(".") {
                if self.dialect != Dialect::Duckdb {
                    return Err(refused("a table named with its database (catalog.schema.table)"));
                }
                self.pos += 1;
                catalog = schema.replace(name);
                name = self.name()?;
            }
        }
        if self.op_is("(") {
            return Err(refused(format!("the table function `{name}`")));
        }
        let alias = self.alias()?;
        Ok(TableRef {
            catalog,
            schema,
            name,
            alias,
            query: None,
        })
    }

    /// The infix operator at the current token, with its precedence (higher binds tighter) and
    /// the number of tokens it takes.
    fn infix(&self) -> Result<Option<(u8, Infix, usize)>, SqlError> {
        let duck = self.dialect == Dialect::Duckdb;
        // SQLite: OR 1, AND 2, NOT 3, = IS IN LIKE BETWEEN 4, < <= > >= 5, + - 6, * / % 7,
        // || 8, unary 9, COLLATE 10. DuckDB: OR 1, AND 2, NOT 3, IS 4, comparisons 5, BETWEEN IN LIKE 6,
        // || 7, + - 8, * / % // 9, unary 10, :: 11.
        let (eq, rel, inlike, is, concat, add, mul) = if duck {
            (5, 5, 6, 4, 7, 8, 9)
        } else {
            (4, 5, 4, 4, 8, 6, 7)
        };
        let bin = |lvl: u8, op: BinOp| Ok(Some((lvl, Infix::Bin(op), 1)));
        match self.peek() {
            Some(Tok::Op(o)) => match *o {
                "||" => bin(concat, BinOp::Concat),
                "+" => bin(add, BinOp::Add),
                "-" => bin(add, BinOp::Sub),
                "*" => bin(mul, BinOp::Mul),
                "/" => bin(mul, BinOp::Div),
                "//" => bin(mul, BinOp::IntDiv),
                "%" => bin(mul, BinOp::Mod),
                "=" | "==" => bin(eq, BinOp::Eq),
                "!=" | "<>" => bin(eq, BinOp::Ne),
                "<" => bin(rel, BinOp::Lt),
                "<=" => bin(rel, BinOp::Le),
                ">" => bin(rel, BinOp::Gt),
                ">=" => bin(rel, BinOp::Ge),
                "~~" => Ok(Some((inlike, Infix::Like(false, false), 1))),
                "!~~" => Ok(Some((inlike, Infix::Like(false, true), 1))),
                "~~*" => Ok(Some((inlike, Infix::Like(true, false), 1))),
                "!~~*" => Ok(Some((inlike, Infix::Like(true, true), 1))),
                "::" => Ok(Some((11, Infix::Cast, 1))),
                _ => Ok(None),
            },
            Some(Tok::Word(w)) => {
                let w = w.to_ascii_uppercase();
                match w.as_str() {
                    "OR" => bin(1, BinOp::Or),
                    "AND" => bin(2, BinOp::And),
                    "IS" => {
                        if self.word_at(1, "NULL") {
                            Ok(Some((is, Infix::IsNull(false), 2)))
                        } else if self.word_at(1, "NOT") && self.word_at(2, "NULL") {
                            Ok(Some((is, Infix::IsNull(true), 3)))
                        } else {
                            Err(refused("IS other than IS [NOT] NULL"))
                        }
                    }
                    "IN" => Ok(Some((inlike, Infix::In(false), 1))),
                    "LIKE" => Ok(Some((inlike, Infix::Like(false, false), 1))),
                    "ILIKE" if duck => Ok(Some((inlike, Infix::Like(true, false), 1))),
                    "BETWEEN" => Ok(Some((inlike, Infix::Between(false), 1))),
                    "NOT" => {
                        if self.word_at(1, "IN") {
                            Ok(Some((inlike, Infix::In(true), 2)))
                        } else if self.word_at(1, "LIKE") {
                            Ok(Some((inlike, Infix::Like(false, true), 2)))
                        } else if duck && self.word_at(1, "ILIKE") {
                            Ok(Some((inlike, Infix::Like(true, true), 2)))
                        } else if self.word_at(1, "BETWEEN") {
                            Ok(Some((inlike, Infix::Between(true), 2)))
                        } else {
                            Err(refused("NOT here"))
                        }
                    }
                    "COLLATE" if !duck => Ok(Some((10, Infix::Collate, 1))),
                    "GLOB" | "REGEXP" | "MATCH" | "SIMILAR" | "COLLATE" | "ISNULL" | "NOTNULL" | "ILIKE" => {
                        Err(refused(w))
                    }
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }

    fn expr(&mut self, min: u8) -> Result<Expr, SqlError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(SqlError(format!("more than {MAX_DEPTH} nested levels")));
        }
        self.open += 1;
        let mut left = self.prefix()?;
        while let Some((lvl, op, n)) = self.infix()? {
            if lvl < min {
                break;
            }
            self.pos += n;
            self.node()?;
            left = match op {
                Infix::Bin(b) => {
                    let right = self.expr(lvl + 1)?;
                    Expr::Binary(b, Box::new(left), Box::new(right))
                }
                Infix::IsNull(not) => Expr::IsNull {
                    expr: Box::new(left),
                    not,
                },
                Infix::In(not) => {
                    self.expect_op("(")?;
                    if self.starts_query() {
                        let query = self.subquery()?;
                        left = Expr::InQuery {
                            expr: Box::new(left),
                            query,
                            not,
                        };
                        continue;
                    }
                    let mut list = Vec::new();
                    if !self.op_is(")") {
                        loop {
                            list.push(self.expr(0)?);
                            if self.op_is(",") {
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect_op(")")?;
                    if list.is_empty() && self.dialect == Dialect::Duckdb {
                        return Err(refused("IN ()"));
                    }
                    Expr::InList {
                        expr: Box::new(left),
                        list,
                        not,
                    }
                }
                Infix::Between(not) => {
                    let low = self.expr(lvl + 1)?;
                    self.expect_word("AND")?;
                    let high = self.expr(lvl + 1)?;
                    Expr::Between {
                        expr: Box::new(left),
                        low: Box::new(low),
                        high: Box::new(high),
                        not,
                    }
                }
                Infix::Like(insensitive, not) => {
                    let pattern = self.expr(lvl + 1)?;
                    let escape = match self.word_is("ESCAPE") {
                        true => Some(self.escape()?),
                        false => None,
                    };
                    Expr::Like {
                        expr: Box::new(left),
                        pattern: Box::new(pattern),
                        insensitive,
                        escape,
                        not,
                    }
                }
                Infix::Cast => {
                    let ty = self.type_name()?;
                    Expr::Cast(Box::new(left), ty)
                }
                Infix::Collate => {
                    let name = self.name()?;
                    let Some(c) = Coll::named(&name) else {
                        return Err(refused(format!("the collation `{name}`")));
                    };
                    Expr::Collate(Box::new(left), c)
                }
            };
        }
        self.depth -= 1;
        self.open -= 1;
        if self.open == 0 && tree_depth(&left) > MAX_TREE_DEPTH {
            return Err(SqlError(format!(
                "an expression more than {MAX_TREE_DEPTH} operations deep"
            )));
        }
        Ok(left)
    }

    fn prefix(&mut self) -> Result<Expr, SqlError> {
        self.node()?;
        let unary = if self.dialect == Dialect::Duckdb { 10 } else { 9 };
        if self.word_is("NOT") {
            self.pos += 1;
            return Ok(Expr::Not(Box::new(self.expr(3)?)));
        }
        if self.op_is("-") {
            self.pos += 1;
            return Ok(Expr::Neg(Box::new(self.expr(unary)?)));
        }
        if self.op_is("+") {
            self.pos += 1;
            return Ok(Expr::Pos(Box::new(self.expr(unary)?)));
        }
        self.primary()
    }

    /// DuckDB's `INTERVAL` after its keyword: `'text'`, or an amount (a number, a string or a
    /// parenthesized expression) then its unit.
    fn interval(&mut self) -> Result<Expr, SqlError> {
        let amount = match self.peek().cloned() {
            Some(Tok::Num(n)) => {
                self.pos += 1;
                Expr::Number(n)
            }
            Some(Tok::Str(s)) => {
                self.pos += 1;
                Expr::Str(s)
            }
            Some(Tok::Op("(")) => {
                self.pos += 1;
                let e = self.expr(0)?;
                self.expect_op(")")?;
                e
            }
            _ => return Err(refused(format!("INTERVAL followed by {}", self.shown()))),
        };
        let unit = match self.peek() {
            Some(Tok::Word(w)) => IntervalUnit::from_word(w),
            _ => None,
        };
        match unit {
            Some(_) => self.pos += 1,
            None if !matches!(amount, Expr::Str(_)) => {
                return Err(refused(format!(
                    "an INTERVAL amount followed by {}",
                    self.shown()
                )));
            }
            None => {}
        }
        Ok(Expr::Interval {
            amount: Box::new(amount),
            unit,
        })
    }

    fn primary(&mut self) -> Result<Expr, SqlError> {
        let Some(tok) = self.peek().cloned() else {
            return self.unexpected();
        };
        match tok {
            Tok::Num(n) => {
                self.pos += 1;
                Ok(Expr::Number(n))
            }
            Tok::Str(s) => {
                self.pos += 1;
                Ok(Expr::Str(s))
            }
            Tok::Op("(") => {
                self.pos += 1;
                if self.starts_query() {
                    return Ok(Expr::Subquery(self.subquery()?));
                }
                let e = self.expr(0)?;
                if self.op_is(",") {
                    return Err(refused("a row value (a, b)"));
                }
                self.expect_op(")")?;
                Ok(e)
            }
            Tok::Word(w) => {
                let up = w.to_ascii_uppercase();
                match up.as_str() {
                    "NULL" => {
                        self.pos += 1;
                        Ok(Expr::Null)
                    }
                    "TRUE" | "FALSE" => {
                        self.pos += 1;
                        Ok(Expr::Bool(up == "TRUE"))
                    }
                    "CASE" => {
                        self.pos += 1;
                        self.case()
                    }
                    "CAST" => {
                        self.pos += 1;
                        self.expect_op("(")?;
                        let e = self.expr(0)?;
                        self.expect_word("AS")?;
                        let ty = self.type_name()?;
                        self.expect_op(")")?;
                        Ok(Expr::Cast(Box::new(e), ty))
                    }
                    "EXISTS" => {
                        self.pos += 1;
                        self.expect_op("(")?;
                        if !self.starts_query() {
                            return self.unexpected();
                        }
                        Ok(Expr::Exists(self.subquery()?))
                    }
                    "TRY_CAST" => Err(refused("TRY_CAST")),
                    "INTERVAL" if self.dialect == Dialect::Duckdb => {
                        self.pos += 1;
                        self.interval()
                    }
                    "INTERVAL" => Err(refused("INTERVAL values")),
                    // a typed literal (`DATE '2024-01-31'`); the bare word stays a column name
                    "DATE" | "TIME" | "TIMESTAMP" | "TIMESTAMPTZ"
                        if matches!(self.peek_at(1), Some(Tok::Str(_))) =>
                    {
                        if self.dialect == Dialect::Sqlite || up == "TIMESTAMPTZ" {
                            return Err(refused(format!("typed literals (`{up} '…'`)")));
                        }
                        self.pos += 1;
                        let text = self.primary()?;
                        let ty = TypeName {
                            name: up,
                            args: Vec::new(),
                        };
                        Ok(Expr::Cast(Box::new(text), ty))
                    }
                    "LEFT" | "RIGHT"
                        if self.dialect == Dialect::Duckdb
                            && matches!(self.peek_at(1), Some(Tok::Op("("))) =>
                    {
                        self.name_expr()
                    }
                    _ if reserved(&up) => self.unexpected(),
                    _ => self.name_expr(),
                }
            }
            Tok::Quoted(_) => self.name_expr(),
            _ => self.unexpected(),
        }
    }

    /// The character of an `ESCAPE`, from the word on.
    fn escape(&mut self) -> Result<String, SqlError> {
        self.pos += 1;
        let Some(Tok::Str(s)) = self.peek().cloned() else {
            return Err(refused("LIKE … ESCAPE with anything but a text"));
        };
        self.pos += 1;
        match s.chars().count() {
            0 if self.dialect == Dialect::Duckdb => Ok(s),
            1 if s != "%" && s != "_" => Ok(s),
            _ => Err(refused(format!("LIKE … ESCAPE '{s}'"))),
        }
    }

    /// DuckDB's `EXTRACT(part FROM x)`, after its `(`: a call of `extract` with the part's text.
    fn extract(&mut self) -> Result<Expr, SqlError> {
        // (DuckDB names a word of its grammar in the singular, any other text as it is written)
        let (named, word) = match self.peek() {
            Some(Tok::Word(w)) => (w.clone(), Part::keyword(w)),
            Some(Tok::Str(w) | Tok::Quoted(w)) => (w.clone(), None),
            _ => return self.unexpected(),
        };
        if Part::named(&named).is_none() {
            return Err(refused(format!("EXTRACT({named} FROM …)")));
        }
        self.pos += 1;
        self.expect_word("FROM")?;
        let x = self.expr(0)?;
        self.expect_op(")")?;
        Ok(Expr::Func {
            name: "extract".into(),
            args: vec![Expr::Str(word.map_or(named, String::from)), x],
            star: false,
            over: None,
            mods: None,
        })
    }

    /// A column (`name`, `t.name`) or a function call (`f(…)`; DuckDB writes some as
    /// `"nullif"(…)` or `main."substring"(…)` in a view's SQL).
    fn name_expr(&mut self) -> Result<Expr, SqlError> {
        // (`LEFT` and `RIGHT` are words of a join, and DuckDB's functions)
        let side = (self.word_is("LEFT") || self.word_is("RIGHT"))
            && self.dialect == Dialect::Duckdb
            && matches!(self.peek_at(1), Some(Tok::Op("(")));
        let first = match self.peek() {
            Some(Tok::Word(w)) if side => {
                let w = w.clone();
                self.pos += 1;
                w
            }
            _ => self.name()?,
        };
        let mut parts = vec![first];
        while self.op_is(".") {
            self.pos += 1;
            parts.push(self.name()?);
        }
        if self.op_is("(") {
            self.pos += 1;
            if self.dialect == Dialect::Duckdb
                && matches!(parts.as_slice(), [f] if f.eq_ignore_ascii_case("extract"))
            {
                return self.extract();
            }
            let name = match parts.as_slice() {
                [f] => f.to_ascii_lowercase(),
                [schema, f] if self.dialect == Dialect::Duckdb && schema.eq_ignore_ascii_case("main") => {
                    f.to_ascii_lowercase()
                }
                _ => return Err(refused(format!("the function `{}`", parts.join(".")))),
            };
            let mut args = Vec::new();
            let mut star = false;
            let mut mods = AggMods {
                distinct: false,
                order: Vec::new(),
                filter: None,
            };
            if self.op_is("*") {
                self.pos += 1;
                star = true;
            } else if !self.op_is(")") {
                if self.word_is("DISTINCT") {
                    self.pos += 1;
                    mods.distinct = true;
                } else if self.word_is("ALL") {
                    self.pos += 1;
                }
                loop {
                    args.push(self.expr(0)?);
                    if self.op_is(",") {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
            }
            if self.word_is("ORDER") && !star {
                self.pos += 1;
                self.expect_word("BY")?;
                if self.word_is("ALL") {
                    return Err(refused(format!(
                        "ORDER BY ALL inside {}()",
                        name.to_ascii_uppercase()
                    )));
                }
                mods.order = self.order_items()?;
            }
            if self.word_is("IGNORE") || self.word_is("RESPECT") {
                return Err(refused(format!(
                    "{} NULLS",
                    self.shown().trim_matches('`').to_ascii_uppercase()
                )));
            }
            self.expect_op(")")?;
            if self.word_is("FILTER") && matches!(self.peek_at(1), Some(Tok::Op("("))) {
                self.pos += 2;
                // DuckDB lets WHERE be left out
                if self.dialect == Dialect::Sqlite || self.word_is("WHERE") {
                    self.expect_word("WHERE")?;
                }
                mods.filter = Some(self.expr(0)?);
                self.expect_op(")")?;
            }
            let plain = !mods.distinct && mods.order.is_empty() && mods.filter.is_none();
            let mods = (!plain).then(|| Box::new(mods));
            for w in ["FILTER", "WITHIN", "IGNORE", "RESPECT"] {
                if self.word_is(w) {
                    return Err(refused(format!("{w} after {}()", name.to_ascii_uppercase())));
                }
            }
            let over = if self.word_is("OVER") {
                self.pos += 1;
                Some(Box::new(self.window()?))
            } else {
                None
            };
            let (name, star) = if name == "count_star" && args.is_empty() {
                ("count".to_string(), true)
            } else {
                (name, star)
            };
            // `iif(a, b, c)`, DuckDB's `if(a, b, c)`: a CASE, as both engines run it
            let iif = match self.dialect {
                Dialect::Sqlite => name == "iif",
                Dialect::Duckdb => name == "if",
            };
            if iif && !star && over.is_none() && mods.is_none() && args.len() == 3 {
                let mut it = args.into_iter();
                if let (Some(when), Some(then), otherwise) = (it.next(), it.next(), it.next()) {
                    return Ok(Expr::Case {
                        operand: None,
                        whens: vec![(when, then)],
                        otherwise: otherwise.map(Box::new),
                    });
                }
                return Err(refused("IIF() without its values"));
            }
            return Ok(Expr::Func {
                name,
                args,
                star,
                over,
                mods,
            });
        }
        match parts.len() {
            1 => Ok(Expr::Column {
                qualifier: None,
                name: parts.pop().unwrap_or_default(),
            }),
            2 => {
                let name = parts.pop().unwrap_or_default();
                Ok(Expr::Column {
                    qualifier: parts.pop(),
                    name,
                })
            }
            _ => Err(refused(format!(
                "the column `{}` named with its schema",
                parts.join(".")
            ))),
        }
    }

    /// `(…)` after `OVER`: `PARTITION BY`, `ORDER BY` and a frame.
    fn window(&mut self) -> Result<Window, SqlError> {
        if !self.op_is("(") {
            return self.named_window();
        }
        self.pos += 1;
        let mut base = None;
        if matches!(self.peek(), Some(Tok::Word(w)) if !reserved(w) && !w.eq_ignore_ascii_case("PARTITION") && !w.eq_ignore_ascii_case("ROWS") && !w.eq_ignore_ascii_case("RANGE") && !w.eq_ignore_ascii_case("GROUPS"))
            || matches!(self.peek(), Some(Tok::Quoted(_)))
        {
            let w = self.named_window()?;
            if w.frame.is_some() {
                return Err(refused("a window made from a named one that has a frame"));
            }
            base = Some(w);
        }
        let mut partition = Vec::new();
        if self.word_is("PARTITION") {
            if base.is_some() {
                return Err(refused("PARTITION BY over a named window"));
            }
            self.pos += 1;
            self.expect_word("BY")?;
            loop {
                partition.push(self.expr(0)?);
                if self.op_is(",") {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        let mut order = Vec::new();
        if self.word_is("ORDER") {
            self.pos += 1;
            self.expect_word("BY")?;
            order = self.order_items()?;
        }
        if let Some(base) = base {
            if !order.is_empty() && !base.order.is_empty() {
                return Err(refused("ORDER BY over a named window that has one"));
            }
            partition = base.partition;
            order = if order.is_empty() { base.order } else { order };
        }
        let units = [
            ("ROWS", FrameUnit::Rows),
            ("RANGE", FrameUnit::Range),
            ("GROUPS", FrameUnit::Groups),
        ];
        let frame = if let Some((_, unit)) = units.into_iter().find(|(w, _)| self.word_is(w)) {
            self.pos += 1;
            let (start, end) = if self.word_is("BETWEEN") {
                self.pos += 1;
                let a = self.frame_bound()?;
                self.expect_word("AND")?;
                (a, self.frame_bound()?)
            } else {
                (self.frame_bound()?, FrameBound::CurrentRow)
            };
            if unit == FrameUnit::Range
                && (matches!(start, FrameBound::Preceding(_) | FrameBound::Following(_))
                    || matches!(end, FrameBound::Preceding(_) | FrameBound::Following(_)))
            {
                return Err(refused("RANGE frames with an offset"));
            }
            if start == FrameBound::UnboundedFollowing || end == FrameBound::UnboundedPreceding {
                return self.unexpected();
            }
            if unit == FrameUnit::Groups && order.is_empty() {
                return Err(refused("GROUPS frames without ORDER BY"));
            }
            let exclude = self.frame_exclude()?;
            Some(Frame {
                unit,
                start,
                end,
                exclude,
            })
        } else {
            None
        };
        self.expect_op(")")?;
        Ok(Window {
            partition,
            order,
            frame,
        })
    }

    /// `EXCLUDE NO OTHERS | CURRENT ROW | GROUP | TIES` after a frame.
    fn frame_exclude(&mut self) -> Result<FrameExclude, SqlError> {
        if !self.word_is("EXCLUDE") {
            return Ok(FrameExclude::NoOthers);
        }
        self.pos += 1;
        let (words, exclude): (&[&str], _) = if self.word_is("NO") {
            (&["NO", "OTHERS"], FrameExclude::NoOthers)
        } else if self.word_is("CURRENT") {
            (&["CURRENT", "ROW"], FrameExclude::CurrentRow)
        } else if self.word_is("GROUP") {
            (&["GROUP"], FrameExclude::Group)
        } else {
            (&["TIES"], FrameExclude::Ties)
        };
        for w in words {
            self.expect_word(w)?;
        }
        Ok(exclude)
    }

    /// The window that the name that comes next stands for.
    fn named_window(&mut self) -> Result<Window, SqlError> {
        let name = self.name()?;
        let known = self.windows.iter().find(|(n, ..)| n.eq_ignore_ascii_case(&name));
        let Some((_, window, nodes)) = known else {
            return Err(refused(format!(
                "the window `{name}`, which no WINDOW clause names"
            )));
        };
        // (its expressions count as if they were written here)
        self.nodes = self.nodes.saturating_add(*nodes);
        if self.nodes > MAX_NODES {
            return Err(refused(format!(
                "a statement of more than {MAX_NODES} expression nodes"
            )));
        }
        Ok(window.clone())
    }

    /// The windows of a `WINDOW` clause, after the word: each may be made from one before it.
    fn named_windows(&mut self) -> Result<(), SqlError> {
        self.windows.clear();
        loop {
            let name = self.name()?;
            self.expect_word("AS")?;
            if !self.op_is("(") {
                return self.unexpected();
            }
            let before = self.nodes;
            let window = self.window()?;
            let nodes = self.nodes.saturating_sub(before);
            if self.windows.iter().any(|(n, ..)| n.eq_ignore_ascii_case(&name)) {
                return Err(refused(format!("two windows named `{name}`")));
            }
            self.windows.push((name, window, nodes));
            if !self.op_is(",") {
                return Ok(());
            }
            self.pos += 1;
        }
    }

    /// Reads the `WINDOW` clause of the `SELECT` that starts here, before what uses its names.
    fn windows_ahead(&mut self) -> Result<(), SqlError> {
        let (mut depth, mut at) = (0usize, self.pos);
        let clause = loop {
            match self.toks.get(at).map(|t| &t.tok) {
                Some(Tok::Op("(")) => depth += 1,
                Some(Tok::Op(")")) => match depth.checked_sub(1) {
                    Some(d) => depth = d,
                    None => break None,
                },
                Some(Tok::Word(w)) if depth == 0 => {
                    let is = |x: &str| w.eq_ignore_ascii_case(x);
                    if is("WINDOW") {
                        break Some(at + 1);
                    }
                    if is("UNION") || is("INTERSECT") || is("EXCEPT") {
                        break None;
                    }
                }
                None => break None,
                _ => {}
            }
            at += 1;
        };
        self.windows.clear();
        if let Some(clause) = clause {
            let from = std::mem::replace(&mut self.pos, clause);
            self.named_windows()?;
            self.pos = from;
        }
        Ok(())
    }

    /// A frame bound: `UNBOUNDED PRECEDING|FOLLOWING`, `CURRENT ROW`, `n PRECEDING|FOLLOWING`.
    fn frame_bound(&mut self) -> Result<FrameBound, SqlError> {
        if self.word_is("UNBOUNDED") {
            self.pos += 1;
            if self.word_is("PRECEDING") {
                self.pos += 1;
                return Ok(FrameBound::UnboundedPreceding);
            }
            self.expect_word("FOLLOWING")?;
            return Ok(FrameBound::UnboundedFollowing);
        }
        if self.word_is("CURRENT") {
            self.pos += 1;
            self.expect_word("ROW")?;
            return Ok(FrameBound::CurrentRow);
        }
        let n = match self.peek() {
            Some(Tok::Num(n)) => match n.parse::<u64>() {
                Ok(n) => n,
                Err(_) => {
                    return Err(refused(format!(
                        "the frame offset {n} (a literal non-negative integer)"
                    )));
                }
            },
            _ => {
                return Err(refused(
                    "a frame offset other than a literal non-negative integer",
                ));
            }
        };
        self.pos += 1;
        if self.word_is("PRECEDING") {
            self.pos += 1;
            return Ok(FrameBound::Preceding(n));
        }
        self.expect_word("FOLLOWING")?;
        Ok(FrameBound::Following(n))
    }

    fn case(&mut self) -> Result<Expr, SqlError> {
        let operand = if self.word_is("WHEN") {
            None
        } else {
            Some(Box::new(self.expr(0)?))
        };
        let mut whens = Vec::new();
        while self.word_is("WHEN") {
            self.pos += 1;
            let w = self.expr(0)?;
            self.expect_word("THEN")?;
            let t = self.expr(0)?;
            whens.push((w, t));
        }
        if whens.is_empty() {
            return self.unexpected();
        }
        let otherwise = if self.word_is("ELSE") {
            self.pos += 1;
            Some(Box::new(self.expr(0)?))
        } else {
            None
        };
        self.expect_word("END")?;
        Ok(Expr::Case {
            operand,
            whens,
            otherwise,
        })
    }

    /// A type name: its words (`DOUBLE PRECISION`) and numbers (`DECIMAL(9, 2)`).
    fn type_name(&mut self) -> Result<TypeName, SqlError> {
        let mut words = Vec::new();
        while let Some(Tok::Word(w) | Tok::Quoted(w)) = self.peek() {
            if reserved(w) {
                break;
            }
            words.push(w.to_ascii_uppercase());
            self.pos += 1;
        }
        if words.is_empty() {
            return self.unexpected();
        }
        let mut args = Vec::new();
        if self.op_is("(") {
            self.pos += 1;
            loop {
                match self.peek() {
                    Some(Tok::Num(n)) => {
                        let v = n
                            .parse::<u32>()
                            .map_err(|_| refused(format!("the type size {n}")))?;
                        args.push(v);
                        self.pos += 1;
                    }
                    _ => return self.unexpected(),
                }
                if self.op_is(",") {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            self.expect_op(")")?;
        }
        Ok(TypeName {
            name: words.join(" "),
            args,
        })
    }
}

/// The depth of an expression tree, counted without recursion (the tree may be too deep for it).
fn tree_depth(e: &Expr) -> usize {
    let mut deepest = 0;
    let mut stack = vec![(e, 1usize)];
    while let Some((e, d)) = stack.pop() {
        deepest = deepest.max(d);
        let d = d.saturating_add(1);
        match e {
            Expr::Null | Expr::Bool(_) | Expr::Number(_) | Expr::Str(_) | Expr::Column { .. } => {}
            Expr::Neg(x) | Expr::Pos(x) | Expr::Not(x) | Expr::Cast(x, _) | Expr::Collate(x, _) => {
                stack.push((x, d));
            }
            Expr::IsNull { expr, .. } | Expr::Interval { amount: expr, .. } => stack.push((expr, d)),
            Expr::Binary(_, a, b)
            | Expr::Like {
                expr: a, pattern: b, ..
            } => {
                stack.push((a, d));
                stack.push((b, d));
            }
            Expr::InList { expr, list, .. } => {
                stack.push((expr, d));
                stack.extend(list.iter().map(|x| (x, d)));
            }
            Expr::Between { expr, low, high, .. } => {
                stack.extend([(&**expr, d), (&**low, d), (&**high, d)]);
            }
            Expr::Case {
                operand,
                whens,
                otherwise,
            } => {
                stack.extend(operand.iter().map(|x| (&**x, d)));
                stack.extend(whens.iter().flat_map(|(w, t)| [(w, d), (t, d)]));
                stack.extend(otherwise.iter().map(|x| (&**x, d)));
            }
            Expr::Func { args, over, mods, .. } => {
                stack.extend(args.iter().map(|x| (x, d)));
                stack.extend(mods.iter().flat_map(|m| m.exprs()).map(|x| (x, d)));
                if let Some(w) = over {
                    stack.extend(w.partition.iter().map(|x| (x, d)));
                    stack.extend(w.order.iter().map(|o| (&o.expr, d)));
                }
            }
            // a subquery runs inside the expression that holds it: its expressions count
            Expr::Subquery(q) | Expr::Exists(q) => stack.extend(query_exprs(q).into_iter().map(|x| (x, d))),
            Expr::InQuery { expr, query, .. } => {
                stack.push((expr, d));
                stack.extend(query_exprs(query).into_iter().map(|x| (x, d)));
            }
        }
    }
    deepest
}

/// Every expression of a query at its top: its `WITH` queries', its `SELECT`s' (and their
/// subqueries' in `FROM`, without end), its `ORDER BY`, `LIMIT` and `OFFSET`.
pub(super) fn query_exprs(q: &Query) -> Vec<&Expr> {
    let mut out = Vec::new();
    let mut queries = vec![q];
    while let Some(q) = queries.pop() {
        queries.extend(q.ctes.iter().map(|c| &*c.query));
        out.extend(q.order.iter().map(|o| &o.expr));
        out.extend(q.limit.iter().chain(&q.offset));
        for s in &q.parts {
            for it in &s.items {
                match it {
                    Item::Expr { expr, .. } => out.push(expr),
                    Item::Star { replace, .. } => out.extend(replace.iter().map(|(e, _)| e)),
                }
            }
            if let Some(f) = &s.from {
                queries.extend(f.first.query.as_deref());
                for j in &f.joins {
                    queries.extend(j.table.query.as_deref());
                    out.push(&j.on);
                }
            }
            out.extend(s.filter.iter().chain(&s.group).chain(&s.having).chain(&s.qualify));
        }
    }
    out
}
