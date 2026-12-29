//! The order in which Power BI Desktop's engine sorts text values, as a sort key: DAX's `<` and
//! `=` between texts and a stored column's own sort.
//! Role: sort text (desktop-compatible)
//!
//! The implementation is `bicraft_collation::desktop` (a foundation crate, shared with the
//! VertiPaq writer); this module keeps the functions where the DAX evaluator reads them.

pub use bicraft_collation::desktop::{Bound, TextOrder, equal, equality_key, is_plain_ascii};
pub use bicraft_collation::{EquivalenceKey, TextIdentity};
