//! The columns of the `INFO.*` functions BIcraft knows, in order, with their types: what the
//! validator resolves `[Column]` against in a row context over them, and what the engine's
//! evaluator returns (`crates/engine/src/preview_eval_info.rs`). From Microsoft's DAX reference,
//! each function's page; `docs/formats/dax-functions.md`, "INFO functions".

/// The type of an INFO column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoType {
    Int,
    Str,
    Bool,
    Time,
}

use InfoType::{Bool, Int, Str, Time};

/// `INFO.TABLES` (TMSCHEMA_TABLES).
pub const TABLES: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Name", Str),
    ("DataCategory", Str),
    ("Description", Str),
    ("IsHidden", Bool),
    ("TableStorageID", Int),
    ("ModifiedTime", Time),
    ("StructureModifiedTime", Time),
    ("SystemFlags", Int),
    ("ShowAsVariationsOnly", Bool),
    ("IsPrivate", Bool),
    ("DefaultDetailRowsDefinitionID", Int),
    ("AlternateSourcePrecedence", Int),
    ("RefreshPolicyID", Int),
    ("CalculationGroupID", Int),
    ("ExcludeFromModelRefresh", Bool),
    ("LineageTag", Str),
    ("SourceLineageTag", Str),
    ("SystemManaged", Bool),
];

/// `INFO.PARTITIONS` (TMSCHEMA_PARTITIONS).
pub const PARTITIONS: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("TableID", Int),
    ("Name", Str),
    ("Description", Str),
    ("DataSourceID", Int),
    ("QueryDefinition", Str),
    ("State", Int),
    ("Type", Int),
    ("PartitionStorageID", Int),
    ("Mode", Int),
    ("DataView", Int),
    ("ModifiedTime", Time),
    ("RefreshedTime", Time),
    ("SystemFlags", Int),
    ("ErrorMessage", Str),
    ("RetainDataTillForceCalculate", Bool),
    ("RangeStart", Str),
    ("RangeEnd", Str),
    ("RangeGranularity", Int),
    ("RefreshBookmark", Str),
    ("QueryGroupID", Int),
    ("ExpressionSourceID", Int),
    ("MAttributes", Str),
];

/// `INFO.MODEL` (TMSCHEMA_MODEL).
pub const MODEL: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("Name", Str),
    ("Description", Str),
    ("StorageLocation", Int),
    ("DefaultMode", Int),
    ("DefaultDataView", Int),
    ("Culture", Str),
    ("Collation", Str),
    ("ModifiedTime", Time),
    ("StructureModifiedTime", Time),
    ("Version", Int),
    ("DataAccessOptions", Str),
    ("DefaultMeasureID", Int),
    ("DefaultPowerBIDataSourceVersion", Int),
    ("ForceUniqueNames", Bool),
    ("DiscourageImplicitMeasures", Bool),
    ("DataSourceVariablesOverrideBehavior", Int),
    ("DataSourceDefaultMaxConnections", Int),
    ("SourceQueryCulture", Str),
    ("MAttributes", Str),
    ("DiscourageCompositeModels", Bool),
    ("AutomaticAggregationOptions", Str),
    ("DisableAutoExists", Int),
    ("VersionMarker", Str),
];

/// `INFO.COLUMNS` (TMSCHEMA_COLUMNS).
pub const COLUMNS: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("TableID", Int),
    ("ExplicitName", Str),
    ("InferredName", Str),
    ("ExplicitDataType", Int),
    ("InferredDataType", Int),
    ("DataCategory", Str),
    ("Description", Str),
    ("IsHidden", Bool),
    ("State", Int),
    ("IsUnique", Bool),
    ("IsKey", Bool),
    ("IsNullable", Bool),
    ("Alignment", Int),
    ("TableDetailPosition", Int),
    ("IsDefaultLabel", Bool),
    ("IsDefaultImage", Bool),
    ("SummarizeBy", Int),
    ("ColumnStorageID", Int),
    ("Type", Int),
    ("SourceColumn", Str),
    ("ColumnOriginID", Int),
    ("Expression", Str),
    ("FormatString", Str),
    ("IsAvailableInMDX", Bool),
    ("SortByColumnID", Int),
    ("AttributeHierarchyID", Int),
    ("ModifiedTime", Time),
    ("StructureModifiedTime", Time),
    ("RefreshedTime", Time),
    ("SystemFlags", Int),
    ("KeepUniqueRows", Bool),
    ("DisplayOrdinal", Int),
    ("ErrorMessage", Str),
    ("SourceProviderType", Str),
    ("DisplayFolder", Str),
    ("EncodingHint", Int),
    ("RelatedColumnDetailsID", Int),
    ("AlternateOfID", Int),
    ("LineageTag", Str),
    ("SourceLineageTag", Str),
];

