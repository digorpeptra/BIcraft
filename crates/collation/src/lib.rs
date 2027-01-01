//! The order in which Power BI's engine sorts text and which texts it takes for the same value.
//! Role: sort text (desktop-compatible)
//!
//! - [`Collation`]: the model collation of a column (`Collation::for_culture`): the order of
//!   its attribute hierarchy (`H$`) and the identity of its values and relationship keys, as the
//!   VertiPaq writer stores them (`docs/formats/vertipaq-system-tables.md` §5), with the
//!   culture's [`Tailoring`] and French accents;
//! - [`desktop`]: DAX's `<` and `=` between texts and a stored column's own sort, as the DAX
//!   evaluator compares them (`docs/formats/export-data.md`, "Text order");
//! - [`TextIdentity`]: which texts of a column are one value in the model's language.
//!
//! A foundation crate: no workspace dependency, so the DAX evaluator's `bicraft-locale` and the
//! writer's `bicraft-vertipaq`, both layer 0, share it (`cargo xtask layers`).

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod alike;
pub mod desktop;
mod identity;
mod linguistic;
mod tailoring;

pub use alike::{Alike, Spellings};
pub use identity::TextIdentity;
pub use linguistic::{Collation, EquivalenceKey, SortKey};
pub use tailoring::Tailoring;
