//! Construct full manifests for the bounded private recorder without accessing storage.
//!
//! Parent and branch fields are borrowed facts authenticated by the private
//! coordinator. This module cannot authenticate them, select scopes, classify
//! content, inspect paths on disk, or mutate native state. Tracking admission
//! remains responsible for the complete canonical path namespace.
//!
//! A comment may hold `[`, which Fossil's wiki formatter reads as the start of a
//! link. The manifest keeps the comment as written. Gossil writes no `backlink`
//! row for it, since backlinks are not ported.
//!
//! ## Recommendations
//! Wire this private child only through authenticated recording admission, and
//! qualify its source controls with the complete shared operation budget.

use crate::storage::{StorageError, content::Budget};

/// Borrow the native name and date of an already authenticated parent.
#[derive(Clone, Copy)]
pub(super) struct ManifestParent<'a> {
    /// Full canonical native name; syntax checks do not establish authority.
    pub(super) hash: &'a str,
    /// Exact date token obtained from the authenticated parent artifact.
    pub(super) date: &'a [u8],
}

/// Select the shape of a check-in: the first or a later L, where S always occupies the
/// final parent slot, a check-in S of a shared branch, or a check-in W of a private
/// branch.
#[derive(Clone, Copy)]
pub(super) enum PrivateParents<'a> {
    /// A check-in S of a shared branch uses exactly P Sprev, or P of the root for the
    /// first one. A later S has no T card, so it inherits its branch, as a child of
    /// Fossil does. The first S of a branch other than `trunk` has the T cards of
    /// `fossil commit --branch`, with the branch of the spec as its name. The branch of
    /// the spec is not read for any other S.
    Shared {
        /// Authenticated preceding public check-in, or the root.
        parent: ManifestParent<'a>,
        /// For the first S of a new shared branch, the T cards of a new branch.
        start: Option<BranchStart<'a>>,
        /// True for `commit --close`, which adds the card `T +closed *`.
        close: bool,
    },
    /// First L uses exactly P S.
    First {
        /// Authenticated S of any shared branch, or the root, the sole first-recording
        /// parent.
        shared: ManifestParent<'a>,
        /// True when the shared commit that writes S also writes this L, which then
        /// takes the date of S. A first L that a private commit writes has a later date than S.
        paired: bool,
        /// The branch of S, whose `sym-` tag the card `T -sym-OLD *` cancels, as
        /// `fossil commit --branch` cancels the propagating tag of its first parent.
        cancel: &'a str,
    },
    /// Later L uses exactly P Lprev S, with distinct native identities.
    Later {
        /// Authenticated preceding private manifest, placed first.
        previous: ManifestParent<'a>,
        /// Authenticated check-in S of the shared line, or the root, placed last.
        shared: ManifestParent<'a>,
    },
    /// A check-in W of a private branch, whose name is the branch of the spec. It uses
    /// P S when it follows its base S, and otherwise P first S, with the base S last.
    Branch {
        /// The check-in that it follows: an S, an L or a W.
        first: ManifestParent<'a>,
        /// Its base S, placed last, or `None` when the first parent is the base S.
        base: Option<ManifestParent<'a>>,
        /// For the first W of a branch, the T cards of a new branch. A later W
        /// inherits its branch and has no T card.
        start: Option<BranchStart<'a>>,
        /// True for `commit --close`, which adds the card `T +closed *`.
        close: bool,
    },
}

/// The T cards of the first check-in of a branch, as `fossil commit --branch`
/// writes them: `T *branch * NAME`, `T *sym-NAME *`, and a cancel of the `sym-` tag of
/// the branch that it leaves.
#[derive(Clone, Copy)]
pub(super) struct BranchStart<'a> {
    /// The branch of the first parent, whose `sym-` tag the card `T -sym-OLD *`
    /// cancels, or `None` when it is the new name, which Fossil does not cancel.
    pub(super) cancel: Option<&'a str>,
}

/// Describe one file in the complete tree; its opaque payload may be binary or empty.
#[derive(Clone, Copy)]
pub(super) struct ManifestFile<'a> {
    /// Canonical namespace already validated by shared tracking admission.
    pub(super) path: &'a str,
    /// Actual native content name authenticated against the captured bytes.
    pub(super) hash: &'a str,
    /// Native mode: zero regular, one executable; all others are unsupported.
    pub(super) mode: i64,
}

/// Collect inputs for the private coordinator; constructing this value grants no authority.
#[derive(Clone, Copy)]
pub(super) struct PrivateManifestSpec<'a> {
    /// Explicit authenticated first/later parent facts.
    pub(super) parents: PrivateParents<'a>,
    /// Complete bytewise strictly ordered F tree; never a selected-path subset.
    pub(super) files: &'a [ManifestFile<'a>],
    /// Decoded bounded UTF-8 actor, nonempty and NUL-free.
    pub(super) actor: &'a [u8],
    /// Decoded bounded UTF-8 comment, NUL-free. A `[` is kept as written.
    pub(super) comment: &'a [u8],
    /// Supported native date token, preserved exactly and later than both parents.
    pub(super) date: &'a [u8],
    /// Authenticated private branch derived from persisted native server-code.
    pub(super) branch: &'a str,
    /// The name of each tag of `commit --tag`, each written as the card
    /// `T +sym-NAME *`, sorted by bytes with no name twice.
    pub(super) tags: &'a [String],
}

/// Check canonical native output names without authenticating their content.
/// The parser's hash helper is private; this mirrors its 40/64 syntax narrowed
/// to the lowercase spelling emitted by existing native content-name helpers.
/// # Arguments
/// * `name` - Candidate native content name or branch suffix.
/// # Returns
/// Whether the name has 40 or 64 lowercase hexadecimal digits.
fn canonical_name(name: &str) -> bool {
    matches!(name.len(), 40 | 64)
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Accumulate logical byte counts with overflow checks before allocating output or tokens.
/// # Arguments
/// * `total` - Running byte count to update after the addition succeeds.
/// * `count` - Additional bytes to include.
/// # Returns
/// Unit after updating the total.
/// # Errors
/// Refuses arithmetic overflow without replacing the prior total.
fn add(total: &mut usize, count: usize) -> Result<(), StorageError> {
    *total = total
        .checked_add(count)
        .ok_or_else(|| StorageError::state("private manifest size overflow"))?;
    Ok(())
}

/// Validate and measure decoded token bytes without allocating an encoded token.
/// # Arguments
/// * `bytes` - Decoded UTF-8 token bytes to validate and measure.
/// * `max` - Maximum decoded and encoded token size in bytes.
/// * `what` - The name of the manifest in a refusal, such as `shared manifest`.
/// # Returns
/// The encoded token size, without allocating its bytes.
/// # Errors
/// Refuses oversized, NUL-containing or invalid UTF-8 input and token-size overflow.
fn token_size(bytes: &[u8], max: usize, what: &str) -> Result<usize, StorageError> {
    if bytes.len() > max || bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
        return Err(StorageError::state(format!("{what} UTF-8 token limit")));
    }
    crate::token_codec::fossilized_size(bytes, max)
        .map_err(|e| StorageError::caused(format!("{what} token size"), e))
}