/// `INFO.MEASURES` (TMSCHEMA_MEASURES).
pub const MEASURES: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("TableID", Int),
    ("Name", Str),
    ("Description", Str),
    ("DataType", Int),
    ("Expression", Str),
    ("FormatString", Str),
    ("IsHidden", Bool),
    ("State", Int),
    ("ModifiedTime", Time),
    ("StructureModifiedTime", Time),
    ("KPIID", Int),
    ("IsSimpleMeasure", Bool),
    ("ErrorMessage", Str),
    ("DisplayFolder", Str),
    ("DetailRowsDefinitionID", Int),
    ("DataCategory", Str),
    ("LineageTag", Str),
    ("SourceLineageTag", Str),
];

/// `INFO.RELATIONSHIPS` (TMSCHEMA_RELATIONSHIPS).
pub const RELATIONSHIPS: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Name", Str),
    ("IsActive", Bool),
    ("Type", Int),
    ("CrossFilteringBehavior", Int),
    ("JoinOnDateBehavior", Int),
    ("RelyOnReferentialIntegrity", Bool),
    ("FromTableID", Int),
    ("FromColumnID", Int),
    ("FromCardinality", Int),
    ("ToTableID", Int),
    ("ToColumnID", Int),
    ("ToCardinality", Int),
    ("State", Int),
    ("RelationshipStorageID", Int),
    ("RelationshipStorage2ID", Int),
    ("ModifiedTime", Time),
    ("RefreshedTime", Time),
    ("SecurityFilteringBehavior", Int),
];

/// `INFO.VIEW.TABLES`.
pub const VIEW_TABLES: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("Name", Str),
    ("Model", Str),
    ("DataCategory", Str),
    ("Description", Str),
    ("IsHidden", Bool),
    ("StorageMode", Str),
    ("TableStorage", Str),
    ("Expression", Str),
    ("ShowAsVariationOnly", Bool),
    ("IsPrivate", Bool),
    ("CalculationGroupPrecedence", Int),
    ("LineageTag", Str),
    ("ExtendedProperties", Str),
];

/// `INFO.VIEW.COLUMNS`.
pub const VIEW_COLUMNS: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("Name", Str),
    ("Table", Str),
    ("DataType", Str),
    ("DataCategory", Str),
    ("Description", Str),
    ("IsHidden", Bool),
    ("IsUnique", Bool),
    ("IsKey", Bool),
    ("IsNullable", Bool),
    ("Alignment", Str),
    ("SummarizeBy", Str),
    ("ColumnStorage", Str),
    ("Type", Str),
    ("SourceColumn", Str),
    ("Expression", Str),
    ("FormatString", Str),
    ("IsAvailableInMDX", Bool),
    ("SortByColumn", Str),
    ("GroupingBehavior", Str),
    ("SourceProviderType", Str),
    ("DisplayFolder", Str),
    ("AlternateOf", Str),
    ("LineageTag", Str),
    ("StringIndexingBehavior", Str),
    ("FullTextIndexingBehavior", Str),
    ("ExtendedProperties", Str),
    ("GroupByColumns", Str),
];

/// `INFO.VIEW.MEASURES`.
pub const VIEW_MEASURES: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("Name", Str),
    ("Table", Str),
    ("Description", Str),
    ("DataType", Str),
    ("Expression", Str),
    ("FormatString", Str),
    ("IsHidden", Bool),
    ("State", Str),
    ("KPIID", Int),
    ("IsSimpleMeasure", Bool),
    ("DisplayFolder", Str),
    ("DetailRowsDefinition", Str),
    ("DataCategory", Str),
    ("FormatStringDefinition", Str),
    ("LineageTag", Str),
    ("ExtendedProperties", Str),
];

