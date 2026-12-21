use super::*;

const SALES: &[u8] = include_bytes!("../tests/fixtures/sales-2016.rdl");
const LIST: &[u8] = include_bytes!("../tests/fixtures/list-2008.rdl");

fn item<'a>(o: &'a Outline, name: &str) -> &'a Item {
    o.items.iter().find(|i| i.name == name).unwrap()
}

#[test]
fn outlines_sources_datasets_parameters_and_items() {
    let o = outline(SALES).unwrap();
    assert_eq!(o.version, Some("2016/01"));

    let shop = &o.data_sources[0];
    assert_eq!((shop.kind, shop.extension.as_deref()), ("embedded", Some("SQL")));
    let conn = shop.connection.as_deref().unwrap();
    assert!(conn.contains("Initial Catalog=Shop"), "{conn}");
    assert!(!conn.contains("not-a-real-one"), "{conn}");
    let central = &o.data_sources[1];
    assert_eq!(central.kind, "shared");
    assert_eq!(central.reference.as_deref(), Some("/Data Sources/Central"));

    let sales = &o.datasets[0];
    assert_eq!(sales.data_source.as_deref(), Some("Shop"));
    assert!(sales.command_text.as_deref().unwrap().starts_with("SELECT"));
    assert_eq!(sales.query_parameters[0].name, "@Year");
    let names: Vec<_> = sales.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Region", "Amount", "Doubled"]);
    assert_eq!(sales.fields[0].type_name.as_deref(), Some("System.String"));
    assert!(sales.fields[2].data_field.is_none() && sales.fields[2].value.is_some());
    assert_eq!(o.datasets[1].command_type.as_deref(), Some("StoredProcedure"));

    let year = &o.parameters[0];
    assert_eq!(
        (year.data_type.as_str(), year.defaults.as_slice()),
        ("Integer", &["2026".to_string()][..])
    );
    assert_eq!(year.allowed_from.as_ref().unwrap().dataset, "Years");
    let region = &o.parameters[1];
    assert!(region.multi_value);
    assert_eq!(region.allowed_values.len(), 2);
    assert_eq!(region.allowed_values[0].label.as_deref(), Some("North region"));

    let table = item(&o, "SalesTable");
    assert_eq!(
        (table.kind.as_str(), table.dataset.as_deref()),
        ("tablix", Some("Sales"))
    );
    assert_eq!(table.fields, ["Amount", "Region"]);
    let cell = item(&o, "AmountCell");
    assert_eq!(cell.container.as_deref(), Some("SalesTable"));
    assert_eq!(cell.dataset.as_deref(), Some("Sales"));
    assert_eq!(cell.fields, ["Amount"]);
    assert_eq!(item(&o, "SalesChart").fields, ["Amount", "Region"]);
    assert!(item(&o, "Title").fields.is_empty());
    assert_eq!(item(&o, "Detail").report_name.as_deref(), Some("SalesDetail"));
    assert_eq!(item(&o, "Logo").image_source.as_deref(), Some("External"));
    assert_eq!(item(&o, "PageNumber").location, "page_footer");
    assert_eq!(item(&o, "Title").location, "body");
}

#[test]
fn reads_the_2008_layout_and_nested_items() {
    let o = outline(LIST).unwrap();
    assert_eq!(o.version, Some("2008/01"));
    assert_eq!(o.data_sources[0].integrated_security, Some(true));
    let list = item(&o, "ProductList");
    assert_eq!(list.container.as_deref(), Some("Frame"));
    assert_eq!(list.fields, ["Product", "Units"]);
    // a rectangle is no data region: it lists only its own expressions
    assert!(item(&o, "Frame").fields.is_empty());
}

#[test]
fn masks_secrets_in_connection_strings() {
    let masked = mask_secrets("Server=s;User Password=a;PWD=b;AccountKey=c;client_secret=d;Database=x");
    for secret in ["=a", "=b", "=c", "=d"] {
        assert!(!masked.contains(secret), "{masked}");
    }
    assert!(
        masked.contains("Server=s") && masked.contains("Database=x"),
        "{masked}"
    );
}

#[test]
fn refuses_hostile_and_foreign_input() {
    // a DTD (entities) is refused, never expanded or fetched
    let dtd = br#"<?xml version="1.0"?><!DOCTYPE Report [<!ENTITY x SYSTEM "file:///etc/passwd">]><Report>&x;</Report>"#;
    assert!(matches!(outline(dtd), Err(Error::Xml(_))));
    // nesting past the cap
    let deep = format!(
        "<Report>{}{}</Report>",
        "<a>".repeat(MAX_DEPTH + 1),
        "</a>".repeat(MAX_DEPTH + 1)
    );
    assert_eq!(outline(deep.as_bytes()), Err(Error::TooDeep));
    assert!(matches!(outline(b"<Other/>"), Err(Error::NotReport(_))));
    assert_eq!(outline(&[0xC3, 0x28]), Err(Error::NotText));
    // UTF-16 with its byte-order mark reads as the same report
    let mut utf16 = vec![0xFF, 0xFE];
    let text = std::str::from_utf8(LIST).unwrap().replace("utf-8", "utf-16");
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(outline(&utf16).unwrap().items, outline(LIST).unwrap().items);
}
