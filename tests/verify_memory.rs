//! Measure the memory of the full proof of a history with many files.
//!
//! The proof walks the history and compares the rows of each check-in as it walks.
//! It keeps the files of the newest check-in and of the one check-in that waits for
//! its parent, and a few facts of each other check-in. Up to 0.28.1 it kept the files
//! of every check-in, and the expected rows of every table, so its memory grew with
//! the files of the history. This test counts the live bytes of every Rust allocation
//! and fails if the proof holds the files of each check-in. The binary holds one test,
//! so that no other test allocates while it measures.
use gossil::storage::{
    CommitOptions, LocalOwnerRepository, PrivateRecordingOutcome, PrivateRecordingRequest,
};
use std::path::Path;

#[path = "support/live_memory.rs"]
mod live_memory;
use live_memory::{cli_limits, measure, ok, tracking, vcs};

/// The files of each check-in.
const FILES: usize = 400;
/// The check-ins of the history.
const CHECKINS: usize = 40;

/// Give the path of one file, long so that the file list of a check-in is large.
/// # Arguments
/// * `n` - The number of the file.
/// # Returns
/// The path.
fn path(n: usize) -> String {
    format!("{}/file-{n:04}", "d".repeat(120))
}

/// Make the repository, open the checkout `work` and track [`FILES`] working files.
/// # Arguments
/// * `home` - An empty fixture home.
fn fixture(home: &Path) {
    let root = home.join("root");
    std::fs::create_dir_all(root.join("d".repeat(120))).unwrap();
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
    for n in 0..FILES {
        std::fs::write(root.join(path(n)), format!("file {n}")).unwrap();
    }
    ok(&vcs(home, &["add", "--path", "."], true));
}

/// Commit [`CHECKINS`] check-ins of every file, each with one changed file.
/// # Arguments
/// * `owner` - The open repository.
/// * `home` - The fixture home.
async fn commit(owner: &mut LocalOwnerRepository, home: &Path) {
    let paths: Vec<String> = (0..FILES).map(path).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut view = owner.checkout_view("work", cli_limits()).await.unwrap();
    for n in 0..CHECKINS {
        if n > 0 {
            std::fs::write(home.join("root").join(path(n)), format!("change {n}")).unwrap();
        }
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
                    paths: &paths,
                    actor: b"tester",
                    comment: format!("change {n}").as_bytes(),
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
/// The proof holds the files of two check-ins, not the files of each one.
///
/// Each manifest lists [`FILES`] files of about 200 bytes each. The content cache may
/// keep a copy of each manifest that the walk reads, one manifest for each check-in.
/// Besides the cache, the proof holds the manifest and the parse that it reads, and
/// the files of two check-ins. In a debug build that was 0.68 MB over the cache of
/// 3.2 MB, about nine manifests. Up to 0.28.1 it kept the files of each check-in and
/// the expected `mlink` and `filename` rows, and held 5.2 MB over the cache, about 65
/// manifests.
/// # Panics
/// Panics if the proof holds more than the cache and 16 manifests.
fn the_proof_holds_the_files_of_two_check_ins() {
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
    let (summary, proof) = measure(|| {
        runtime.block_on(async {
            let mut owner = LocalOwnerRepository::open(home.join("repo"), cli_limits())
                .await
                .unwrap();
            owner.verify(cli_limits()).await.unwrap()
        })
    });
    assert_eq!(summary.checkins, CHECKINS);
    let manifest = FILES * (path(0).len() + 64 + 4);
    let cache = CHECKINS * manifest;
    eprintln!("{FILES} files of {CHECKINS} check-ins: manifest {manifest}, proof {proof}");
    assert!(proof < cache + 16 * manifest, "proof held {proof} bytes");
}
