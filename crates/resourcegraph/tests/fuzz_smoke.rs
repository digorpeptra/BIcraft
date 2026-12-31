//! Fuzz smoke test: mutated Azure Resource Graph answers (pages in the table and object-array
//! formats, error bodies) and Azure Cost Management answers (lists and single objects, each item
//! read as every table's row) must give `Err` or a page, never a panic, a hang or an unbounded
//! allocation, and every cell read must convert to an M value of its column's type or an error.
//! Mirrors the `resourcegraph_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The readers over one input (shared logic with the fuzz target), at most 10 000 rows.
fn exercise(data: &[u8]) {
    if let Ok(p) = bicraft_resourcegraph::read_page(data, 10_000) {
        let types: Vec<_> = p
            .columns
            .iter()
            .map(|c| bicraft_resourcegraph::answer::remote_type(&c.ty))
            .collect();
        for row in p.rows {
            for (v, ty) in row.into_iter().zip(&types) {
                let _ = bicraft_resourcegraph::answer::cell(v, *ty);
            }
        }
    }
    // Azure Cost Management's lists and single objects, each item as every table reads it
    for single in [false, true] {
        if let Ok(p) = bicraft_resourcegraph::cost::read_page(data, single, 10_000) {
            for item in p.items {
                for t in bicraft_resourcegraph::cost::TABLES {
                    let _ = bicraft_resourcegraph::cost::row(item.clone(), t);
                }
            }
        }
    }
    let _ = bicraft_resourcegraph::read_error(data);
}

const TABLE: &[u8] = br#"{"totalRecords":2,"count":2,"resultTruncated":"false","$skipToken":"ew0KICAiJGlkIjogIjEiLA0K","data":{"columns":[{"name":"name","type":"string"},{"name":"cores","type":"integer"},{"name":"load","type":"number"},{"name":"on","type":"boolean"},{"name":"created","type":"datetime"},{"name":"properties","type":"object"}],"rows":[["vm1",4,0.5,true,"2026-12-15T09:30:05.1234567Z",{"zones":["1"],"os":{"type":"Linux"}}],["vm2",null,1e3,false,null,"x"]]},"facets":[]}"#;
const OBJECTS: &[u8] = br#"{"totalRecords":2,"count":2,"resultTruncated":true,"data":[{"id":"/subscriptions/a/vm1","tags":{"env":"test"}},{"name":"vm2"}],"facets":[]}"#;
const ERROR: &[u8] = br#"{"error":{"code":"BadRequest","message":"the query is not valid","details":[{"code":"InvalidQuery","message":"unknown table"}]}}"#;

const COST_LIST: &[u8] = br#"{"value":[{"id":"x","name":"x","properties":{"eventDate":"2026-01-05T00:00:00Z","quantity":2,"amount":"12.5","billingMonth":20260101,"description":"d","usageDate":"2026-02-01","costWithNoReservedInstances":{"currency":"EUR","value":3.5},"skuProperties":[{"name":"Cores","value":"4"}],"priceHidden":true}},{"properties":null}],"nextLink":"https://management.azure.com/providers/Microsoft.Billing/billingAccounts/100/providers/Microsoft.Consumption/budgets?api-version=2026-06-01&$skiptoken=2"}"#;
const COST_SINGLE: &[u8] = br#"{"id":"x","properties":{"currency":"EUR","beginningBalance":10.5,"newPurchasesDetails":[{"name":"a","value":1}],"priceHidden":false}}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        TABLE.to_vec(),
        OBJECTS.to_vec(),
        ERROR.to_vec(),
        COST_LIST.to_vec(),
        COST_SINGLE.to_vec(),
    ]
}

#[test]
fn resourcegraph_answers() {
    let seeds = seeds();
    let p = bicraft_resourcegraph::read_page(&seeds[0], 10_000).unwrap();
    assert_eq!((p.columns.len(), p.rows.len()), (6, 2));
    for row in &p.rows {
        for (v, c) in row.iter().zip(&p.columns) {
            let ty = bicraft_resourcegraph::answer::remote_type(&c.ty);
            assert!(bicraft_resourcegraph::answer::cell(v.clone(), ty).is_ok(), "{v}");
        }
    }
    assert_eq!(
        bicraft_resourcegraph::read_page(&seeds[1], 10_000)
            .unwrap()
            .columns
            .len(),
        3
    );
    assert!(bicraft_resourcegraph::read_page(&seeds[0], 1).is_err());
    assert!(bicraft_resourcegraph::read_error(&seeds[2]).is_some());
    // the Cost Management seeds read: their first item is a row of every table
    let cost = bicraft_resourcegraph::cost::read_page(&seeds[3], false, 10_000).unwrap();
    assert_eq!(cost.items.len(), 2);
    assert!(cost.next_link.is_some());
    for t in bicraft_resourcegraph::cost::TABLES {
        assert!(
            bicraft_resourcegraph::cost::row(cost.items[0].clone(), t).is_ok(),
            "{}",
            t.name
        );
    }
    assert!(bicraft_resourcegraph::cost::read_page(&seeds[3], false, 1).is_err());
    let one = bicraft_resourcegraph::cost::read_page(&seeds[4], true, 10_000).unwrap();
    assert_eq!(one.items.len(), 1);
    let dict: &[&[u8]] = &[
        b"\"data\":{",
        b"\"columns\":[",
        b"\"rows\":[",
        b"{\"name\":",
        b"\"type\":\"datetime\"",
        b"\"type\":\"integer\"",
        b"\"$skipToken\":",
        b"\"resultTruncated\":",
        b"\"totalRecords\":",
        b"\"error\":{",
        b"\"value\":[",
        b"\"nextLink\":",
        b"\"properties\":{",
        b"\"details\":[",
        b"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[",
        b"{\"a\":{\"a\":{\"a\":{\"a\":{\"a\":{\"a\":",
        b"1e999",
        b"-9223372036854775809",
        b"\"9999-12-31T23:59:59.9999999Z\"",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("resourcegraph_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
