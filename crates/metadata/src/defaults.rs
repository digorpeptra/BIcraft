//! Values a TMSL or TMDL file may spell out and a `metadata.sqlitedb` reads back as absent: the
//! TOM default of a property, and an empty text. [`normalize_spellings`] clears them before a model
//! is compared with the stored one, so that writing a default is no change (and never a refused
//! one). The lists hold the defaults `build` leaves out; a property missing here is compared as it
//! is written.
//!
//! Role: normalize model

use std::borrow::Cow;

use bicraft_model::{Column, Properties, SemanticModel};
use serde_json::Value;

use crate::{AVAILABLE_IN_MDX, AVAILABLE_IN_MDX_LEGACY};

/// The value of a property that is the same as its absence.
#[derive(Clone, Copy)]
enum Unset {
    Flag(bool),
    Number(i64),
    /// An enumeration value, whatever its letter case.
    Word(&'static str),
    /// An empty text.
    Empty,
}
use Unset::{Empty, Flag, Number, Word};

type Defaults = &'static [(&'static str, Unset)];

const MODEL: Defaults = &[
    ("defaultMode", Word("import")),
    ("defaultDataView", Word("full")),
    ("collation", Empty),
    ("storageLocation", Empty),
    ("forceUniqueNames", Flag(false)),
    ("discourageImplicitMeasures", Flag(false)),
    ("discourageReportMeasures", Flag(false)),
    ("discourageCompositeModels", Flag(false)),
    ("disableSystemDefaultExpression", Flag(false)),
    ("defaultPowerBIDataSourceVersion", Word("powerBI_V1")),
    ("sourceQueryCulture", Empty),
    ("dataSourceVariablesOverrideBehavior", Word("disallow")),
    ("dataSourceDefaultMaxConnections", Number(10)),
    ("maxParallelismPerRefresh", Number(-1)),
    ("maxParallelismPerQuery", Number(0)),
    ("disableAutoExists", Number(-1)),
    ("directLakeBehavior", Word("automatic")),
    ("valueFilterBehavior", Word("automatic")),
    ("selectionExpressionBehavior", Word("automatic")),
    ("metadataAccessPolicy", Word("inherited")),
    ("defaultDirectLakeIndexingBehavior", Word("auto")),
    ("mAttributes", Empty),
];
const TABLE: Defaults = &[
    ("isHidden", Flag(false)),
    ("dataCategory", Empty),
    ("showAsVariationsOnly", Flag(false)),
    ("isPrivate", Flag(false)),
    ("alternateSourcePrecedence", Number(0)),
    ("excludeFromModelRefresh", Flag(false)),
    ("sourceLineageTag", Empty),
    ("systemManaged", Flag(false)),
    ("excludeFromAutomaticAggregations", Flag(false)),
    ("directLakeIndexingBehavior", Word("default")),
];
const COLUMN: Defaults = &[
    ("isHidden", Flag(false)),
    ("isNameInferred", Flag(false)),
    ("isDataTypeInferred", Flag(false)),
    ("isUnique", Flag(false)),
    ("isKey", Flag(false)),
    ("isNullable", Flag(true)),
    ("alignment", Word("default")),
    ("tableDetailPosition", Number(-1)),
    ("isDefaultLabel", Flag(false)),
    ("isDefaultImage", Flag(false)),
    (AVAILABLE_IN_MDX, Flag(true)),
    ("keepUniqueRows", Flag(false)),
    ("displayOrdinal", Number(0)),
    ("sourceProviderType", Empty),
    ("encodingHint", Word("default")),
    ("sourceLineageTag", Empty),
];
const MEASURE: Defaults = &[
    ("isHidden", Flag(false)),
    ("dataCategory", Empty),
    ("isSimpleMeasure", Flag(false)),
    ("sourceLineageTag", Empty),
];
const PARTITION: Defaults = &[
    ("description", Empty),
    ("dataView", Word("default")),
    ("retainDataTillForceCalculate", Flag(false)),
];
const RELATIONSHIP: Defaults = &[
    ("isActive", Flag(true)),
    ("joinOnDateBehavior", Word("dateAndTime")),
    ("relyOnReferentialIntegrity", Flag(false)),
    ("securityFilteringBehavior", Word("oneDirection")),
];
const EXPRESSION: Defaults = &[
    ("sourceLineageTag", Empty),
    ("remoteParameterName", Empty),
    ("mAttributes", Empty),
];
const ROLE: Defaults = &[("description", Empty)];
const TABLE_PERMISSION: Defaults = &[("metadataPermission", Word("default"))];