/// `INFO.VIEW.RELATIONSHIPS`.
pub const VIEW_RELATIONSHIPS: &[(&str, InfoType)] = &[
    ("ID", Int),
    ("Name", Str),
    ("Relationship", Str),
    ("Model", Str),
    ("IsActive", Bool),
    ("CrossFilteringBehavior", Str),
    ("RelyOnReferentialIntegrity", Bool),
    ("FromTable", Str),
    ("FromColumn", Str),
    ("FromCardinality", Str),
    ("ToTable", Str),
    ("ToColumn", Str),
    ("ToCardinality", Str),
    ("State", Str),
    ("SecurityFilteringBehavior", Str),
    ("ExtendedProperties", Str),
];

/// The columns of an INFO function, with their types.
type Columns = &'static [(&'static str, InfoType)];

// The objects of the model other than tables, columns, measures, partitions and relationships
// (`crates/engine/src/preview_eval_metadata.rs`). A page that gives a column's data type is followed
// (a code is then a name where it says text); the others tell what a column holds, and an
// identifier or a code is a whole number, as in the rowsets of [MS-SSAS-T].

/// `INFO.ALTERNATEOFDEFINITIONS`.
const ALTERNATEOFDEFINITIONS: Columns = &[
    ("ID", Int),
    ("ColumnID", Int),
    ("BaseColumnID", Int),
    ("BaseTableID", Int),
    ("Summarization", Int),
];

/// `INFO.ANNOTATIONS`.
const ANNOTATIONS: Columns = &[
    ("ID", Int),
    ("ObjectID", Int),
    ("ObjectType", Int),
    ("Name", Str),
    ("Value", Str),
    ("ModifiedTime", Time),
];

/// `INFO.CALCULATIONGROUPS`.
const CALCULATIONGROUPS: Columns = &[
    ("ID", Int),
    ("TableID", Int),
    ("Description", Str),
    ("ModifiedTime", Time),
    ("Precedence", Int),
];

/// `INFO.CALCULATIONITEMS`.
const CALCULATIONITEMS: Columns = &[
    ("ID", Int),
    ("CalculationGroupID", Int),
    ("FormatStringDefinition", Str),
    ("Name", Str),
    ("Description", Str),
    ("ModifiedTime", Time),
    ("State", Str),
    ("ErrorMessage", Str),
    ("Expression", Str),
    ("Ordinal", Int),
];

/// `INFO.CALENDARCOLUMNGROUPS`.
const CALENDARCOLUMNGROUPS: Columns = &[
    ("ID", Int),
    ("CalendarID", Int),
    ("TimeUnit", Int),
    ("ModifiedTime", Time),
];

/// `INFO.CALENDARCOLUMNREFERENCES`.
const CALENDARCOLUMNREFERENCES: Columns = &[
    ("ID", Int),
    ("CalendarColumnGroupID", Int),
    ("ColumnID", Int),
    ("IsPrimaryColumn", Bool),
    ("ModifiedTime", Time),
];

/// `INFO.CALENDARS`.
const CALENDARS: Columns = &[
    ("ID", Int),
    ("TableID", Int),
    ("Name", Str),
    ("Description", Str),
    ("LineageTag", Str),
    ("SourceLineageTag", Str),
    ("ModifiedTime", Time),
];

/// `INFO.CHANGEDPROPERTIES`.
const CHANGEDPROPERTIES: Columns = &[
    ("ID", Int),
    ("ObjectID", Int),
    ("ObjectType", Int),
    ("Property", Str),
];

/// `INFO.COLUMNPERMISSIONS`.
const COLUMNPERMISSIONS: Columns = &[
    ("ID", Int),
    ("TablePermissionID", Int),
    ("ColumnID", Int),
    ("ModifiedTime", Time),
    ("MetadataPermission", Int),
];

/// `INFO.CULTURES`.
const CULTURES: Columns = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Name", Str),
    ("LinguisticMetadataID", Int),
    ("ModifiedTime", Time),
    ("StructureModifiedTime", Time),
];

/// `INFO.DATACOVERAGEDEFINITIONS`.
const DATACOVERAGEDEFINITIONS: Columns = &[
    ("ID", Int),
    ("PartitionID", Int),
    ("Description", Str),
    ("Expression", Str),
    ("ModifiedTime", Time),
    ("State", Int),
    ("ErrorMessage", Str),
];

