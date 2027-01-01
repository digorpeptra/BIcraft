//! The synthetic models of the Desktop session: small tables, each made for one doubt about what
//! Power BI answers, and two ledgers of numbers that hardly compress. Every table is a Power Query
//! expression that reads no file, so a refresh in Desktop needs no source.
//! Role: create model (oracle)

use serde_json::{Value, json};

use crate::oracles::Cmds;

/// A model: its tables, relationships (many side, one side, options) and measures.
pub struct Model {
    pub name: &'static str,
    pub tables: Vec<(&'static str, String)>,
    pub links: Vec<(&'static str, &'static str, Value)>,
    pub measures: Vec<(&'static str, &'static str, &'static str, &'static str)>,
    pub roles: Vec<(&'static str, &'static str, &'static str)>,
}

fn table(columns: &str, rows: &str) -> String {
    format!("#table(type table [{columns}], {{{rows}}})")
}

/// A ledger of `rows` rows made from their number alone. The multipliers are primes: the values
/// look drawn, so their blocks hardly compress, and they are the same at each refresh.
fn ledger(rows: u32) -> String {
    format!(
        "Table.FromList({{1..{rows}}}, (i) => {{i, 1 + Number.Mod(i * 1299709, 300000), \
         Date.AddDays(#date(2021, 1, 1), Number.Mod(i * 15485863, 1826)), \
         Number.Mod(i * 1103515245, 2147483647), Number.Mod(i * 32452843, 100000007) / 8, \
         \"R\" & Number.ToText(Number.Mod(i * 1664525, 4294967291), \"X8\")}}, type table [Line = Int64.Type, \
         Customer = Int64.Type, Day = date, Code = Int64.Type, Weight = number, Ref = text])"
    )
}

/// The model of the project `1-questions`.
pub fn questions() -> Model {
    let days = "Table.FromList(List.Dates(#date(2024, 1, 1), 731, #duration(1, 0, 0, 0)), ";
    let prices: Vec<String> = (1..=30)
        .flat_map(|item| std::iter::repeat_n(format!("{{{item}, 0.1}}"), item))
        .collect();
    Model {
        name: "Questions",
        tables: vec![
            (
                "Cal",
                format!(
                    "{days}(d) => {{d, Date.Year(d), Date.Month(d)}}, type table [Day = date, Year = Int64.Type, \
                     Month = Int64.Type])"
                ),
            ),
            (
                "Years",
                table(
                    "Year = Int64.Type, Label = text",
                    "{2024, \"Y24\"}, {2025, \"Y25\"}",
                ),
            ),
            (
                "DayNote",
                format!("{days}(d) => {{d, \"open\"}}, type table [Day = date, Note = text])"),
            ),
            // Every arrival is a day of Cal; the fourth stay ends after it, the fifth has not ended.
            (
                "Stays",
                table(
                    "Id = Int64.Type, Arrive = date, Leave = nullable date",
                    "{1, #date(2025, 1, 10), #date(2025, 1, 12)}, {2, #date(2025, 2, 10), #date(2025, 2, 20)}, \
                     {3, #date(2025, 2, 25), #date(2025, 3, 2)}, {4, #date(2025, 12, 30), #date(2026, 1, 2)}, \
                     {5, #date(2025, 3, 5), null}",
                ),
            ),
            ("Cat", table("Name = text", "{\"Bikes\"}, {\"Hats\"}")),
            // The third product has no name, the fourth a category that Cat does not have.
            (
                "Prod",
                table(
                    "Id = Int64.Type, Name = nullable text, Cat = text",
                    "{1, \"Road\", \"Bikes\"}, {2, \"Cap\", \"Hats\"}, {3, null, \"Hats\"}, {4, \"Loose\", \"Lost\"}",
                ),
            ),
            // The third row has no product; products 3 and 4 have no row here.
            (
                "Info",
                table(
                    "Id = Int64.Type, Grade = text",
                    "{1, \"A\"}, {2, \"B\"}, {5, \"C\"}",
                ),
            ),
            // Product 9 does not exist.
            (
                "Sales",
                table(
                    "Day = date, Prod = Int64.Type, Qty = Int64.Type, Amount = Currency.Type",
                    "{#date(2024, 2, 5), 1, 1, 10}, {#date(2024, 5, 6), 2, 2, 20}, {#date(2024, 9, 7), 3, 3, 30}, \
                     {#date(2025, 2, 8), 4, 4, 40}, {#date(2025, 6, 9), 9, 5, 50}, {#date(2025, 8, 10), 1, 6, 60}, \
                     {#date(2025, 11, 11), 3, 7, 70}",
                ),
            ),
            // A respondent of two panels, asked by web and by phone.
            ("Resp", table("Id = Int64.Type", "{1}, {2}, {3}")),
            (
                "Answers",
                table(
                    "Resp = Int64.Type, Channel = text",
                    "{1, \"web\"}, {1, \"phone\"}, {2, \"web\"}, {3, \"phone\"}",
                ),
            ),
            (
                "Panel",
                table("Id = Int64.Type, Label = text", "{10, \"P0\"}, {11, \"P1\"}"),
            ),
            (
                "Bridge",
                table(
                    "Resp = Int64.Type, Panel = Int64.Type",
                    "{1, 10}, {1, 11}, {2, 10}, {3, 11}",
                ),
            ),
            // Two products of 5 x 10^14 each fit a fixed decimal number, their sum does not.
            (
                "Big",
                table(
                    "Id = Int64.Type, Whole = Int64.Type, Cur = Currency.Type",
                    "{1, 1000000, 500000000}, {2, 1000000, 500000000}",
                ),
            ),
            (
                "Moments",
                table(
                    "Id = Int64.Type, At = datetime",
                    "{1, #datetime(2025, 1, 1, 13, 59, 59.7)}",
                ),
            ),
            ("Nums", table("N = Int64.Type", "{1}, {1}, {2}, {3}, {4}, {5}")),
            (
                "Prices",
                table("Item = Int64.Type, Price = number", &prices.join(", ")),
            ),
            (
                "Mixed",
                table(
                    "Id = Int64.Type, Cur = Currency.Type, Whole = Int64.Type",
                    "{1, 1.25, 2}, {2, 2.5, 1}, {3, 3, 1}",
                ),
            ),
            // Seen under the role only: security goes both ways between RSales and RProd, and the
            // product of the one sale seen has no row in RInfo, its one-to-one partner.
            ("RInfo", table("Id = Int64.Type, Grade = text", "{2, \"B\"}")),
            ("RCat", table("Name = text", "{\"Bikes\"}, {\"Hats\"}")),
            (
                "RProd",
                table(
                    "Id = Int64.Type, Name = text, Cat = text",
                    "{1, \"Road\", \"Bikes\"}, {2, \"Cap\", \"Hats\"}, {4, \"Loose\", \"Lost\"}",
                ),
            ),
            (
                "RSales",
                table(
                    "Prod = Int64.Type, Shop = text, Qty = Int64.Type",
                    "{4, \"North\", 4}, {1, \"South\", 8}",
                ),
            ),
            (
                "Bars",
                table(
                    "Item = text, Parent = nullable text, Even = Int64.Type, Uneven = Int64.Type, Town = text",
                    "{\"One\", null, 30000, 25100, \"Paris\"}, {\"Two\", \"One\", 20000, 20000, \"Madrid\"}, \
                     {\"Three\", \"One\", 10000, 10000, \"Vienna\"}",
                ),
            ),
            ("Ask", table("Id = text", &super::questions::role_ids())),
            ("Ledger", ledger(300_000)),
        ],
        links: vec![
            ("Cal[Year]", "Years[Year]", json!({})),
            (
                "DayNote[Day]",
                "Cal[Day]",
                json!({"from_cardinality": "one", "cross_filter": "both"}),
            ),
            ("Stays[Arrive]", "Cal[Day]", json!({})),
            ("Stays[Leave]", "Cal[Day]", json!({"active": false})),
            ("Sales[Day]", "Cal[Day]", json!({})),
            ("Sales[Prod]", "Prod[Id]", json!({})),
            ("Prod[Cat]", "Cat[Name]", json!({})),
            (
                "Info[Id]",
                "Prod[Id]",
                json!({"from_cardinality": "one", "cross_filter": "both"}),
            ),
            ("Answers[Resp]", "Resp[Id]", json!({})),
            ("Bridge[Resp]", "Resp[Id]", json!({"cross_filter": "both"})),
            ("Bridge[Panel]", "Panel[Id]", json!({})),
            ("RProd[Cat]", "RCat[Name]", json!({})),
            (
                "RInfo[Id]",
                "RProd[Id]",
                json!({"from_cardinality": "one", "cross_filter": "both"}),
            ),
            (
                "RSales[Prod]",
                "RProd[Id]",
                json!({"cross_filter": "both", "security_filtering": "both"}),
            ),
        ],
        measures: vec![
            ("Stays", "Stay count", "COUNTROWS(Stays)", "0"),
            (
                "Stays",
                "Left",
                "CALCULATE([Stay count], USERELATIONSHIP(Stays[Leave], Cal[Day]))",
                "0",
            ),
            ("Stays", "Left or 0", "[Left] + 0", "0"),
            ("Sales", "Units", "SUM(Sales[Qty])", "0"),
            ("Sales", "Units YTD", "TOTALYTD([Units], Cal[Day])", "0"),
            (
                "Sales",
                "First half YTD",
                "CALCULATE([Units YTD], Cal[Month] <= 6)",
                "0",
            ),
            (
                "Sales",
                "First half YTD, year before",
                "CALCULATE([First half YTD], SAMEPERIODLASTYEAR(Cal[Day]))",
                "0",
            ),
            ("Big", "Too large", "SUMX(Big, Big[Whole] * Big[Cur])", "0"),
            ("Bars", "Even value", "SUM(Bars[Even])", "#,0"),
            ("Bars", "Uneven value", "SUM(Bars[Uneven])", "#,0"),
        ],
        roles: vec![
            ("Reader", "Cal", "Cal[Month] <= 2"),
            ("Reader", "RSales", "RSales[Shop] = \"North\""),
        ],
    }
}

/// The model of the file `2-large`: enough customers and days for the count of new customers to
/// take the way that was wrong (G907).
pub fn large() -> Model {
    Model {
        name: "Large",
        tables: vec![
            (
                "Calendar",
                "Table.FromList(List.Dates(#date(2021, 1, 1), 1826, #duration(1, 0, 0, 0)), (d) => {d, \
                 Date.Year(d)}, type table [Day = date, Year = Int64.Type])"
                    .into(),
            ),
            ("Ledger", ledger(1_000_000)),
        ],
        links: vec![("Ledger[Day]", "Calendar[Day]", json!({}))],
        measures: vec![
            ("Ledger", "Lines", "COUNTROWS(Ledger)", "#,0"),
            ("Ledger", "Codes", "SUM(Ledger[Code])", "#,0"),
            (
                "Ledger",
                "New customers",
                "COUNTROWS(FILTER(VALUES(Ledger[Customer]), CALCULATE(MIN(Ledger[Day]), ALL(Calendar)) >= MIN(Calendar[Day])))",
                "#,0",
            ),
        ],
        roles: Vec::new(),
    }
}

impl Model {
    /// The commands that make the model in a new session.
    pub fn commands(&self) -> Cmds {
        let mut c = Cmds::default();
        c.c("model.new", json!({"name": self.name}));
        for (name, m) in &self.tables {
            c.c("table.import", json!({"name": name, "m": m}));
        }
        for (from, to, more) in &self.links {
            c.c(
                "relationship.add",
                crate::oracles::merged(
                    json!({"from": from, "to": to, "name": format!("{from} {to}")}),
                    more.clone(),
                ),
            );
        }
        for (table, name, expression, format) in &self.measures {
            c.c(
                "measure.add",
                json!({"table": table, "name": name, "expression": expression, "format_string": format}),
            );
        }
        let mut made: Vec<&str> = Vec::new();
        for (role, table, filter) in &self.roles {
            if !made.contains(role) {
                made.push(role);
                c.c("role.add", json!({"name": role}));
            }
            c.c(
                "role.set_filter",
                json!({"role": role, "table": table, "filter_expression": filter}),
            );
        }
        c
    }
}
