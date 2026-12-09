//! Keep the parse of each control artifact in the tag-check table `g_control_card`.
//!
//! The rule of the public artifacts,
//! [`crate::storage::WriteTransaction::refuse_exposed`], and the proof of the control
//! artifacts, [`crate::storage::WriteTransaction::admit_controls`], read the T cards of
//! every control artifact. A write parses only the control artifacts that have no valid
//! row, and writes their rows in its own transaction. So the cost of a write does not
//! grow with the parse of every tag.
//!
//! A row holds the hash of its artifact. An artifact never changes its bytes, so a row
//! whose hash matches the blob of its RID gives the parse of those exact bytes. A write
//! treats any other row, and a row whose bytes do not decode, as missing.
//!
//! ## Recommendations
//! Read the cards only through [`crate::storage::WriteTransaction::control_cards`]. The
//! full proof runs [`crate::storage::WriteTransaction::prove_control_cards`] first, so
//! `verify` refuses a row that differs from a full parse.
use super::recorded_history::{bounded_rows, parse_owned_recording_budgeted};
use super::update::text_value;
use super::{ParseWork, Principal, StorageError, Value};
use crate::artifact::{ArtifactType, ParsedArtifact};
use crate::storage::{WriteTransaction, content::Budget};

/// The version of the encoding of a row, its first byte.
const FORMAT: u8 = 1;

/// The refusal context of a malformed control row of SQL.
const SHAPE: &str = "recording control artifact shape";

/// One T card of a control artifact, as the parser gives it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CachedCard {
    /// The name of the card with its sign, such as `+sym-v1`.
    pub(super) name: Vec<u8>,
    /// The hash that the card names, absent for `*`.
    pub(super) target: Option<Vec<u8>>,
    /// The decoded value, if the card has one.
    pub(super) value: Option<Vec<u8>>,
}

/// The facts of one control artifact that the rule and the proof read.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ControlCards {
    /// The type that the parser found, which is a control artifact, a manifest or another.
    pub(super) kind: ArtifactType,
    /// The decoded U card.
    pub(super) user: Option<Vec<u8>>,
    /// The raw D token.
    pub(super) date: Option<Vec<u8>>,
    /// The Julian day of the D card.
    pub(super) julian: Option<f64>,
    /// The T cards, in the order of the artifact.
    pub(super) cards: Vec<CachedCard>,
}

impl ControlCards {
    /// Take the facts of a parsed artifact.
    /// # Arguments
    /// * `artifact` - The parse.
    /// # Returns
    /// The facts.
    pub(super) fn from_parsed(artifact: &ParsedArtifact) -> Self {
        Self {
            kind: artifact.artifact_type(),
            user: artifact.user().map(|user| user.bytes.clone()),
            date: artifact.date_token().map(<[u8]>::to_vec),
            julian: artifact.date(),
            cards: artifact
                .tags()
                .iter()
                .map(|tag| CachedCard {
                    name: tag.name().bytes.clone(),
                    target: tag.target().map(<[u8]>::to_vec),
                    value: tag.value().map(|value| value.bytes.clone()),
                })
                .collect(),
        }
    }

    /// Name the artifact in a refusal, as [`super::recorded_history::foreign_subject`]
    /// names a parsed one.
    /// # Arguments
    /// * `hash` - The hash of the artifact.
    /// # Returns
    /// Text such as `the public control artifact HASH (by USER, DATE)`.
    pub(super) fn subject(&self, hash: &str) -> String {
        let kind = match self.kind {
            ArtifactType::Manifest => "check-in",
            ArtifactType::Control => "control artifact",
            _ => "artifact",
        };
        let lossy = |bytes: &Option<Vec<u8>>| {
            bytes
                .as_deref()
                .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                .unwrap_or_default()
        };
        format!(
            "the public {kind} {hash} (by {}, {})",
            lossy(&self.user),
            lossy(&self.date)
        )
    }