/// Give the branch that the card `T -sym-OLD *` of a check-in of the private line
/// cancels.
/// # Arguments
/// * `parents` - The parents of the manifest.
/// # Returns
/// The branch of the S of a first L, `trunk` for a later L, and `None` for a check-in
/// of a shared or a private branch.
fn line_cancel<'a>(parents: &PrivateParents<'a>) -> Option<&'a str> {
    match parents {
        PrivateParents::First { cancel, .. } => Some(cancel),
        PrivateParents::Later { .. } => Some("trunk"),
        PrivateParents::Shared { .. } | PrivateParents::Branch { .. } => None,
    }
}

/// Name the kind of a manifest in a refusal.
/// # Arguments
/// * `parents` - The parents of the manifest, which give its line.
/// # Returns
/// `shared manifest` for a check-in of a shared branch, `branch manifest` for a check-in
/// of a private branch, and `private manifest` for one of the private line.
fn manifest_kind(parents: &PrivateParents<'_>) -> &'static str {
    match parents {
        PrivateParents::Shared { .. } => "shared manifest",
        PrivateParents::Branch { .. } => "branch manifest",
        PrivateParents::First { .. } | PrivateParents::Later { .. } => "private manifest",
    }
}

/// Emit one measured token straight into the manifest buffer.
///
/// The encoding makes no temporary copy, so the manifest holds a long comment once.
/// Preflight still charges a temporary copy of each token, so that a manifest keeps
/// the charge that earlier versions gave it.
/// # Arguments
/// * `out` - Manifest buffer to receive the encoded token.
/// * `bytes` - Decoded token bytes whose encoding size was already checked.
/// # Returns
/// Unit after appending the encoded token to the buffer.
/// # Errors
/// Preserves token-encoding failures, including allocation and size failures.
pub(super) fn token(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), StorageError> {
    crate::token_codec::fossilize_into(bytes, out)
        .map_err(|e| StorageError::caused("private manifest token encoding", e))?;
    Ok(())
}

/// Holds the sizes and the parents of one manifest, as [`measure`] counts them.
struct Plan<'a> {
    /// The exact length of the manifest, with its Z card.
    total: usize,
    /// The bytes of the encoded tokens. The build holds no copy of them apart from the
    /// manifest, but preflight still charges them, so that a manifest keeps the charge
    /// that earlier versions gave it.
    temporary: usize,
    /// The first parent of the P card.
    primary: ManifestParent<'a>,
    /// The second parent of the P card, after the first check-in.
    secondary: Option<ManifestParent<'a>>,
}

