//! Check that the full proof refuses a stored envelope over its ceiling before it
//! loads the envelope.
//!
//! The proof reads the length of each envelope first, and charges it to the stored
//! ceiling of one artifact. Up to 0.28.1 it loaded the envelope and then charged it, so
//! a foreign row of any size was copied into memory before the refusal. This test
//! counts the live bytes of every Rust allocation. The binary holds one test, so that
//! no other test allocates while it measures.
use gossil::storage::LocalOwnerRepository;
use std::path::Path;

#[path = "support/live_memory.rs"]
mod live_memory;
use live_memory::{cli_limits, measure, ok, vcs};

/// The bytes of the foreign envelope.
const ENVELOPE: usize = 50_000_000;

/// Make the repository, open the checkout `work` and commit one private file.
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
    ok(&vcs(
        home,
        &[
            "commit",
            "--scope",
            "private",
            "--all-tracked",
            "--user",
            "tester",
            "--comment",
            "first",
            "--date-override",
            "2026-11-21T00:00:00",
        ],
        true,
    ));
}

#[test]
/// A foreign envelope of 50 MB over a stored ceiling of 1 MB is refused unread.
/// # Panics
/// Panics if the proof admits the row, refuses it with another message, or holds
/// a tenth of the envelope.
fn the_proof_refuses_a_large_envelope_before_it_loads_it() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fixture(home);
    let repo = home.join("repo");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let database = libsql::Builder::new_local(&repo).build().await.unwrap();
        database
            .connect()
            .unwrap()
            .execute(
                &format!("INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(999,1,10,printf('%064d',9),zeroblob({ENVELOPE}))"),
                (),
            )
            .await
            .unwrap();
    });
    let mut limits = cli_limits();
    limits.content.max_stored_bytes = 1_000_000;
    let (refusal, peak) = measure(|| {
        runtime.block_on(async {
            let mut owner = LocalOwnerRepository::open(&repo, limits).await.unwrap();
            owner.verify(limits).await.unwrap_err().to_string()
        })
    });
    eprintln!("refusal {refusal:?}, peak {peak}");
    assert!(refusal.contains("stored content limit"), "{refusal}");
    assert!(peak < ENVELOPE / 10, "the proof held {peak} bytes");
}
