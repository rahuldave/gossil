//! Read the recorded bytes of files of one version, for `gos v cat`.
//!
//! The version is any check-in of either line, or the shared root, and a name
//! selects it as it selects the target of `update`. With no name, the read takes
//! the version that the checkout is at, as Fossil's `cat` does. Each file is read
//! through the one chain reader of the content module, under the ceilings of one
//! artifact, and given to the caller before the next file is read. The read writes
//! nothing and reads no working file.
//!
//! ## Recommendations
//! Give the files to standard output as they come, so that a read holds one file at
//! a time.
use super::tracking::{TrackingLimits, capture};
use super::update::Line;
use super::{AdmissionLimits, LocalOwnerRepository, StorageError};

/// One request to read files of a version.
pub struct CatRequest<'a> {
    /// The version name, or `None` for the version that the checkout is at.
    pub version: Option<&'a str>,
    /// The paths of the files, relative to the root, in the order of the output.
    pub paths: &'a [String],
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
    /// Success after `out` took each file.
    /// # Errors
    /// Refuses an invalid path, an unknown or ambiguous version name, a path that the
    /// version does not hold, in Fossil's words, a file over the ceiling of one
    /// artifact, corrupt content, and the checks of each command. A failure of `out`
    /// stops the read with that failure as its cause.
    /// # Examples
    /// ```no_run
    /// async fn first(owner: &mut gossil::storage::LocalOwnerRepository,
    ///     limits: gossil::storage::AdmissionLimits, tracking: gossil::storage::TrackingLimits) {
    ///     let paths = vec!["notes.txt".to_owned()];
    ///     let mut bytes = Vec::new();
    ///     let request = gossil::storage::CatRequest { version: Some("prev"), paths: &paths };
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
    ) -> Result<(), StorageError> {
        for path in request.paths {
            capture::checked_path(path, tracking)?;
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
            let line = Line::read(
                &mut tx,
                &self.principal,
                checkout,
                limits,
                &mut work,
                &mut parse,
            )
            .await?;
            let version = line
                .named_tree(
                    &mut tx,
                    &self.principal,
                    request.version,
                    limits,
                    &mut work,
                    &mut parse,
                )
                .await?;
            for path in request.paths {
                let file = version
                    .files
                    .iter()
                    .find(|file| file.path == *path)
                    .ok_or_else(|| absent(path, request.version))?;
                // A version that `gos v purge` removed names its own path, also when
                // the purge removed the same bytes at another path.
                if file.rid == 0
                    && let Some((_, at)) = tx.purged_on(&file.hash).await?
                {
                    return Err(StorageError::state(format!("{path}: purged on {at}")));
                }
                let bytes = tx
                    .read_recording_content_budget(&self.principal, &file.hash, &mut work)
                    .await?;
                out(&bytes)
                    .map_err(|error| StorageError::caused(format!("cat output: {error}"), error))?;
            }
            Ok(())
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