/// Check the grammar of a manifest and count its bytes, without building it.
///
/// # Arguments
/// * `spec` - The cards other than F; its own `files` are not read.
/// * `files` - The F cards, in order.
/// * `max` - The manifest ceiling, which is also the ceiling of one token.
/// # Returns
/// The exact size of the manifest and of its encoded tokens, and the parents.
/// # Errors
/// Rejects malformed tokens, names, order, duplicates, modes and dates, and
/// arithmetic overflow. It does not refuse a manifest over `max`; the caller does.
fn measure<'a, 'f>(
    spec: &PrivateManifestSpec<'a>,
    files: impl Iterator<Item = ManifestFile<'f>>,
    max: usize,
) -> Result<Plan<'a>, StorageError> {
    let what = manifest_kind(&spec.parents);
    // Explicit grammar validation precedes all output allocation and budget mutation.
    if spec.comment.len() > max || spec.actor.is_empty() || spec.date.len() > 30 {
        return Err(StorageError::state(format!("unsupported {what} grammar")));
    }
    // The cards of a new branch and of a close, which a check-in of the shared or a
    // private branch may have. Each check-in of the private line has the cards of its
    // branch and cancels `trunk`.
    let (start, close) = match spec.parents {
        PrivateParents::Shared { start, close, .. }
        | PrivateParents::Branch { start, close, .. } => (start, close),
        PrivateParents::First { .. } | PrivateParents::Later { .. } => (None, false),
    };
    let line = matches!(
        spec.parents,
        PrivateParents::First { .. } | PrivateParents::Later { .. }
    );
    let named = line || start.is_some();
    match spec.parents {
        // The name of a private branch is a token of 1 to 255 bytes, and never the
        // private line.
        PrivateParents::Branch { .. } => {
            if spec.branch.is_empty()
                || spec.branch.len() > 255
                || spec.branch.starts_with("gossil-private/")
            {
                return Err(StorageError::state("unsupported private branch"));
            }
        }
        // So is the name of a new shared branch, which is never `trunk` either.
        PrivateParents::Shared { .. } if named => {
            if spec.branch.is_empty()
                || spec.branch.len() > 255
                || spec.branch.starts_with("gossil-private/")
                || spec.branch == "trunk"
            {
                return Err(StorageError::state("unsupported shared branch"));
            }
        }
        PrivateParents::Shared { .. } => (),
        PrivateParents::First { .. } | PrivateParents::Later { .. } => {
            let branch_suffix = spec
                .branch
                .strip_prefix("gossil-private/")
                .ok_or_else(|| StorageError::state("unsupported private branch"))?;
            if branch_suffix.len() != 40 || !canonical_name(branch_suffix) {
                return Err(StorageError::state("unsupported private branch"));
            }
        }
    }
    let date = crate::native_date::NativeDate::parse(spec.date)
        .map_err(|e| StorageError::caused(format!("{what} native date"), e))?;
    // A private check-in may have the date of its included S when one shared commit
    // writes both, but not an earlier one. It follows each other parent, and a first
    // private check-in that a private commit writes follows its S. A check-in of a
    // private branch follows each of its parents.
    let (primary, secondary) = match spec.parents {
        PrivateParents::Shared { parent, .. } => ((parent, true), None),
        PrivateParents::First { shared, paired, .. } => ((shared, !paired), None),
        PrivateParents::Later { previous, shared } => {
            if previous.hash == shared.hash {
                return Err(StorageError::state("duplicate private manifest parents"));
            }
            ((previous, true), Some((shared, false)))
        }
        PrivateParents::Branch { first, base, .. } => {
            if base.is_some_and(|base| base.hash == first.hash) {
                return Err(StorageError::state("duplicate private manifest parents"));
            }
            ((first, true), base.map(|base| (base, true)))
        }
    };
    for (parent, strict) in std::iter::once(primary).chain(secondary) {
        if !canonical_name(parent.hash) || parent.date.len() > 30 {
            return Err(StorageError::state(format!("invalid {what} parent")));
        }
        let parent_date = crate::native_date::NativeDate::parse(parent.date)
            .map_err(|e| StorageError::caused(format!("{what} parent native date"), e))?;
        if date < parent_date || (strict && date == parent_date) {
            let shown = String::from_utf8_lossy(parent.date);
            return Err(StorageError::date_order(format!(
                "{what} date must follow all parents: the parent {} is at {shown}; {}",
                parent.hash,
                crate::storage::later_date(&shown)
            )));
        }
    }
    // Fixed C/D/P/T/U/Z card delimiters plus checksum digits are exact, not slack. A
    // later check-in of a shared or a private branch has no T card, unless it closes
    // its branch.
    let mut total = b"C \nD \nP \nU \nZ ".len();
    if named {
        add(&mut total, b"T *branch * \nT *sym- *\n".len())?;
    }
    // A first L cancels the branch of its S, and a later L cancels `trunk`, which its
    // first parent, the L before it, does not carry. The name of the cancel is not
    // charged as a temporary token, as when every L cancelled `trunk`.
    if let Some(cancel) = line_cancel(&spec.parents) {
        add(&mut total, b"T -sym- *\n".len())?;
        add(&mut total, token_size(cancel.as_bytes(), max, what)?)?;
    }
    if close {
        add(&mut total, b"T +closed *\n".len())?;
    }
    let cancel = start.and_then(|start| start.cancel);
    if cancel.is_some() {
        add(&mut total, b"T -sym- *\n".len())?;
    }
    // Each tag of `commit --tag` is one card `T +sym-NAME *`, in byte order, which
    // is also the order of Fossil's sorted T cards.
    let mut prior_tag: Option<&str> = None;
    for tag in spec.tags {
        if tag.is_empty() || prior_tag.is_some_and(|prior| prior >= tag.as_str()) {
            return Err(StorageError::state(format!("invalid {what} tag order")));
        }
        prior_tag = Some(tag);
        add(&mut total, b"T +sym- *\n".len())?;
        add(&mut total, token_size(tag.as_bytes(), max, what)?)?;
    }
    add(&mut total, 33)?; // 32 checksum digits and final newline.
    add(&mut total, spec.date.len())?;
    add(&mut total, primary.0.hash.len())?;
    if let Some((parent, _)) = secondary {
        add(&mut total, 1)?;
        add(&mut total, parent.hash.len())?;
    }
    let mut temporary = 0;
    let names: &[&[u8]] = if named {
        &[spec.branch.as_bytes(), spec.branch.as_bytes()]
    } else {
        &[]
    };
    for bytes in [spec.comment, spec.actor]
        .into_iter()
        .chain(names.iter().copied())
        .chain(cancel.map(str::as_bytes))
    {
        let n = token_size(bytes, max, what)?;
        add(&mut total, n)?;
        add(&mut temporary, n)?;
    }
    let mut prior = None;
    for file in files {
        if file.path.is_empty()
            || prior.is_some_and(|p: &str| p >= file.path)
            || !canonical_name(file.hash)
            || !matches!(file.mode, 0 | 1)
        {
            return Err(StorageError::state(format!(
                "invalid {what} file order/name/mode"
            )));
        }
        prior = Some(file.path);
        let n = token_size(file.path.as_bytes(), max, what)?;
        add(&mut total, n)?;
        add(&mut temporary, n)?;
        add(&mut total, b"F  \n".len())?;
        add(&mut total, file.hash.len())?;
        if file.mode == 1 {
            add(&mut total, 2)?;
        }
    }
    Ok(Plan {
        total,
        temporary,
        primary: primary.0,
        secondary: secondary.map(|(parent, _)| parent),
    })
}

/// Refuse a commit whose manifest cannot fit, before the commit reads a file.
///
/// The size of a manifest follows from its paths and its fixed cards, with two
/// facts that only the read of each file gives: the length of the hash and the
/// executable flag. The count takes the smallest value of each. A carried path
/// counts the hash of its parent, which is never longer than the 64-digit SHA3-256
/// name of new content. A new path gets a 64-digit name, and no file has the
/// flag. So the count never refuses a manifest that would fit, and the build after
/// the reads still refuses the rest.
/// # Arguments
/// * `spec` - The cards other than F; its own `files` are not read.
/// * `files` - Each path, in order, with the hash of its parent version, if any.
/// * `max_manifest_bytes` - The manifest ceiling.
/// # Returns
/// Success when the smallest manifest fits.
/// # Errors
/// Refuses a manifest whose smallest size is over the ceiling, with that size, and
/// each refusal of the grammar that the build gives.
pub(super) fn check_private_manifest_floor<'p>(
    spec: &PrivateManifestSpec<'_>,
    files: impl ExactSizeIterator<Item = (&'p str, Option<&'p str>)>,
    max_manifest_bytes: usize,
) -> Result<(), StorageError> {
    /// A name of the length of every new hash, for the count only.
    const NEW: &str = "0000000000000000000000000000000000000000000000000000000000000000";
    let max = max_manifest_bytes.min(isize::MAX as usize);
    let count = files.len();
    let floor = measure(
        spec,
        files.map(|(path, parent)| ManifestFile {
            path,
            hash: parent.filter(|hash| hash.len() < NEW.len()).unwrap_or(NEW),
            mode: 0,
        }),
        max,
    )?
    .total;
    if floor > max {
        return Err(StorageError::state(format!(
            "the check-in manifest of {count} files needs at least {floor} bytes, more than the {max} bytes of one manifest"
        )));
    }
    Ok(())
}

