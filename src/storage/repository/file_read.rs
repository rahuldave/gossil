//! Read the recorded bytes of files of one version, for `gos v cat`.
//!
//! The version is any check-in of either line, or the shared root, and a name
//! selects it as it selects the target of `update`. With no name, the read takes
//! the version that the checkout is at, as Fossil's `cat` does. A hash or a hash prefix
//! may also name a check-in C of a compartment (D1 of the compartment addressing
//! amendment).
//!
//! Each path is read from the code or from the compartment that holds it. With no
//! name, a compartment is read at the C that the working copy shows. With a name of
//! another part, it is read at its commit at the date of that version. The code comes
//! first, as decision 4 keeps a path of the code with the code. Each file is read
//! through the one chain reader of the content module, under the ceilings of one
//! artifact, and given to the caller before the next file is read. The read writes
//! nothing and reads no working file.
//!
//! ## Recommendations
//! Give the files to standard output as they come, so that a read holds one file at
//! a time.
use super::compartment_read::{
    ReadParts, ReadWork, part_at, point_parts, read_parts, read_version,
};
use super::tracking::{TrackingLimits, capture};
use super::update::Line;
use super::{AdmissionLimits, LocalOwnerRepository, StorageError};

/// One request to read files of a version.
pub struct CatRequest<'a> {
    /// The version name, or `None` for the version that the checkout is at.
    pub version: Option<&'a str>,
    /// The paths of the files, relative to the root, in the order of the output.
    pub paths: &'a [String],
    /// The value of `--compartment`: `main` for the code, the name of one compartment,
    /// or `None` for the code and every compartment.
    pub compartment: Option<&'a str>,
}

/// Give the refusal of a path that the version does not hold, in Fossil's words.
/// # Arguments
/// * `path` - The path.
/// * `version` - The version name of the command line, if any.
/// # Returns
/// The refusal.
fn absent(path: &str, version: Option<&str>) -> StorageError {
    match version {
        Some(name) => StorageError::state(format!("file {path} does not exist in check-in {name}")),
        None => StorageError::state(format!("no such file: {path}")),
    }
}

impl LocalOwnerRepository {
    /// Read the files of one version and give the bytes of each to `out`, in order.
    ///
    /// One transaction makes the checks of each command, reads the branches of the
    /// history and selects the version, as `update` does. With no name, it selects
    /// the version that the checkout is at. It then reads each named file of that
    /// version through the chain reader, and gives its bytes to `out` before it reads
    /// the next. So the memory of the read follows the largest file, and not the
    /// count of the files. A later failure leaves the bytes that `out` took, as
    /// Fossil's `cat` leaves the files that it printed.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The version and the paths.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// * `out` - Takes the bytes of each file.
    /// # Returns
    /// A note when the read shows the code only, because the proof refuses the state of
    /// the compartments, after `out` took each file.
    /// # Errors
    /// Refuses an invalid path, an unknown or ambiguous version name, an unknown
    /// compartment, a path that no part holds, in Fossil's words, a file over the ceiling of one
    /// artifact, corrupt content, and the checks of each command. A failure of `out`
    /// stops the read with that failure as its cause.
    /// # Examples
    /// ```no_run
    /// async fn first(owner: &mut gossil::storage::LocalOwnerRepository,
    ///     limits: gossil::storage::AdmissionLimits, tracking: gossil::storage::TrackingLimits) {
    ///     let paths = vec!["notes.txt".to_owned()];
    ///     let mut bytes = Vec::new();
    ///     let request = gossil::storage::CatRequest {
    ///         version: Some("prev"), paths: &paths, compartment: None,
    ///     };
    ///     owner.cat_files("work", request, limits, tracking, &mut |chunk| {
    ///         bytes.extend_from_slice(chunk);
    ///         Ok(())
    ///     }).await.unwrap();
    /// }
    /// ```
    pub async fn cat_files(
        &mut self,
        checkout: &str,
        request: CatRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
        out: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
    ) -> Result<Option<String>, StorageError> {
        // A captured path, below `.gossil/capture/`, is a name too.
        for path in request.paths {
            capture::checked_name(path, tracking)?;
        }
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            let scope = tx.read_scope("cat", request.compartment, &mut work).await?;
            let ReadParts { shown, scope, note } = read_parts(
                &mut tx,
                &self.principal,
                checkout,
                scope,
                limits,
                (&mut work, &mut parse),
            )
            .await?;
            let line = Line::read(
                &mut tx,
                &self.principal,
                checkout,
                limits,
                &mut work,
                &mut parse,
            )
            .await?;
            let mut read = ReadWork {
                principal: &self.principal,
                limits,
                work: &mut work,
                parse: &mut parse,
            };
            let version = match request.version {
                Some(name) => Some(read_version(&mut tx, &line, name, &mut read).await?),
                None => None,
            };
            // The tree of each part that the command covers: the code first, then each
            // compartment in the order of its registry ID.
            let mut trees = Vec::new();
            // A point covers only the compartments that it names.
            let named = point_parts("cat", &scope, note.as_deref(), &[version.as_ref()])?;
            let parts = std::iter::once(None).chain(shown.iter().map(Some));
            for part in parts.filter(|part| {
                scope.covers(part.map(|c| c.id.as_str()))
                    && named.as_ref().is_none_or(|parts| parts.names(*part))
            }) {
                if let Some(commit) = part_at(
                    &mut tx,
                    &line,
                    part,
                    version.as_ref(),
                    &mut read,
                    super::compartment_read::AtHead::Shown,
                )
                .await?
                {
                    trees.push(commit.files);
                }
            }
            for path in request.paths {
                let file = trees
                    .iter()
                    .find_map(|files| files.iter().find(|file| file.path == *path))
                    .ok_or_else(|| absent(path, request.version))?;
                // A version that `gos v purge` removed names its own path, also when
                // the purge removed the same bytes at another path.
                if let Some(at) = tx.purge_time(file).await? {
                    return Err(StorageError::state(super::purge::purged_line(path, &at)));
                }
                let bytes = tx
                    .read_recording_content_budget(&self.principal, &file.hash, read.work)
                    .await?;
                out(&bytes)
                    .map_err(|error| StorageError::caused(format!("cat output: {error}"), error))?;
            }
            Ok(note)
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

#[cfg(test)]
mod tests {
    //! Check the refusals that need no repository.
    use super::*;

    /// A missing path is refused in Fossil's words, with and without a version name.
    #[test]
    fn absent_paths_use_fossil_words() {
        assert_eq!(absent("a/b", None).to_string(), "no such file: a/b");
        assert_eq!(
            absent("a/b", Some("tip")).to_string(),
            "file a/b does not exist in check-in tip"
        );
    }
}
