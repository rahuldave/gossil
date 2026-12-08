//! Write and read the attachment that carries a record (ENC-07, ENC-08).
//!
//! A carrier has exactly the cards A, D, U and Z, in that order:
//!
//! ```text
//! A gossil-<record_kind>-<payload hash>.json <target K> <payload hash>
//! D <UTC time with nine fraction digits>
//! U <user>
//! Z <MD5 of all earlier bytes>
//! ```
use std::fmt;

use super::{Record, RecordKind, encode, is_hex, payload_hash};
use crate::native_date::NativeDate;
use crate::token_codec::{defossilize, fossilize};

/// The facts of an attachment that passes every carrier rule that needs no payload (ENC-08).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carrier {
    /// The record kind in the filename.
    pub kind: String,
    /// The payload hash, in the filename and in the A source.
    pub payload_hash: String,
    /// The target K of the A card.
    pub target: String,
    /// The time of the D card.
    pub date: NativeDate,
    /// The login of the U card, decoded from its token.
    pub user: String,
}

/// Why carrier bytes could not be written, because an argument lacks its form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CarrierError(pub &'static str);

impl fmt::Display for CarrierError {
    /// Describe the failure.
    ///
    /// # Errors
    /// Returns the formatter error if writing fails.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for CarrierError {}

/// An attachment that is not a carrier, with the diagnostic of the first rule that it breaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotCarrier(pub String);

/// Make a refusal.
///
/// # Arguments
/// * `why` - The rule that the attachment breaks.
///
/// # Returns
/// The refusal.
fn not_carrier<T>(why: &str) -> Result<T, NotCarrier> {
    Err(NotCarrier(why.to_owned()))
}

/// Write the exact bytes of a carrier (ENC-07).
///
/// # Arguments
/// * `kind` - The record kind.
/// * `payload_hash` - The SHA3-256 name of the payload, 64 lowercase hex characters.
/// * `target_k` - The K of the entity of the record, 40 lowercase hex characters.
/// * `date` - The time of the D card, written in UTC with nine fraction digits.
/// * `user` - The login of the local user, written as a Fossil token.
///
/// # Returns
/// The carrier bytes, ending with the Z card and a newline.
///
/// # Errors
/// Returns [`CarrierError`] for a bad hash, a bad K, an empty user, or a user token that
/// cannot be encoded.
pub fn carrier_bytes(
    kind: RecordKind,
    payload_hash: &str,
    target_k: &str,
    date: NativeDate,
    user: &str,
) -> Result<Vec<u8>, CarrierError> {
    if !is_hex(payload_hash, &[64]) {
        return Err(CarrierError(
            "payload hash is not 64 lowercase hex characters",
        ));
    }
    if !is_hex(target_k, &[40]) {
        return Err(CarrierError("target K is not 40 lowercase hex characters"));
    }
    if user.is_empty() {
        return Err(CarrierError("user is empty"));
    }
    let kind = kind.as_str();
    let mut out =
        format!("A gossil-{kind}-{payload_hash}.json {target_k} {payload_hash}\nD {date}\nU ")
            .into_bytes();
    let token = fossilize(user.as_bytes()).ok();
    out.extend_from_slice(&token.ok_or(CarrierError("user token cannot be encoded"))?);
    out.push(b'\n');
    let checksum = crate::content_hash::hex(&crate::artifact_checksum::md5(&out));
    out.extend_from_slice(format!("Z {checksum}\n").as_bytes());
    Ok(out)
}

/// Read the raw cards of an attachment, and keep it only when it is a carrier (ENC-08).
///
/// The rules that need the payload, the kind of the record and the K that it targets, are in
/// [`check_carrier_for`].
///
/// # Arguments
/// * `bytes` - The raw attachment bytes.
///
/// # Returns
/// The facts of the carrier.
///
/// # Errors
/// Returns [`NotCarrier`] when the cards are not exactly A, D, U and Z, or the raw filename is
/// not `gossil-<kind>-<hash>.json`. It also refuses an A source that differs from the hash in
/// the name, a D card without nine fraction digits, a U token that is empty or not canonical,
/// and a wrong Z card.
pub fn parse_carrier(bytes: &[u8]) -> Result<Carrier, NotCarrier> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return not_carrier("attachment is not UTF-8");
    };
    let Some(body) = text.strip_suffix('\n') else {
        return not_carrier("attachment has no final newline");
    };
    let lines: Vec<&str> = body.split('\n').collect();
    let [a, d, u, z] = lines.as_slice() else {
        return not_carrier("cards are not exactly A, D, U and Z");
    };
    let (Some(a), Some(d), Some(u), Some(checksum)) = (
        a.strip_prefix("A "),
        d.strip_prefix("D "),
        u.strip_prefix("U "),
        z.strip_prefix("Z "),
    ) else {
        return not_carrier("cards are not exactly A, D, U and Z");
    };
    let tokens: Vec<&str> = a.split(' ').collect();
    let [name, target, source] = tokens.as_slice() else {
        return not_carrier("A card does not have a name, a target and a source");
    };
    let Some((kind, hash)) = name
        .strip_prefix("gossil-")
        .and_then(|rest| rest.strip_suffix(".json"))
        .and_then(|rest| rest.rsplit_once('-'))
        .filter(|(kind, hash)| {
            !kind.is_empty()
                && kind.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'_'))
                && is_hex(hash, &[64])
        })
    else {
        return not_carrier("A name is not gossil-<kind>-<hash>.json");
    };
    if source != &hash {
        return not_carrier("A source differs from the hash in the name");
    }
    if !is_hex(target, &[40]) {
        return not_carrier("A target is not a K");
    }
    let Some(date) = NativeDate::parse(d.as_bytes())
        .ok()
        .filter(|date| date.to_string() == *d)
    else {
        return not_carrier("D card is not UTC with nine fraction digits");
    };
    let Some(user) = defossilize(u.as_bytes())
        .ok()
        .filter(|decoded| {
            !decoded.bytes.is_empty()
                && fossilize(&decoded.bytes).ok().as_deref() == Some(u.as_bytes())
        })
        .and_then(|decoded| String::from_utf8(decoded.bytes).ok())
    else {
        return not_carrier("U card is empty or not a canonical token");
    };
    let head = &bytes[..bytes.len() - z.len() - 1];
    if crate::content_hash::hex(&crate::artifact_checksum::md5(head)) != *checksum {
        return not_carrier("Z card does not match");
    }
    Ok(Carrier {
        kind: kind.to_owned(),
        payload_hash: hash.to_owned(),
        target: (*target).to_owned(),
        date,
        user,
    })
}

/// Check the carrier rules that need the record (ENC-08).
///
/// The kind in the name must equal the record kind, the target must be the K of the record
/// ([`Record::target_k`]), and the payload hash must be the hash of the record's canonical
/// bytes. A record that [`super::read`] admitted has those bytes.
///
/// # Arguments
/// * `record` - The record that the payload holds.
/// * `carrier` - The facts of the carrier.
///
/// # Returns
/// Success when the carrier holds every rule for the record.
///
/// # Errors
/// Returns [`NotCarrier`] with the first rule that the pair breaks.
pub fn check_carrier_for(record: &Record, carrier: &Carrier) -> Result<(), NotCarrier> {
    if carrier.kind != record.kind().as_str() {
        return not_carrier("kind in the name differs from the record kind");
    }
    if carrier.target != record.target_k() {
        return not_carrier("target is not the K of the record");
    }
    if carrier.payload_hash != payload_hash(&encode(record)) {
        return not_carrier("carrier names another payload");
    }
    Ok(())
}
