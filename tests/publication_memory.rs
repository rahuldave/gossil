//! Count the heap of a commit on `trunk` that publishes a large private working file.
//!
//! A working file of 10,000,000 random bytes is committed on a private branch, then
//! committed again with one more line, so the first version becomes a delta of the
//! second. The working copy then moves to `trunk`, the first version is written back and
//! added, and a commit on `trunk` publishes it. That commit reads the working file,
//! compares it with the stored version, and stores the published version in full.
//!
//! The commit frees the bytes of the file and of the stored version before it publishes.
//! Without each of those frees the commit holds one more copy of the file at its peak. The
//! memory of a process does not show this in a debug build, which holds memory that does
//! not grow with the file. So this test counts the bytes that Rust allocates, through a
//! counting global allocator, while the shared commit runs. On 5 December 2026 the peak
//! was 4.50 times the file, and 5.13 times without either free.
//!
//! SQLite allocates through its own allocator, which the count leaves out. So the count
//! does not see the free of the full bytes in the rewrite in full, which lowers the peak
//! only while SQLite copies the stored form.
//!
//! ## Recommendations
//! Keep this test alone in its binary, because the allocator counts every thread of the
//! process.
use gossil::artifact::ParseLimits;
use gossil::storage::{
    AdmissionLimits, CheckoutView, CommitOptions, InitializeOptions, Limits, LocalOwnerRepository,
    MaterializeKind, PrivateRecordingOutcome, PrivateRecordingRequest, TrackingLimits,
    UpdateRequest,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The size of the file to publish.
const FILE: usize = 10_000_000;

/// The bytes that Rust holds now.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The most bytes that Rust has held since the last reset.
static PEAK: AtomicUsize = AtomicUsize::new(0);

/// A global allocator that counts the bytes held, and their peak, and allocates through
/// the system allocator.
struct Counting;

/// Count bytes that were allocated.
/// # Arguments
/// * `bytes` - The count.
fn grow(bytes: usize) {
    let now = CURRENT.fetch_add(bytes, Ordering::SeqCst) + bytes;
    PEAK.fetch_max(now, Ordering::SeqCst);
}

/// Count bytes that were freed.
/// # Arguments
/// * `bytes` - The count.
fn shrink(bytes: usize) {
    CURRENT.fetch_sub(bytes, Ordering::SeqCst);
}

// SAFETY: each method passes its arguments to the system allocator unchanged, and only
// counts the sizes of the blocks that it returns.
unsafe impl GlobalAlloc for Counting {
    /// Allocate a block, and count it.
    /// # Arguments
    /// * `layout` - The size and alignment.
    /// # Returns
    /// The block, or null.
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc`.
        let block = unsafe { System.alloc(layout) };
        if !block.is_null() {
            grow(layout.size());
        }
        block
    }

    /// Allocate a zeroed block, and count it.
    /// # Arguments
    /// * `layout` - The size and alignment.
    /// # Returns
    /// The block, or null.
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller keeps the contract of `GlobalAlloc::alloc_zeroed`.
        let block = unsafe { System.alloc_zeroed(layout) };
        if !block.is_null() {
            grow(layout.size());
        }
        block
    }

    /// Free a block, and count it.
    /// # Arguments
    /// * `block` - The block.
    /// * `layout` - Its size and alignment.
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller keeps the contract of `GlobalAlloc::dealloc`.
        unsafe { System.dealloc(block, layout) };
        shrink(layout.size());
    }

    /// Resize a block, and count the change.
    /// # Arguments
    /// * `block` - The block.
    /// * `layout` - Its size and alignment.
    /// * `size` - The new size.
    /// # Returns
    /// The resized block, or null, which leaves the old block as it was.
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller keeps the contract of `GlobalAlloc::realloc`.
        let moved = unsafe { System.realloc(block, layout, size) };
        if !moved.is_null() {
            if size > layout.size() {
                grow(size - layout.size());
            } else {
                shrink(layout.size() - size);
            }
        }
        moved
    }
}

#[global_allocator]
/// The allocator of this test binary.
static ALLOCATOR: Counting = Counting;

/// The ceilings of the commands, large enough for the file.
/// # Returns
/// Content and parser ceilings.
fn limits() -> AdmissionLimits {
    AdmissionLimits {
        content: Limits {
            max_stored_bytes: 64 << 20,
            max_output_bytes: 64 << 20,
            max_total_stored_bytes: 1 << 40,
            max_total_decoded_bytes: 1 << 40,
        },
        parser: ParseLimits {
            input_bytes: 4 << 20,
            cards: 65536,
            owned_bytes: 16 << 20,
            entries: 8192,
        },
    }
}

/// The path ceilings, large enough for the file.
/// # Returns
/// Tracking ceilings.
fn tracking() -> TrackingLimits {
    TrackingLimits {
        paths: 16,
        path_bytes: 4096,
        components: 32,
        retained_bytes: 64 << 20,
        io_buffer_bytes: 65536,
    }
}

/// Fill a buffer with bytes that do not compress, from a simple generator.
/// # Arguments
/// * `size` - The count of bytes.
/// # Returns
/// The bytes.
fn random(size: usize) -> Vec<u8> {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    (0..size)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[3]
        })
        .collect()
}

/// Commit the file, and require a new check-in.
/// # Arguments
/// * `owner` - The repository.
/// * `view` - The view of the working copy before the commit.
/// * `branch` - The name of a new private branch, or `None` for the branch of the head.
/// * `second` - The second of the date of the check-in.
/// # Returns
/// The view of the working copy after the commit.
/// # Panics
/// Panics if the commit fails or records nothing.
async fn commit(
    owner: &mut LocalOwnerRepository,
    view: &CheckoutView,
    branch: Option<&str>,
    second: u32,
) -> CheckoutView {
    let date = format!("2026-11-20T00:00:{second:02}");
    let outcome = owner
        .commit_with_options(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: view,
                paths: &["data.bin"],
                actor: b"Owner",
                comment: b"publish",
                date: date.as_bytes(),
            },
            CommitOptions {
                branch,
                ..CommitOptions::default()
            },
            limits(),
            tracking(),
        )
        .await
        .unwrap();
    let PrivateRecordingOutcome::Recorded { view, .. } = outcome else {
        panic!("commit {second} recorded nothing");
    };
    view
}

/// Read how a repository stores one blob.
/// # Arguments
/// * `repo` - The repository.
/// * `content` - The content of the blob.
/// # Returns
/// Whether it is a delta, and whether it is private.
/// # Panics
/// Panics if the repository holds no such blob.
async fn stored(repo: &std::path::Path, content: &[u8]) -> (bool, bool) {
    let hash: String = gossil::content_hash::sha3(content, 256)
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let db = libsql::Builder::new_local(repo).build().await.unwrap();
    let conn = db.connect().unwrap();
    let mut rows = conn
        .query(
            "SELECT EXISTS(SELECT 1 FROM delta d WHERE d.rid=b.rid), EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) FROM blob b WHERE b.uuid=?1",
            [hash],
        )
        .await
        .unwrap();
    let row = rows.next().await.unwrap().expect("the blob of version 1");
    (
        row.get::<i64>(0).unwrap() != 0,
        row.get::<i64>(1).unwrap() != 0,
    )
}

#[tokio::test]
/// The commit on `trunk` that publishes a private file of 10 MB, stored as a delta, holds
/// less than 4.8 times the file in Rust's heap at its peak, which lies between the
/// peaks with and without the frees.
/// # Panics
/// Panics if a step fails, or the peak reaches 4.8 times the file.
async fn publication_frees_the_file_before_it_publishes() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    let root = temp.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    let file = root.join("data.bin");
    let first = random(FILE);
    std::fs::write(&file, &first).unwrap();
    let mut owner = LocalOwnerRepository::initialize(
        &repo,
        InitializeOptions {
            repository_id: "0123456789abcdef0123456789abcdef01234567",
            owner_id: "owner",
            date: "2026-11-20T00:00:00",
            user: b"Owner",
            password: "secret",
            sha1: false,
            content_limits: limits().content,
            parse_limits: limits().parser,
        },
    )
    .await
    .unwrap();
    let view = owner
        .register_checkout("work", &root, limits())
        .await
        .unwrap();
    let view = owner
        .add_files("work", &["data.bin"], &view, limits(), tracking())
        .await
        .unwrap();
    let mut view = commit(&mut owner, &view, Some("feat"), 1).await;
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.extend_from_slice(b"\none more line\n");
    std::fs::write(&file, &bytes).unwrap();
    drop(bytes);
    view = commit(&mut owner, &view, None, 2).await;
    // Move to trunk, which removes the working file, then write version 1 back and add it.
    view = owner
        .update_checkout(
            "work",
            UpdateRequest {
                compartment: None,
                expected: &view,
                version: Some("trunk"),
                kind: MaterializeKind::Update,
                dry_run: false,
                command: "update trunk",
                planned: &Default::default(),
            },
            limits(),
            tracking(),
        )
        .await
        .unwrap()
        .view;
    assert!(!file.exists());
    std::fs::write(&file, &first).unwrap();
    view = owner
        .add_files("work", &["data.bin"], &view, limits(), tracking())
        .await
        .unwrap();
    // Version 1 is a private delta of version 2, so the commit rewrites it in full.
    assert_eq!(stored(&repo, &first).await, (true, true));
    let start = CURRENT.load(Ordering::SeqCst);
    PEAK.store(start, Ordering::SeqCst);
    commit(&mut owner, &view, None, 3).await;
    let above = PEAK.load(Ordering::SeqCst) - start;
    assert!(
        above * 10 < 48 * FILE,
        "the commit on trunk held {above} bytes above its start, {:.2} times the file",
        above as f64 / FILE as f64
    );
    assert_eq!(stored(&repo, &first).await, (false, false));
}