    /// Encode the facts as the value of the column `cards`.
    /// # Returns
    /// The bytes.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = vec![
            FORMAT,
            match self.kind {
                ArtifactType::Control => 2,
                ArtifactType::Manifest => 1,
                _ => 0,
            },
        ];
        put_optional(&mut out, self.user.as_deref());
        put_optional(&mut out, self.date.as_deref());
        match self.julian {
            Some(julian) => {
                out.push(1);
                out.extend_from_slice(&julian.to_bits().to_le_bytes());
            }
            None => out.push(0),
        }
        put_length(&mut out, self.cards.len());
        for card in &self.cards {
            put_bytes(&mut out, &card.name);
            put_optional(&mut out, card.target.as_deref());
            put_optional(&mut out, card.value.as_deref());
        }
        out
    }

    /// Decode the value of the column `cards`.
    ///
    /// The kind of an artifact that is neither a control artifact nor a manifest
    /// decodes as a cluster, which the rule and the proof treat as any other kind.
    /// # Arguments
    /// * `bytes` - The value.
    /// # Returns
    /// The facts, or `None` for bytes that [`Self::encode`] does not write.
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader { bytes };
        if reader.byte()? != FORMAT {
            return None;
        }
        let kind = match reader.byte()? {
            2 => ArtifactType::Control,
            1 => ArtifactType::Manifest,
            0 => ArtifactType::Cluster,
            _ => return None,
        };
        let user = reader.optional()?;
        let date = reader.optional()?;
        let julian = match reader.byte()? {
            0 => None,
            1 => Some(f64::from_bits(u64::from_le_bytes(
                reader.take(8)?.try_into().ok()?,
            ))),
            _ => return None,
        };
        let count = reader.length()?;
        let mut cards = Vec::new();
        for _ in 0..count {
            cards.push(CachedCard {
                name: reader.take_bytes()?,
                target: reader.optional()?,
                value: reader.optional()?,
            });
        }
        reader.bytes.is_empty().then_some(Self {
            kind,
            user,
            date,
            julian,
            cards,
        })
    }

    /// Say whether the facts equal those of a fresh parse, with the same bits of the
    /// date.
    /// # Arguments
    /// * `other` - The facts of the parse.
    /// # Returns
    /// True when they are the same.
    fn same(&self, other: &Self) -> bool {
        self.encode() == other.encode()
    }
}

/// Append a length as four bytes, little-endian.
/// # Arguments
/// * `out` - The encoding.
/// * `length` - The length, which an artifact under the ceiling of the parser keeps
///   below 2^32.
fn put_length(out: &mut Vec<u8>, length: usize) {
    out.extend_from_slice(&u32::try_from(length).unwrap_or(u32::MAX).to_le_bytes());
}

/// Append bytes with their length.
/// # Arguments
/// * `out` - The encoding.
/// * `bytes` - The bytes.
fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_length(out, bytes.len());
    out.extend_from_slice(bytes);
}

/// Append a flag, then the bytes when present.
/// # Arguments
/// * `out` - The encoding.
/// * `bytes` - The bytes, if any.
fn put_optional(out: &mut Vec<u8>, bytes: Option<&[u8]>) {
    match bytes {
        Some(bytes) => {
            out.push(1);
            put_bytes(out, bytes);
        }
        None => out.push(0),
    }
}

/// Read the encoding of [`ControlCards::encode`] from the front.
struct Reader<'a> {
    /// The bytes not yet read.
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    /// Take `n` bytes.
    /// # Arguments
    /// * `n` - The count.
    /// # Returns
    /// The bytes, or `None` past the end.
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.bytes.split_at_checked(n)?;
        self.bytes = rest;
        Some(head)
    }

    /// Take one byte.
    /// # Returns
    /// The byte, or `None` past the end.
    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    /// Take a length.
    /// # Returns
    /// The length, or `None` past the end.
    fn length(&mut self) -> Option<usize> {
        let bytes: [u8; 4] = self.take(4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    }

    /// Take bytes with their length.
    /// # Returns
    /// The bytes, or `None` past the end.
    fn take_bytes(&mut self) -> Option<Vec<u8>> {
        let length = self.length()?;
        self.take(length).map(<[u8]>::to_vec)
    }

    /// Take a flag, then the bytes when present.
    /// # Returns
    /// `Some(None)` for absent bytes, and `None` for a bad flag or past the end.
    fn optional(&mut self) -> Option<Option<Vec<u8>>> {
        match self.byte()? {
            0 => Some(None),
            1 => self.take_bytes().map(Some),
            _ => None,
        }
    }
}