/// Encode a complete native private manifest with exact parent ordering and Z.
///
/// # Arguments
/// * `spec` - Borrowed complete tree and privately authenticated parent/branch facts.
/// * `work` - The same caller-owned budget used for capture, content and later work.
/// * `max_manifest_bytes` - Finite output ceiling, checked before allocating.
/// # Returns
/// Canonical full manifest bytes, retaining the exact accepted date/comment bytes.
/// # Errors
/// Rejects malformed tokens, names, order, duplicates, modes, dates and capacity.
/// Invalid input does not charge work; valid input charges all planned output,
/// the encoded tokens and checksum work before allocation. The tokens are encoded
/// straight into the output, but their charge is kept as it was. Later allocation
/// failure may consume budget; callers must abandon the failed whole operation.
/// No parent or branch authority is manufactured by successful syntax validation.
pub(super) fn build_private_manifest(
    spec: &PrivateManifestSpec<'_>,
    work: &mut Budget,
    max_manifest_bytes: usize,
) -> Result<Vec<u8>, StorageError> {
    let max = max_manifest_bytes.min(isize::MAX as usize);
    let plan = measure(spec, spec.files.iter().copied(), max)?;
    let (total, temporary, primary, secondary) =
        (plan.total, plan.temporary, plan.primary, plan.secondary);
    if total > max {
        return Err(StorageError::state(format!(
            "the check-in manifest of {} files needs {total} bytes, more than the {max} bytes of one manifest",
            spec.files.len()
        )));
    }
    // Account output, every encoded token (charged as before, though no longer held
    // apart), checksum scan and its hex allocation together before any allocation.
    // Input retention belongs to capture.
    let mut charge = total;
    add(&mut charge, temporary)?;
    add(&mut charge, total - 35)?; // Z card is absent from its own MD5 input.
    add(&mut charge, 32)?;
    work.charge_decoded(charge)?;
    let mut out = Vec::new();
    out.try_reserve_exact(total)
        .map_err(|e| StorageError::caused("private manifest allocation", e))?;
    out.extend_from_slice(b"C ");
    token(&mut out, spec.comment)?;
    out.extend_from_slice(b"\nD ");
    out.extend_from_slice(spec.date);
    out.push(b'\n');
    for file in spec.files {
        out.extend_from_slice(b"F ");
        token(&mut out, file.path.as_bytes())?;
        out.push(b' ');
        out.extend_from_slice(file.hash.as_bytes());
        if file.mode == 1 {
            out.extend_from_slice(b" x");
        }
        out.push(b'\n');
    }
    out.extend_from_slice(b"P ");
    out.extend_from_slice(primary.hash.as_bytes());
    if let Some(parent) = secondary {
        out.push(b' ');
        out.extend_from_slice(parent.hash.as_bytes());
    }
    // The T cards come in the order of `fossil commit --branch --close --tag`, which
    // is also their sorted order: `*branch`, `*sym-NAME`, `+closed`, each `+sym-TAG`,
    // then the cancel.
    let (named, close, cancel) = match spec.parents {
        PrivateParents::Shared { start, close, .. }
        | PrivateParents::Branch { start, close, .. } => {
            (start.is_some(), close, start.and_then(|s| s.cancel))
        }
        PrivateParents::First { .. } | PrivateParents::Later { .. } => {
            (true, false, line_cancel(&spec.parents))
        }
    };
    if named {
        out.extend_from_slice(b"\nT *branch * ");
        token(&mut out, spec.branch.as_bytes())?;
        out.extend_from_slice(b"\nT *sym-");
        token(&mut out, spec.branch.as_bytes())?;
        out.extend_from_slice(b" *");
    }
    if close {
        out.extend_from_slice(b"\nT +closed *");
    }
    for tag in spec.tags {
        out.extend_from_slice(b"\nT +sym-");
        token(&mut out, tag.as_bytes())?;
        out.extend_from_slice(b" *");
    }
    if let Some(cancel) = cancel {
        out.extend_from_slice(b"\nT -sym-");
        token(&mut out, cancel.as_bytes())?;
        out.extend_from_slice(b" *");
    }
    out.extend_from_slice(b"\nU ");
    token(&mut out, spec.actor)?;
    out.push(b'\n');
    let checksum = crate::content_hash::hex(&crate::artifact_checksum::md5(&out));
    out.extend_from_slice(b"Z ");
    out.extend_from_slice(checksum.as_bytes());
    out.push(b'\n');
    require_planned_size(out.len(), total)?;
    Ok(out)
}

/// Verify that canonical emission used exactly its preflight allocation plan.
/// # Arguments
/// * `actual` - Complete emitted manifest length, including Z and final newline.
/// * `planned` - Exact length computed before allocation and charged to the ledger.
/// # Returns
/// Success only when the encoder and its allocation plan agree.
/// # Errors
/// Rejects both shorter and longer output as an encoder consistency failure.
fn require_planned_size(actual: usize, planned: usize) -> Result<(), StorageError> {
    if actual != planned {
        return Err(StorageError::state("private manifest preflight mismatch"));
    }
    Ok(())
}

#[cfg(test)]
/// Check exact private manifest bytes, validation and cumulative work bounds.
mod tests {
    use super::*;

    /// Supply the fixed shared-root identity for manifest controls.
    const SHARED: &str = "0000000000000000000000000000000000000000";
    /// Supply the fixed preceding private identity for later-parent controls.
    const PREVIOUS: &str = "2222222222222222222222222222222222222222";
    /// Supply a fixed content identity without needing a stored payload.
    const CONTENT: &str = "1111111111111111111111111111111111111111";
    /// Supply the owner-private branch token used by exact byte controls.
    const BRANCH: &str = "gossil-private/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    /// Supply the shared-root parent date for strict chronology controls.
    const OLD: &[u8] = b"2026-11-20T00:00:00";
    /// Supply a date strictly after the fixture parent.
    const NEW: &[u8] = b"2026-11-20T00:00:01";

    /// Construct finite accounting only in tests; production always borrows it.
    fn budget(total: u64) -> Budget {
        Budget::new(crate::storage::content::Limits {
            max_stored_bytes: 4096,
            max_output_bytes: 4096,
            max_total_stored_bytes: 4096,
            max_total_decoded_bytes: total,
        })
        .unwrap()
    }

