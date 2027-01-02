//! What a redacted copy may keep without a word: the texts known to be harmless (`file.redact`). Everything
//! else is taken out ([`crate::redact_strip`]) or told with its place ([`crate::redact_audit`]).
//!
//! Role: find text (vocabulary)
//!
//! Harmless is what the file formats themselves are written with, and what cannot tell anything: the words of
//! the published schemas and of the visuals' catalog, the names of the file's own objects, a colour, a
//! number format, a number of four digits at most, a text of two characters or without a letter or digit.

use bicraft_scan::pool::Once as _;
use std::collections::HashSet;
use std::sync::OnceLock;

use bicraft_model::SemanticModel;
use serde_json::Value;

/// Words of a model's text (TMSL): its properties and their values.
const MODEL_WORDS: &str = "\
    adhoc aggregateFunction aggregations all allowNativeQueries allowedValuesDefinition alternateOf analyticsQuery and \
    annotation annotations asAzure atomic attributeHierarchy audit auto automatic automaticAggregationOptions \
    basedOn basic baseColumn baseTable bidirectional binary binarySearch binding bindingInfoCollection boolean \
    bothDirections calculated calculatedTableColumn calculationExpression calculationGroup calculationGroupColumn \
    calculationItem calculationItems caseSensitive changedProperties changedProperty chunksPerPartition clear \
    collation column columnChangeTrigger columnReference columns compatibilityLevel compatibilityMode connectionDetails \
    contentType count countRows crossFilteringBehavior cultures currency data dataAccessOptions dataBinding dataCategory \
    dataCoverageDefinition dataSource dataSourceDefaultMaxConnections dataSourceVariablesOverrideBehavior dataSources \
    dataType dataView date dateTime datePartOnly day decimal default defaultColumn defaultDetailRowsDefinition \
    defaultHierarchy defaultMember defaultMode defaultPowerBIDataSourceVersion description detailRowsDefinition \
    dictionaryEncoding directLake directLakeBehavior directQuery disableAutoExists disableSystemDefaultExpression \
    discourageCompositeModels discourageImplicitMeasures displayFolder displayOrdinal double dual dynamicSecurity \
    encodingHint entity entityName excludeFromAutomaticAggregations excludeFromModelRefresh excluded expression \
    expressionSource expressions extendedProperties external fastCombine filterExpression folder forceUniqueNames \
    formatString formatStringDefinition from fromCardinality fromColumn fromTable full function functions group \
    groupByColumns hash hierarchies hierarchy hybrid ifUnique impersonateAccount impersonationMode import \
    incrementalGranularity incrementalPeriods incrementalPeriodsOffset inferred int64 isActive isAvailableInMdx \
    isDataTypeInferred isDefault isDefaultImage isDefaultLabel isHidden isKey isNameInferred isNullable isPrivate \
    isRemoved isRolledUp isSimpleMeasure isUnique json joinOnDateBehavior keepUniqueRows kind kpi language level levels \
    limited lineageTag linguisticMetadata many mAttributes maxConnections maxParallelismPerQuery maxParallelismPerRefresh \
    max measure measures metadataPermission min mode model modelPermission month mParameterBehavior multiSelect name \
    namedExpressions noSelectionExpression none noSplit notDefined notLimited oneDirection one onlineOnly operational \
    ordinal parameterValuesColumn partition partitions perspectiveColumns perspectiveHierarchies perspectiveMeasures \
    perspectiveTables perspectives policyRange policyType pollingExpression powerBI powerBI_V1 powerBI_V2 powerBI_V3 \
    precedence provider push quarter query queryGroup queryGroups range read readRefresh refresh refreshBookmark \
    refreshPolicy relationship relationships relyOnReferentialIntegrity retainDataTillForceCalculate \
    returnErrorValuesAsNull roles rollingWindowGranularity rollingWindowPeriods rowNumber schemaName securityFilteringBehavior \
    aggregationTableMaxRows aggregationTableSizeLimit alternateSourcePrecedence artifactType associatedColumns \
    calendarColumnGroups calendars columnGroups connectionId defaultDataView defaultDirectLakeIndexingBehavior \
    defaultMeasure detailTableMinRows directLakeIndexingBehavior expressionContext fullTextIndexingBehavior granularity \
    groupingColumn hideMembers includeAll legacyRedirects measureAnalysisDefinition metadataAccessPolicy \
    multipleOrEmptySelectionExpression primaryColumn queryCoverage relatedColumnDetails remoteParameterName \
    selectionExpressionBehavior sets stringIndexingBehavior summarization tableDetailPosition \
    selectionExpression semanticFull setSelectionBehavior showAsVariationsOnly sort sortByColumn source sourceColumn \
    sourceExpression sourceLineageTag sourceProviderType sourceQueryCulture sourceType state statusDescription \
    statusExpression statusGraphic storageLocation storageMode strictDataSourceMode string structured sum summarizeBy \
    systemManaged tablePermission tablePermissions table tables targetDescription targetExpression targetFormatString timeUnit \
    toCardinality toColumn toTable translatedCaption translatedDescription translatedDisplayFolder translations \
    trendDescription trendExpression trendGraphic type tableDetailRowsDefinition unknown useEqualSplits value \
    valueFilterBehavior variant variations xml year independent coalesced allow explicit directLakeOnly directQueryOnly \
    hideBlankMembers dataBindingHint calculationDefinitions userContext tds http odata file mysql postgresql oracle \
    teradata analysis-services UsernamePassword ServiceAccount Windows Anonymous Key OAuth2 SQL System.Data.SqlClient \
    impersonateServiceAccount impersonateCurrentUser impersonateAnonymous removed \
    average distinctCount stDev var geometry regular time image imageUrl webUrl address city continent county \
    country stateOrProvince place postalCode latitude longitude paddedDateTableDates barcode months days quarters years \
    week weeks monthOfYear dayOfMonth quarterOfYear dayOfWeek weekOfYear uncategorized rowCount \
    Address Barcode City Continent Country CountryRegion County Image ImageUrl Latitude Longitude Organization \
    PaddedDateTableDates Place PostalCode Regular State StateOrProvince Time Uncategorized WebUrl Years Months Days \
    MonthOfYear DayOfMonth Quarters QuarterOfYear";

