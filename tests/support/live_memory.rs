//! Count the live bytes of every Rust allocation of a test binary, and run `gos v`.
//!
//! A test binary that includes this file with `#[path]` gets a counting global
//! allocator. [`measure`] gives the most live bytes that a piece of work added. Hold
//! one test in such a binary, so that no other test allocates while it measures.
#![allow(
    dead_code,
    reason = "each test binary that includes this module uses only some of its functions"
)]
use gossil::storage::{AdmissionLimits, Limits, TrackingLimits};
use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The live bytes of every Rust allocation of the process.
static LIVE: AtomicUsize = AtomicUsize::new(0);
/// The most live bytes since the last [`measure`] began.
static PEAK: AtomicUsize = AtomicUsize::new(0);

/// Count the live bytes of each allocation, and forward the allocation to `System`.
struct Counting;

/// Add `size` live bytes and raise the peak.
/// # Arguments
/// * `size` - The bytes allocated.
fn grow(size: usize) {
    let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

// SAFETY: every request and its layout are forwarded unchanged to System.
unsafe impl GlobalAlloc for Counting {
    /// Forward an allocation and count its bytes.
    /// # Safety
    /// The caller must supply a nonzero layout satisfying [`GlobalAlloc::alloc`].
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies GlobalAlloc's valid layout contract.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            grow(layout.size());
        }
        pointer
    }
    /// Forward a zeroed allocation and count its bytes.
    /// # Safety
    /// The caller must supply a nonzero layout satisfying [`GlobalAlloc::alloc_zeroed`].
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies GlobalAlloc's valid layout contract.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            grow(layout.size());
        }
        pointer
    }
    /// Release an allocation and stop counting its bytes.
    /// # Safety
    /// The pointer must be a live allocation from this allocator with the original layout.
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: this is the original pointer and layout from this allocator.
        unsafe { System.dealloc(pointer, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    /// Forward a resize and count the change of its bytes.
    /// # Safety
    /// The pointer and layout must identify a live allocation from this allocator, and
    /// the new size must satisfy [`GlobalAlloc::realloc`].
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller supplies the original allocation and a valid new size.
        let moved = unsafe { System.realloc(pointer, layout, size) };
        if !moved.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            grow(size);
        }
        moved
    }
}

/// The allocator of this test binary.
#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Run `work` and give the most live bytes that it added to those before it.
/// # Arguments
/// * `work` - The code to measure.
/// # Returns
/// The result of `work` and its peak of live bytes over the start.
pub fn measure<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let result = work();
    let peak = PEAK.load(Ordering::Relaxed);
    (result, peak.saturating_sub(base))
}

/// Give the ceilings of one `gos v` command, as `vcs_open::limits` sets them.
/// # Returns
/// The content and parser ceilings of the CLI, with no total.
pub fn cli_limits() -> AdmissionLimits {
    let file: usize = 2_147_418_109;
    AdmissionLimits {
        content: Limits {
            max_stored_bytes: 999_998_976,
            max_output_bytes: u32::try_from(file).unwrap(),
            max_total_stored_bytes: u64::MAX,
            max_total_decoded_bytes: u64::MAX,
        },
        parser: gossil::artifact::ParseLimits {
            input_bytes: file,
            cards: file / 2,
            owned_bytes: 4 * file,
            entries: file / 2,
        },
    }
}

/// Give the tracking ceilings of `gos v commit`.
/// # Returns
/// The path and read ceilings of the CLI.
pub fn tracking() -> TrackingLimits {
    TrackingLimits {
        paths: 4096,
        path_bytes: 4096,
        components: 128,
        retained_bytes: 64 << 20,
        io_buffer_bytes: 65536,
    }
}

/// Run one verb of `gos v` in the fixture home on the repository and checkout `work`.
/// # Arguments
/// * `home` - The fixture home.
/// * `verb` - The verb and its own flags.
/// * `selected` - True to add the repository and checkout selections.
/// # Returns
/// The finished process output.
pub fn vcs(home: &Path, verb: &[&str], selected: bool) -> Output {
    let repo = home.join("repo");
    let mut args = vec!["v", verb[0]];
    if selected {
        args.extend(["--repository", repo.to_str().unwrap(), "--checkout", "work"]);
    }
    args.extend_from_slice(&verb[1..]);
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_gos"));
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("GOSSIL_USER", "tester")
        .current_dir(home.join("root"))
        .args(args)
        .output()
        .unwrap()
}

/// Require a command to succeed.
/// # Arguments
/// * `output` - The finished process output.
pub fn ok(output: &Output) {
    assert!(
        output.status.success(),
        "status {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
}