    /// Borrow a first-manifest fixture without manufacturing production authority.
    fn spec<'a>(files: &'a [ManifestFile<'a>]) -> PrivateManifestSpec<'a> {
        PrivateManifestSpec {
            parents: PrivateParents::First {
                cancel: "trunk",
                shared: ManifestParent {
                    hash: SHARED,
                    date: OLD,
                },
                paired: false,
            },
            files,
            actor: b"alice",
            comment: b"hello world",
            date: NEW,
            branch: BRANCH,
            tags: &[],
        }
    }

    /// Supply a complete tree with one regular file for the independent byte fixture.
    fn files() -> [ManifestFile<'static>; 1] {
        [ManifestFile {
            path: "a.txt",
            hash: CONTENT,
            mode: 0,
        }]
    }

    #[test]
    /// The floor of a manifest is its exact size when each file keeps the hash of its
    /// parent and has no executable flag. It is never larger than the built manifest,
    /// so the build after the reads refuses each manifest over the ceiling that the
    /// floor lets through.
    /// # Panics
    /// Panics if the floor refuses a manifest that fits, accepts one that cannot fit,
    /// or differs from the size of the built manifest.
    fn the_floor_refuses_only_a_manifest_that_cannot_fit() {
        let exact = build_private_manifest(&spec(&files()), &mut budget(1 << 20), 4096)
            .unwrap()
            .len();
        let floor = |max| {
            check_private_manifest_floor(&spec(&[]), [("a.txt", Some(CONTENT))].into_iter(), max)
        };
        floor(exact).unwrap();
        assert_eq!(
            floor(exact - 1).unwrap_err().operation,
            format!(
                "the check-in manifest of 1 files needs at least {exact} bytes, more than the {} bytes of one manifest",
                exact - 1
            )
        );
        // A new path counts a 64-digit name, as a carried path with a 64-digit hash.
        let new = 24 + exact;
        let sha3 = "3".repeat(64);
        for parent in [None, Some(sha3.as_str())] {
            let files = [("a.txt", parent)];
            check_private_manifest_floor(&spec(&[]), files.into_iter(), new).unwrap();
            assert!(check_private_manifest_floor(&spec(&[]), files.into_iter(), new - 1).is_err());
        }
        // An executable file and a changed file of a 40-digit parent are larger than
        // the floor, and the build refuses them with the size of the whole manifest.
        for file in [
            ManifestFile {
                path: "a.txt",
                hash: CONTENT,
                mode: 1,
            },
            ManifestFile {
                path: "a.txt",
                hash: &sha3,
                mode: 0,
            },
        ] {
            let files = [file];
            let error = build_private_manifest(&spec(&files), &mut budget(1 << 20), exact)
                .unwrap_err()
                .operation;
            assert!(
                error.starts_with("the check-in manifest of 1 files needs ")
                    && error.ends_with(&format!(
                        "bytes, more than the {exact} bytes of one manifest"
                    ))
                    && !error.contains("at least"),
                "{error}"
            );
        }
        // The floor checks the grammar as the build does.
        assert!(
            check_private_manifest_floor(
                &spec(&[]),
                [("b", None), ("a", None)].into_iter(),
                1 << 20
            )
            .is_err()
        );
    }

    #[test]
    /// The tags of `commit --tag` follow the other cards in byte order, and the build
    /// refuses an empty tag and tags that are not strictly in order.
    /// # Panics
    /// Panics if a tag card is missing or a wrong order passes.
    fn tags_follow_in_byte_order() {
        let files = files();
        let tags = ["alpha".to_owned(), "beta".to_owned()];
        let mut spec = spec(&files);
        spec.tags = &tags;
        let built = build_private_manifest(&spec, &mut budget(10000), 10000).unwrap();
        let text = String::from_utf8(built).unwrap();
        assert!(
            text.contains("T +sym-alpha *\nT +sym-beta *\nT -sym-trunk *\n"),
            "{text}"
        );
        let wrongs = [
            ["beta".to_owned(), "alpha".to_owned()],
            ["beta".to_owned(), "beta".to_owned()],
            [String::new(), "beta".to_owned()],
        ];
        for wrong in &wrongs {
            let mut spec = super::tests::spec(&files);
            spec.tags = wrong;
            assert_eq!(
                build_private_manifest(&spec, &mut budget(10000), 10000)
                    .unwrap_err()
                    .operation,
                "invalid private manifest tag order"
            );
        }
    }

    #[test]
    /// Encoder consistency rejects either direction of divergence from the charged plan.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after empty/exact boundaries and short/long mismatch controls.
    /// # Panics
    /// Panics if an encoder drift could escape its unchanged final guard.
    fn emitted_size_must_equal_the_charged_plan() {
        for size in [0, 1, usize::MAX] {
            require_planned_size(size, size).unwrap();
        }
        for (actual, planned) in [
            (0, 1),
            (1, 0),
            (usize::MAX - 1, usize::MAX),
            (usize::MAX, usize::MAX - 1),
        ] {
            assert_eq!(
                require_planned_size(actual, planned).unwrap_err().operation,
                "private manifest preflight mismatch"
            );
        }
    }

    #[test]
    /// Check the first private manifest spelling, checksum and exact byte ceiling.
    /// # Panics
    /// Panics if fixture setup fails or the asserted manifest contract differs.
    fn first_manifest_has_exact_native_bytes_checksum_and_exact_cap() {
        let files = files();
        let spec = spec(&files);
        let expected = concat!(
            "C hello\\sworld\nD 2026-11-20T00:00:01\n",
            "F a.txt 1111111111111111111111111111111111111111\n",
            "P 0000000000000000000000000000000000000000\n",
            "T *branch * gossil-private/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n",
            "T *sym-gossil-private/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa *\n",
            "T -sym-trunk *\nU alice\nZ 597e5d650f5c7713ab44236d0b9db2ce\n"
        )
        .as_bytes();
        // Fixed checksum independently calculated with Python hashlib, not this encoder.
        assert_eq!(
            build_private_manifest(&spec, &mut budget(10000), expected.len()).unwrap(),
            expected
        );
        assert!(build_private_manifest(&spec, &mut budget(10000), expected.len() - 1).is_err());
    }

    #[test]
    /// A check-in of the shared line has the cards C, D, F, P, U and Z, as a trunk child
    /// of Fossil with `repo-cksum` off, and its branch is not read. A date that does not
    /// follow a parent is refused with the [`crate::storage::DateOrder`] marker.
    /// # Panics
    /// Panics if the bytes, the checksum, the exact cap or the floor differ, or if a
    /// date refusal lacks the marker or comes at the wrong date.
    fn trunk_manifest_has_no_tag_card_and_ignores_the_branch() {
        let files = files();
        let mut spec = spec(&files);
        spec.parents = PrivateParents::Shared {
            parent: ManifestParent {
                hash: SHARED,
                date: OLD,
            },
            start: None,
            close: false,
        };
        spec.branch = "not a private branch";
        let expected = concat!(
            "C hello\\sworld\nD 2026-11-20T00:00:01\n",
            "F a.txt 1111111111111111111111111111111111111111\n",
            "P 0000000000000000000000000000000000000000\n",
            "U alice\nZ dddacb36123564ce5d267e3b8ca8ba74\n"
        )
        .as_bytes();
        // Fixed checksum independently calculated with Python hashlib, not this encoder.
        assert_eq!(
            build_private_manifest(&spec, &mut budget(10000), expected.len()).unwrap(),
            expected
        );
        assert!(build_private_manifest(&spec, &mut budget(10000), expected.len() - 1).is_err());
        check_private_manifest_floor(
            &spec,
            [("a.txt", Some(CONTENT))].into_iter(),
            expected.len(),
        )
        .unwrap();
        // The date must still follow the parent.
        spec.date = OLD;
        let refused = build_private_manifest(&spec, &mut budget(10000), 4096).unwrap_err();
        // The refusal carries the marker that lets a command with the date of the clock
        // run once more, and a refusal of another kind does not.
        assert!(crate::storage::date_order(&refused), "{refused}");
        assert!(!crate::storage::date_order(&StorageError::state("other")));
        let boxed: Box<dyn std::error::Error> = Box::new(refused);
        assert!(crate::storage::date_order(&*boxed));
        assert_eq!(
            crate::storage::DateOrder.to_string(),
            "the date does not follow the dates that it must follow"
        );
        // A first private check-in that a private commit writes follows its S. The one
        // that the shared commit of its S writes may take the date of that S, but no
        // earlier one.
        let first = |paired, date| {
            build_private_manifest(
                &PrivateManifestSpec {
                    parents: PrivateParents::First {
                        cancel: "trunk",
                        shared: ManifestParent {
                            hash: SHARED,
                            date: OLD,
                        },
                        paired,
                    },
                    date,
                    branch: BRANCH,
                    ..spec
                },
                &mut budget(10000),
                4096,
            )
            .map_err(|e| e.operation.split(':').next().unwrap_or_default().to_owned())
        };
        let refused = Err("private manifest date must follow all parents".to_owned());
        assert_eq!(first(false, OLD), refused);
        assert!(first(true, OLD).is_ok());
        assert_eq!(first(true, b"2026-11-19T00:00:00"), refused);
        assert!(first(false, NEW).is_ok());
    }

    #[test]
    /// Each refusal of the grammar names the line of the manifest. A check-in of the
    /// shared line is a shared manifest, and every other is a private manifest.
    /// # Panics
    /// Panics if a refusal names the other line.
    fn refusals_name_the_line_of_the_manifest() {
        let files = files();
        let unordered = [files[0], files[0]];
        let private = spec(&files);
        let mut shared = private;
        shared.parents = PrivateParents::Shared {
            parent: ManifestParent {
                hash: SHARED,
                date: OLD,
            },
            start: None,
            close: false,
        };
        let refusal = |spec: PrivateManifestSpec<'_>| {
            build_private_manifest(&spec, &mut budget(10000), 4096)
                .unwrap_err()
                .operation
        };
        let bad_parent = ManifestParent {
            hash: "bad",
            date: OLD,
        };
        for (kind, base) in [("shared", shared), ("private", private)] {
            let parents = match base.parents {
                PrivateParents::Shared { .. } => PrivateParents::Shared {
                    parent: bad_parent,
                    start: None,
                    close: false,
                },
                _ => PrivateParents::First {
                    cancel: "trunk",
                    shared: bad_parent,
                    paired: false,
                },
            };
            let cases: [(PrivateManifestSpec<'_>, &str); 6] = [
                (
                    PrivateManifestSpec {
                        date: b"2026-11-19T00:00:00",
                        ..base
                    },
                    "manifest date must follow all parents",
                ),
                (
                    PrivateManifestSpec {
                        date: b"bad date",
                        ..base
                    },
                    "manifest native date",
                ),
                (
                    PrivateManifestSpec { actor: b"", ..base },
                    "manifest grammar",
                ),
                (
                    PrivateManifestSpec {
                        comment: b"\xff",
                        ..base
                    },
                    "manifest UTF-8 token limit",
                ),
                (
                    PrivateManifestSpec {
                        files: &unordered,
                        ..base
                    },
                    "manifest file order/name/mode",
                ),
                (PrivateManifestSpec { parents, ..base }, "manifest parent"),
            ];
            let other = if kind == "shared" {
                "private"
            } else {
                "shared"
            };
            for (case, ending) in cases {
                let message = refusal(case);
                assert!(message.contains(&format!("{kind} {ending}")), "{message}");
                assert!(!message.contains(other), "{message}");
            }
            // A parent whose date does not parse, and a comment whose encoded token
            // is longer than the ceiling, though its bytes fit.
            let late = ManifestParent {
                hash: SHARED,
                date: b"bad date",
            };
            let parents = match base.parents {
                PrivateParents::Shared { .. } => PrivateParents::Shared {
                    parent: late,
                    start: None,
                    close: false,
                },
                _ => PrivateParents::First {
                    cancel: "trunk",
                    shared: late,
                    paired: false,
                },
            };
            let message = refusal(PrivateManifestSpec { parents, ..base });
            assert_eq!(message, format!("{kind} manifest parent native date"));
            let spaces = [b' '; 60];
            let message = build_private_manifest(
                &PrivateManifestSpec {
                    comment: &spaces,
                    ..base
                },
                &mut budget(10000),
                100,
            )
            .unwrap_err()
            .operation;
            assert_eq!(message, format!("{kind} manifest token size"));
        }
    }

    #[test]
    /// Check later parent order and the exact private branch tag set.
    /// # Panics
    /// Panics if fixture setup fails or the asserted manifest contract differs.
    fn later_manifest_has_exact_previous_then_shared_parents_and_three_tags() {
        let files = files();
        let mut spec = spec(&files);
        spec.parents = PrivateParents::Later {
            previous: ManifestParent {
                hash: PREVIOUS,
                date: OLD,
            },
            shared: ManifestParent {
                hash: SHARED,
                date: OLD,
            },
        };
        let bytes = build_private_manifest(&spec, &mut budget(10000), 4096).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert_eq!(
            text.lines()
                .filter(|s| s.starts_with("P "))
                .collect::<Vec<_>>(),
            vec![
                "P 2222222222222222222222222222222222222222 0000000000000000000000000000000000000000"
            ]
        );
        assert_eq!(text.lines().filter(|s| s.starts_with("T ")).count(), 3);
        let z = bytes.len() - 35;
        assert_eq!(
            &bytes[z + 2..bytes.len() - 1],
            crate::content_hash::hex(&crate::artifact_checksum::md5(&bytes[..z])).as_bytes()
        );
    }

    #[test]
    /// Check escaped metadata and both supported executable-mode spellings.
    /// # Panics
    /// Panics if fixture setup fails or the asserted manifest contract differs.
    fn quoted_tokens_regular_executable_and_binary_content_references() {
        // Content hashing accepts opaque binary/empty payloads; the encoder only
        // receives authenticated names, never treats file payloads as text.
        let binary = crate::content_hash::hex(&crate::content_hash::sha1(b"\0\xff\n"));
        let empty = crate::content_hash::hex(&crate::content_hash::sha3(b"", 256).unwrap());
        let files = [
            ManifestFile {
                path: "a space.txt",
                hash: &binary,
                mode: 0,
            },
            ManifestFile {
                path: "z.txt",
                hash: &empty,
                mode: 1,
            },
        ];
        let mut spec = spec(&files);
        spec.actor = b"a b\\c";
        spec.comment = "caf\u{e9}\tline\nslash\\".as_bytes();
        let bytes = build_private_manifest(&spec, &mut budget(10000), 4096).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(text.starts_with("C caf\u{e9}\\tline\\nslash\\\\\n"));
        assert!(text.contains(&format!("F a\\sspace.txt {binary}\n")));
        assert!(text.contains(&format!("F z.txt {empty} x\n")));
        assert!(text.contains("\nU a\\sb\\\\c\n"));
    }

    #[test]
    /// Keep each Fossil link form of a comment as written, a `[` included.
    /// # Panics
    /// Panics if a comment with `[` is refused or its C card differs.
    fn keeps_link_forms_in_the_comment() {
        let files = files();
        let base = spec(&files);
        for (comment, card) in [
            ("[abcd]", "C [abcd]\n"),
            ("[/info/abcd]", "C [/info/abcd]\n"),
            (
                "see [ABCD|label] and [wiki page]",
                "C see\\s[ABCD|label]\\sand\\s[wiki\\spage]\n",
            ),
            ("[x](https://x) ]][[", "C [x](https://x)\\s]][[\n"),
        ] {
            let mut changed = base;
            changed.comment = comment.as_bytes();
            let bytes = build_private_manifest(&changed, &mut budget(10000), 4096).unwrap();
            assert!(bytes.starts_with(card.as_bytes()), "{comment}");
        }
    }

    #[test]
    /// Reject malformed metadata and parents before reserving output work.
    /// # Panics
    /// Panics if fixture setup fails or the asserted manifest contract differs.
    fn rejects_invalid_inputs_before_charging_output_budget() {
        let files = files();
        let base = spec(&files);
        let bad_comments: &[&[u8]] = &[b"\0", b"\xff"];
        for comment in bad_comments {
            let mut changed = base;
            changed.comment = comment;
            let mut work = budget(10000);
            assert!(build_private_manifest(&changed, &mut work, 4096).is_err());
            work.charge_decoded(10000).unwrap();
        }
        let bad_actors: &[&[u8]] = &[b"", b"\0", b"\xff"];
        for actor in bad_actors {
            let mut changed = base;
            changed.actor = actor;
            assert!(build_private_manifest(&changed, &mut budget(10000), 4096).is_err());
        }
        // A private check-in may have the date of its included S when one shared
        // commit writes both, but it follows the private check-in before it.
        let mut same = base;
        same.date = OLD;
        assert!(build_private_manifest(&same, &mut budget(10000), 4096).is_err());
        same.parents = PrivateParents::First {
            cancel: "trunk",
            shared: ManifestParent {
                hash: SHARED,
                date: OLD,
            },
            paired: true,
        };
        assert!(build_private_manifest(&same, &mut budget(10000), 4096).is_ok());
        same.parents = PrivateParents::Later {
            previous: ManifestParent {
                hash: "1111111111111111111111111111111111111111",
                date: OLD,
            },
            shared: ManifestParent {
                hash: SHARED,
                date: OLD,
            },
        };
        assert!(build_private_manifest(&same, &mut budget(10000), 4096).is_err());
        same.parents = PrivateParents::Later {
            previous: ManifestParent {
                hash: "1111111111111111111111111111111111111111",
                date: b"2026-11-19T00:00:00",
            },
            shared: ManifestParent {
                hash: SHARED,
                date: OLD,
            },
        };
        assert!(build_private_manifest(&same, &mut budget(10000), 4096).is_ok());
        for date in [
            b"2026-11-19T00:00:00".as_slice(),
            b"bad date",
            b"2026-02-30T00:00:00",
        ] {
            let mut changed = base;
            changed.date = date;
            assert!(build_private_manifest(&changed, &mut budget(10000), 4096).is_err());
        }
        for branch in [
            "trunk",
            "gossil-private/no",
            "gossil-private/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ] {
            let mut changed = base;
            changed.branch = branch;
            assert!(build_private_manifest(&changed, &mut budget(10000), 4096).is_err());
        }
        let mut changed = base;
        changed.parents = PrivateParents::Later {
            previous: ManifestParent {
                hash: PREVIOUS,
                date: OLD,
            },
            shared: ManifestParent {
                hash: SHARED,
                date: b"2026-11-20T00:00:02",
            },
        };
        assert!(build_private_manifest(&changed, &mut budget(10000), 4096).is_err());
        changed.parents = PrivateParents::Later {
            previous: ManifestParent {
                hash: SHARED,
                date: OLD,
            },
            shared: ManifestParent {
                hash: SHARED,
                date: OLD,
            },
        };
        assert!(build_private_manifest(&changed, &mut budget(10000), 4096).is_err());
        changed.parents = PrivateParents::First {
            cancel: "trunk",
            shared: ManifestParent {
                hash: "bad",
                date: OLD,
            },
            paired: false,
        };
        assert!(build_private_manifest(&changed, &mut budget(10000), 4096).is_err());
    }

    #[test]
    /// Reject unsupported full-tree path, mode and content identity forms.
    /// An empty tree is valid, so a check-in can remove the last file.
    /// # Panics
    /// Panics if fixture setup fails or the asserted manifest contract differs.
    fn rejects_duplicate_unordered_bad_mode_and_hash_trees() {
        let good = files()[0];
        let duplicate = [good, good];
        let unordered = [ManifestFile { path: "z", ..good }, good];
        let bad_mode = [ManifestFile { mode: 2, ..good }];
        let negative_mode = [ManifestFile { mode: -1, ..good }];
        let bad_hash = [ManifestFile {
            hash: "111111111111111111111111111111111111111g",
            ..good
        }];
        let short_hash = [ManifestFile {
            hash: "1234",
            ..good
        }];
        let empty_path = [ManifestFile { path: "", ..good }];
        let nul_path = [ManifestFile {
            path: "a\0b",
            ..good
        }];
        for files in [
            &duplicate[..],
            &unordered,
            &bad_mode,
            &negative_mode,
            &bad_hash,
            &short_hash,
            &empty_path,
            &nul_path,
        ] {
            let mut work = budget(10000);
            assert!(build_private_manifest(&spec(files), &mut work, 4096).is_err());
            work.charge_decoded(10000).unwrap();
        }
    }

    #[test]
    /// A check-in that removes the last tracked file holds no F card, like the empty
    /// shared root. The commit tests parse and replay such a check-in.
    /// # Panics
    /// Panics if the empty tree is refused or its bytes hold a file card.
    fn empty_tree_has_no_file_card() {
        let bytes = build_private_manifest(&spec(&[]), &mut budget(10000), 4096).unwrap();
        assert!(bytes.starts_with(b"C "));
        assert!(!bytes.windows(3).any(|w| w == b"\nF "));
        assert!(bytes.windows(3).any(|w| w == b"\nP "));
    }

    #[test]
    /// Check that repeated encodes share the caller cumulative work ledger.
    /// # Panics
    /// Panics if fixture setup fails or the asserted manifest contract differs.
    fn two_encodes_share_cumulative_work_and_charge_prior_capture() {
        let files = files();
        let spec = spec(&files);
        // Exact 320 output + 132 charged as token copies + 285 checksum scan + 32 hex.
        /// Set the exact retained work charged by this manifest fixture.
        const CHARGE: u64 = 769;
        let mut exact = budget(CHARGE * 2);
        build_private_manifest(&spec, &mut exact, 320).unwrap();
        build_private_manifest(&spec, &mut exact, 320).unwrap();
        assert!(exact.charge_decoded(1).is_err());
        let mut short = budget(CHARGE * 2 - 1);
        build_private_manifest(&spec, &mut short, 320).unwrap();
        assert!(build_private_manifest(&spec, &mut short, 320).is_err());
        let mut capture = budget(CHARGE);
        capture.charge_decoded(1).unwrap();
        assert!(build_private_manifest(&spec, &mut capture, 320).is_err());
    }

    #[test]
    /// A W refuses a branch name that is empty, over 255 bytes or the private line, and
    /// a base that is its first parent.
    /// # Panics
    /// Panics if such a W builds, or if a W with a good name and two parents fails.
    fn a_branch_manifest_refuses_a_bad_name_and_a_repeated_parent() {
        let files = files();
        let parent = ManifestParent {
            hash: SHARED,
            date: OLD,
        };
        let previous = ManifestParent {
            hash: PREVIOUS,
            date: OLD,
        };
        let long = "b".repeat(256);
        for (name, base, error) in [
            ("", Some(previous), "unsupported private branch"),
            (long.as_str(), Some(previous), "unsupported private branch"),
            (BRANCH, Some(previous), "unsupported private branch"),
            ("feat", Some(parent), "duplicate private manifest parents"),
        ] {
            let mut spec = spec(&files);
            spec.branch = name;
            spec.parents = PrivateParents::Branch {
                first: parent,
                base,
                start: Some(BranchStart {
                    cancel: Some("trunk"),
                }),
                close: false,
            };
            let refused = build_private_manifest(&spec, &mut budget(1 << 20), 4096)
                .err()
                .map(|e| e.operation);
            assert_eq!(refused.as_deref(), Some(error), "{name}");
        }
        let mut spec = spec(&files);
        spec.branch = "feat";
        spec.parents = PrivateParents::Branch {
            first: previous,
            base: Some(parent),
            start: None,
            close: false,
        };
        build_private_manifest(&spec, &mut budget(1 << 20), 4096).unwrap();
    }

    #[test]
    /// The first check-in of a shared branch has the cards of `fossil branch new`, and a
    /// closed one adds `+closed` before the cancel. A later one has no T card, and a bad
    /// name of a new shared branch is refused.
    /// # Panics
    /// Panics if a card is missing or out of order, or if a bad name builds.
    fn a_shared_branch_manifest_has_the_cards_of_fossil() {
        let files = files();
        let parent = ManifestParent {
            hash: SHARED,
            date: OLD,
        };
        let build = |name: &'static str, start: Option<BranchStart<'static>>, close| {
            let mut spec = spec(&files);
            spec.branch = name;
            spec.parents = PrivateParents::Shared {
                parent,
                start,
                close,
            };
            build_private_manifest(&spec, &mut budget(1 << 20), 4096)
                .map(|bytes| String::from_utf8(bytes).unwrap())
                .map_err(|e| e.operation)
        };
        let start = Some(BranchStart {
            cancel: Some("trunk"),
        });
        let text = build("feat", start, false).unwrap();
        assert!(
            text.contains(&format!(
                "P {}\nT *branch * feat\nT *sym-feat *\nT -sym-trunk *\nU alice\n",
                SHARED
            )),
            "{text}"
        );
        let text = build("feat", start, true).unwrap();
        assert!(
            text.contains(
                "T *branch * feat\nT *sym-feat *\nT +closed *\nT -sym-trunk *\nU alice\n"
            ),
            "{text}"
        );
        let text = build("feat", None, true).unwrap();
        assert!(text.contains("\nT +closed *\nU alice\n"), "{text}");
        assert!(!build("feat", None, false).unwrap().contains("\nT "));
        let long = "b".repeat(256);
        let long: &'static str = Box::leak(long.into_boxed_str());
        for name in ["", long, BRANCH, "trunk"] {
            assert_eq!(
                build(name, start, false),
                Err("unsupported shared branch".to_owned()),
                "{name}"
            );
        }
    }
}