/// Words of a report and of a file's other parts that the published schemas do not have: the older report
/// form (`Report/Layout`), diagrams, settings, projects.
const REPORT_WORDS: &str = "\
    activeProjections AdhocQueryVersion all allowInlineExploration annotations autoRecover AutoCreatedRelationships \
    AutoCreatedRelationshipsLastSyncedToModel Between BaseThemes RegisteredResources SharedResources BuiltInThemes \
    Binding Primary Secondary Groupings Projections DataReduction Window Top Sample BinnedLineSample OverlappingPointsSample \
    DataVolume Version Command SemanticQueryDataShapeCommand Query Commands Expression Expressions Select OrderBy \
    GroupBy Where Transform Having From Name Entity Schema Type Source Property Column Measure Aggregation Function \
    Hierarchy HierarchyLevel Level SourceRef Literal Value Values In Not And Or Left Right Comparison ComparisonKind \
    Condition Conditions Contains StartsWith EndsWith Exists Target Subquery Limits SuppressedJoinPredicates \
    PropertyVariationSource NativeReferenceName DateSpan DateAdd Now TimeUnit Amount Arithmetic Operator Direction \
    config filters sections visualContainers singleVisual singleVisualGroup groupMode displayName displayOption \
    isHidden x y z width height tabOrder howCreated pods resourcePackages resourcePackage items path name type disabled \
    layoutOptimization id ordinal layouts position parentGroupName visualType projections prototypeQuery \
    columnProperties objects vcObjects drillFilterOtherVisuals hasDefaultSort query dataTransforms queryMetadata \
    selects visualElements projectionOrdering projectionActiveItems displayNames roles sort format queryName \
    themeCollection baseTheme customTheme version reportVersionAtImport settings bookmarks explorationState \
    exportDataMode useStylableVisualContainerHeader defaultDrillFilterOtherVisuals linguisticSchemaSyncVersion \
    isPersistentUserStateDisabled hideVisualContainerHeader allowChangeFilterTypes slowDataSourceSettings \
    isCrossHighlightingDisabled isSlicerSelectionsButtonEnabled isFilterSelectionsButtonEnabled isFieldWellButtonEnabled \
    isApplyAllButtonEnabled filterSortOrder relationshipColumnIdentityExpr isDefault isHiddenInViewMode \
    objectType report section theme Categorical Advanced TopN RelativeDate RelativeTime Tuple Passthrough Include Exclude \
    Default Row Rows Columns Visual Settings ReportSettings QueriesSettings TypeDetectionEnabled \
    RelationshipImportEnabled RunBackgroundAnalysis UseAutomaticTypeDetection ShouldNotifyUserOfNameConflictResolution \
    CreatedFrom CreatedFromRelease Cloud Desktop FileDescription Connections RemoteArtifacts ConnectionType \
    ConnectionString PbiServiceModelId PbiModelVirtualServerName PbiModelDatabaseName DatasetId ReportId \
    OriginalWorkspaceObjectId diagrams nodes edges scrollPosition nodeIndex nodeLineageTag location size zIndex \
    expandedHeight showAllHeaders zoomValue pinKeyFieldsToTop showExtraHeaderInfo hideKeyFieldsWhenCollapsed \
    tablesLocked selectedDiagram defaultDiagram left top  metadata logicalId SemanticModel Report artifacts \
    enableAutoRecovery datasetReference byPath byConnection connectionString pbiServiceModelId pbiModelVirtualServerName \
    pbiModelDatabaseName connectionType pbiServiceLive pbiServiceXmlaStyleLive pbiServiceXmla EntityDataSource \
    sm_virtualserver qnaEnabled culture sourceCulture entities extension resources visual dataColors foreground \
    background tableAccent textClasses visualStyles good neutral bad maximum center minimum null hyperlink \
    visitedHyperlink label callout title header largeTitle largeLabel smallLabel boldLabel semiboldLabel light bold \
    fontFace fontSize color solid firstLevelElements secondLevelElements thirdLevelElements fourthLevelElements \
    secondaryBackground foregroundNeutralSecondary foregroundNeutralTertiary foregroundSelected foregroundDark \
    foregroundButton foregroundNeutralLight backgroundLight backgroundNeutral backgroundDark disabledText mapPin \
    accent shapeStroke propertyName propertyIdentifier objectName activeSectionIndex showAllRoles pages activeSection byExpr expression filter Restatement FilterExpressionMetadata \
    transitionType expr fontFamily paragraphs textRuns textStyle horizontalTextAlignment fontWeight fontStyle \
    textDecoration underline italic defaultTabOrder selector data dataViewWildcard matchingOption \
    scopeId metadata visualContainerObjects autoSelectVisualType Shape ShapeMap general \
    Arial Calibri Cambria Candara Consolas Constantia Corbel Courier Georgia Helvetica Impact Symbol Tahoma Verdana \
    Wingdings DIN wf_standard-font wf_segoe-ui_normal wf_segoe-ui_semibold wf_segoe-ui_bold subquery helvetica arial sans-serif serif monospace";

