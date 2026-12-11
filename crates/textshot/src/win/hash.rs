//! SHA-256 through Windows CNG, so no hashing crate is needed.

use anyhow::Result;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

/// SHA-256 digest of `data` (at most 4 GB).
pub fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let mut digest = [0u8; 32];
    // SAFETY: the pseudo-handle needs no setup or release (Windows 10+); the input and output
    // slices are valid for the call and BCrypt writes exactly `digest.len()` bytes.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut digest) }.ok()?;
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use textshot_core::update::to_hex;

    #[test]
    fn matches_the_standard_test_vectors() {
        assert_eq!(
            to_hex(&sha256(b"abc").unwrap()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            to_hex(&sha256(b"").unwrap()),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
