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
//! After the change that made the proof compare each check-in as it walks, the proof
//! held 24.0 MB.
//! The source of 0.25.0, which kept each manifest and its parse, held 10.0 MB,
//! 66.0 MB and 68.0 MB.
use gossil::storage::{
    CommitOptions, LocalOwnerRepository, PrivateRecordingOutcome, PrivateRecordingRequest,
};
use std::path::Path;

#[path = "support/live_memory.rs"]
mod live_memory;
use live_memory::{cli_limits, measure, ok, tracking, vcs};

/// The bytes of the comment of each check-in. The content cache keeps an artifact of
/// up to 32,000,000 bytes, so it keeps each of these manifests.
const COMMENT: usize = 2_000_000;
/// The check-ins of the history.
const CHECKINS: usize = 8;

/// Make the repository, open the checkout `work` and track one working file.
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
        // The first check-in starts the private branch `work`, and the others follow it.
        let options = CommitOptions {
            branch: (n == 0).then_some("work"),
            ..CommitOptions::default()
        };
        let outcome = owner
            .commit_with_options(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["file"],
                    actor: b"tester",
                    comment: &comment,
                    date: format!("2026-11-21T00:00:{n:02}").as_bytes(),
                },
                options,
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
/// its parse, about three comments for each check-in. The proof compares each
/// check-in as it walks, and keeps the cards of none, so besides the cache it holds
/// the manifest, the parse and the `event` row of one check-in, about four comments.
/// Up to 0.28.1 it kept the comment of each check-in and read the whole `event`
/// table, about three comments for each check-in with the cache.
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
    // The proof holds the cache and five comments at most.
    assert!(proof < cache + 5 * COMMENT, "proof held {proof} bytes");
}
