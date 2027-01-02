//! The Azure Cost Management connector (Power BI Desktop's Azure Cost Management connector,
//! `AzureCostManagement.Tables(scope, scopeValue, numberOfMonths [, options])`), over the
//! Microsoft.Consumption REST API on Azure Resource Manager.
//!
//! The call is a navigation table (`Name`, `Data`, `Key`, `Kind`) of the tables Learn's connector
//! page lists for the scope's level ([`TABLES`]); each table is one `GET` of its list, its pages
//! linked by `nextLink`, its columns the item's `properties` typed as the REST reference says.
//! The date range ([`Range`]) goes to the tables that take one. It shares the Resource Graph
//! connector's HTTPS client, bounds and access token. See docs/formats/cost-management.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, NavEntry, Pred, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteType, RemoteValue, Source,
};
use bicraft_data::retry::{Retry, Throttle};
use jiff::civil::Date;
use serde_json::{Map, Value};

use crate::client::{self, COST_PRODUCT as PRODUCT, Client, Outcome};
use crate::{ENCRYPT_ENV, Settings, Token, TokenProvider, answer};

/// The M function this connector runs.
pub const FUNCTION: &str = "AzureCostManagement.Tables";

/// The one data source of the connector: credentials, sign-ins and privacy levels key it by this
/// name.
pub const SOURCE: &str = "AzureCostManagement";

/// The REST API version every request names (the Microsoft.Consumption reference's).
pub const API_VERSION: &str = "2026-06-01";

/// Most months of `numberOfMonths`.
pub const MAX_MONTHS: i64 = 120;
/// Longest billing account or billing profile id.
const MAX_ID: usize = 128;
/// Most properties of an item.
const MAX_PROPERTIES: usize = 4096;

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

fn data_source(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, message.into())
}

/// Whether a scope is a billing account or a billing profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Account,
    Profile,
}

/// The scope of a call: its Azure Resource Manager path, without a trailing `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub path: String,
    pub level: Level,
}

/// The dates the tables that take a range are read over, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub start: Date,
    pub end: Date,
}

/// One call's scope and range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub scope: Scope,
    pub range: Range,
}

/// The `scope` argument: `Enrollment Number`, `Manually Input Scope` or `Billing Profile Id`
/// (case and spaces ignored).
pub fn scope_name(text: &str) -> Option<&'static str> {
    let t: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    match t.as_str() {
        "enrollmentnumber" => Some("Enrollment Number"),
        "manuallyinputscope" => Some("Manually Input Scope"),
        "billingprofileid" => Some("Billing Profile Id"),
        _ => None,
    }
}

fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
}

/// The scope of `kind` (a [`scope_name`]) and its value.
pub fn scope(kind: &str, value: &str) -> Result<Scope, String> {
    let v = value.trim();
    let shown = || v.chars().take(80).collect::<String>();
    match scope_name(kind) {
        Some("Enrollment Number") if id_ok(v) => Ok(Scope {
            path: format!("/providers/Microsoft.Billing/billingAccounts/{v}"),
            level: Level::Account,
        }),
        Some("Enrollment Number") => Err(format!(
            "`{}` is not an enrollment number (1 to {MAX_ID} letters, digits, -, _, : or .)",
            shown()
        )),
        Some("Manually Input Scope") => {
            let bad = || {
                format!(
                    "`{}` is not a billing account or billing profile scope \
                     (/providers/Microsoft.Billing/billingAccounts/{{id}}[/billingProfiles/{{id}}])",
                    shown()
                )
            };
            let parts: Vec<&str> = v.trim_matches('/').split('/').collect();
            let eq = |i: usize, w: &str| parts.get(i).is_some_and(|p| p.eq_ignore_ascii_case(w));
            if !(eq(0, "providers") && eq(1, "Microsoft.Billing") && eq(2, "billingAccounts")) {
                return Err(bad());
            }
            match (parts.get(3), parts.len()) {
                (Some(a), 4) if id_ok(a) => Ok(Scope {
                    path: format!("/providers/Microsoft.Billing/billingAccounts/{a}"),
                    level: Level::Account,
                }),
                (Some(a), 6) if id_ok(a) && eq(4, "billingProfiles") => match parts.get(5) {
                    Some(p) if id_ok(p) => Ok(Scope {
                        path: format!("/providers/Microsoft.Billing/billingAccounts/{a}/billingProfiles/{p}"),
                        level: Level::Profile,
                    }),
                    _ => Err(bad()),
                },
                _ => Err(bad()),
            }
        }
        Some(_) => Err(
            "the Billing Profile Id scope is not supported by bicraft: a billing profile's REST path also names \
             its billing account; choose Manually Input Scope with \
             /providers/Microsoft.Billing/billingAccounts/{id}/billingProfiles/{id}"
                .into(),
        ),
        None => Err(format!(
            "the scope `{}` is not Enrollment Number, Manually Input Scope or Billing Profile Id",
            kind.chars().take(80).collect::<String>()
        )),
    }
}