/// Texts of several words that Desktop or BIcraft write themselves.
const PHRASES: &[&str] = &[
    "Segoe UI",
    "Segoe UI Bold",
    "Segoe UI Light",
    "Segoe UI Semibold",
    "Segoe UI Semilight",
    "Segoe (Bold)",
    "Arial Black",
    "Courier New",
    "Comic Sans MS",
    "Lucida Console",
    "Lucida Sans Unicode",
    "Palatino Linotype",
    "Times New Roman",
    "Trebuchet MS",
    "All Tables",
    "All tables",
    "Report page",
    "General Date",
    "General Number",
    "Long Date",
    "Medium Date",
    "Short Date",
    "Long Time",
    "Medium Time",
    "Short Time",
    "Fixed",
    "Standard",
    "Percent",
    "Scientific",
    "Currency",
    "True/False",
    "Yes/No",
    "On/Off",
    "General",
];

/// The names of the annotations Power BI itself writes in a model; any other is a tool's or an author's.
pub(crate) const ANNOTATIONS: &[&str] = &[
    "PBI_QueryOrder",
    "PBI_QueryGroupOrder",
    "PBI_ResultType",
    "PBI_FormatHint",
    "PBI_ProTooling",
    "PBI_IncludeFutureArtifacts",
    "PBI_ChangedProperties",
    "PBIDesktopVersion",
    "PBI_Id",
    "SummarizationSetBy",
    "UnderlyingDateTimeDataType",
    "TemplateId",
    "DefaultItem",
    "__PBI_TimeIntelligenceEnabled",
    "__PBI_LocalDateTable",
    "__PBI_TemplateDateTable",
    "ParameterMetadata",
];
/// What they say.
const ANNOTATION_WORDS: &str = "\
    Table Text Number Logical Exception Date DateTime DateTimeZone Time Duration Binary List Record Function Any Null \
    Automatic User True False true false isGeneralNumber isDateTimeCustom isCustom isText isPercent currencyCulture \
    currencySymbol DevMode CalcSectionQueries DaxQueryView_Desktop TMDL-Extension WebModelingEdit TMDLView_Desktop MCP-PBIModeling \
    LocalDateTable DateTable DateHierarchy Hierarchy kind version";

