//! The fuzzers' entry to the files BIcraft keeps between sessions in this user's cache folder: private readers, met
//! nowhere with bytes of one's choice (docs/dev/checks.md, "The smoke tests", `kept_files`).
//!
//! Role: test cache-file

use crate::Session;

/// Reads `data` as one of the files kept, by its first byte: report-derived aggregations, the columns of a table, the
/// record of a file checked before, what a report last showed, put in the session `report`, what is known of columns, or what
/// the tables of a file were read from.
pub fn kept_files(data: &[u8], report: &Session) {
    let Some((which, file)) = data.split_first() else {
        return;
    };
    match which % 6 {
        0 => super::general::storage::aggs::disk::fuzz(file),
        1 => super::kept::fuzz(file),
        2 => super::store::fuzz_known(file),
        3 => super::last::fuzz(file, report),
        4 => super::facts::fuzz(file),
        _ => crate::refresh_kept::fuzz(file),
    }
}

#[cfg(test)]
#[path = "../../../testsupport/kept_report.rs"]
mod kept_report;
#[cfg(test)]
#[path = "../../../testsupport/smoke.rs"]
pub(crate) mod smoke;

#[cfg(test)]
mod tests {
    use super::{kept_report, smoke};

    #[test]
    fn kept_files() {
        let report = kept_report::report();
        let mut seeds = Vec::new();
        let mut seed = |which: u8, file: &[u8]| seeds.push([&[which], file].concat());
        seed(0, &super::super::general::storage::aggs::disk::tests::seed());
        seed(1, &super::super::kept::tests::seed());
        seed(2, &[0x5a; 12 + 96]);
        for text in super::super::last::tests::seeds(&report) {
            seed(3, &text);
        }
        seed(4, &super::super::facts::tests::seed());
        seed(5, &crate::refresh_kept::tests::seed());
        smoke::run("kept_files", &seeds, smoke::JSON_DICT, 6_000, |d| {
            super::kept_files(d, &report)
        });
    }
}