/// The range of `months` (0 to [`MAX_MONTHS`]) before `today`, or of the dates when `months` is
/// 0: the current month and the `months - 1` before it, to `today`.
pub fn range(months: i64, start: Option<Date>, end: Option<Date>, today: Date) -> Result<Range, String> {
    match (months, start, end) {
        (0, Some(start), Some(end)) if start <= end => Ok(Range { start, end }),
        (0, Some(_), Some(_)) => Err("the start date is after the end date".into()),
        (0, ..) => Err("numberOfMonths 0 reads the options' startDate and endDate: give both".into()),
        (1..=MAX_MONTHS, None, None) => {
            let back = jiff::Span::new()
                .try_months(months.saturating_sub(1))
                .map_err(|e| e.to_string())?;
            let start = today
                .first_of_month()
                .checked_sub(back)
                .map_err(|e| e.to_string())?;
            Ok(Range { start, end: today })
        }
        (1..=MAX_MONTHS, ..) => Err("startDate and endDate apply when numberOfMonths is 0".into()),
        _ => Err(format!("numberOfMonths is a whole number from 0 to {MAX_MONTHS}")),
    }
}

/// A `YYYY-MM-DD` date as (year, month, day).
pub fn parse_date(text: &str) -> Option<(i32, u8, u8)> {
    let d = text.trim().parse::<Date>().ok()?;
    Some((
        i32::from(d.year()),
        u8::try_from(d.month()).ok()?,
        u8::try_from(d.day()).ok()?,
    ))
}

fn date_arg(v: &Arg) -> Result<Option<Date>, String> {
    match v {
        Arg::Null => Ok(None),
        Arg::Date { year, month, day } => {
            let (Ok(y), Ok(m), Ok(d)) = (i16::try_from(*year), i8::try_from(*month), i8::try_from(*day))
            else {
                return Err("a date is out of range".into());
            };
            Date::new(y, m, d).map(Some).map_err(|e| e.to_string())
        }
        _ => Err("must be a date".into()),
    }
}

/// The arguments of a call, the months counted back from `today`.
pub fn arguments(args: &[Arg], today: Date) -> Result<Call, ConnectError> {
    const F: &str = FUNCTION;
    if args.len() < 3 || args.len() > 4 {
        return Err(unsupported(format!(
            "{F} takes a scope, a scope value, a number of months and optionally an options record"
        )));
    }
    let text = |i: usize, what: &str| match args.get(i) {
        Some(Arg::Text(t)) => Ok(t.as_str()),
        _ => Err(unsupported(format!("{F}: the {what} must be text"))),
    };
    let kind = text(0, "scope")?;
    let value = text(1, "scope value")?;
    let scope = scope(kind, value).map_err(|m| unsupported(format!("{F}: {m}")))?;
    let months = match args.get(2) {
        Some(Arg::Number(n)) if n.fract() == 0.0 && (0.0..=MAX_MONTHS as f64).contains(n) => *n as i64,
        _ => {
            return Err(unsupported(format!(
                "{F}: the number of months must be a whole number from 0 to {MAX_MONTHS}"
            )));
        }
    };
    let (mut start, mut end) = (None, None);
    match args.get(3) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                let at = match name.as_str() {
                    "startDate" => &mut start,
                    "endDate" => &mut end,
                    _ if matches!(v, Arg::Null) => continue,
                    other => {
                        return Err(unsupported(format!(
                            "{F}: the option `{}` is not supported by bicraft (it reads startDate and endDate)",
                            other.chars().take(80).collect::<String>()
                        )));
                    }
                };
                *at = date_arg(v).map_err(|m| unsupported(format!("{F}: the option {name} {m}")))?;
            }
        }
        Some(_) => return Err(unsupported(format!("{F}: the options must be a record"))),
    }
    let range = range(months, start, end, today).map_err(|m| unsupported(format!("{F}: {m}")))?;
    Ok(Call { scope, range })
}

/// The type of a column, as the REST reference gives the property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Text,
    Number,
    Int,
    Logical,
    DateTime,
    /// An object, an array, or a property typed differently by the legacy and modern answers.
    Any,
}

/// The REST call of a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// One object, one row.
    Balances,
    Events,
    Budgets,
    Charges,
    Lots,
    /// `Shared` or `Single`.
    Recommendations(&'static str),
    Transactions,
    Details,
    Summaries,
}

/// A table of the Navigator.
#[derive(Debug, Clone, Copy)]
pub struct Table {
    /// Learn's name.
    pub name: &'static str,
    /// Listed for a billing account, a billing profile.
    pub levels: (bool, bool),
    pub call: Request,
    pub columns: &'static [(&'static str, Ty)],
}

impl Table {
    /// The navigation key: the name in lower case, letters and digits only.
    pub fn key(&self) -> String {
        self.name
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    }

