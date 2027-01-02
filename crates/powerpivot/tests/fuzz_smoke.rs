//! Stable-Rust fuzz smoke test of the Power Pivot reader (docs/dev/checks.md, "The smoke tests"): mutations of a
//! synthetic backup and workbook never panic, with small caps.

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

/// `seed` and `iters` changes of it.
fn mutated(target: &str, seed: Vec<u8>, iters: usize) {
    let seeds = [seed];
    let change = |rng: &mut smoke::Rng| smoke::bytes_set(rng, &seeds, 8);
    smoke::run_made(target, &seeds, iters, change, bicraft_powerpivot::fuzz);
}

#[test]
fn mutated_backups_never_panic() {
    let model = bicraft_powerpivot::synthetic::sample_model();
    let item = bicraft_powerpivot::synthetic::backup(&model).unwrap();
    mutated("powerpivot_backup", item, 600);
}

#[test]
fn mutated_workbooks_never_panic() {
    let wb = bicraft_powerpivot::synthetic::sample().unwrap();
    mutated("powerpivot_workbook", wb, 300);
}

#[test]
fn random_inputs_never_panic() {
    let random = |rng: &mut smoke::Rng| smoke::random(rng, 300);
    smoke::run_made(
        "powerpivot_random",
        &[Vec::new()],
        300,
        random,
        bicraft_powerpivot::fuzz,
    );
}
