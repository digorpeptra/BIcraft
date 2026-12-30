//! The blocks of a part, listed where they are read: a chunk's envelope alone says where the next one is, so that listing
//! them all is a read of the disk for each, and small chunks are many. Original bicraft code.
//! Role: read xpress9 (incremental)
//!
//! A part this crate writes has its chunks on a grid. A *cell* is [`DEFAULT_CHUNK_SIZE`] bytes of the decompressed data: one
//! chunk, or several of [`FINE_CHUNK_SIZE`]. A *group* is [`GROUP`] bytes: its first chunk says how many bytes its chunks
//! take in the part ([`sums::Said::takes`]), and so does the first of a cell that was cut for those of the cell
//! ([`crate::datamodel::Appended`]). Opening a part reads one place for each group; the cells of a group are listed when one of
//! them is asked for, and the chunks of a cell too.
//!
//! What a chunk says of the others is believed no further than it is found true: each place reached has a header with
//! its own checksum, of the same session, whose number follows. A part without lengths is listed whole
//! ([`List::All`]); one whose lengths do not hold gives an error, and is then decompressed whole.

use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::datamodel::{
    BANNER_SIZE, CHUNK_HEADER_SIZE, DEFAULT_CHUNK_SIZE, FINE_CHUNK_SIZE, GROUP, Layout, detect_layout,
};
use crate::dec_fast::{Job, SessionParams};
use crate::dec_par::PieceBlocks;
use crate::dec_ranges::{PartReader, PartSource};
use crate::sums::{self, Said};
use crate::{BLOCK_HEADER_SIZE, BlockHeader, WINDOW_SIZE_LOG2_MAX};

/// Cells of a group.
const CELLS: usize = GROUP / DEFAULT_CHUNK_SIZE;

/// Chunks of a cell that was cut, most: a job is numbered by its cell, then its place there.
const CHUNKS: usize = DEFAULT_CHUNK_SIZE / FINE_CHUNK_SIZE;

/// Threads that list at once: they wait for the disk, not for a processor.
const LISTING: usize = 16;

/// The jobs of a part, in order, by increasing numbers.
pub(crate) enum List {
    All { blocks: PieceBlocks, jobs: Vec<Job> },
    Cells(Cells),
}

/// The blocks of a job: the place of each in the part, and its header.
pub(crate) type JobBlocks = PieceBlocks;

impl List {
    /// Job `j`; `None`: there is none, or its place cannot be read. The numbers of its blocks are those of [`List::blocks`].
    pub fn job(&self, j: usize, source: &dyn PartSource) -> Option<Job> {
        match self {
            List::All { jobs, .. } => jobs.get(j).cloned(),
            List::Cells(c) => c.job(j, source),
        }
    }

    /// The blocks of `job`, the one numbered `j`.
    pub fn blocks(&self, j: usize, job: &Job, source: &dyn PartSource) -> Option<JobBlocks> {
        match self {
            List::All { blocks, .. } => blocks.get(job.blocks.clone()).map(<[_]>::to_vec),
            List::Cells(c) => c.block(j, source).map(|b| vec![b]),
        }
    }

    /// The number of the job that has byte `at` of the output, or of the last one before it.
    pub fn at(&self, at: usize, source: &dyn PartSource) -> Option<usize> {
        match self {
            List::All { jobs, .. } => jobs.partition_point(|j| j.out_start <= at).checked_sub(1),
            List::Cells(c) => c.at(at, source),
        }
    }

    /// The number of the job before `j`.
    pub fn before(&self, j: usize, source: &dyn PartSource) -> Option<usize> {
        match self {
            List::All { .. } => j.checked_sub(1),
            List::Cells(c) => match j % CHUNKS {
                0 => c.at((j / CHUNKS * DEFAULT_CHUNK_SIZE).checked_sub(1)?, source),
                _ => j.checked_sub(1),
            },
        }
    }