/// `INFO.DATASOURCES`.
const DATASOURCES: Columns = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Name", Str),
    ("Description", Str),
    ("Type", Str),
    ("ConnectionString", Str),
    ("ImpersonationMode", Str),
    ("Account", Str),
    ("Password", Str),
    ("MaxConnections", Int),
    ("Isolation", Str),
    ("Timeout", Int),
    ("Provider", Str),
    ("ModifiedTime", Time),
    ("ConnectionDetails", Str),
    ("Options", Str),
    ("Credential", Str),
    ("ContextExpression", Str),
];

/// `INFO.DETAILROWSDEFINITIONS`.
const DETAILROWSDEFINITIONS: Columns = &[
    ("ID", Int),
    ("ObjectID", Int),
    ("ObjectType", Str),
    ("Expression", Str),
    ("ModifiedTime", Time),
    ("State", Int),
    ("ErrorMessage", Str),
];

/// `INFO.EXCLUDEDARTIFACTS`: the page names no column; those of the rowset ([MS-SSAS-T], `ExcludedArtifact`).
const EXCLUDEDARTIFACTS: Columns = &[
    ("ID", Int),
    ("ObjectID", Int),
    ("ObjectType", Int),
    ("ArtifactType", Int),
    ("Reference", Str),
];

/// `INFO.EXPRESSIONS`.
const EXPRESSIONS: Columns = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Name", Str),
    ("Description", Str),
    ("Kind", Int),
    ("Expression", Str),
    ("ModifiedTime", Time),
    ("QueryGroupID", Int),
    ("ParameterValuesColumnID", Int),
    ("MAttributes", Str),
    ("LineageTag", Str),
    ("SourceLineageTag", Str),
];

/// `INFO.EXTENDEDPROPERTIES`.
const EXTENDEDPROPERTIES: Columns = &[
    ("ID", Int),
    ("ObjectID", Int),
    ("ObjectType", Int),
    ("Name", Str),
    ("Type", Int),
    ("Value", Str),
    ("ModifiedTime", Time),
];

/// `INFO.FORMATSTRINGDEFINITIONS`.
const FORMATSTRINGDEFINITIONS: Columns = &[
    ("ID", Int),
    ("ObjectID", Int),
    ("ObjectType", Int),
    ("Expression", Str),
    ("ModifiedTime", Time),
    ("State", Int),
    ("ErrorMessage", Str),
];

/// `INFO.GROUPBYCOLUMNS`.
const GROUPBYCOLUMNS: Columns = &[
    ("ID", Int),
    ("RelatedColumnDetailsID", Int),
    ("GroupingColumnID", Int),
    ("ModifiedTime", Time),
];

/// `INFO.HIERARCHIES`.
const HIERARCHIES: Columns = &[
    ("ID", Int),
    ("TableID", Int),
    ("Name", Str),
    ("Description", Str),
    ("IsHidden", Bool),
    ("State", Int),
    ("HierarchyStorageID", Int),
    ("ModifiedTime", Time),
    ("StructureModifiedTime", Time),
    ("RefreshedTime", Time),
    ("DisplayFolder", Str),
    ("HideMembers", Int),
    ("LineageTag", Str),
    ("SourceLineageTag", Str),
];

/// `INFO.KPIS`.
const KPIS: Columns = &[
    ("ID", Int),
    ("MeasureID", Int),
    ("Description", Str),
    ("TargetDescription", Str),
    ("TargetExpression", Str),
    ("TargetFormatString", Str),
    ("StatusGraphic", Str),
    ("StatusDescription", Str),
    ("StatusExpression", Str),
    ("TrendGraphic", Str),
    ("TrendDescription", Str),
    ("TrendExpression", Str),
    ("ModifiedTime", Time),
];

/// `INFO.LEVELS`.
const LEVELS: Columns = &[
    ("ID", Int),
    ("HierarchyID", Int),
    ("Ordinal", Int),
    ("Name", Str),
    ("Description", Str),
    ("ColumnID", Int),
    ("ModifiedTime", Time),
    ("LineageTag", Str),
    ("SourceLineageTag", Str),
];

