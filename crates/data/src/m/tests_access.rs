//! `Access.Database` (G108) over the databases of `oracles/access-fixtures/make-fixtures.ps1`
//! (`crates/access/tests/data`), read through `File.Contents`. The navigation table's shape is
//! BIcraft's (the columns of its other database navigation tables); none of these results was
//! compared with Desktop.

use crate::{CellValue, SourceOptions};

/// The fixture copied into a folder the evaluator may read, and the M text of its path.
fn setup(name: &str) -> (crate::tempdir::TempDir, SourceOptions, String) {
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../access/tests/data")
        .join(name);
    let dir = crate::tempdir::TempDir::new("mq-access");
    let path = dir.join(name);
    std::fs::copy(&from, &path).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let p = path.to_str().unwrap().replace('"', "\"\"");
    (dir, opts, p)
}

/// `actual = expected` is true.
fn eq(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = super::load_m_with(&e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

/// An OLE DB connection string naming the ACE or Jet provider reads the file `Data Source` names
/// as `Access.Database(File.Contents(path))` does; a statement or a password is refused.
#[test]
fn oledb_access_providers_read_the_file() {
    for (file, provider) in [
        ("items.accdb", "Microsoft.ACE.OLEDB.12.0"),
        ("items.mdb", "Microsoft.Jet.OLEDB.4.0"),
    ] {
        let (_dir, opts, p) = setup(file);
        let cs = format!("Provider={provider};Data Source=\"\"{p}\"\";Mode=Read");
        let oledb = format!("OleDb.DataSource(\"{cs}\")");
        let access = format!("Access.Database(File.Contents(\"{p}\"))");
        eq(&opts, &format!("{oledb}[Name]"), &format!("{access}[Name]"));
        let items = "{[Schema = \"\", Item = \"Items\"]}[Data]";
        eq(&opts, &format!("{oledb}{items}"), &format!("{access}{items}"));
        let e = super::load_m_with(&format!("OleDb.Query(\"{cs}\", \"SELECT * FROM Items\")"), &opts)
            .unwrap_err();
        assert!(e.to_string().contains("no SQL statement"), "{e}");
        let e = super::load_m_with(
            &format!("OleDb.DataSource(\"{cs};Jet OLEDB:Database Password=Hunter2\")"),
            &opts,
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
            "{e}"
        );
    }
}

#[test]
fn access_database_lists_tables_and_queries_with_typed_rows() {
    for file in ["items.accdb", "items.mdb"] {
        let (_dir, opts, p) = setup(file);
        let db = format!("Access.Database(File.Contents(\"{p}\"), [CreateNavigationProperties = true])");
        let queries = "\"BigItems\", \"ByCode\", \"CodesAndItems\", \"CodeTitles\", \"CountByFlag\", \
                       \"DropNothing\", \"Flags\", \"LikeItems\", \"TopPrices\"";
        let names = if file.ends_with(".accdb") {
            format!("{{\"Blobs\", \"Codes\", \"Empty\", \"Files\", \"Items\", {queries}}}")
        } else {
            format!("{{\"Blobs\", \"Codes\", \"Empty\", \"Items\", {queries}}}")
        };
        eq(&opts, &format!("{db}[Name]"), &names);
        eq(&opts, &format!("{db}[Item]"), &names);
        eq(
            &opts,
            &format!("Table.ColumnNames({db})"),
            "{\"Name\", \"Data\", \"Schema\", \"Item\", \"Kind\"}",
        );
        eq(&opts, &format!("List.Last({db}[Kind])"), "\"View\"");
        eq(&opts, &format!("{db}{{[Name = \"Items\"]}}[Kind]"), "\"Table\"");
        // the step Power Query's navigator writes for an Access table
        let items = format!("{db}{{[Schema = \"\", Item = \"Items\"]}}[Data]");
        eq(&opts, &format!("Table.RowCount({items})"), "299");
        eq(
            &opts,
            &format!("{items}{{0}}"),
            "[ID = 1, Label = \"Item 001 alpha beta gamma\", Code = \"C1\", Notes = \"Short note\", \
             Active = false, Tiny = 1, Small = -14963, Big = 99993, Ratio = 0.25, Measure = 1.375, \
             Price = 1.2345, Stamp = #datetime(2020, 1, 2, 0, 1, 0), \
             Key = \"9e3779b1-0000-4000-8000-000000000001\", Amount = -1.001]",
        );
        // the row deleted in the database is not read; the long memo is whole
        eq(&opts, &format!("List.Contains({items}[ID], 11)"), "false");
        eq(
            &opts,
            &format!("Text.Length({items}{{[ID = 2]}}[Notes]) >= 9000"),
            "true",
        );
        eq(
            &opts,
            &format!("{items}{{[ID = 8]}}[Stamp]"),
            "#datetime(1850, 6, 15, 12, 0, 0)",
        );
        eq(
            &opts,
            &format!("{items}{{[ID = 3]}}[Label]"),
            "\"Ελληνικά κείμενο 3\"",
        );
        // the columns' types
        eq(
            &opts,
            &format!("Table.Schema({items})[TypeName]"),
            "{\"Int32.Type\", \"Text.Type\", \"Text.Type\", \"Text.Type\", \"Logical.Type\", \
             \"Byte.Type\", \"Int16.Type\", \"Int32.Type\", \"Single.Type\", \"Double.Type\", \
             \"Currency.Type\", \"DateTime.Type\", \"Text.Type\", \"Decimal.Type\"}",
        );
        // a simple saved query gives its rows, typed as the columns it reads
        let big = format!("{db}{{[Schema = \"\", Item = \"BigItems\"]}}[Data]");
        eq(&opts, &format!("Table.RowCount({big})"), "289");
        eq(
            &opts,
            &format!("Table.Schema({big})[TypeName]"),
            "{\"Int32.Type\", \"Text.Type\"}",
        );
        eq(&opts, &format!("List.Min({big}[ID])"), "12");
        eq(
            &opts,
            &format!("{db}{{[Name = \"TopPrices\"]}}[Data]"),
            "#table(type table [ID = Int32.Type, Cost = Currency.Type], \
             {{298, 367.881}, {296, 365.412}, {294, 362.943}})",
        );
        // another query's data is an error naming it, saying why and showing its SQL
        let message = format!("(try {db}{{[Name = \"CountByFlag\"]}}[Data])[Error][Message]");
        for part in [
            "CountByFlag",
            "GROUP BY",
            "SELECT Active, Count(*) AS N FROM Items GROUP BY Active;",
        ] {
            eq(&opts, &format!("Text.Contains({message}, \"{part}\")"), "true");
        }
        // an OLE cell is an error
        eq(
            &opts,
            &format!("(try {db}{{[Name = \"Blobs\"]}}[Data]{{0}}[Picture])[HasError]"),
            "true",
        );
        eq(&opts, &format!("{db}{{[Name = \"Blobs\"]}}[Data]{{0}}[ID]"), "1");
    }
}

#[test]
fn access_database_refuses_encrypted_files_and_unknown_options() {
    let (_dir, opts, p) = setup("encrypted.mdb");
    let e = super::load_m_with(&format!("Access.Database(File.Contents(\"{p}\"))"), &opts).unwrap_err();
    assert!(e.to_string().contains("encrypted"), "{e}");
    let (_dir, opts, p) = setup("items.mdb");
    let e = super::load_m_with(
        &format!("Access.Database(File.Contents(\"{p}\"), [NavigationPropertyNameGenerator = (x) => x])"),
        &opts,
    )
    .unwrap_err();
    assert!(e.to_string().contains("NavigationPropertyNameGenerator"), "{e}");
    // bytes that are not a database are a DataFormat.Error
    eq(
        &opts,
        "(try Access.Database(Text.ToBinary(\"not a database\")))[Error][Reason]",
        "\"DataFormat.Error\"",
    );
}

/// The navigation table reads each table only when its `Data` is used: a table whose definition
/// page is broken, or whose rows are over the row cap, fails only where it is used.
#[test]
fn access_database_reads_each_table_only_when_it_is_used() {
    let (dir, mut opts, p) = setup("items.mdb");
    let path = dir.join("items.mdb");
    let mut bytes = std::fs::read(&path).unwrap();
    // the definition page of `Items`: the table definition (type 2) naming its column `Measure`
    let measure: Vec<u8> = "Measure".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let page = bytes
        .chunks(4096)
        .position(|pg| pg.first() == Some(&2) && pg.windows(measure.len()).any(|w| w == measure.as_slice()))
        .unwrap();
    let db = format!("Access.Database(File.Contents(\"{p}\"))");
    // more rows than the cap in `Items` (299): the listing and the other tables still read
    opts.limits.max_rows = 200;
    eq(
        &opts,
        &format!("List.FirstN({db}[Name], 5)"),
        "{\"Blobs\", \"Codes\", \"Empty\", \"Items\", \"BigItems\"}",
    );
    eq(
        &opts,
        &format!("Table.RowCount({db}{{[Name = \"Blobs\"]}}[Data])"),
        "1",
    );
    let e = super::load_m_with(&format!("{db}{{[Name = \"Items\"]}}[Data]"), &opts).unwrap_err();
    assert!(e.to_string().contains("200"), "{e}");
    // a broken definition page: an error where the table is used, not when the database is listed
    opts.limits.max_rows = crate::Limits::default().max_rows;
    bytes[page * 4096] = 1;
    std::fs::write(&path, &bytes).unwrap();
    eq(&opts, &format!("Table.RowCount({db})"), "13");
    eq(
        &opts,
        &format!("Table.RowCount({db}{{[Name = \"Empty\"]}}[Data])"),
        "0",
    );
    eq(
        &opts,
        &format!("(try {db}{{[Name = \"Items\"]}}[Data])[Error][Reason]"),
        "\"DataFormat.Error\"",
    );
}