    /// How many there are.
    pub fn count(&self, source: &dyn PartSource) -> usize {
        match self {
            List::All { jobs, .. } => jobs.len(),
            List::Cells(c) => {
                let cells = 0..c.len.div_ceil(DEFAULT_CHUNK_SIZE);
                cells.filter_map(|i| c.cell(i, source)).map(|c| c.chunks()).sum()
            }
        }
    }

    /// Lists what `ranges` of the output are in, with their blocks when `whole`, on several threads.
    pub fn prepare(&self, ranges: &[Range<usize>], whole: bool, source: &dyn PartSource) {
        if let List::Cells(c) = self {
            c.prepare(ranges, whole, source);
        }
    }
}

/// The start of a chunk: its envelope and the header of its block, alone there.
#[derive(Debug, Clone, Copy)]
struct Head {
    /// Bytes it decodes to, and those it takes in the part with its envelope.
    len: usize,
    takes: usize,
    header: BlockHeader,
    said: Option<Said>,
}

impl Head {
    fn read(reader: &dyn PartReader, at: usize, size: usize) -> Option<Head> {
        const READ: usize = CHUNK_HEADER_SIZE + sums::START;
        let mut bytes = [0; READ];
        let bytes = bytes.get_mut(..READ.min(size.checked_sub(at)?))?;
        reader.read(at, bytes).ok()?;
        let (sizes, block) = bytes.split_first_chunk::<CHUNK_HEADER_SIZE>()?;
        let sizes = u64::from_le_bytes(*sizes);
        let (len, compressed) = (sizes as u32 as usize, (sizes >> 32) as usize);
        let header = BlockHeader::parse(block.get(..BLOCK_HEADER_SIZE)?).ok()?;
        let takes = compressed.checked_add(CHUNK_HEADER_SIZE)?;
        let alone = header.block_size() == compressed && header.original_size as usize == len;
        (alone && len > 0 && at.checked_add(takes)? <= size).then_some(Head {
            len,
            takes,
            header,
            said: sums::of_start(&header, block),
        })
    }

    /// The bytes the chunks it speaks of take.
    fn says(&self) -> Option<usize> {
        self.said.map(|s| s.takes).filter(|t| *t >= self.takes)
    }

    fn block(&self, at: usize) -> (Range<usize>, BlockHeader) {
        let from = at.saturating_add(CHUNK_HEADER_SIZE);
        (from..at.saturating_add(self.takes), self.header)
    }
}

/// The parts whose first chunks say lengths.
pub(crate) struct Cells {
    /// Bytes of the part, and of the output.
    size: usize,
    len: usize,
    signature: u32,
    params: SessionParams,
    groups: Vec<Group>,
}

struct Group {
    place: Range<usize>,
    /// The number of its first block.
    first: u32,
    cells: OnceLock<Option<Vec<Cell>>>,
}

struct Cell {
    place: Range<usize>,
    len: usize,
    /// Its first chunk, and the number of its first block.
    head: Head,
    first: u32,
    /// Its blocks, when it was cut.
    cut: Option<OnceLock<Option<JobBlocks>>>,
}

impl Cell {
    fn chunks(&self) -> usize {
        match self.cut {
            Some(_) => self.len.div_ceil(FINE_CHUNK_SIZE),
            None => 1,
        }
    }
}

