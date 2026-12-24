//! The compatibility level the objects of a TMDL script need: the "only supported when the
//! compatibility level of the database is at N or above" remark of each class or property in the
//! public Tabular Object Model reference (Microsoft Learn, `Microsoft.AnalysisServices.Tabular`,
//! read on 2026-12-23). Objects of level 1200, the lowest TMDL knows, are not listed.
//! Role: infer tmdl

use crate::parse::{Document, Node};

/// (the parent's kind, "" for any; the kind; the level), lower case.
const LEVELS: &[(&str, &str, u32)] = &[
    ("", "function", 1702),
    ("table", "calendar", 1701),
    ("", "bindinginfo", 1608),
    ("model", "valuefilterbehavior", 1606),
    ("calculationgroup", "noselectionexpression", 1605),
    ("calculationgroup", "multipleoremptyselectionexpression", 1605),
    ("partition", "datacoveragedefinition", 1603),
    ("measure", "formatstringdefinition", 1601),
    ("", "changedproperty", 1567),
    ("model", "disableautoexists", 1566),
    ("", "querygroup", 1480),
    ("table", "calculationgroup", 1470),
    ("column", "alternateof", 1460),
    ("table", "refreshpolicy", 1450),
    ("", "detailrowsdefinition", 1400),
    ("", "defaultdetailrowsdefinition", 1400),
];

/// Something of a script that needs a compatibility level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needs {
    pub level: u32,
    /// The object, as TMDL writes it: ``function `Half` ``, ``calendar `Fiscal` of table `Date` ``.
    pub object: String,
    /// 1-based line in the text.
    pub line: usize,
}

fn label(n: &Node) -> String {
    match &n.name {
        Some(name) => format!("{} `{name}`", n.keyword),
        None => n.keyword.clone(),
    }
}

/// Everything in `text` that needs more than level `have`, in the order of the text; empty for a
/// text that does not parse.
pub fn above(text: &str, have: u32) -> Vec<Needs> {
    let Ok(doc) = crate::parse("script", text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack: Vec<(usize, Option<usize>)> = doc.roots.iter().rev().map(|&r| (r, None)).collect();
    while let Some((id, parent)) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        let owner = parent.and_then(|p| doc.node(p));
        let kind = owner.map_or("", |p| p.kind.as_str());
        let level = LEVELS
            .iter()
            .find(|(p, k, _)| *k == n.kind && (p.is_empty() || *p == kind))
            .map(|(_, _, level)| *level);
        if let Some(level) = level.filter(|l| *l > have && !n.is_ref) {
            out.push(Needs {
                level,
                object: match owner.filter(|p| p.name.is_some()) {
                    Some(p) => format!("{} of {}", label(n), label(p)),
                    None => label(n),
                },
                line: n.line,
            });
        }
        stack.extend(children(&doc, n).map(|c| (c, Some(id))));
    }
    out
}

/// The children of `n`, last first (for a stack).
fn children<'a>(doc: &'a Document, n: &'a Node) -> impl Iterator<Item = usize> + 'a {
    n.children
        .iter()
        .rev()
        .copied()
        .filter(|&c| doc.node(c).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_names_what_needs_a_higher_level_at_its_line() {
        let text = "createOrReplace\n\tref table Sales\n\t\tmeasure M = 1\n\t\t\tformatStringDefinition = \"0\"\n\tfunction F = () => 1\n";
        let got = above(text, 1550);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!((got[0].line, got[0].level), (4, 1601));
        assert!(got[0].object.contains("measure `M`"), "{got:?}");
        assert_eq!((got[1].line, got[1].object.as_str()), (5, "function `F`"));
        assert_eq!(above(text, 1601).len(), 1);
        assert_eq!(above(text, 1702), []);
        let deep = format!("function F = () => 1\ntable T\n{}x\n", "\t".repeat(70));
        assert_eq!(above(&deep, 1), []);
    }
}
