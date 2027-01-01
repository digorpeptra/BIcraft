//! Section documents and text literal scans (`scan.rs`).

use super::scan::{Around, comments, is_section, map_literal_data, placed, section_members, text_literals};
use crate::Limits;

#[test]
fn section_members_split_on_top_level_semicolons() {
    let doc = "section Section1;\r\n\r\nshared Sales = let\r\n    Source = Csv.Document(\"a;b\"),\r\n    \
               T = Table.SelectRows(Source, each [x] = \";\")\r\nin\r\n    T;\r\n\
               [ Description = \"x\" ] shared #\"My query\" = 1 + (2; 3);\r\nHelper = 5;\r\n";
    let (name, members) = section_members(doc, &Limits::default()).unwrap();
    assert_eq!(name, "Section1");
    assert_eq!(members.len(), 3);
    assert_eq!(members[0].name, "Sales");
    assert!(members[0].shared);
    assert!(members[0].expression.starts_with("let"));
    assert!(members[0].expression.ends_with("T"));
    assert_eq!(members[1].name, "My query");
    assert_eq!(members[1].expression, "1 + (2; 3)");
    assert_eq!(members[2].name, "Helper");
    assert!(!members[2].shared);
}

/// G103: a Dataflow Gen2's `mashup.pq` starts with the section's attributes (Microsoft Learn,
/// "Dataflow definition"), and a member's attributes are kept.
#[test]
fn a_section_and_its_members_may_have_attributes() {
    let l = Limits::default();
    let doc = "// exported\r\n[StagingDefinition = [Kind = \"FastCopy\"]]\r\nsection Section1;\r\n\
               shared A = 1;\r\n[ItemType = \"MDF\"]\r\nshared B = \"x\";";
    assert!(is_section(doc, &l));
    let (name, members) = section_members(doc, &l).unwrap();
    assert_eq!(name, "Section1");
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].attributes, None);
    assert_eq!(members[1].attributes.as_deref(), Some("[ItemType = \"MDF\"]"));
    assert!(!is_section("[section = 1]", &l));
    assert!(!is_section("let section = 1 in section", &l));
    assert!(section_members("[section S; shared A = 1;", &l).is_err());
}

#[test]
fn section_members_refuse_what_is_not_a_section() {
    let l = Limits::default();
    assert!(section_members("let a = 1 in a", &l).is_err());
    assert!(section_members("section S; shared A = (1", &l).is_err());
    assert!(section_members("section S; shared = 1;", &l).is_err());
    assert!(section_members("", &l).is_err());
    // deep nesting is capped, never a stack overflow
    let deep = format!("section S; shared A = {};", "(".repeat(100_000));
    assert!(section_members(&deep, &l).is_err());
    let small = Limits {
        max_bytes: 10,
        ..Limits::default()
    };
    assert!(section_members("section S; shared A = 1;", &small).is_err());
}

#[test]
fn text_literals_know_their_call_and_field() {
    let m = "let Source = Sql.Database(\"srv\", \"db\", [Query=\"select 1\"]), \
             W = Web.Contents(Url, [Headers=[Authorization=\"Bearer x\"]]), \
             F = Table.SelectRows(Source, each [City] = \"Paris\") in F";
    let (lits, idents) = text_literals(m, &Limits::default()).unwrap();
    let find = |v: &str| lits.iter().find(|l| l.value == v).unwrap();
    assert_eq!(find("srv").call, Some(("Sql.Database".into(), 0)));
    assert_eq!(find("db").call, Some(("Sql.Database".into(), 1)));
    assert_eq!(find("select 1").field.as_deref(), Some("Query"));
    assert_eq!(find("Bearer x").field.as_deref(), Some("Authorization"));
    assert_eq!(find("Paris").call, None);
    assert!(
        idents
            .iter()
            .any(|i| i.name == "Url" && i.call == "Web.Contents" && i.position == 0)
    );
    let deep = "(".repeat(100_000);
    assert!(text_literals(&deep, &Limits::default()).is_err());
}

#[test]
fn text_literals_know_the_record_of_an_item_access() {
    let m = "let Source = Sql.Databases(\"srv\"), Db = Source{[Name = \"WideWorld\"]}[Data], \
             T = Db{[Schema = \"dbo\", Item = \"Orders\"]}[Data], L = {[Name = \"list\"]} in T";
    let (lits, _) = text_literals(m, &Limits::default()).unwrap();
    let find = |v: &str| lits.iter().find(|l| l.value == v).unwrap();
    let db = find("WideWorld");
    assert!(db.selector.is_some());
    assert_eq!(m.get(db.span.0..db.span.1), Some("\"WideWorld\""));
    assert_eq!(find("dbo").selector, find("Orders").selector);
    assert_ne!(find("dbo").selector, db.selector);
    // a list of records is no item access, a call argument no record field
    assert_eq!(find("list").selector, None);
    assert_eq!(find("srv").selector, None);
}