impl Cells {
    /// Those of the part `source`; `None`: it does not say where its groups are.
    pub fn of(source: &dyn PartSource) -> Option<Cells> {
        let size = source.size();
        let reader = source.reader().ok()?;
        let mut banner = [0; BANNER_SIZE];
        reader.read(0, &mut banner).ok()?;
        if detect_layout(&banner).ok()? != Layout::SingleThreaded {
            return None;
        }
        let mut groups = Vec::new();
        let (mut at, mut session) = (BANNER_SIZE, None);
        while at < size {
            let head = Head::read(&*reader, at, size)?;
            let own = (head.header.session_signature, SessionParams::of(&head.header));
            let same = *session.get_or_insert(own) == own;
            let end = at.checked_add(head.says()?).filter(|e| *e <= size && same)?;
            groups.push(Group {
                place: at..end,
                first: head.header.block_index,
                cells: OnceLock::new(),
            });
            at = end;
        }
        let (signature, params) = session.filter(|s| s.1.window_size_log2 <= WINDOW_SIZE_LOG2_MAX)?;
        let last = groups.len().checked_sub(1)?;
        let mut cells = Cells {
            size,
            len: 0,
            signature,
            params,
            groups,
        };
        // (the last group says how many bytes there are)
        let tail: usize = cells.group(last, source)?.iter().map(|c| c.len).sum();
        cells.len = last.checked_mul(GROUP)?.checked_add(tail)?;
        (cells.groups.first()?.first == 0).then_some(cells)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether a chunk is one of this part's session, its block numbered `number`.
    fn follows(&self, head: &Head, number: u32) -> bool {
        head.header.session_signature == self.signature
            && head.header.block_index == number
            && SessionParams::of(&head.header) == self.params
    }

    fn group(&self, g: usize, source: &dyn PartSource) -> Option<&[Cell]> {
        let group = self.groups.get(g)?;
        let cells = group
            .cells
            .get_or_init(|| self.listed(g, &*source.reader().ok()?));
        cells.as_deref()
    }

    /// The cells of group `g`.
    fn listed(&self, g: usize, reader: &dyn PartReader) -> Option<Vec<Cell>> {
        let group = self.groups.get(g)?;
        let following = self.groups.get(g.checked_add(1)?);
        let (mut at, mut number) = (group.place.start, group.first);
        let mut cells: Vec<Cell> = Vec::with_capacity(CELLS);
        while at < group.place.end {
            let head = Head::read(reader, at, self.size)?;
            if cells.len() == CELLS || !self.follows(&head, number) {
                return None;
            }
            let says = head.says().filter(|_| !cells.is_empty());
            // (one shorter than a cut is the last of the part, whole or cut alike)
            let cell = if head.len != FINE_CHUNK_SIZE {
                Cell {
                    place: at..at.checked_add(head.takes)?,
                    len: head.len,
                    head,
                    first: number,
                    cut: None,
                }
            } else if let Some(end) = says.and_then(|s| at.checked_add(s)).filter(|e| *e < self.size) {
                Cell {
                    place: at..end,
                    len: DEFAULT_CHUNK_SIZE,
                    head,
                    first: number,
                    cut: Some(OnceLock::new()),
                }
            } else {
                // the first cell of the group, whose chunk speaks of the group, or the last of the part
                let blocks = self.walked(reader, at, number, group.place.end)?;
                let len = blocks.iter().map(|(_, h)| h.original_size as usize).sum();
                Cell {
                    place: at..blocks.last()?.0.end,
                    len,
                    head,
                    first: number,
                    cut: Some(OnceLock::from(Some(blocks))),
                }
            };
            at = cell.place.end;
            number = number.checked_add(u32::try_from(cell.chunks()).ok()?)?;
            cells.push(cell);
        }
        let full = |c: &Cell| c.len == DEFAULT_CHUNK_SIZE;
        let (last, others) = cells.split_last()?;
        let right = at == group.place.end
            && others.iter().all(full)
            && last.len <= DEFAULT_CHUNK_SIZE
            && following.is_none_or(|f| f.first == number && cells.len() == CELLS && full(last));
        right.then_some(cells)
    }

    /// The chunks of the cell that starts at `at` with block `number`, up to `end` at most.
    fn walked(&self, reader: &dyn PartReader, at: usize, number: u32, end: usize) -> Option<JobBlocks> {
        let (mut at, mut number, mut len) = (at, number, 0usize);
        let mut blocks = Vec::with_capacity(CHUNKS);
        while len < DEFAULT_CHUNK_SIZE && at < end {
            let head = Head::read(reader, at, self.size)?;
            // (each has its place on the grid: none but the last is shorter)
            if !self.follows(&head, number)
                || head.len > FINE_CHUNK_SIZE
                || !len.is_multiple_of(FINE_CHUNK_SIZE)
            {
                return None;
            }
            blocks.push(head.block(at));
            len = len.checked_add(head.len)?;
            at = at.checked_add(head.takes)?;
            number = number.checked_add(1)?;
        }
        Some(blocks)
    }

    fn cell(&self, i: usize, source: &dyn PartSource) -> Option<&Cell> {
        self.group(i / CELLS, source)?.get(i % CELLS)
    }

    /// The blocks of a cell that was cut.
    fn chunks_of<'c>(&self, cell: &'c Cell, source: &dyn PartSource) -> Option<&'c JobBlocks> {
        let blocks = cell.cut.as_ref()?.get_or_init(|| {
            let blocks = self.walked(
                &*source.reader().ok()?,
                cell.place.start,
                cell.first,
                cell.place.end,
            )?;
            let right = blocks.len() == cell.chunks() && blocks.last()?.0.end == cell.place.end;
            right.then_some(blocks)
        });
        blocks.as_ref()
    }

    fn at(&self, at: usize, source: &dyn PartSource) -> Option<usize> {
        let at = at.min(self.len.checked_sub(1)?);
        let i = at / DEFAULT_CHUNK_SIZE;
        let chunk = match self.cell(i, source)?.cut {
            Some(_) => at % DEFAULT_CHUNK_SIZE / FINE_CHUNK_SIZE,
            None => 0,
        };
        Some(i.saturating_mul(CHUNKS).saturating_add(chunk))
    }

    fn job(&self, j: usize, source: &dyn PartSource) -> Option<Job> {
        let (i, chunk) = (j / CHUNKS, j % CHUNKS);
        let cell = self.cell(i, source).filter(|c| chunk < c.chunks())?;
        let within = chunk * FINE_CHUNK_SIZE;
        let left = cell.len.saturating_sub(within);
        Some(Job {
            blocks: 0..1,
            out_start: i.checked_mul(DEFAULT_CHUNK_SIZE)?.checked_add(within)?,
            out_len: if cell.cut.is_some() {
                left.min(FINE_CHUNK_SIZE)
            } else {
                left
            },
            session_start: 0,
            params: self.params,
        })
    }

    fn block(&self, j: usize, source: &dyn PartSource) -> Option<(Range<usize>, BlockHeader)> {
        let cell = self.cell(j / CHUNKS, source)?;
        match cell.cut {
            Some(_) => self.chunks_of(cell, source)?.get(j % CHUNKS).cloned(),
            None => j
                .is_multiple_of(CHUNKS)
                .then(|| cell.head.block(cell.place.start)),
        }
    }

    fn prepare(&self, ranges: &[Range<usize>], whole: bool, source: &dyn PartSource) {
        let numbers = |size: usize| {
            let of = |r: &Range<usize>| r.start / size..r.end.min(self.len).div_ceil(size);
            let mut all: Vec<usize> = ranges.iter().filter(|r| !r.is_empty()).flat_map(of).collect();
            all.sort_unstable();
            all.dedup();
            all
        };
        let mut groups = numbers(GROUP);
        groups.retain(|g| self.groups.get(*g).is_some_and(|g| g.cells.get().is_none()));
        each(&groups, source, |g| {
            self.group(g, source);
        });
        if !whole {
            return;
        }
        let mut cells = numbers(DEFAULT_CHUNK_SIZE);
        let unlisted = |c: &Cell| c.cut.as_ref().is_some_and(|b| b.get().is_none());
        cells.retain(|i| self.cell(*i, source).is_some_and(unlisted));
        each(&cells, source, |i| {
            if let Some(cell) = self.cell(i, source) {
                self.chunks_of(cell, source);
            }
        });
    }
}

/// `f` of each of `these`, on several threads when it waits for a disk.
fn each(these: &[usize], source: &dyn PartSource, f: impl Fn(usize) + Sync) {
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some(i) = these.get(next.fetch_add(1, Ordering::Relaxed)) {
            f(*i);
        }
    };
    let threads = if source.waits() {
        LISTING.min(these.len())
    } else {
        1
    };
    std::thread::scope(|scope| {
        for _ in 1..threads {
            // (what no thread does is done here)
            let _ = std::thread::Builder::new().spawn_scoped(scope, work);
        }
        work();
    });
}