    fn at(&self, level: Level) -> bool {
        match level {
            Level::Account => self.levels.0,
            Level::Profile => self.levels.1,
        }
    }

    /// The table's M columns.
    pub fn remote_columns(&self) -> Vec<RemoteColumn> {
        self.columns
            .iter()
            .map(|(name, ty)| RemoteColumn {
                name: (*name).to_string(),
                ty: match ty {
                    Ty::Text => RemoteType::Text,
                    Ty::Number => RemoteType::Double,
                    Ty::Int => RemoteType::Int64,
                    Ty::Logical => RemoteType::Logical,
                    Ty::DateTime => RemoteType::DateTime,
                    Ty::Any => RemoteType::Any,
                },
                comparable: false,
                padded_text: false,
                binary_collation: None,
            })
            .collect()
    }
}

use Ty::{Any as A, DateTime as D, Int as I, Logical as L, Number as N, Text as T};

const RESERVATION_DETAILS: &[(&str, Ty)] = &[
    ("reservationOrderId", T),
    ("reservationId", T),
    ("skuName", T),
    ("reservedHours", N),
    ("usageDate", D),
    ("usedHours", N),
    ("instanceId", T),
    ("totalReservedQuantity", N),
    ("kind", T),
    ("instanceFlexibilityGroup", T),
    ("instanceFlexibilityRatio", T),
];

const RECOMMENDATIONS: &[(&str, Ty)] = &[
    ("scope", T),
    ("subscriptionId", T),
    ("lookBackPeriod", A),
    ("resourceType", T),
    ("meterId", T),
    ("term", T),
    ("instanceFlexibilityGroup", T),
    ("instanceFlexibilityRatio", N),
    ("normalizedSize", T),
    ("recommendedQuantity", N),
    ("recommendedQuantityNormalized", N),
    ("costWithNoReservedInstances", A),
    ("totalCostWithReservedInstances", A),
    ("netSavings", A),
    ("firstUsageDate", D),
    ("totalHours", I),
    ("skuProperties", A),
];

/// The tables, in Learn's order (docs/formats/cost-management.md: those whose REST call is
/// documented).
pub const TABLES: &[Table] = &[
    Table {
        name: "Balance summary",
        levels: (true, false),
        call: Request::Balances,
        columns: &[
            ("currency", T),
            ("beginningBalance", N),
            ("endingBalance", N),
            ("newPurchases", N),
            ("adjustments", N),
            ("utilized", N),
            ("serviceOverage", N),
            ("chargesBilledSeparately", N),
            ("totalOverage", N),
            ("totalUsage", N),
            ("azureMarketplaceServiceCharges", N),
            ("billingFrequency", T),
            ("priceHidden", L),
            ("overageRefund", N),
            ("newPurchasesDetails", A),
            ("adjustmentDetails", A),
        ],
    },
    Table {
        name: "Billing events",
        levels: (false, true),
        call: Request::Events,
        columns: &[
            ("transactionDate", D),
            ("description", T),
            ("eventType", T),
            ("invoiceNumber", T),
            ("billingCurrency", T),
            ("creditCurrency", T),
            ("newCredit", A),
            ("adjustments", A),
            ("creditExpired", A),
            ("charges", A),
            ("closedBalance", A),
            ("canceledCredit", A),
            ("newCreditInBillingCurrency", A),
            ("adjustmentsInBillingCurrency", A),
            ("chargesInBillingCurrency", A),
            ("creditExpiredInBillingCurrency", A),
            ("closedBalanceInBillingCurrency", A),
            ("billingAccountId", T),
            ("billingAccountDisplayName", T),
            ("billingProfileId", T),
            ("billingProfileDisplayName", T),
            ("lotId", T),
            ("lotSource", T),
            ("isEstimatedBalance", L),
            ("reseller", A),
        ],
    },
    Table {
        name: "Budgets",
        levels: (true, true),
        call: Request::Budgets,
        columns: &[
            ("category", T),
            ("amount", N),
            ("timeGrain", T),
            ("timePeriod", A),
            ("filter", A),
            ("currentSpend", A),
            ("forecastSpend", A),
            ("notifications", A),
        ],
    },
    Table {
        name: "Charges",
        levels: (false, true),
        call: Request::Charges,
        columns: &[
            ("usageStart", D),
            ("usageEnd", D),
            ("billingPeriodId", T),
            ("currency", T),
            ("azureCharges", A),
            ("chargesBilledSeparately", A),
            ("azureMarketplaceCharges", N),
            ("marketplaceCharges", A),
            ("billingAccountId", T),
            ("billingProfileId", T),
            ("invoiceSectionId", T),
            ("customerId", T),
            ("subscriptionId", T),
            ("isInvoiced", L),
        ],
    },
    Table {
        name: "Credit lots",
        levels: (false, true),
        call: Request::Lots,
        columns: &[
            ("originalAmount", A),
            ("closedBalance", A),
            ("source", T),
            ("startDate", D),
            ("expirationDate", D),
            ("poNumber", T),
            ("purchasedDate", D),
            ("status", T),
            ("creditCurrency", T),
            ("billingCurrency", T),
            ("originalAmountInBillingCurrency", A),
            ("closedBalanceInBillingCurrency", A),
            ("reseller", A),
            ("isEstimatedBalance", L),
            ("usedAmount", A),
            ("OrganizationType", T),
        ],
    },
    Table {
        name: "RI recommendations (shared)",
        levels: (true, true),
        call: Request::Recommendations("Shared"),
        columns: RECOMMENDATIONS,
    },
    Table {
        name: "RI recommendations (single)",
        levels: (true, true),
        call: Request::Recommendations("Single"),
        columns: RECOMMENDATIONS,
    },
    Table {
        name: "RI transactions",
        levels: (true, true),
        call: Request::Transactions,
        columns: &[
            ("eventDate", D),
            ("reservationOrderId", T),
            ("description", T),
            ("eventType", T),
            ("quantity", N),
            ("amount", N),
            ("currency", T),
            ("reservationOrderName", T),
            ("purchasingEnrollment", T),
            ("purchasingSubscriptionGuid", T),
            ("purchasingSubscriptionName", T),
            ("armSkuName", T),
            ("term", T),
            ("region", T),
            ("accountName", T),
            ("accountOwnerEmail", T),
            ("departmentName", T),
            ("costCenter", T),
            ("currentEnrollment", T),
            ("billingFrequency", T),
            ("billingMonth", I),
            ("monetaryCommitment", N),
            ("overage", N),
            ("billingProfileId", T),
            ("billingProfileName", T),
            ("invoice", T),
            ("invoiceId", T),
            ("invoiceSectionId", T),
            ("invoiceSectionName", T),
        ],
    },
    Table {
        name: "RI usage details",
        levels: (true, true),
        call: Request::Details,
        columns: RESERVATION_DETAILS,
    },
    Table {
        name: "RI usage summary",
        levels: (true, true),
        call: Request::Summaries,
        columns: &[
            ("reservationOrderId", T),
            ("reservationId", T),
            ("skuName", T),
            ("reservedHours", N),
            ("usageDate", D),
            ("usedHours", N),
            ("minUtilizationPercentage", N),
            ("avgUtilizationPercentage", N),
            ("maxUtilizationPercentage", N),
            ("utilizedPercentage", N),
            ("purchasedQuantity", N),
            ("remainingQuantity", N),
            ("totalReservedQuantity", N),
            ("usedQuantity", N),
            ("kind", T),
        ],
    },
];