impl Unset {
    fn is(self, v: &Value) -> bool {
        match self {
            Flag(b) => v.as_bool() == Some(b),
            Number(n) => v.as_i64() == Some(n),
            Word(w) => v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(w)),
            Empty => v.as_str() == Some(""),
        }
    }
}

/// `model` as the metadata reads it back: legacy property spellings (`isAvailableInMDX`) renamed to
/// TOM's, and the values that mean the same as an absent property cleared; borrowed when there is
/// none.
pub fn normalize_spellings(model: &SemanticModel) -> Cow<'_, SemanticModel> {
    let mut out = model.clone();
    let mut s = Strip { changed: false };
    s.model(&mut out);
    if s.changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(model)
    }
}

struct Strip {
    changed: bool,
}

impl Strip {
    fn extra(&mut self, extra: &mut Properties, defaults: Defaults) {
        let before = extra.len();
        extra.retain(|k, v| !defaults.iter().any(|(key, d)| key == k && d.is(v)));
        self.changed |= extra.len() != before;
    }

    fn texts<const N: usize>(&mut self, texts: [&mut Option<String>; N]) {
        for t in texts {
            self.word(t, "");
        }
    }

    fn word(&mut self, v: &mut Option<String>, default: &str) {
        if v.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(default)) {
            *v = None;
            self.changed = true;
        }
    }

    fn model(&mut self, m: &mut SemanticModel) {
        self.extra(&mut m.extra, MODEL);
        self.texts([&mut m.culture, &mut m.description]);
        for t in &mut m.tables {
            self.extra(&mut t.extra, TABLE);
            self.texts([&mut t.description, &mut t.lineage_tag]);
            t.columns.iter_mut().for_each(|c| self.column(c));
            for x in &mut t.measures {
                self.extra(&mut x.extra, MEASURE);
                self.texts([&mut x.format_string, &mut x.display_folder]);
                self.texts([&mut x.description, &mut x.lineage_tag]);
            }
            for p in &mut t.partitions {
                self.extra(&mut p.extra, PARTITION);
                self.word(&mut p.mode, "default");
                self.texts([&mut p.expression]);
            }
        }
        for r in &mut m.relationships {
            self.extra(&mut r.extra, RELATIONSHIP);
            self.word(&mut r.from_cardinality, "many");
            self.word(&mut r.to_cardinality, "one");
            self.word(&mut r.cross_filtering_behavior, "oneDirection");
        }
        for e in &mut m.expressions {
            self.extra(&mut e.extra, EXPRESSION);
            self.texts([&mut e.description, &mut e.lineage_tag]);
        }
        for r in &mut m.roles {
            self.extra(&mut r.extra, ROLE);
            for p in &mut r.table_permissions {
                self.extra(&mut p.extra, TABLE_PERMISSION);
                self.texts([&mut p.filter_expression]);
            }
        }
    }

    fn column(&mut self, c: &mut Column) {
        if let Some(v) = c.extra.shift_remove(AVAILABLE_IN_MDX_LEGACY) {
            c.extra.entry(AVAILABLE_IN_MDX.to_string()).or_insert(v);
            self.changed = true;
        }
        self.extra(&mut c.extra, COLUMN);
        self.word(&mut c.summarize_by, "default");
        self.texts([&mut c.source_column, &mut c.format_string]);
        self.texts([&mut c.display_folder, &mut c.data_category]);
        self.texts([&mut c.description, &mut c.lineage_tag, &mut c.sort_by_column]);
    }
}
