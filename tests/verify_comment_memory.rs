//! Measure the memory of the full proof of a check-in with a long comment.
//!
//! The proof parses the manifest of the check-in, builds the manifest that replay
//! gives, and reads its `event` row. Up to 0.28.5 the parse copied the manifest, and
//! the build held the encoded comment twice, so the proof held about three copies of
//! the comment at once. Now it holds about two. This test counts the live bytes of
//! every Rust allocation. The binary holds one test, so that no other test allocates
//! while it measures.
use gossil::storage::LocalOwnerRepository;

#[path = "support/live_memory.rs"]
mod live_memory;
use live_memory::{cli_limits, measure, ok, vcs};

/// The bytes of the comment, above the 32,000,000 bytes of the largest version that
/// the content cache keeps, so that the cache holds no copy.
const COMMENT: usize = 40_000_000;

#[test]
/// The proof of a check-in with a comment of [`COMMENT`] bytes holds less than two and
/// a half copies of the comment. Up to 0.28.5 it held about three.
/// # Panics
/// Panics if the proof fails or holds more.
fn the_proof_holds_two_copies_of_a_long_comment() {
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
    ok(&vcs(
        home,
        &["scope", "--scope", "private", "--path", "file"],
        true,
    ));
    let message = home.join("message");
    std::fs::write(&message, "c".repeat(COMMENT)).unwrap();
    ok(&vcs(
        home,
        &[
            "commit",
            "--scope",
            "private",
            "--all-tracked",
            "--user",
            "tester",
            "--message-file",
            message.to_str().unwrap(),
            "--date-override",
            "2026-11-21T00:00:00",
        ],
        true,
    ));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (summary, proof) = measure(|| {
        runtime.block_on(async {
            let mut owner = LocalOwnerRepository::open(&repo, cli_limits())
                .await
                .unwrap();
            owner.verify(cli_limits()).await.unwrap()
        })
    });
    assert_eq!(summary.checkins, 1);
    eprintln!("comment {COMMENT}, proof {proof}");
    assert!(proof < COMMENT * 5 / 2, "the proof held {proof} bytes");
}