/// The tables listed for `level`.
pub fn tables(level: Level) -> impl Iterator<Item = &'static Table> {
    TABLES.iter().filter(move |t| t.at(level))
}

/// The first page's URL (after `base`, `scheme://host[:port]`) of `table` over `call`.
pub fn url(base: &str, call: &Call, table: &Table) -> String {
    let Range { start, end } = call.range;
    let dates = format!("startDate={start}&endDate={end}");
    let filter = |property: &str| {
        format!(
            "$filter={}",
            bicraft_env::encode::url_part(&format!(
                "properties/{property} ge {start} AND properties/{property} le {end}"
            ))
        )
    };
    let usage = || match call.scope.level {
        Level::Profile => dates.clone(),
        Level::Account => filter("usageDate"),
    };
    let (resource, query) = match table.call {
        Request::Balances => ("balances", None),
        Request::Events => ("events", Some(dates.clone())),
        Request::Budgets => ("budgets", None),
        Request::Charges => ("charges", Some(dates.clone())),
        Request::Lots => ("lots", None),
        Request::Recommendations(scope) => (
            "reservationRecommendations",
            Some(format!(
                "$filter={}",
                bicraft_env::encode::url_part(&format!("properties/scope eq '{scope}'"))
            )),
        ),
        Request::Transactions => ("reservationTransactions", Some(filter("eventDate"))),
        Request::Details => ("reservationDetails", Some(usage())),
        Request::Summaries => ("reservationSummaries", Some(format!("grain=daily&{}", usage()))),
    };
    let mut u = format!(
        "{base}{}/providers/Microsoft.Consumption/{resource}?api-version={API_VERSION}",
        call.scope.path
    );
    if let Some(q) = query {
        u.push('&');
        u.push_str(&q);
    }
    u
}

/// One page of a list: its items' `properties`, and the next page's link.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub items: Vec<Map<String, Value>>,
    pub next_link: Option<String>,
}

