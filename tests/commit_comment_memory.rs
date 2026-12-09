//! Measure the memory of a commit with a long comment.
//!
//! A commit builds the manifest, parses it, stores it and writes the comment to the
//! `event` row. Up to 0.28.8 it parsed the manifest twice, with a copy of the manifest
//! in each parse, and copied the decoded comment once more for the row. So the Rust
//! side of the commit held about seven copies of the comment at once. Now it parses
//! once, after it stores the manifest, and the parse keeps the manifest without a copy.
//! It holds about three copies, which are the comment of the request, the manifest
//! and the decoded comment. This test counts
//! the live bytes of every Rust allocation, and not the memory of SQLite. The binary
//! holds one test, so that no other test allocates while it measures.
use gossil::storage::{
    CommitOptions, LocalOwnerRepository, PrivateRecordingOutcome, PrivateRecordingRequest,
};

#[path = "support/live_memory.rs"]
mod live_memory;
use live_memory::{cli_limits, measure, ok, tracking, vcs};

/// The bytes of the comment, above the 32,000,000 bytes of the largest version that
/// the content cache keeps, so that the cache holds no copy.
const COMMENT: usize = 40_000_000;

/// Give a comment of `size` bytes that needs no escape and that compresses poorly,
/// as base64 text does, so that the stored manifest is about as large as the comment.
/// # Arguments
/// * `size` - The bytes of the comment.
/// # Returns
/// The comment.
fn comment(size: usize) -> Vec<u8> {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    (0..size)
        .map(|_| {
            // xorshift64: a fixed sequence, enough to defeat the compressor.
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            DIGITS[(state >> 58) as usize]
        })
        .collect()
}

#[test]
/// The commit of a check-in with a comment of [`COMMENT`] bytes holds less than three
/// and a half copies of the comment in Rust allocations, the comment of the request
/// included. Up to 0.28.8 it held about seven.
/// # Panics
/// Panics if the commit fails or holds more.
fn the_commit_holds_few_copies_of_a_long_comment() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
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
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (recorded, peak) = measure(|| {
        // The comment of the request counts as one copy, as the CLI holds it.
        let text = comment(COMMENT);
        runtime.block_on(async {
            let mut owner = LocalOwnerRepository::open(&repo, cli_limits())
                .await
                .unwrap();
            let view = owner.checkout_view("work", cli_limits()).await.unwrap();
            // The check-in starts the private branch `work`.
            let options = CommitOptions {
                branch: Some("work"),
                ..CommitOptions::default()
            };
            owner
                .commit_with_options(
                    "work",
                    PrivateRecordingRequest {
                        clock: None,
                        hash_every_file: false,
                        expected: &view,
                        paths: &["file"],
                        actor: b"tester",
                        comment: &text,
                        date: b"2026-11-21T00:00:00",
                    },
                    options,
                    cli_limits(),
                    tracking(),
                )
                .await
                .unwrap()
        })
    });
    assert!(matches!(recorded, PrivateRecordingOutcome::Recorded { .. }));
    eprintln!("comment {COMMENT}, commit {peak}");
    assert!(peak < COMMENT * 7 / 2, "the commit held {peak} bytes");
    // The check-in is whole: the full proof accepts it.
    ok(&vcs(
        home,
        &["verify", "--repository", repo.to_str().unwrap()],
        false,
    ));
}