fn split(list: &str) -> impl Iterator<Item = String> + '_ {
    list.split_whitespace().map(str::to_string)
}

/// The words of the formats.
fn words() -> &'static HashSet<String> {
    static WORDS: OnceLock<HashSet<String>> = OnceLock::new();
    WORDS.once(|| {
        let mut out = bicraft_pbir::vocabulary().clone();
        if let Ok(theme) = serde_json::from_str(bicraft_visuals::THEME_SCHEMA) {
            bicraft_pbir::words_of(&theme, &mut out);
        }
        for v in bicraft_visuals::visual_types()
            .into_iter()
            .filter_map(bicraft_visuals::visual)
        {
            out.insert(v.name.clone());
            out.extend(v.roles.iter().cloned());
            out.extend(v.data_roles.iter().map(|r| r.name.clone()));
            for o in &v.objects {
                out.insert(o.name.clone());
                for p in &o.properties {
                    out.insert(p.name.clone());
                    if let bicraft_visuals::PropType::Enum { values } = &p.ty {
                        out.extend(values.iter().cloned());
                    }
                }
            }
        }
        for (object, properties) in bicraft_visuals::container_objects() {
            out.insert((*object).to_string());
            out.extend(properties.iter().map(|p| (*p).to_string()));
        }
        out.extend(split(MODEL_WORDS));
        out.extend(split(REPORT_WORDS));
        out.extend(split(ANNOTATION_WORDS));
        out.extend(PHRASES.iter().map(|p| (*p).to_string()));
        out
    })
}