/// One page: `{"value": [items], "nextLink": …}`, or with `single` one item (an object), at most
/// `max_rows` items (more is an error saying `more than`). An empty body (HTTP 204) has no item.
pub fn read_page(data: &[u8], single: bool, max_rows: usize) -> Result<Page, String> {
    if data.iter().all(u8::is_ascii_whitespace) {
        return Ok(Page::default());
    }
    let mut o = match serde_json::from_slice::<Value>(data) {
        Ok(Value::Object(o)) => o,
        Ok(_) => return Err("the answer is not a JSON object".into()),
        Err(e) => return Err(format!("the answer is not JSON: {e}")),
    };
    // (an answer that began well may still hold an error, beside its items or in place of one)
    let sound = |o: &Map<String, Value>| match o.get("error") {
        None | Some(Value::Null) => Ok(()),
        Some(e) => Err(format!(
            "the service put an error in its answer: {}",
            answer::error_text(e)
        )),
    };
    sound(&o)?;
    let props = |item: Value| -> Result<Map<String, Value>, String> {
        let Value::Object(mut item) = item else {
            return Err("an item is not an object".into());
        };
        sound(&item)?;
        match item.remove("properties") {
            Some(Value::Object(p)) if p.len() <= MAX_PROPERTIES => Ok(p),
            Some(Value::Object(_)) => Err(format!("an item has more than {MAX_PROPERTIES} properties")),
            None | Some(Value::Null) => Ok(Map::new()),
            Some(_) => Err("an item's `properties` is not an object".into()),
        }
    };
    if single {
        if max_rows == 0 {
            return Err("more than 0 rows".into());
        }
        return Ok(Page {
            items: vec![props(Value::Object(o))?],
            next_link: None,
        });
    }
    let next_link = match o.remove("nextLink") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.is_empty() => None,
        Some(Value::String(t)) => Some(t),
        Some(_) => return Err("`nextLink` is not text".into()),
    };
    let items = match o.remove("value") {
        Some(Value::Array(v)) => v,
        None | Some(Value::Null) => Vec::new(),
        Some(_) => return Err("`value` is not an array".into()),
    };
    if items.len() > max_rows {
        return Err(format!("more than {max_rows} rows"));
    }
    Ok(Page {
        items: items.into_iter().map(props).collect::<Result<_, _>>()?,
        next_link,
    })
}

/// A property's value as a cell of a column of type `ty`.
pub fn cell(v: Value, ty: Ty) -> Result<RemoteValue, String> {
    let bad = |v: &Value| {
        format!(
            "unexpected value `{}` for a {ty:?} column",
            v.to_string().chars().take(80).collect::<String>()
        )
    };
    Ok(match (ty, v) {
        (_, Value::Null) => RemoteValue::Null,
        (Ty::Text, Value::String(s)) => RemoteValue::Text(s),
        (Ty::Text, v @ (Value::Number(_) | Value::Bool(_))) => RemoteValue::Text(v.to_string()),
        (Ty::Number, Value::Number(n)) => match n.as_f64() {
            Some(x) => RemoteValue::Double(x),
            None => return Err(bad(&Value::Number(n))),
        },
        (Ty::Number, Value::String(s)) => match s.trim().parse::<f64>() {
            Ok(x) if x.is_finite() => RemoteValue::Double(x),
            _ => return Err(bad(&Value::String(s))),
        },
        (Ty::Int, Value::Number(n)) => match n.as_i64() {
            Some(i) => RemoteValue::Int(i),
            None => return Err(bad(&Value::Number(n))),
        },
        (Ty::Int, Value::String(s)) => match s.trim().parse::<i64>() {
            Ok(i) => RemoteValue::Int(i),
            Err(_) => return Err(bad(&Value::String(s))),
        },
        (Ty::Logical, Value::Bool(b)) => RemoteValue::Logical(b),
        (Ty::DateTime, Value::String(s)) => match answer::iso_date(&s).or_else(|| {
            let d = s.trim().parse::<Date>().ok()?;
            Some(RemoteValue::DateTime {
                year: i32::from(d.year()),
                month: u8::try_from(d.month()).ok()?,
                day: u8::try_from(d.day()).ok()?,
                millis: 0,
            })
        }) {
            Some(d) => d,
            None => return Err(bad(&Value::String(s))),
        },
        (Ty::Any, v) => answer::value(v)?,
        (_, v) => return Err(bad(&v)),
    })
}

/// An item's row: one cell per column of `table`.
pub fn row(mut props: Map<String, Value>, table: &Table) -> Result<Vec<RemoteValue>, String> {
    table
        .columns
        .iter()
        .map(|(name, ty)| {
            cell(props.remove(*name).unwrap_or(Value::Null), *ty).map_err(|m| format!("column {name}: {m}"))
        })
        .collect()
}

/// The connector.
pub struct CostManagementConnector {
    token: TokenProvider,
    settings: Settings,
}

impl CostManagementConnector {
    pub fn new(token: TokenProvider, settings: Settings) -> Self {
        Self { token, settings }
    }
}

/// Today's date on UTC's clock.
pub fn today() -> Date {
    jiff::tz::TimeZone::UTC.to_datetime(jiff::Timestamp::now()).date()
}

