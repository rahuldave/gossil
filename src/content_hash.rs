//! Compute Fossil byte digests independently of repository hash policy.

/// Hash bytes with Fossil's collision-detecting SHA-1 safe-hash mode.
///
/// On an attack collision, return the mitigated digest. Like Fossil's
/// `sha1sum_blob`, this byte helper ignores the separate collision indication.
/// # Arguments
/// * `input` - Complete byte content.
/// # Returns
/// The twenty binary digest bytes.
/// # Examples
/// ```
/// assert_eq!(gossil::content_hash::sha1(b"abc").len(), 20);
/// ```
pub fn sha1(input: &[u8]) -> [u8; 20] {
    let mut hasher = sha1collisiondetection::Sha1CD::default();
    hasher.update(input);
    let mut output = sha1collisiondetection::Output::default();
    let _ = hasher.finalize_into_dirty_cd(&mut output);
    output.into()
}

/// Hash bytes with Fossil's SHA3 padding and width-dependent capacity.
///
/// This small sponge adapter ports `SHA3Init`, `SHA3Update` and `SHA3Final`;
/// the maintained `keccak` crate supplies the complete permutation. It does
/// not truncate a standard-width digest to produce a nonstandard width.
/// # Arguments
/// * `input` - Complete byte content.
/// * `bits` - A multiple of 32 from 128 through 512.
/// # Returns
/// Binary digest bytes, or `None` for an unsupported width.
/// # Examples
/// ```
/// assert_eq!(gossil::content_hash::sha3(b"abc", 160).unwrap().len(), 20);
/// ```
pub fn sha3(input: &[u8], bits: u16) -> Option<Vec<u8>> {
    if !(128..=512).contains(&bits) || !bits.is_multiple_of(32) {
        return None;
    }
    let size = usize::from(bits / 8);
    let rate = 200 - 2 * size;
    let mut state = [0_u64; 25];
    let mut loaded = 0;
    for &byte in input {
        state[loaded / 8] ^= u64::from(byte) << (8 * (loaded % 8));
        loaded += 1;
        if loaded == rate {
            keccak::f1600(&mut state);
            loaded = 0;
        }
    }
    state[loaded / 8] ^= 0x06_u64 << (8 * (loaded % 8));
    state[(rate - 1) / 8] ^= 0x80_u64 << (8 * ((rate - 1) % 8));
    keccak::f1600(&mut state);
    Some(
        (0..size)
            .map(|i| (state[i / 8] >> (8 * (i % 8))) as u8)
            .collect(),
    )
}

/// Hash a stream of bytes with SHA3-256, as [`sha3`] hashes one buffer with 256 bits.
///
/// A command that compares a working file with a stored version hashes the file as
/// it reads it, so it never holds the whole file.
pub(crate) struct Sha3_256 {
    /// The Keccak state.
    state: [u64; 25],
    /// The count of bytes of the current block.
    loaded: usize,
}

impl Sha3_256 {
    /// The rate of SHA3-256 in bytes, which is 200 less twice the digest of 32 bytes.
    const RATE: usize = 136;

    /// Start an empty hash.
    /// # Returns
    /// The hash of no bytes so far.
    pub(crate) fn new() -> Self {
        Self {
            state: [0; 25],
            loaded: 0,
        }
    }

    /// Add bytes to the hash.
    /// # Arguments
    /// * `input` - The next bytes of the stream.
    pub(crate) fn update(&mut self, input: &[u8]) {
        for &byte in input {
            self.state[self.loaded / 8] ^= u64::from(byte) << (8 * (self.loaded % 8));
            self.loaded += 1;
            if self.loaded == Self::RATE {
                keccak::f1600(&mut self.state);
                self.loaded = 0;
            }
        }
    }

    /// Finish the hash.
    /// # Returns
    /// The digest as 64 lowercase hexadecimal digits, as a native name.
    pub(crate) fn finish(mut self) -> String {
        self.state[self.loaded / 8] ^= 0x06_u64 << (8 * (self.loaded % 8));
        self.state[(Self::RATE - 1) / 8] ^= 0x80_u64 << (8 * ((Self::RATE - 1) % 8));
        keccak::f1600(&mut self.state);
        let digest: Vec<u8> = (0..32)
            .map(|i| (self.state[i / 8] >> (8 * (i % 8))) as u8)
            .collect();
        hex(&digest)
    }
}

/// Render binary digest bytes as lowercase hexadecimal.
/// # Arguments
/// * `bytes` - Digest bytes in their original order.
/// # Returns
/// Two lowercase ASCII characters per byte.
/// # Examples
/// ```
/// assert_eq!(gossil::content_hash::hex(&[0, 255]), "00ff");
/// ```
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|b| {
            [
                char::from(DIGITS[usize::from(b >> 4)]),
                char::from(DIGITS[usize::from(b & 15)]),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    //! Check that the stream hash equals the one-buffer hash at each block boundary.
    use super::*;

    /// Any split of any length gives the digest of [`sha3`] with 256 bits.
    #[test]
    fn the_stream_hash_equals_the_buffer_hash() {
        for length in [0, 1, 135, 136, 137, 272, 1000] {
            let bytes: Vec<u8> = (0..length).map(|i| (i * 7 % 251) as u8).collect();
            let whole = hex(&sha3(&bytes, 256).unwrap());
            for split in [0, length / 3, length] {
                let mut stream = Sha3_256::new();
                stream.update(&bytes[..split]);
                stream.update(&bytes[split..]);
                assert_eq!(stream.finish(), whole, "{length} {split}");
            }
        }
    }
}
