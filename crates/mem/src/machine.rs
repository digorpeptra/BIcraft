//! The memory of a machine whose system does not say it in files (Windows, macOS): the few numbers read there, and
//! what of them a process may have, by the rules [`crate::holdable_bytes`] has on Linux.
//!
//! The rules are functions of the numbers, so that they are tested on any system; only [`read`] asks the system,
//! through crates that hold the `unsafe` calls (`winsafe`, `sysinfo`, `memory-stats`).
//!
//! Role: read memory

/// What Windows says (`GlobalMemoryStatusEx`,
/// <https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/ns-sysinfoapi-memorystatusex>).
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Windows {
    /// The physical memory.
    pub physical: u64,
    /// What of it can be had without writing anything to disk first.
    pub physical_left: u64,
    /// What can be committed, by the whole system (its memory and its page files) or by this process when that is less.
    pub commit: u64,
    /// What this process can still commit.
    pub commit_left: u64,
}

/// What macOS says (`host_statistics64` and `vm.swapusage`, as `sysinfo` adds them up).
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mac {
    /// The physical memory.
    pub physical: u64,
    /// What cannot be had back as it is: what programs hold but for what they said can be purged, what is wired, and
    /// what the compressed pages take.
    pub used: u64,
    /// The pages that are free, or can be had by compressing or dropping what is in them (the system's own measure of
    /// what is available: XNU, `doc/vm/memorystatus_notify.md`).
    pub pageable: u64,
    /// What is free in the swap files there are.
    pub swap_left: u64,
}

/// The memory a process may use at most and what is left for it now, as the least of what bounds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Room {
    pub all: u64,
    pub left: u64,
}

#[cfg(any(windows, test))]
impl Windows {
    /// The page files are room as swap space is on Linux, up to what may still be committed: past it an allocation fails,
    /// whatever memory is free. A process that may commit less than the machine has (a job's limit) has that.
    pub(crate) fn room(self) -> Room {
        let files = self.commit.saturating_sub(self.physical);
        Room {
            all: self.physical.min(self.commit),
            left: self.physical_left.saturating_add(files).min(self.commit_left),
        }
    }
}

#[cfg(any(target_os = "macos", test))]
impl Mac {
    /// Free pages, those of files and those that can be purged are room, and what is free of the swap files; so is a
    /// quarter of what the other programs hold uncompressed: the system compresses what they do not use before anything
    /// else, here half of it to half its size (estimated). `held`: what this process holds, which is not others'.
    pub(crate) fn room(self, held: u64) -> Room {
        let there = self.physical.saturating_sub(self.used);
        let others = self.pageable.saturating_sub(there).saturating_sub(held);
        Room {
            all: self.physical,
            left: there.saturating_add(others / 4).saturating_add(self.swap_left),
        }
    }
}

/// What the system says now; `None` where it does not answer, or where files say it (Linux).
#[cfg(windows)]
pub(crate) fn read() -> Option<Windows> {
    let m = winsafe::GlobalMemoryStatusEx().ok()?;
    Some(Windows {
        physical: m.ullTotalPhys,
        physical_left: m.ullAvailPhys,
        commit: m.ullTotalPageFile,
        commit_left: m.ullAvailPageFile,
    })
    .filter(|w| w.physical > 0 && w.commit > 0)
}

/// What the system says now; `None` where it does not answer.
#[cfg(target_os = "macos")]
pub(crate) fn read() -> Option<Mac> {
    use std::sync::{Mutex, PoisonError};
    use sysinfo::{MemoryRefreshKind, System};
    // (one for the process: each new one asks the kernel for its port and lists the processors)
    static SYSTEM: Mutex<Option<System>> = Mutex::new(None);
    let mut kept = SYSTEM.lock().unwrap_or_else(PoisonError::into_inner);
    let system = kept.get_or_insert_with(System::new);
    system.refresh_memory_specifics(MemoryRefreshKind::everything());
    Some(Mac {
        physical: system.total_memory(),
        used: system.used_memory(),
        pageable: system.available_memory(),
        swap_left: system.free_swap(),
    })
    // (a failed call leaves zeros)
    .filter(|m| m.physical > 0 && m.used > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    /// A computer of 8 GB of which other programs hold 5, its page file of 2.
    const PC: Windows = Windows {
        physical: 8 * GB,
        physical_left: 3 * GB,
        commit: 10 * GB,
        commit_left: 4 * GB,
    };

    #[test]
    fn on_windows_what_may_be_committed_bounds_the_memory_that_is_free() {
        let room = PC.room();
        assert_eq!(room.all, PC.physical);
        // memory that is free, and page files beside it
        assert!(room.left > PC.physical_left && room.left <= PC.commit_left);
        // programs that reserved much and use little of it: an allocation fails with memory free
        let promised = Windows {
            commit_left: GB,
            ..PC
        };
        assert_eq!(promised.room().left, GB);
        // what is committed is little beside what caches and drivers hold: no more than there is
        let held_elsewhere = Windows {
            commit_left: 9 * GB,
            ..PC
        };
        assert_eq!(held_elsewhere.room().left, 5 * GB);
        // a process whose job lets it commit 2 GB, 1.5 of them left
        let job = Windows {
            commit: 2 * GB,
            commit_left: 3 * GB / 2,
            ..PC
        };
        assert_eq!(
            job.room(),
            Room {
                all: 2 * GB,
                left: 3 * GB / 2
            }
        );
    }

    /// A Mac of 8 GB: 5 used (1 of them wired, 1 the compressed pages, 3 programs' own), the rest free or files'.
    const MAC: Mac = Mac {
        physical: 8 * GB,
        used: 5 * GB,
        pageable: 6 * GB,
        swap_left: 0,
    };

    #[test]
    fn on_a_mac_what_can_be_dropped_or_compressed_is_room() {
        let room = MAC.room(0);
        assert_eq!(room.all, MAC.physical);
        // what is free or the files', and some of what the others hold, never all of it
        assert!(room.left > 3 * GB && room.left < MAC.pageable);
        // what a program says can be purged is not used any more
        let purgeable = Mac { used: 4 * GB, ..MAC };
        assert!(purgeable.room(0).left > room.left);
        // more is compressed: the pages it takes are used, and no longer pageable
        let compressed = Mac {
            used: 6 * GB,
            pageable: 5 * GB,
            ..MAC
        };
        assert!(compressed.room(0).left < room.left);
        // what this process holds is not the others' to be compressed
        assert_eq!(MAC.room(3 * GB).left, 3 * GB);
        let swap = Mac { swap_left: GB, ..MAC };
        assert_eq!(swap.room(0).left, room.left + GB);
    }
}
