//! The bytes of a gzip file (RFC 1952) unpacked as they are read, so that a large one need not be held
//! whole: of all its members, one after the other, as files written in pieces or appended have. And of
//! deflated data alone (RFC 1951), as a ZIP archive holds a file.
//!
//! Role: decompress connector (streaming)

use std::io::{self, BufRead, BufReader, Read};

use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

/// Most bytes a member's header (its file name, its comment) may take.
const MAX_HEADER: u64 = 1 << 20;

/// What a gzip member starts with.
const MAGIC: [u8; 3] = [0x1f, 0x8b, 8];

/// Whether `head`, the first bytes of a file, starts as a gzip file does.
pub(crate) fn is_gzip(head: &[u8]) -> bool {
    head.starts_with(&MAGIC)
}

/// Unpacks what `from` gives. An error of kind `InvalidData` is the data's, any other is `from`'s.
pub(crate) struct Gunzip<R> {
    from: BufReader<R>,
    state: Box<InflateState>,
    /// Deflated data alone, without the header and the end of a gzip member.
    bare: bool,
    /// The last member is read.
    done: bool,
}

fn corrupt() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the data could not be decompressed")
}

/// Reads past the header of a gzip member; `false` when `from` does not start with one.
fn header(from: &mut impl Read) -> io::Result<bool> {
    let mut from = from.take(MAX_HEADER);
    let mut fixed = Vec::new();
    from.by_ref().take(10).read_to_end(&mut fixed)?;
    let Some(flags) = fixed.get(3).filter(|_| is_gzip(&fixed) && fixed.len() == 10) else {
        return Ok(false);
    };
    let mut byte = || {
        let mut b = [0u8; 1];
        match from.read_exact(&mut b) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Err(corrupt()),
            read => read.map(|()| b[0]),
        }
    };
    if flags & 4 != 0 {
        let extra = u16::from_le_bytes([byte()?, byte()?]);
        for _ in 0..extra {
            byte()?;
        }
    }
    // the file's name and a comment, each ended by a zero
    for bit in [8u8, 16] {
        if flags & bit != 0 {
            while byte()? != 0 {}
        }
    }
    if flags & 2 != 0 {
        byte()?;
        byte()?;
    }
    Ok(true)
}

impl<R: Read> Gunzip<R> {
    /// An error of kind `InvalidData` when `from` is not a gzip file.
    pub(crate) fn new(from: R) -> io::Result<Self> {
        let mut from = BufReader::with_capacity(64 * 1024, from);
        if !header(&mut from)? {
            return Err(corrupt());
        }
        Ok(Self {
            from,
            state: InflateState::new_boxed(DataFormat::Raw),
            bare: false,
            done: false,
        })
    }

    /// Of deflated data alone; what follows its end is not read.
    pub(crate) fn bare(from: R) -> Self {
        Self {
            from: BufReader::with_capacity(64 * 1024, from),
            state: InflateState::new_boxed(DataFormat::Raw),
            bare: true,
            done: false,
        }
    }
}

impl<R: Read> Read for Gunzip<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while !self.done && !out.is_empty() {
            let input = self.from.fill_buf()?;
            let ended = input.is_empty();
            let step = inflate(&mut self.state, input, out, MZFlush::None);
            self.from.consume(step.bytes_consumed);
            match step.status {
                Ok(MZStatus::StreamEnd) if self.bare => self.done = true,
                Ok(MZStatus::StreamEnd) => {
                    // the member's checksum and length, then the next member (or padding)
                    io::copy(&mut self.from.by_ref().take(8), &mut io::sink())?;
                    self.done = !header(&mut self.from)?;
                    self.state = InflateState::new_boxed(DataFormat::Raw);
                }
                Ok(_) | Err(MZError::Buf) if step.bytes_written > 0 || step.bytes_consumed > 0 => {}
                Err(MZError::Buf) if !ended => {}
                _ => return Err(corrupt()),
            }
            if step.bytes_written > 0 {
                return Ok(step.bytes_written);
            }
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gzip file of two members, the first with a name and a comment.
    fn packed(a: &[u8], b: &[u8]) -> Vec<u8> {
        let mut out = vec![0x1f, 0x8b, 8, 8 | 16, 0, 0, 0, 0, 0, 255];
        out.extend(b"name\0a comment\0");
        out.extend(miniz_oxide::deflate::compress_to_vec(a, 6));
        out.extend([0; 8]);
        out.extend([0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255]);
        out.extend(miniz_oxide::deflate::compress_to_vec(b, 6));
        out.extend([0; 8]);
        out
    }

    #[test]
    fn members_are_read_one_after_the_other_and_a_cut_file_is_an_error() {
        let a: Vec<u8> = (0..300_000u32)
            .flat_map(|i| i.wrapping_mul(i).to_le_bytes())
            .collect();
        let file = packed(&a, b"the end");
        let mut all = Vec::new();
        Gunzip::new(file.as_slice())
            .unwrap()
            .read_to_end(&mut all)
            .unwrap();
        assert_eq!(all, [a.as_slice(), b"the end"].concat());
        // hostile input: cut anywhere, or changed, it ends or is an error, without a panic
        for n in (0..file.len()).step_by(4_999) {
            let cut = Gunzip::new(&file[..n]).and_then(|mut g| g.read_to_end(&mut Vec::new()));
            assert!(cut.is_err(), "{n}");
            let mut bad = file.clone();
            bad[n] ^= 0x55;
            if let Ok(g) = Gunzip::new(bad.as_slice()) {
                let _ = g.take(1 << 24).read_to_end(&mut Vec::new());
            }
        }
    }
}
