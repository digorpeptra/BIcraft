//! The sales star of the engine bench (`xtask/src/engine_bench.rs`, its formulas), written as CSV
//! files and loaded from them.

use std::fmt::Write as _;
use std::path::Path;

use bicraft_locale::calendar;
use serde_json::{Value, json};

use super::models::mix;

const PRODUCTS: u64 = 1_000;
const STORES: u64 = 200;
const DAYS: u64 = 1_826;

/// (table, its columns with their Power Query types).
const TABLES: [(&str, &[(&str, &str)]); 4] = [
    (
        "Produit",
        &[
            ("ProduitKey", "Int64.Type"),
            ("Produit", "type text"),
            ("Categorie", "type text"),
            ("SousCategorie", "type text"),
            ("PrixCatalogue", "Currency.Type"),
        ],
    ),
    (
        "Magasin",
        &[
            ("MagasinKey", "Int64.Type"),
            ("Magasin", "type text"),
            ("Region", "type text"),
        ],
    ),
    (
        "Calendrier",
        &[
            ("Date", "type date"),
            ("Annee", "Int64.Type"),
            ("MoisNum", "Int64.Type"),
            ("AnneeMois", "Int64.Type"),
        ],
    ),
    (
        "Ventes",
        &[
            ("Date", "type date"),
            ("ProduitKey", "Int64.Type"),
            ("MagasinKey", "Int64.Type"),
            ("ClientKey", "Int64.Type"),
            ("Quantite", "Int64.Type"),
            ("Montant", "Currency.Type"),
        ],
    ),
];

const MEASURES: [(&str, &str); 8] = [
    ("CA", "SUM(Ventes[Montant])"),
    ("Qte", "SUM(Ventes[Quantite])"),
    ("Nb clients", "DISTINCTCOUNT(Ventes[ClientKey])"),
    ("CA YTD", "TOTALYTD([CA], Calendrier[Date])"),
    ("CA N-1", "CALCULATE([CA], SAMEPERIODLASTYEAR(Calendrier[Date]))"),
    ("CA Var N-1", "DIVIDE([CA] - [CA N-1], [CA N-1])"),
    ("Part CA", "DIVIDE([CA], CALCULATE([CA], ALL(Produit)))"),
    (
        "Rang produit",
        "IF(HASONEVALUE(Produit[Produit]), RANKX(ALL(Produit[Produit]), [CA]))",
    ),
];

fn cents(c: u64) -> String {
    format!("{}.{:02}", c / 100, c % 100)
}

/// A product's price, in cents.
fn price(product: u64) -> u64 {
    500 + mix(product ^ 0xC0_FFEE) % 50_000
}

/// Day `d` of the calendar, from 2021-01-01 on.
fn day(d: u64) -> (i64, i64, i64) {
    calendar::civil_from_days(calendar::days_from_civil(2021, 1, 1) + i64::try_from(d).unwrap())
}

/// Row `k`, from 1 on, of a table, for `sales` rows of the facts.
fn line(table: &str, k: u64, sales: u64, s: &mut String) {
    match table {
        "Produit" => {
            let sub = 1 + mix(k ^ 0xAB) % 50;
            let cat = 1 + (sub - 1) % 10;
            write!(s, "{k},P{k:04},Cat{cat:02},Sous{sub:02},{}", cents(price(k)))
        }
        "Magasin" => write!(s, "{k},M{k:03},Region{}", 1 + mix(k ^ 0x5EED) % 8),
        "Calendrier" => {
            let (y, m, d) = day(k - 1);
            write!(s, "{y:04}-{m:02}-{d:02},{y},{m},{}", y * 100 + m)
        }
        _ => {
            let r = mix(k);
            let r2 = mix(r);
            let (y, m, d) = day(r % DAYS);
            let product = 1 + (r >> 20) % PRODUCTS;
            let store = 1 + (r >> 40) % STORES;
            let customer = 1 + r2 % (sales / 10).max(1);
            let quantity = 1 + (r2 >> 40) % 10;
            let amount = quantity * price(product) * (100 - (r2 >> 50) % 31) / 100;
            write!(
                s,
                "{y:04}-{m:02}-{d:02},{product},{store},{customer},{quantity},{}",
                cents(amount)
            )
        }
    }
    .unwrap();
    s.push('\n');
}

/// Writes the star's files in `dir`; the commands that make it from them and save it as `pbix`.
pub fn build(sales: u64, dir: &Path, pbix: &Path) -> Vec<Value> {
    let mut c = vec![json!({"command": "model.new", "params": {"name": "Star", "culture": "en-US"}})];
    for (table, columns) in TABLES {
        let rows = match table {
            "Produit" => PRODUCTS,
            "Magasin" => STORES,
            "Calendrier" => DAYS,
            _ => sales,
        };
        let names: Vec<&str> = columns.iter().map(|(n, _)| *n).collect();
        let mut text = names.join(",") + "\n";
        for k in 1..=rows {
            line(table, k, sales, &mut text);
        }
        let file = dir.join(format!("{table}.csv"));
        std::fs::write(&file, text).unwrap();
        let types: Vec<String> = columns.iter().map(|(n, t)| format!("{{\"{n}\", {t}}}")).collect();
        let m = format!(
            "let\n    Source = Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\", Encoding = 65001]),\n    \
             Headers = Table.PromoteHeaders(Source, [PromoteAllScalars = true]),\n    \
             Typed = Table.TransformColumnTypes(Headers, {{{}}}, \"en-US\")\nin\n    Typed",
            file.display(),
            types.join(", ")
        );
        c.push(json!({"command": "table.import",
            "params": {"name": table, "m": m, "data_root": dir.display().to_string()}}));
    }
    c.push(json!({"command": "table.set",
        "params": {"name": "Calendrier", "data_category": "Time", "key_column": "Date"}}));
    for (from, to) in [
        ("Ventes[Date]", "Calendrier[Date]"),
        ("Ventes[ProduitKey]", "Produit[ProduitKey]"),
        ("Ventes[MagasinKey]", "Magasin[MagasinKey]"),
    ] {
        c.push(json!({"command": "relationship.add", "params": {"from": from, "to": to}}));
    }
    for (name, dax) in MEASURES {
        c.push(json!({"command": "measure.add",
            "params": {"table": "Ventes", "name": name, "expression": dax}}));
    }
    c.push(json!({"command": "report.new", "params": {}}));
    c.push(json!({"command": "file.save_as",
        "params": {"path": pbix.display().to_string(), "overwrite": true, "data_root": dir.display().to_string()}}));
    c
}
