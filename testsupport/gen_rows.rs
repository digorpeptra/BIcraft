//! Rows for the tables of a generated model (`gen_model.rs`), to build its `DataModel` with. Included
//! with a `#[path]` attribute; needs `bicraft-model`, `bicraft-pbix` and `bicraft-vertipaq`.

use bicraft_model::{Column, DataType, SemanticModel};
use bicraft_pbix::structural::{self, ColumnValues, StructuralData, TableValues};
use bicraft_vertipaq::CellValue;

/// Three rows for every column of a model that needs them, each value its own, so that any column
/// can be the "one" side of a relationship.
pub fn values(model: &SemanticModel) -> StructuralData {
    let value = |c: &Column, row: u8| match c.data_type {
        DataType::Int64 => CellValue::Int(row.into()),
        DataType::Double => CellValue::Real(f64::from(row) + 0.5),
        DataType::Decimal => CellValue::Decimal(i64::from(row) * 10_000),
        DataType::DateTime => CellValue::DateTime(45_000.0 + f64::from(row)),
        DataType::Boolean if row > 1 => CellValue::Null,
        DataType::Boolean => CellValue::Bool(row == 1),
        _ => CellValue::Text(format!("value {row}")),
    };
    let tables = model.tables.iter().map(|t| {
        let items = structural::calculation_rows(t);
        let columns = t.columns.iter().enumerate().map(|(i, c)| {
            let rows = if items.is_empty() {
                (0..3).map(|row| value(c, row)).collect()
            } else if i == 0 {
                items
                    .iter()
                    .map(|(name, _)| CellValue::Text(name.clone()))
                    .collect()
            } else {
                items
                    .iter()
                    .map(|(_, ordinal)| CellValue::Int(*ordinal))
                    .collect()
            };
            ColumnValues::new(c.name.clone(), rows).unwrap()
        });
        TableValues {
            name: t.name.clone(),
            columns: columns.collect(),
        }
    });
    StructuralData {
        replaced_columns: Vec::new(),
        tables: tables.collect(),
        columns: Vec::new(),
    }
}