impl Connector for CostManagementConnector {
    fn name(&self) -> &'static str {
        "costmanagement"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if !self.handles(function) {
            return Err(unsupported(format!(
                "`{function}` is not an Azure Cost Management function"
            )));
        }
        let call = arguments(args, today())?;
        let e =
            crate::endpoint(&self.settings.endpoint).map_err(|m| unsupported(format!("{function}: {m}")))?;
        if !e.tls && self.settings.encrypt {
            return Err(unsupported(format!(
                "{function}: `{}` is plain HTTP; Azure Resource Manager is reached over HTTPS (set {ENCRYPT_ENV}=0 \
                 for a local test server)",
                e.base()
            )));
        }
        let s = &self.settings;
        Ok(Box::new(Tables {
            client: Client::new(&e, s).named(PRODUCT),
            base: e.base(),
            token: Arc::clone(&self.token),
            call,
            max_pages: s.max_pages,
            max_page_bytes: s.max_page_bytes,
            retry: Retry {
                max_retries: s.max_retries,
                max_wait: s.max_throttle_wait,
                max_total: s.max_throttle_wait.saturating_mul(s.max_retries),
                ..Retry::default()
            },
            read: HashMap::new(),
        }))
    }
}

/// One `AzureCostManagement.Tables` call.
struct Tables {
    client: Client,
    /// `scheme://host[:port]` of the endpoint: every `nextLink` stays on it.
    base: String,
    token: TokenProvider,
    call: Call,
    max_pages: usize,
    max_page_bytes: u64,
    retry: Retry,
    /// The tables read whole, by name.
    read: HashMap<&'static str, RemoteRows>,
}

fn limit_rows(max: usize) -> ConnectError {
    client::limit(format!("{PRODUCT}: more than {max} rows"))
}

impl Tables {
    fn table(&self, path: &[String]) -> Result<&'static Table, ConnectError> {
        let found = match path {
            [name] => tables(self.call.scope.level).find(|t| t.name == name.as_str()),
            _ => None,
        };
        found.ok_or_else(|| {
            data_source(format!(
                "{PRODUCT}: no table `{}` for this scope",
                path.join("/").chars().take(80).collect::<String>()
            ))
        })
    }

    /// The rows of `table`, its pages read until `enough` rows (`None`: all) or the last page.
    fn rows(
        &self,
        table: &Table,
        enough: Option<usize>,
        max_rows: usize,
    ) -> Result<RemoteRows, ConnectError> {
        let token: Token = (self.token)().map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, m))?;
        let mut throttle = Throttle::new(self.retry);
        let mut next = Some(url(&self.base, &self.call, table));
        let mut seen: Vec<String> = Vec::new();
        let mut rows: Vec<Vec<RemoteValue>> = Vec::new();
        let single = table.call == Request::Balances;
        for _ in 0..self.max_pages {
            let Some(u) = next.take() else {
                return Ok(RemoteRows {
                    columns: table.remote_columns(),
                    rows,
                });
            };
            let bytes = loop {
                match self.client.get(&token, &u, self.max_page_bytes)? {
                    Outcome::Done(b) => break b,
                    Outcome::Throttled { wait, error } => {
                        if !throttle.wait(wait) {
                            return Err(error);
                        }
                    }
                }
            };
            let left = max_rows.saturating_sub(rows.len());
            let page = read_page(&bytes, single, left).map_err(|m| {
                if m.starts_with("more than") {
                    limit_rows(max_rows)
                } else {
                    client::net(format!("{PRODUCT}: {m}"))
                }
            })?;
            for item in page.items {
                rows.push(
                    row(item, table).map_err(|m| data_source(format!("{PRODUCT}: {}: {m}", table.name)))?,
                );
            }
            if enough.is_some_and(|n| rows.len() >= n) {
                next = None;
                continue;
            }
            seen.push(u);
            if let Some(link) = page.next_link {
                let on_base = link
                    .strip_prefix(self.base.as_str())
                    .is_some_and(|rest| rest.starts_with('/'));
                if !on_base {
                    return Err(client::net(format!(
                        "{PRODUCT}: the service linked a page outside {}",
                        self.base
                    )));
                }
                if seen.contains(&link) {
                    return Err(client::net(format!(
                        "{PRODUCT}: the service linked the same page twice"
                    )));
                }
                next = Some(link);
            }
        }
        if next.is_none() {
            return Ok(RemoteRows {
                columns: table.remote_columns(),
                rows,
            });
        }
        Err(client::limit(format!(
            "{PRODUCT}: the answer has more than {} pages",
            self.max_pages
        )))
    }
}

