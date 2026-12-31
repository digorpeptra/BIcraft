//! The server's side of NTLM, for the tests of the sign-ins on a proxy and on a web source.

/// NTLM's second message ([MS-NLMP] 2.2.1.2), as a server named `vm` sends it.
pub fn challenge() -> Vec<u8> {
    let mut info = Vec::new();
    for (id, text) in [(1u16, "VM"), (2, "NET"), (3, "vm")] {
        let text: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        info.extend(id.to_le_bytes());
        info.extend((text.len() as u16).to_le_bytes());
        info.extend(text);
    }
    info.extend([0; 4]);
    let field = |len: usize, at: u32| {
        [
            &(len as u16).to_le_bytes()[..],
            &(len as u16).to_le_bytes(),
            &at.to_le_bytes(),
        ]
        .concat()
    };
    let mut m = b"NTLMSSP\0\x02\0\0\0".to_vec();
    m.extend(field(6, 56));
    m.extend(0xe28a_8235u32.to_le_bytes());
    m.extend(*b"\x01\x23\x45\x67\x89\xab\xcd\xef");
    m.extend([0; 8]);
    m.extend(field(info.len(), 62));
    m.extend([10, 0, 0, 0, 0, 0, 0, 15]);
    m.extend(*b"N\0E\0T\0");
    m.extend(info);
    m
}