/// `INFO.LINGUISTICMETADATA`.
const LINGUISTICMETADATA: Columns = &[
    ("ID", Int),
    ("CultureID", Int),
    ("Content", Str),
    ("ModifiedTime", Time),
    ("ContentType", Int),
];

/// `INFO.OBJECTTRANSLATIONS`.
const OBJECTTRANSLATIONS: Columns = &[
    ("ID", Int),
    ("CultureID", Int),
    ("ObjectID", Int),
    ("ObjectType", Int),
    ("Property", Str),
    ("Value", Str),
    ("ModifiedTime", Time),
];

/// `INFO.PERSPECTIVECOLUMNS`.
const PERSPECTIVECOLUMNS: Columns = &[
    ("ID", Int),
    ("PerspectiveTableID", Int),
    ("ColumnID", Int),
    ("ModifiedTime", Time),
];

/// `INFO.PERSPECTIVEHIERARCHIES`.
const PERSPECTIVEHIERARCHIES: Columns = &[
    ("ID", Int),
    ("PerspectiveTableID", Int),
    ("HierarchyID", Int),
    ("ModifiedTime", Time),
];

/// `INFO.PERSPECTIVEMEASURES`.
const PERSPECTIVEMEASURES: Columns = &[
    ("ID", Int),
    ("PerspectiveTableID", Int),
    ("MeasureID", Int),
    ("ModifiedTime", Time),
];

/// `INFO.PERSPECTIVES`.
const PERSPECTIVES: Columns = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Name", Str),
    ("Description", Str),
    ("ModifiedTime", Time),
];

/// `INFO.PERSPECTIVETABLES`.
const PERSPECTIVETABLES: Columns = &[
    ("ID", Int),
    ("PerspectiveID", Int),
    ("TableID", Int),
    ("IncludeAll", Bool),
    ("ModifiedTime", Time),
];

/// `INFO.QUERYGROUPS`.
const QUERYGROUPS: Columns = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Folder", Str),
    ("Description", Str),
];

/// `INFO.REFRESHPOLICIES`.
const REFRESHPOLICIES: Columns = &[
    ("ID", Int),
    ("TableID", Int),
    ("PolicyType", Int),
    ("RollingWindowGranularity", Int),
    ("RollingWindowPeriods", Int),
    ("IncrementalGranularity", Int),
    ("IncrementalPeriods", Int),
    ("IncrementalPeriodsOffset", Int),
    ("PollingExpression", Str),
    ("SourceExpression", Str),
    ("Mode", Int),
];

/// `INFO.RELATEDCOLUMNDETAILS`.
const RELATEDCOLUMNDETAILS: Columns = &[("ID", Int), ("ColumnID", Int), ("ModifiedTime", Time)];

/// `INFO.ROLEMEMBERSHIPS`.
const ROLEMEMBERSHIPS: Columns = &[
    ("ID", Int),
    ("RoleID", Int),
    ("MemberName", Str),
    ("MemberID", Str),
    ("IdentityProvider", Str),
    ("MemberType", Int),
    ("ModifiedTime", Time),
];

/// `INFO.ROLES`.
const ROLES: Columns = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Name", Str),
    ("Description", Str),
    ("ModelPermission", Int),
    ("ModifiedTime", Time),
];

/// `INFO.TABLEPERMISSIONS`.
const TABLEPERMISSIONS: Columns = &[
    ("ID", Int),
    ("RoleID", Int),
    ("TableID", Int),
    ("FilterExpression", Str),
    ("ModifiedTime", Time),
    ("State", Int),
    ("ErrorMessage", Str),
    ("MetadataPermission", Int),
];

/// `INFO.USERDEFINEDFUNCTIONS`.
const USERDEFINEDFUNCTIONS: Columns = &[
    ("ID", Int),
    ("ModelID", Int),
    ("Name", Str),
    ("Description", Str),
    ("Expression", Str),
    ("IsHidden", Bool),
    ("State", Int),
    ("ErrorMessage", Str),
    ("ModifiedTime", Time),
    ("StructureModifiedTime", Time),
    ("LineageTag", Str),
    ("SourceLineageTag", Str),
];