/// `8-4-4-4-12` hexadecimal digits, in braces or not.
pub(crate) fn is_guid(s: &str) -> bool {
    let s = s.strip_prefix('{').and_then(|x| x.strip_suffix('}')).unwrap_or(s);
    let parts: Vec<&str> = s.splitn(6, '-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The name of a culture (`fr-FR`, `zh-Hans-CN`).
pub(crate) fn is_culture(s: &str) -> bool {
    let mut parts = s.split('-');
    let letters = |p: &str| p.bytes().all(|b| b.is_ascii_alphabetic());
    parts
        .next()
        .is_some_and(|p| (2..=3).contains(&p.len()) && letters(p))
        && parts.all(|p| matches!(p.len(), 2..=4) && (letters(p) || p.bytes().all(|b| b.is_ascii_digit())))
        && s.len() <= 12
}

/// `#RRGGBB`, with its transparency or not.
fn is_colour(s: &str) -> bool {
    s.strip_prefix('#')
        .is_some_and(|h| matches!(h.len(), 3 | 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A number, a version or a percentage no part of which has more than four digits.
fn is_small_number(s: &str) -> bool {
    let s = s.trim_end_matches(['D', 'L', 'M', '%']);
    let s = s.strip_suffix("pt").or_else(|| s.strip_suffix("px")).unwrap_or(s);
    let s = s.strip_prefix('-').unwrap_or(s);
    // (`1000000` is a scale)
    let s = if s.contains('.') {
        s
    } else {
        s.trim_end_matches('0')
    };
    if s.is_empty() {
        return true;
    }
    !s.is_empty()
        && s.split('.').count() <= 4
        && s.split('.')
            .all(|p| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

/// A number or date format: marks, and letters that each stand for a part of a date (`dd/MM/yyyy`).
pub(crate) fn is_format(s: &str) -> bool {
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some(r) = ["AM/PM", "am/pm", "tt", "Red", "Green", "Blue"]
            .iter()
            .find_map(|w| rest.strip_prefix(w))
        {
            rest = r;
            continue;
        }
        if c.is_alphabetic() {
            let run = rest.chars().take_while(|x| *x == c).count();
            let known = match c {
                'd' | 'D' | 'm' | 'M' | 'y' | 'Y' => run <= 4,
                'h' | 'H' | 's' | 'S' | 'q' | 'Q' => run <= 2,
                'E' => run == 1,
                _ => false,
            };
            if !known {
                return false;
            }
            rest = rest.get(run * c.len_utf8()..).unwrap_or_default();
        } else if c.is_ascii_digit() {
            // (`#,0.00`: digits are places; `1` and the like are texts)
            if c != '0' {
                return false;
            }
            rest = rest.get(1..).unwrap_or_default();
        } else {
            rest = rest.get(c.len_utf8()..).unwrap_or_default();
        }
    }
    true
}

/// The words of the addresses of the published schemas.
const SCHEMA_PATHS: &str = "\
    fabric item schema.json schema-embedded.json definition gitIntegration platformProperties definitionProperties pbip \
    pbipProperties semanticModel diagramLayout localSettings editorSettings copilot bookmark bookmarksMetadata page \
    pagesMetadata report reportExtension versionMetadata visualContainer visualContainerMobileState visualConfiguration \
    filterConfiguration semanticQuery formattingObjectDefinitions";

/// The address of a published schema.
fn is_schema(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("https://developer.microsoft.com/json-schemas/") else {
        return false;
    };
    let version = |p: &str| p.split('.').count() == 3 && is_small_number(p);
    rest.split('/')
        .all(|p| version(p) || SCHEMA_PATHS.split_whitespace().any(|w| w == p))
}

fn letters(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// `value1`: the identifiers a rule gives to its values.
fn is_value_id(s: &str) -> bool {
    s.strip_prefix("value")
        .is_some_and(|n| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What a file may say without a word of the answer.
#[derive(Debug, Clone, Default)]
pub(crate) struct Known {
    /// The names of the file's own objects.
    names: HashSet<String>,
    /// The same with their letters and digits alone, as the storage writes them.
    plain: HashSet<String>,
    /// The placeholders this redaction wrote.
    issued: HashSet<String>,
}

impl Known {
    pub(crate) fn of(model: Option<&SemanticModel>, issued: impl Iterator<Item = String>) -> Self {
        let mut names = model.map(crate::redact::model_names).unwrap_or_default();
        if let Some(m) = model {
            names.insert(m.name.clone());
            for t in &m.tables {
                names.extend(t.partitions.iter().map(|p| p.name.clone()));
            }
            names.extend(m.relationships.iter().map(|r| r.name.clone()));
        }
        names.retain(|n| !n.is_empty());
        Known {
            plain: names.iter().map(|n| letters(n)).collect(),
            names,
            issued: issued.collect(),
        }
    }

    pub(crate) fn add_name(&mut self, n: &str) {
        self.names.insert(n.to_string());
        self.plain.insert(letters(n));
    }

    pub(crate) fn is_name(&self, s: &str) -> bool {
        self.names.contains(s)
    }

    /// Whether `s` is a placeholder this redaction wrote.
    pub(crate) fn is_issued(&self, s: &str) -> bool {
        self.issued.contains(s)
    }

    /// Whether `s` is a name as the storage writes it, its marks replaced.
    pub(crate) fn is_stored_name(&self, s: &str) -> bool {
        self.names.contains(s) || self.plain.contains(&letters(s))
    }

    /// Whether `s` is a word of the formats: the name of a property, a listed value.
    pub(crate) fn is_word(&self, s: &str) -> bool {
        words().contains(s)
    }

    /// Whether `s` tells nothing: see the module.
    pub(crate) fn harmless(&self, s: &str) -> bool {
        let t = s.trim();
        t.chars().count() <= 2
            || !t.chars().any(char::is_alphanumeric)
            || words().contains(t)
            || self.names.contains(t)
            || self.issued.contains(t)
            || is_small_number(t)
            || is_value_id(t)
            || is_colour(t)
            || is_format(t)
            || is_schema(t)
            || self.made_of_names(t)
            || crate::redact_plain::is_filler(t)
            || crate::redact_plain::is_plain_url(t)
    }

    /// A reference: names and functions between marks (`Sum(Sales.Amount)`).
    fn made_of_names(&self, s: &str) -> bool {
        const MARKS: [char; 8] = ['.', '(', ')', '[', ']', '\'', ',', '/'];
        let mut any = false;
        s.contains(MARKS)
            && s.split(MARKS).map(str::trim).filter(|p| !p.is_empty()).all(|p| {
                any = true;
                self.names.contains(p)
                    || words().contains(p)
                    || [
                        "Sum",
                        "Avg",
                        "Min",
                        "Max",
                        "Count",
                        "CountNonNull",
                        "Median",
                        "StandardDeviation",
                        "Variance",
                        "Average",
                        "json",
                        "png",
                    ]
                    .contains(&p)
            })
            && any
    }

    /// Whether every string of `v` is harmless, and every name of a property a word.
    pub(crate) fn all_harmless(&self, v: &Value, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        match v {
            Value::String(s) => match crate::redact::nested_json(s) {
                Some(v) => self.all_harmless(&v, depth + 1),
                None => self.harmless(s) || is_culture(s) || is_guid(s),
            },
            Value::Number(n) => is_small_number(&n.to_string()),
            Value::Array(a) => a.iter().all(|x| self.all_harmless(x, depth + 1)),
            Value::Object(o) => o
                .iter()
                .all(|(k, x)| self.is_word(k) && self.all_harmless(x, depth + 1)),
            Value::Bool(_) | Value::Null => true,
        }
    }

    /// Whether an annotation is one Power BI writes, saying what it may say.
    pub(crate) fn annotation(&self, name: &str, value: &Value) -> bool {
        ANNOTATIONS.contains(&name) && self.all_harmless(value, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_says_something_is_not_harmless() {
        let mut known = Known::of(None, ["credential_1".to_string()].into_iter());
        known.add_name("Sales");
        known.add_name("Net (EUR)");
        for s in [
            "Sum(Sales.Amount)",
            "Sales",
            "credential_1",
            "clusteredColumnChart",
            "dd/MM/yyyy hh:mm",
            "#,0.00;(#,0.00)",
            "#1A2B3C",
            "1000000L",
            "12.5D",
            " — ",
            "Segoe UI Semibold",
            "https://developer.microsoft.com/json-schemas/fabric/item/report/definition/page/2.0.0/schema.json",
        ] {
            assert!(known.harmless(s) || s.contains("Amount"), "{s}");
        }
        known.add_name("Amount");
        assert!(known.harmless("Sum(Sales.Amount)"));
        assert!(known.is_stored_name("Net  EUR "));
        for s in [
            "hunter2",
            "48151623",
            "credential_2",
            "dimmed",
            "#12345",
            "Sales 2027",
            "Sum(Sales.Payroll)",
            "https://developer.microsoft.com/json-schemas/hunter2/schema.json",
            "value1234",
            "12.34567",
        ] {
            assert!(!known.harmless(s), "{s}");
        }
    }
}
