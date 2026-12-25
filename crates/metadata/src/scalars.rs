//! The plain properties of the model, its tables, columns, partitions and shared expressions kept in
//! `extra`: one cell of the object's row each, which no stored data depends on. The spellings and
//! defaults are those `build.rs` reads.
//!
//! Role: write model value

use serde_json::Value;

use crate::codes;
use crate::input::MetaValue;
use crate::spec::CodeFn;

/// How the property is stored.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// 0 or 1, with the value when absent.
    Flag(bool),
    /// An integer of 32 bits, with the value when absent.
    Int(i64),
    /// An enumeration code, with the one when absent.
    Code(CodeFn, i64),
    Text,
    /// JSON kept as text, indented as the engine stores it.
    Json,
}

pub(crate) struct Scalar {
    pub key: &'static str,
    pub col: &'static str,
    kind: Kind,
}

const fn s(key: &'static str, col: &'static str, kind: Kind) -> Scalar {
    Scalar { key, col, kind }
}

use Kind::{Code, Flag, Int, Json, Text};

/// Left out, since the stored rows depend on them: `culture`, `collation`, `defaultMode`,
/// `storageLocation`; `defaultMeasure` is a reference (`apply.rs`).
pub(crate) const MODEL: &[Scalar] = &[
    s("name", "Name", Text),
    s("defaultDataView", "DefaultDataView", Code(codes::data_view, 0)),
    s("dataAccessOptions", "DataAccessOptions", Json),
    s("forceUniqueNames", "ForceUniqueNames", Flag(false)),
    s(
        "discourageImplicitMeasures",
        "DiscourageImplicitMeasures",
        Flag(false),
    ),
    s(
        "discourageReportMeasures",
        "DiscourageReportMeasures",
        Flag(false),
    ),
    s(
        "defaultPowerBIDataSourceVersion",
        "DefaultPowerBIDataSourceVersion",
        Code(codes::power_bi_data_source_version, 0),
    ),
    s("sourceQueryCulture", "SourceQueryCulture", Text),
    s(
        "dataSourceVariablesOverrideBehavior",
        "DataSourceVariablesOverrideBehavior",
        Code(codes::data_source_variables_override, 0),
    ),
    s(
        "dataSourceDefaultMaxConnections",
        "DataSourceDefaultMaxConnections",
        Int(10),
    ),
    s(
        "discourageCompositeModels",
        "DiscourageCompositeModels",
        Flag(false),
    ),
    s("maxParallelismPerRefresh", "MaxParallelismPerRefresh", Int(-1)),
    s("maxParallelismPerQuery", "MaxParallelismPerQuery", Int(0)),
    s("disableAutoExists", "DisableAutoExists", Int(-1)),
    s(
        "disableSystemDefaultExpression",
        "DisableSystemDefaultExpression",
        Flag(false),
    ),
    s(
        "directLakeBehavior",
        "DirectLakeBehavior",
        Code(codes::direct_lake_behavior, 0),
    ),
    s(
        "valueFilterBehavior",
        "ValueFilterBehavior",
        Code(codes::value_filter_behavior, 0),
    ),
    s(
        "selectionExpressionBehavior",
        "SelectionExpressionBehavior",
        Code(codes::selection_expression_behavior, 0),
    ),
    s(
        "metadataAccessPolicy",
        "MetadataAccessPolicy",
        Code(codes::metadata_category, 0),
    ),
    s(
        "defaultDirectLakeIndexingBehavior",
        "DefaultDirectLakeIndexingBehavior",
        Code(codes::direct_lake_indexing_behavior, 0),
    ),
    s("mAttributes", "MAttributes", Text),
    s("automaticAggregationOptions", "AutomaticAggregationOptions", Json),
];

