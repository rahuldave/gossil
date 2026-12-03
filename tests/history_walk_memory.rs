//! Measure the memory that a walk of the history holds, for `timeline` and `verify`.
//!
//! The walk keeps the facts of each check-in and drops its manifest and the parse of
//! the manifest. This test counts the live bytes of every Rust allocation, and fails
//! if a page or the proof holds each manifest that it walked. Each check-in has a
//! comment of [`COMMENT`] bytes, so the manifests are much larger than the other
//! allocations. The content cache of the chain reader may keep a copy of each manifest
//! that it reads, so each bound below allows one manifest for each check-in for it.
//! The binary holds one test, so that no other test allocates while it measures.
//!
//! In a debug build of the change that made the walk drop each manifest, the first
//! page held 8.0 MB, the page of the oldest check-in 22.0 MB and the proof 48.0 MB.
//! The source of 0.25.0, which kept each manifest and its parse, held 10.0 MB,
//! 66.0 MB and 68.0 MB.
use gossil::storage::{
    AdmissionLimits, Limits, LocalOwnerRepository, PathScope, PrivateRecordingOutcome,
    PrivateRecordingRequest, TrackingLimits,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::process::Output;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The bytes of the comment of each check-in. The content cache keeps an artifact of
/// up to 32,000,000 bytes, so it keeps each of these manifests.
const COMMENT: usize = 2_000_000;
/// The check-ins of the history.
const CHECKINS: usize = 8;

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
fn measure<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let result = work();
    let peak = PEAK.load(Ordering::Relaxed);
    (result, peak.saturating_sub(base))
}

/// Give the ceilings of one `gos v` command, as `vcs_open::limits` sets them.
/// # Returns
/// The content and parser ceilings of the CLI, with no total.
fn cli_limits() -> AdmissionLimits {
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
fn tracking() -> TrackingLimits {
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
fn vcs(home: &Path, verb: &[&str], selected: bool) -> Output {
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
fn ok(output: &Output) {
    assert!(
        output.status.success(),
        "status {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Make the repository, open the checkout `work` and track one private file.
/// # Arguments
/// * `home` - An empty fixture home.
fn fixture(home: &Path) {
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    let init = ["init", "--date-override", "2026-11-20T00:00:00"];
    ok(&vcs(
        home,
        &[&init[..], &[repo.to_str().unwrap()]].concat(),
        false,
    ));
    let root = root.canonicalize().unwrap();
    ok(&vcs(
        home,
        &["open", "--root", root.to_str().unwrap()],
        true,
    ));
    std::fs::write(root.join("file"), "content").unwrap();
    ok(&vcs(home, &["add", "--path", "file"], true));
    ok(&vcs(
        home,
        &["scope", "--scope", "private", "--path", "file"],
        true,
    ));
}

/// Commit [`CHECKINS`] check-ins, each with a comment of [`COMMENT`] bytes.
/// # Arguments
/// * `owner` - The open repository.
/// * `home` - The fixture home.
async fn commit(owner: &mut LocalOwnerRepository, home: &Path) {
    let comment = vec![b'c'; COMMENT];
    let mut view = owner.checkout_view("work", cli_limits()).await.unwrap();
    for n in 0..CHECKINS {
        std::fs::write(home.join("root/file"), format!("content {n}")).unwrap();
        let outcome = owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    hash_every_file: false,
                    expected: &view,
                    paths: &["file"],
                    scope: PathScope::Private,
                    actor: b"tester",
                    comment: &comment,
                    date: format!("2026-11-21T00:00:{n:02}").as_bytes(),
                },
                cli_limits(),
                tracking(),
            )
            .await
            .unwrap();
        let PrivateRecordingOutcome::Recorded { view: next, .. } = outcome else {
            panic!("check-in {n} recorded nothing");
        };
        view = next;
    }
}

#[test]
/// A page and the proof hold the facts of each check-in, not its manifest.
///
/// A page of the oldest check-in walks every manifest. The content cache may keep a
/// copy of each, one comment for each check-in. Besides the cache, the page holds
/// the comment that it prints and the manifest and parse that it reads, about three
/// comments, as the first page does. Up to 0.25.0 it also kept each manifest and
/// its parse, about three comments for each check-in. The proof keeps the comment of
/// each check-in and reads the event table, which holds it again, so with the cache it
/// holds about three comments for each check-in. Up to 0.25.0 it held more than
/// four.
/// # Panics
/// Panics if a page or the proof holds more than these bounds.
fn a_walk_holds_the_facts_of_each_check_in_and_not_its_manifest() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fixture(home);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut owner = LocalOwnerRepository::open(home.join("repo"), cli_limits())
            .await
            .unwrap();
        commit(&mut owner, home).await;
    });
    let page = |offset: usize| {
        runtime.block_on(async {
            let mut owner = LocalOwnerRepository::open(home.join("repo"), cli_limits())
                .await
                .unwrap();
            owner
                .recorded_timeline_page("work", offset, 1, cli_limits())
                .await
                .unwrap()
        })
    };
    let (newest, shallow) = measure(|| page(0));
    let (oldest, deep) = measure(|| page(CHECKINS - 1));
    assert_eq!(newest[0].comment.len(), COMMENT);
    assert_eq!(oldest[0].comment.len(), COMMENT);
    assert_ne!(newest[0].hash, oldest[0].hash);
    let (summary, proof) = measure(|| {
        runtime.block_on(async {
            let mut owner = LocalOwnerRepository::open(home.join("repo"), cli_limits())
                .await
                .unwrap();
            owner.verify(cli_limits()).await.unwrap()
        })
    });
    assert_eq!(summary.checkins, CHECKINS);
    eprintln!(
        "comments of {COMMENT} bytes: page 0 {shallow}, page {} {deep}, proof {proof}",
        CHECKINS - 1
    );
    // The deep page holds the cache and five comments at most.
    let cache = CHECKINS * COMMENT;
    assert!(deep < cache + 5 * COMMENT, "deep page held {deep} bytes");
    assert!(shallow < 5 * COMMENT, "first page held {shallow} bytes");
    // The proof holds three and a half comments for each check-in at most.
    assert!(proof < 7 * cache / 2, "proof held {proof} bytes");
}