/// `INFO.VARIATIONS`.
const VARIATIONS: Columns = &[
    ("ID", Int),
    ("ColumnID", Int),
    ("Name", Str),
    ("Description", Str),
    ("RelationshipID", Int),
    ("DefaultHierarchyID", Int),
    ("DefaultColumnID", Int),
    ("IsDefault", Bool),
];

/// The columns of an INFO function BIcraft knows (any case); `None` for the others.
pub fn info_columns(name: &str) -> Option<&'static [(&'static str, InfoType)]> {
    let up = name.to_ascii_uppercase();
    Some(match up.as_str() {
        "INFO.TABLES" => TABLES,
        "INFO.PARTITIONS" => PARTITIONS,
        "INFO.MODEL" => MODEL,
        "INFO.COLUMNS" => COLUMNS,
        "INFO.MEASURES" => MEASURES,
        "INFO.RELATIONSHIPS" => RELATIONSHIPS,
        "INFO.VIEW.TABLES" => VIEW_TABLES,
        "INFO.VIEW.COLUMNS" => VIEW_COLUMNS,
        "INFO.VIEW.MEASURES" => VIEW_MEASURES,
        "INFO.VIEW.RELATIONSHIPS" => VIEW_RELATIONSHIPS,
        "INFO.ALTERNATEOFDEFINITIONS" => ALTERNATEOFDEFINITIONS,
        "INFO.ANNOTATIONS" => ANNOTATIONS,
        "INFO.CALCULATIONGROUPS" => CALCULATIONGROUPS,
        "INFO.CALCULATIONITEMS" => CALCULATIONITEMS,
        "INFO.CALENDARCOLUMNGROUPS" => CALENDARCOLUMNGROUPS,
        "INFO.CALENDARCOLUMNREFERENCES" => CALENDARCOLUMNREFERENCES,
        "INFO.CALENDARS" => CALENDARS,
        "INFO.CHANGEDPROPERTIES" => CHANGEDPROPERTIES,
        "INFO.COLUMNPERMISSIONS" => COLUMNPERMISSIONS,
        "INFO.CULTURES" => CULTURES,
        "INFO.DATACOVERAGEDEFINITIONS" => DATACOVERAGEDEFINITIONS,
        "INFO.DATASOURCES" => DATASOURCES,
        "INFO.DETAILROWSDEFINITIONS" => DETAILROWSDEFINITIONS,
        "INFO.EXCLUDEDARTIFACTS" => EXCLUDEDARTIFACTS,
        "INFO.EXPRESSIONS" => EXPRESSIONS,
        "INFO.EXTENDEDPROPERTIES" => EXTENDEDPROPERTIES,
        "INFO.FORMATSTRINGDEFINITIONS" => FORMATSTRINGDEFINITIONS,
        "INFO.GROUPBYCOLUMNS" => GROUPBYCOLUMNS,
        "INFO.HIERARCHIES" => HIERARCHIES,
        "INFO.KPIS" => KPIS,
        "INFO.LEVELS" => LEVELS,
        "INFO.LINGUISTICMETADATA" => LINGUISTICMETADATA,
        "INFO.OBJECTTRANSLATIONS" => OBJECTTRANSLATIONS,
        "INFO.PERSPECTIVECOLUMNS" => PERSPECTIVECOLUMNS,
        "INFO.PERSPECTIVEHIERARCHIES" => PERSPECTIVEHIERARCHIES,
        "INFO.PERSPECTIVEMEASURES" => PERSPECTIVEMEASURES,
        "INFO.PERSPECTIVES" => PERSPECTIVES,
        "INFO.PERSPECTIVETABLES" => PERSPECTIVETABLES,
        "INFO.QUERYGROUPS" => QUERYGROUPS,
        "INFO.REFRESHPOLICIES" => REFRESHPOLICIES,
        "INFO.RELATEDCOLUMNDETAILS" => RELATEDCOLUMNDETAILS,
        "INFO.ROLEMEMBERSHIPS" => ROLEMEMBERSHIPS,
        "INFO.ROLES" => ROLES,
        "INFO.TABLEPERMISSIONS" => TABLEPERMISSIONS,
        "INFO.USERDEFINEDFUNCTIONS" => USERDEFINEDFUNCTIONS,
        "INFO.VARIATIONS" => VARIATIONS,
        _ => return None,
    })
}
