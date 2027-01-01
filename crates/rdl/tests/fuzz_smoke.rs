//! Stable-Rust fuzz smoke test of the report definition reader (docs/dev/checks.md, "The smoke tests"): mutations of
//! the hand-written fixtures never panic.

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn mutated_report_definitions_never_panic() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    for good in [
        &include_bytes!("fixtures/sales-2016.rdl")[..],
        &include_bytes!("fixtures/list-2008.rdl")[..],
    ] {
        for _ in 0..400 {
            let mut bytes = good.to_vec();
            for _ in 0..1 + xorshift(&mut state) % 8 {
                let at = (xorshift(&mut state) as usize) % bytes.len();
                bytes[at] = (xorshift(&mut state) >> 40) as u8;
            }
            let cut = (xorshift(&mut state) as usize) % (bytes.len() + 1);
            bicraft_rdl::fuzz(&bytes);
            bicraft_rdl::fuzz(&bytes[..cut]);
        }
    }
    for len in 0..300 {
        let data: Vec<u8> = (0..len).map(|_| (xorshift(&mut state) >> 24) as u8).collect();
        bicraft_rdl::fuzz(&data);
    }
}