/// One control artifact with the facts of its parse.
#[derive(Debug)]
pub(super) struct ControlRow {
    /// The RID.
    pub(super) rid: i64,
    /// The hash.
    pub(super) hash: String,
    /// True when the artifact has no row of `private`.
    pub(super) public: bool,
    /// The receive record of its blob.
    pub(super) receipt: i64,
    /// The facts of its parse.
    pub(super) cards: ControlCards,
}

/// The control artifacts up to a RID, with the row of the tag-check table whose hash
/// matches. A phantom, a blob with no content, never takes a row.
const CONTROLS: &str = "SELECT e.objid,CAST(b.uuid AS BLOB),NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=e.objid),b.rcvid,CASE WHEN b.size>=0 THEN c.cards END FROM event e JOIN blob b ON b.rid=e.objid LEFT JOIN g_control_card c ON c.rid=e.objid AND c.uuid=b.uuid WHERE e.type='g' AND e.objid<=?1 ORDER BY e.objid";

/// The first row of the tag-check table that names no control artifact, or a control
/// artifact of another hash.
const LEFT_ROW: &str = "SELECT c.rid,CAST(c.uuid AS BLOB) FROM g_control_card c WHERE NOT EXISTS(SELECT 1 FROM event e JOIN blob b ON b.rid=e.objid WHERE e.objid=c.rid AND e.type='g' AND b.uuid=c.uuid) ORDER BY c.rid LIMIT 1";

/// Each control artifact with its row of the tag-check table, if any, and whether the
/// mark of `g_admitted` covers it.
const PROVED: &str = "SELECT e.objid,CAST(b.uuid AS BLOB),c.cards,e.objid<=(SELECT rid FROM g_admitted) FROM event e JOIN blob b ON b.rid=e.objid LEFT JOIN g_control_card c ON c.rid=e.objid WHERE e.type='g' ORDER BY e.objid";

/// Read an integer column, or 0 for another value, which the schema does not allow.
/// # Arguments
/// * `value` - The value.
/// # Returns
/// The integer.
fn integer(value: &Value) -> i64 {
    value.as_integer().copied().unwrap_or_default()
}

/// Split a row of [`CONTROLS`].
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The RID, the hash, 1 for a public artifact, the receive record and the row of the
/// table, or `None` for another shape.
fn control_columns(row: &[Value]) -> Option<(i64, &Value, i64, i64, &Value)> {
    match row {
        [rid, hash, public, receipt, cached] => Some((
            *rid.as_integer()?,
            hash,
            *public.as_integer()?,
            *receipt.as_integer()?,
            cached,
        )),
        _ => None,
    }
}

/// Split a row of [`PROVED`].
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The RID, the hash, whether the mark covers it and the bytes of its row, or `None`
/// for another shape.
fn proved_columns(row: &[Value]) -> Option<(i64, &Value, bool, Option<&[u8]>)> {
    match row {
        [rid, hash, cached, covered] => Some((
            *rid.as_integer()?,
            hash,
            *covered.as_integer()? == 1,
            match cached {
                Value::Blob(bytes) => Some(bytes.as_slice()),
                _ => None,
            },
        )),
        _ => None,
    }
}

/// The recovery of a row of the tag-check table that differs from a full parse.
const EDITED: &str = "Gossil writes each row from a parse of its artifact, so only an edit of the file by hand does this. Restore a backup with gos v backup --repository REPO --restore BACKUP";