#[test]
fn literal_data_of_entered_and_table_literals_is_rewritten() {
    let l = Limits::default();
    let json = r#"[["Paris","10"],["Lyon","20"]]"#;
    let b64 = bicraft_env::encode::base64(&miniz_oxide::deflate::compress_to_vec(json.as_bytes(), 9));
    let m = format!(
        "let Source = Table.FromRows(Json.Document(Binary.Decompress(Binary.FromText(\"{b64}\", \
         BinaryEncoding.Base64), Compression.Deflate)), let _t = ((type nullable text) meta \
         [Serialized.Text = true]) in type table [City = _t, N = _t]), \
         T = #table({{\"City\", \"N\"}}, {{{{\"Nice\", 1}}, {{\"Paris\", 2}}}}) in T"
    );
    let mut seen = Vec::new();
    let mut f = |s: &str| {
        seen.push(s.to_string());
        (s.parse::<f64>().is_err()).then(|| format!("v_{}", s.len()))
    };
    let out = map_literal_data(&m, &l, &mut f).unwrap().unwrap();
    // the column names are kept, every row text was offered, numbers kept
    assert!(
        out.contains("{\"City\", \"N\"}") && out.contains("{\"v_4\", 1}"),
        "{out}"
    );
    assert!(!out.contains("Nice") && !out.contains(&b64), "{out}");
    assert!(seen.iter().any(|s| s == "Lyon") && seen.iter().any(|s| s == "10"));
    let (lits, _) = text_literals(&out, &l).unwrap();
    let packed = lits
        .iter()
        .find(|x| x.call.as_ref().is_some_and(|(c, _)| c == "Binary.FromText"))
        .unwrap();
    let raw = miniz_oxide::inflate::decompress_to_vec(&bicraft_env::encode::unbase64(&packed.value).unwrap())
        .unwrap();
    assert_eq!(String::from_utf8(raw).unwrap(), r#"[["v_5","10"],["v_4","20"]]"#);
    // nothing to change, and a block that is not rows is refused
    assert_eq!(
        map_literal_data("let a = \"x\" in a", &l, &mut |_| Some("y".into())).unwrap(),
        None
    );
    let bad = "Binary.Decompress(Binary.FromText(\"!!!\", BinaryEncoding.Base64), Compression.Deflate)";
    assert!(map_literal_data(bad, &l, &mut |_| None).is_err());
}

#[test]
fn placed_literals_know_what_is_around_them() {
    let m = "section S; shared Key = \"k1\" meta [Type = \"Text\"]; shared Q = let pwd = \"p1\", \
             Source = Web.Contents(\"u\" & Base, [Headers = [Authorization = \"Basic \" & \
             Binary.ToText(Text.ToBinary(\"a:b\"))]]), T = Table.SelectRows(Source, each [Token] = \"no\") in T;";
    let list = placed(m, &Limits::default()).unwrap();
    let around = |v: &str| {
        let p = list.iter().find(|p| p.value == v).unwrap();
        p.around.clone()
    };
    let b = |n: &str| Around::Binding(n.into());
    let f = |n: &str| Around::Field(n.into());
    let c = |n: &str| Around::Call(n.into());
    assert_eq!(around("k1"), [b("Key")]);
    assert_eq!(around("Text"), [b("Key"), f("Type")]);
    assert_eq!(around("p1"), [b("pwd")]);
    assert_eq!(around("Base"), [b("Source"), c("Web.Contents")]);
    assert_eq!(
        around("a:b"),
        [
            b("Source"),
            c("Web.Contents"),
            f("Headers"),
            f("Authorization"),
            c("Binary.ToText"),
            c("Text.ToBinary")
        ]
    );
    assert_eq!(around("no"), [b("T"), c("Table.SelectRows")]);
    // a text after a `let` within a field is still the field's (G460)
    let m = "[Password = let a = \"in\", b = [c = 1] in \"after\" & Text.From(a), User = \"u\"]";
    let list = placed(m, &Limits::default()).unwrap();
    let around = |v: &str| list.iter().find(|p| p.value == v).unwrap().around.clone();
    assert_eq!(around("after"), [f("Password")]);
    assert_eq!(around("in"), [f("Password"), b("a")]);
    assert_eq!(around("u"), [f("User")]);
    assert!(placed(&"(".repeat(100_000), &Limits::default()).is_err());
    assert!(placed(&"let ".repeat(100_000), &Limits::default()).is_err());
    assert_eq!(
        comments(
            "// a \"x\"\nlet /* b\n c */ s = \"// no\" in s // end",
            &Limits::default()
        ),
        ["a \"x\"", "b\nc", "end"]
    );
    assert!(placed(")]}", &Limits::default()).unwrap().is_empty());
}
