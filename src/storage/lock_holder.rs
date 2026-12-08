//! Name the process that holds the write lock of a repository.
//!
//! In WAL mode SQLite takes the write lock as a POSIX lock on byte 120 of the
//! shared-memory file `REPO-shm`. The kernel keeps that lock with the process that
//! holds it, and drops it when the process ends, also when it crashes. So
//! `fcntl(F_GETLK)` on that byte names the process that holds the lock now, and never
//! a process that is gone. Stock Fossil takes the same lock, so the holder can be a
//! stock command too.
//!
//! A process loses each POSIX lock on a file when it closes any descriptor of that
//! file. The command that asks may hold the shared-memory file open through SQLite,
//! with locks of its own. So the module never closes a descriptor that it opened on
//! the file. It keeps one for each file for the life of the process.
//!
//! ## Recommendations
//! Name only what the kernel reports at the time of the refusal. Do not write a note
//! of the holder into a file, which a crash would leave behind.
use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The byte of the shared-memory file that SQLite locks for its one writer:
/// `UNIX_SHM_BASE` (120) plus `WAL_WRITE_LOCK` (0).
const WRITE_LOCK_BYTE: libc::off_t = 120;

/// A descriptor of one shared-memory file, with the device and inode of the file.
type Opened = (u64, u64, File);

/// The descriptors that the module opened, by path. They stay open until the process
/// ends.
static OPENED: Mutex<BTreeMap<PathBuf, Vec<Opened>>> = Mutex::new(BTreeMap::new());

/// Describe the process that holds the write lock of a database in WAL mode.
/// # Arguments
/// * `database` - The path of the database, as SQLite opened it.
/// # Returns
/// A phrase such as `process 4242 (gos v commit, started 2026-12-08 09:12:03 UTC)
/// holds the write lock`, or `None` when no other process holds it or the holder
/// cannot be read.
pub(super) fn describe(database: &Path) -> Option<String> {
    let mut shm = database.as_os_str().to_owned();
    shm.push("-shm");
    let shm = PathBuf::from(shm);
    let mut opened = OPENED.lock().ok()?;
    let metadata = std::fs::metadata(&shm).ok()?;
    let files = opened.entry(shm.clone()).or_default();
    let index = match files
        .iter()
        .position(|(device, inode, _)| (*device, *inode) == (metadata.dev(), metadata.ino()))
    {
        Some(index) => index,
        None => {
            // The descriptor is kept from here on, so no path of this function closes it.
            files.push((metadata.dev(), metadata.ino(), File::open(&shm).ok()?));
            files.len() - 1
        }
    };
    let file = &files.get(index)?.2;
    let pid = holder(file)?;
    let before = process(pid);
    // The facts belong to the holder only if the same process still holds the lock
    // after they were read, and its start time did not change.
    let stable = holder(file) == Some(pid) && process(pid) == before;
    let facts = before.map_or(String::new(), |(command, started)| {
        format!(" ({command}, started {started})")
    });
    stable.then(|| format!("process {pid}{facts} holds the write lock"))
}

/// Give the process that holds the write lock byte of a shared-memory file.
/// # Arguments
/// * `file` - A descriptor of the file, which the module never closes.
/// # Returns
/// The process ID, or `None` when no other process holds the byte.
fn holder(file: &File) -> Option<i32> {
    // SAFETY: flock is plain data, and zero is a valid value of each field.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    lock.l_start = WRITE_LOCK_BYTE;
    lock.l_len = 1;
    // SAFETY: the descriptor is open, and F_GETLK writes only into `lock`.
    let status = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) };
    (status == 0 && i32::from(lock.l_type) != libc::F_UNLCK && lock.l_pid > 0).then_some(lock.l_pid)
}

/// Give the command words and the start time of a process.
/// # Arguments
/// * `pid` - The process ID.
/// # Returns
/// The program and its first words that are not options, such as `gos v commit`, and
/// the start time in UTC, or `None` where the system does not show them.
#[cfg(target_os = "linux")]
fn process(pid: i32) -> Option<(String, String)> {
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let mut words = line
        .split(|byte| *byte == 0)
        .filter(|word| !word.is_empty())
        .map(|word| String::from_utf8_lossy(word).into_owned());
    let program = words.next()?;
    let program = program.rsplit('/').next().unwrap_or(&program).to_owned();
    let mut command = vec![program];
    command.extend(words.take_while(|word| !word.starts_with('-')).take(2));
    // A long word, such as a path, is cut, so the message stays one short line.
    let command: String = command.join(" ").chars().take(80).collect();
    // Field 22 of /proc/PID/stat is the start time in clock ticks after boot. The name
    // in field 2 may hold spaces, so the fields are counted after its closing `)`.
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields = stat.rsplit_once(')')?.1;
    let ticks: u64 = fields.split_whitespace().nth(19)?.parse().ok()?;
    let boot = std::fs::read_to_string("/proc/stat").ok()?;
    let boot = boot.lines().find_map(|line| line.strip_prefix("btime "))?;
    let boot: i64 = boot.trim().parse().ok()?;
    // SAFETY: sysconf reads a constant of the system.
    let hertz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    let seconds = boot.checked_add(i64::try_from(ticks / hertz.max(1)).ok()?)?;
    let started = chrono::DateTime::from_timestamp(seconds, 0)?;
    let started = started.format("%Y-%m-%d %H:%M:%S UTC").to_string();
    Some((command, started))
}

/// Give the command words and the start time of a process.
/// # Arguments
/// * `pid` - The process ID.
/// # Returns
/// `None`, because this system has no `/proc`.
#[cfg(not(target_os = "linux"))]
fn process(_pid: i32) -> Option<(String, String)> {
    None
}

#[cfg(test)]
#[path = "../../tests/support/storage_lock_holder.rs"]
mod tests;