/// `rows` with `q`'s limit and columns.
fn select(rows: &RemoteRows, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let n = q.limit.map_or(rows.rows.len(), |l| {
        usize::try_from(l).unwrap_or(usize::MAX).min(rows.rows.len())
    });
    if n > max_rows {
        return Err(limit_rows(max_rows));
    }
    let at: Vec<usize> = match &q.columns {
        None => (0..rows.columns.len()).collect(),
        Some(names) => names
            .iter()
            .map(|c| {
                rows.columns
                    .iter()
                    .position(|x| x.name == *c)
                    .ok_or_else(|| data_source(format!("{PRODUCT}: no column `{c}`")))
            })
            .collect::<Result<_, _>>()?,
    };
    Ok(RemoteRows {
        columns: at.iter().filter_map(|&i| rows.columns.get(i).cloned()).collect(),
        rows: rows
            .rows
            .iter()
            .take(n)
            .map(|r| {
                at.iter()
                    .map(|&i| r.get(i).cloned().unwrap_or(RemoteValue::Null))
                    .collect()
            })
            .collect(),
    })
}

impl Source for Tables {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        _: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        if !path.is_empty() {
            return Ok(None);
        }
        Ok(tables(self.call.scope.level).find(|t| t.name == name).map(entry))
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if !path.is_empty() {
            return Err(unsupported(format!("{PRODUCT}: a table has no children")));
        }
        Ok(tables(self.call.scope.level).map(entry).collect())
    }

    fn fields(&self, _: &[String]) -> &'static [&'static str] {
        &["Key"]
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(self.table(path)?.remote_columns())
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.group.is_some() || !q.joins.is_empty() || !q.sort.is_empty() || !q.filter.is_empty() {
            return Err(unsupported(format!(
                "{PRODUCT}: bicraft sends no filter, grouping, join or sort to Azure Cost Management"
            )));
        }
        let table = self.table(&q.table)?;
        if let Some(r) = self.read.get(table.name) {
            return select(r, q, max_rows);
        }
        let enough = q.limit.map(|l| usize::try_from(l).unwrap_or(usize::MAX));
        if enough == Some(0) {
            return select(
                &RemoteRows {
                    columns: table.remote_columns(),
                    rows: Vec::new(),
                },
                q,
                max_rows,
            );
        }
        let rows = self.rows(table, enough, max_rows)?;
        let out = select(&rows, q, max_rows);
        if enough.is_none() {
            self.read.insert(table.name, rows);
        }
        out
    }

    fn folds_filter(&self, _: &Pred) -> bool {
        false
    }
}

