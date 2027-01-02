//! Stable-Rust fuzz smoke test of the Plain LZ77 decoder (docs/dev/checks.md, "The smoke tests"): random and mutated
//! inputs never panic, and every output stays within the caps.

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

#[test]
fn random_inputs_never_panic() {
    let random = |rng: &mut smoke::Rng| smoke::random(rng, 600);
    smoke::run_made(
        "xpress8_random",
        &[Vec::new()],
        600,
        random,
        bicraft_xpress8::fuzz,
    );
}

#[test]
fn mutated_valid_streams_never_panic() {
    let text: Vec<u8> = (0..4000u32)
        .flat_map(|i| format!("{};{}|", i % 31, i % 7).into_bytes())
        .collect();
    let seeds = [bicraft_xpress8::compress_chunked(&text, 4096)];
    let change = |rng: &mut smoke::Rng| smoke::bytes_set(rng, &seeds, 4);
    smoke::run_made("xpress8_decompress", &seeds, 4000, change, |input| {
        if let Ok(out) = bicraft_xpress8::decompress_chunked(input, None, 1 << 20) {
            assert!(out.len() <= 1 << 20);
        }
        let _ = bicraft_xpress8::decompress_chunked(input, Some(text.len() as u64), 1 << 20);
        bicraft_xpress8::fuzz(input);
    });
}