pub(crate) const TABLE: &[Scalar] = &[
    // `Time`: a date table
    s("dataCategory", "DataCategory", Text),
    s("showAsVariationsOnly", "ShowAsVariationsOnly", Flag(false)),
    s("isPrivate", "IsPrivate", Flag(false)),
    // an aggregation table's precedence (Manage aggregations)
    s("alternateSourcePrecedence", "AlternateSourcePrecedence", Int(0)),
    // Include in report refresh (the Power Query editor's per-query flag)
    s("excludeFromModelRefresh", "ExcludeFromModelRefresh", Flag(false)),
    s("sourceLineageTag", "SourceLineageTag", Text),
    s("systemManaged", "SystemManaged", Flag(false)),
    s(
        "excludeFromAutomaticAggregations",
        "ExcludeFromAutomaticAggregations",
        Flag(false),
    ),
    s(
        "directLakeIndexingBehavior",
        "DirectLakeIndexingBehavior",
        Code(codes::direct_lake_indexing_behavior, 3),
    ),
];

/// `isAvailableInMdx`, `type` and `isDataTypeInferred` come with the column's storage.
pub(crate) const COLUMN: &[Scalar] = &[
    s("isUnique", "IsUnique", Flag(false)),
    // a date table's date column
    s("isKey", "IsKey", Flag(false)),
    s("isNullable", "IsNullable", Flag(true)),
    s("alignment", "Alignment", Code(codes::alignment, 1)),
    s("tableDetailPosition", "TableDetailPosition", Int(-1)),
    // the table's row label
    s("isDefaultLabel", "IsDefaultLabel", Flag(false)),
    s("isDefaultImage", "IsDefaultImage", Flag(false)),
    s("keepUniqueRows", "KeepUniqueRows", Flag(false)),
    s("displayOrdinal", "DisplayOrdinal", Int(0)),
    s("sourceProviderType", "SourceProviderType", Text),
    // read when the column is next loaded
    s("encodingHint", "EncodingHint", Code(codes::encoding_hint, 0)),
    s("sourceLineageTag", "SourceLineageTag", Text),
];

pub(crate) const PARTITION: &[Scalar] = &[
    s("description", "Description", Text),
    s("dataView", "DataView", Code(codes::data_view, 3)),
    s(
        "retainDataTillForceCalculate",
        "RetainDataTillForceCalculate",
        Flag(false),
    ),
];

pub(crate) const EXPRESSION: &[Scalar] = &[
    s("sourceLineageTag", "SourceLineageTag", Text),
    s("remoteParameterName", "RemoteParameterName", Text),
    s("mAttributes", "MAttributes", Text),
];

impl Scalar {
    /// The cell of value `v` (`None`: the property is absent), or why it has none.
    pub(crate) fn cell(&self, v: Option<&Value>) -> Result<MetaValue, String> {
        let key = self.key;
        let v = v.filter(|v| !v.is_null());
        Ok(match (self.kind, v) {
            (Flag(d), None) => MetaValue::from(d),
            (Flag(_), Some(Value::Bool(b))) => MetaValue::from(*b),
            (Flag(_), Some(_)) => return Err(format!("{key} is not a boolean")),
            (Int(d), None) | (Code(_, d), None) => MetaValue::Integer(d),
            (Int(_), Some(v)) => MetaValue::Integer(
                v.as_i64()
                    .filter(|n| i32::try_from(*n).is_ok())
                    .ok_or_else(|| format!("{key} is not a whole number"))?,
            ),
            (Code(f, _), Some(v)) => MetaValue::Integer(
                v.as_str()
                    .and_then(|s| codes::code_of(f, s))
                    .ok_or_else(|| format!("unknown {key} value {v}"))?,
            ),
            (Text | Json, None) => MetaValue::Null,
            (Text | Json, Some(Value::String(s))) => MetaValue::Text(s.clone()),
            (Text, Some(_)) => return Err(format!("{key} is not text")),
            (Json, Some(v)) => {
                MetaValue::Text(serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string()))
            }
        })
    }
}

/// The scalar of `list` with this key.
pub(crate) fn find(list: &'static [Scalar], key: &str) -> Option<&'static Scalar> {
    list.iter().find(|s| s.key == key)
}