fn entry(t: &Table) -> NavEntry {
    NavEntry {
        name: t.name.to_string(),
        kind: "Table".into(),
        leaf: true,
        fields: vec![("Key".into(), t.key())],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_inside_an_answer_is_one() {
        for (body, single) in [
            (
                r#"{"value":[{"properties":{}}],"error":{"code":"Busy","message":"lost"}}"#,
                false,
            ),
            (
                r#"{"value":[{"properties":{}},{"error":{"code":"Busy","message":"lost"}}]}"#,
                false,
            ),
            (r#"{"error":{"code":"Busy","message":"lost"}}"#, true),
        ] {
            let e = read_page(body.as_bytes(), single, 10).unwrap_err();
            assert!(e.contains("Busy: lost"), "{body}: {e}");
        }
        assert!(read_page(br#"{"value":[{"properties":{}}],"error":null}"#, false, 10).is_ok());
    }

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    #[test]
    fn scopes() {
        let s = scope("enrollment number", " 1234567 ").unwrap();
        assert_eq!(s.path, "/providers/Microsoft.Billing/billingAccounts/1234567");
        assert_eq!(s.level, Level::Account);
        let p = scope(
            "Manually Input Scope",
            "providers/microsoft.billing/BILLINGACCOUNTS/ab:cd_2019-05-31/billingProfiles/XY-Z/",
        )
        .unwrap();
        assert_eq!(
            p.path,
            "/providers/Microsoft.Billing/billingAccounts/ab:cd_2019-05-31/billingProfiles/XY-Z"
        );
        assert_eq!(p.level, Level::Profile);
        for (k, v) in [
            ("Enrollment Number", "12/34"),
            ("Enrollment Number", ""),
            ("Manually Input Scope", "/subscriptions/abc"),
            (
                "Manually Input Scope",
                "/providers/Microsoft.Billing/billingAccounts/a/invoiceSections/b",
            ),
            (
                "Manually Input Scope",
                "/providers/Microsoft.Billing/billingAccounts/a b",
            ),
            (
                "Manually Input Scope",
                "/providers/Microsoft.Billing/billingAccounts/a?x=1",
            ),
            ("Billing Profile Id", "abc"),
            ("Subscription", "abc"),
        ] {
            assert!(scope(k, v).is_err(), "{k} {v}");
        }
    }

    #[test]
    fn ranges() {
        let today = d(2026, 3, 17);
        let r = range(3, None, None, today).unwrap();
        assert_eq!((r.start, r.end), (d(2026, 1, 1), today));
        assert_eq!(range(1, None, None, today).unwrap().start, d(2026, 3, 1));
        let r = range(0, Some(d(2025, 12, 1)), Some(d(2025, 12, 20)), today).unwrap();
        assert_eq!(r.start, d(2025, 12, 1));
        assert!(range(0, Some(d(2025, 12, 2)), Some(d(2025, 12, 1)), today).is_err());
        assert!(range(0, None, Some(d(2025, 12, 1)), today).is_err());
        assert!(range(2, Some(d(2025, 12, 1)), Some(d(2025, 12, 2)), today).is_err());
        assert!(range(MAX_MONTHS + 1, None, None, today).is_err());
        assert!(range(MAX_MONTHS, None, None, today).is_ok());
    }

    #[test]
    fn checked_arguments() {
        let t = |s: &str| Arg::Text(s.into());
        let today = d(2026, 3, 17);
        let c = arguments(&[t("Enrollment Number"), t("100"), Arg::Number(2.0)], today).unwrap();
        assert_eq!(c.range.start, d(2026, 2, 1));
        let dates = Arg::Record(vec![
            (
                "startDate".into(),
                Arg::Date {
                    year: 2026,
                    month: 1,
                    day: 5,
                },
            ),
            (
                "endDate".into(),
                Arg::Date {
                    year: 2026,
                    month: 1,
                    day: 9,
                },
            ),
        ]);
        let c = arguments(
            &[t("Enrollment Number"), t("100"), Arg::Number(0.0), dates],
            today,
        )
        .unwrap();
        assert_eq!((c.range.start, c.range.end), (d(2026, 1, 5), d(2026, 1, 9)));
        for bad in [
            vec![t("Enrollment Number"), t("100")],
            vec![t("Enrollment Number"), t("100"), Arg::Number(1.5)],
            vec![t("Enrollment Number"), t("100"), Arg::Number(-1.0)],
            vec![t("Enrollment Number"), t("100"), t("3")],
            vec![t("Enrollment Number"), Arg::Number(100.0), Arg::Number(3.0)],
            vec![
                t("Enrollment Number"),
                t("100"),
                Arg::Number(3.0),
                Arg::Record(vec![("startBillingDataWindow".into(), t("-9"))]),
            ],
            vec![
                t("Enrollment Number"),
                t("100"),
                Arg::Number(0.0),
                Arg::Record(vec![("startDate".into(), t("2026-01-01"))]),
            ],
            vec![
                t("Enrollment Number"),
                t("100"),
                Arg::Number(3.0),
                Arg::Number(1.0),
            ],
        ] {
            assert!(arguments(&bad, today).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn keys_and_levels() {
        let keys: Vec<String> = TABLES.iter().map(Table::key).collect();
        assert!(keys.contains(&"riusagedetails".to_string()));
        assert!(keys.contains(&"rirecommendationsshared".to_string()));
        let account: Vec<&str> = tables(Level::Account).map(|t| t.name).collect();
        let profile: Vec<&str> = tables(Level::Profile).map(|t| t.name).collect();
        assert!(account.contains(&"Balance summary") && !profile.contains(&"Balance summary"));
        assert!(profile.contains(&"Charges") && !account.contains(&"Charges"));
    }

    #[test]
    fn urls_carry_the_range_where_it_applies() {
        let call = Call {
            scope: scope("Enrollment Number", "100").unwrap(),
            range: Range {
                start: d(2026, 1, 1),
                end: d(2026, 3, 17),
            },
        };
        let by = |name: &str| TABLES.iter().find(|t| t.name == name).unwrap();
        let u = url("https://h", &call, by("RI transactions"));
        assert!(u.starts_with(
            "https://h/providers/Microsoft.Billing/billingAccounts/100/providers/Microsoft.Consumption/reservationTransactions?api-version=2026-06-01&$filter="
        ));
        assert!(u.ends_with(
            "properties%2FeventDate%20ge%202026-01-01%20AND%20properties%2FeventDate%20le%202026-03-17"
        ));
        assert!(!url("https://h", &call, by("Budgets")).contains("2026-01-01"));
        let profile = Call {
            scope: scope(
                "Manually Input Scope",
                "/providers/Microsoft.Billing/billingAccounts/a/billingProfiles/b",
            )
            .unwrap(),
            ..call
        };
        assert!(
            url("https://h", &profile, by("RI usage summary"))
                .ends_with("grain=daily&startDate=2026-01-01&endDate=2026-03-17")
        );
    }

    #[test]
    fn cells_follow_the_column_types() {
        assert_eq!(
            cell(Value::from("2026-01-02"), Ty::DateTime).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 2,
                millis: 0
            }
        );
        assert_eq!(
            cell(Value::from("1.5"), Ty::Number).unwrap(),
            RemoteValue::Double(1.5)
        );
        assert_eq!(
            cell(Value::from(7), Ty::Text).unwrap(),
            RemoteValue::Text("7".into())
        );
        assert!(cell(Value::from("x"), Ty::Number).is_err());
        assert!(cell(Value::from(true), Ty::DateTime).is_err());
        assert!(cell(serde_json::json!({"a": 1}), Ty::Text).is_err());
    }
}
