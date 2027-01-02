//! Stable-Rust fuzz smoke test of the report definition reader (docs/dev/checks.md, "The smoke tests"): mutations of
//! the hand-written fixtures never panic.

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

#[test]
fn mutated_report_definitions_never_panic() {
    let seeds = [
        &include_bytes!("fixtures/sales-2016.rdl")[..],
        &include_bytes!("fixtures/list-2008.rdl")[..],
    ]
    .map(<[u8]>::to_vec);
    let change = |rng: &mut smoke::Rng| smoke::bytes_set(rng, &seeds, 8);
    smoke::run_made("rdl_outline", &seeds, 1600, change, bicraft_rdl::fuzz);
}

#[test]
fn random_inputs_never_panic() {
    let random = |rng: &mut smoke::Rng| smoke::random(rng, 300);
    smoke::run_made("rdl_random", &[Vec::new()], 300, random, bicraft_rdl::fuzz);
}