impl WriteTransaction<'_> {
    /// Give the facts of each control artifact up to a RID, from the tag-check table.
    ///
    /// The method reads and parses each control artifact that has no row of
    /// `g_control_card` whose hash matches, or whose row holds bytes that do not decode.
    /// A stock command that adds a control artifact adds no row, so the next write parses
    /// it. A write then stores the row in its own transaction, and a read only uses the
    /// parse. The first such read checks the principal once, as
    /// [`Self::recorded_bytes_of_checked_principal`] requires.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `upto` - The largest RID to read.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The control artifacts, by RID.
    /// # Errors
    /// Refuses a malformed row of SQL, and the refusals of the read, the parse and SQL.
    pub(super) async fn control_cards(
        &mut self,
        principal: &Principal,
        upto: i64,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Vec<ControlRow>, StorageError> {
        let rows = bounded_rows(
            self,
            CONTROLS,
            vec![Value::Integer(upto)],
            usize::MAX,
            // A row holds the cards of one artifact, and the ledger bounds the bytes
            // that the scan keeps.
            usize::MAX,
            work,
        )
        .await?;
        let mut controls = Vec::with_capacity(rows.len());
        let mut checked = false;
        for row in rows {
            let (rid, hash, public, receipt, cached) =
                control_columns(&row).ok_or(StorageError::state(SHAPE))?;
            let hash = text_value(hash, SHAPE)?;
            let known = match cached {
                Value::Blob(bytes) => ControlCards::decode(bytes),
                _ => None,
            };
            let cards = match known {
                Some(cards) => cards,
                None => {
                    if !checked {
                        self.validate_recording_principal_budgeted(principal, work)
                            .await?;
                        checked = true;
                    }
                    let bytes = self
                        .recorded_bytes_of_checked_principal(&hash, work)
                        .await?;
                    let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
                    let cards = ControlCards::from_parsed(&artifact);
                    if self.writes() {
                        self.execute_bound(
                            "REPLACE INTO g_control_card(rid,uuid,cards) VALUES(?1,?2,?3)",
                            vec![
                                Value::Integer(rid),
                                Value::Text(hash.clone()),
                                Value::Blob(cards.encode()),
                            ],
                        )
                        .await?;
                    }
                    cards
                }
            };
            controls.push(ControlRow {
                rid,
                hash,
                public: public == 1,
                receipt,
                cards,
            });
        }
        Ok(controls)
    }

    /// Require the tag-check table to equal a full parse of the control artifacts.
    ///
    /// The full proof runs this check before the rule of the public artifacts, which
    /// then reads the rows. Each control artifact at or below the mark of
    /// `g_admitted` has a row, because each write that moves the mark first stores the
    /// row of each control artifact. A control artifact above the mark may have none,
    /// because stock Fossil added it, or because Gossil wrote it after the last check of
    /// its write.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Success when each row matches its artifact.
    /// # Errors
    /// Refuses, by RID and hash, a row whose artifact is gone or has another hash, a
    /// row that differs from the parse of its artifact, and a control artifact at or
    /// below the mark with no row. Also gives the refusals of the read, the parse and
    /// SQL.
    pub(super) async fn prove_control_cards(
        &mut self,
        principal: &Principal,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(), StorageError> {
        let left = bounded_rows(self, LEFT_ROW, vec![], 1, 4096, work).await?;
        if let Some([rid, hash]) = left.first().map(Vec::as_slice) {
            let (rid, hash) = (integer(rid), text_value(hash, SHAPE)?);
            return Err(StorageError::state(format!(
                "the tag-check table g_control_card holds a row for the RID {rid} and the artifact {hash}, which is no control artifact of the file. A stock command that removes artifacts, such as fossil purge or fossil test-content-erase, leaves such a row, and so does an edit of the file by hand. Restore a backup with gos v backup --repository REPO --restore BACKUP"
            )));
        }
        let rows = bounded_rows(self, PROVED, vec![], usize::MAX, usize::MAX, work).await?;
        self.validate_recording_principal_budgeted(principal, work)
            .await?;
        for row in rows {
            let (rid, hash, covered, cached) =
                proved_columns(&row).ok_or(StorageError::state(SHAPE))?;
            let hash = text_value(hash, SHAPE)?;
            let bytes = self
                .recorded_bytes_of_checked_principal(&hash, work)
                .await?;
            let artifact = parse_owned_recording_budgeted(self, bytes, parse, work).await?;
            let parsed = ControlCards::from_parsed(&artifact);
            // The schema keeps each value of `cards` a blob, so a row is a blob or absent.
            match cached {
                Some(bytes) => {
                    if !ControlCards::decode(bytes).is_some_and(|cards| cards.same(&parsed)) {
                        return Err(StorageError::state(format!(
                            "the row of the tag-check table g_control_card for the control artifact {hash} (RID {rid}) differs from the T cards of the artifact. {EDITED}"
                        )));
                    }
                }
                None if covered => {
                    return Err(StorageError::state(format!(
                        "the tag-check table g_control_card has no row for the control artifact {hash} (RID {rid}), which the file admitted. {EDITED}"
                    )));
                }
                None => (),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Facts with each field set, and each optional field absent.
    fn samples() -> [ControlCards; 2] {
        [
            ControlCards {
                kind: ArtifactType::Control,
                user: Some(b"tester".to_vec()),
                date: Some(b"2026-11-21T12:00:00.000".to_vec()),
                julian: Some(2_461_366.000_000_1),
                cards: vec![
                    CachedCard {
                        name: b"+sym-v1".to_vec(),
                        target: Some(b"ab".repeat(32)),
                        value: Some(b"a value".to_vec()),
                    },
                    CachedCard {
                        name: b"-closed".to_vec(),
                        target: None,
                        value: None,
                    },
                ],
            },
            ControlCards {
                kind: ArtifactType::Wiki,
                user: None,
                date: None,
                julian: None,
                cards: Vec::new(),
            },
        ]
    }

    /// Each encoding decodes to the same facts, a kind other than a control artifact or a
    /// manifest decodes as a cluster, and each other byte string is refused.
    #[test]
    fn the_encoding_of_the_cards_decodes_to_the_same_facts() {
        let [control, other] = samples();
        let bytes = control.encode();
        assert_eq!(ControlCards::decode(&bytes), Some(control.clone()));
        assert!(control.same(&ControlCards::decode(&bytes).unwrap()));
        // Facts that differ in one card, or in the bits of the date, are not the same.
        let mut renamed = control.clone();
        renamed.cards[0].name = b"+sym-w1".to_vec();
        assert!(!control.same(&renamed));
        let later = ControlCards {
            julian: control.julian.map(|julian| julian + 1e-9),
            ..control.clone()
        };
        assert!(!control.same(&later));
        let manifest = ControlCards {
            kind: ArtifactType::Manifest,
            ..control.clone()
        };
        assert_eq!(ControlCards::decode(&manifest.encode()), Some(manifest));
        let decoded = ControlCards::decode(&other.encode()).unwrap();
        assert_eq!(decoded.kind, ArtifactType::Cluster);
        assert!(decoded.same(&other));
        for bad in [
            Vec::new(),
            vec![2],
            vec![FORMAT, 3],
            vec![FORMAT, 2, 7],
            vec![FORMAT, 2, 0, 0, 2],
        ] {
            assert_eq!(ControlCards::decode(&bad), None, "{bad:?}");
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert_eq!(ControlCards::decode(&trailing), None);
        for cut in 0..bytes.len() {
            assert_eq!(ControlCards::decode(&bytes[..cut]), None, "{cut}");
        }
        // The last byte is the flag of the value of the last card.
        let mut flag = control.encode();
        *flag.last_mut().unwrap() = 5;
        assert_eq!(ControlCards::decode(&flag), None);
    }

    /// A row of SQL of another shape gives no columns, and a value that is not an
    /// integer reads as 0.
    #[test]
    fn rows_of_another_shape_give_no_columns() {
        assert_eq!(integer(&Value::Null), 0);
        assert_eq!(integer(&Value::Integer(7)), 7);
        assert!(control_columns(&[]).is_none());
        assert!(proved_columns(&[]).is_none());
        let hash = Value::Text("h".to_owned());
        let row = [
            Value::Integer(1),
            hash.clone(),
            Value::Integer(1),
            Value::Integer(2),
            Value::Null,
        ];
        assert_eq!(
            control_columns(&row).map(|(rid, _, public, receipt, _)| (rid, public, receipt)),
            Some((1, 1, 2))
        );
        let row = [
            Value::Integer(3),
            hash,
            Value::Blob(vec![9]),
            Value::Integer(1),
        ];
        assert_eq!(
            proved_columns(&row).map(|(rid, _, covered, cached)| (rid, covered, cached)),
            Some((3, true, Some(&[9u8][..])))
        );
    }

    /// The subject names the kind, the user and the date, as a parse names them.
    #[test]
    fn the_subject_names_the_kind_the_user_and_the_date() {
        let [control, other] = samples();
        assert_eq!(
            control.subject("h"),
            "the public control artifact h (by tester, 2026-11-21T12:00:00.000)"
        );
        assert_eq!(other.subject("h"), "the public artifact h (by , )");
        let manifest = ControlCards {
            kind: ArtifactType::Manifest,
            ..other
        };
        assert_eq!(manifest.subject("h"), "the public check-in h (by , )");
    }
}
