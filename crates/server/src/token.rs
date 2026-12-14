//! Random tokens and their hashes. The server keeps only hashes of fill and pickup tokens.

use envpaste_protocol::b64_encode;
use sha2::{Digest, Sha256};

pub type Hash = [u8; 32];

/// `n` random bytes as base64url.
pub fn random(n: usize) -> String {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).expect("OS random number generator failed");
    b64_encode(&buf)
}

pub fn hash(token: &str) -> Hash {
    Sha256::digest(token.as_bytes()).into()
}

/// Constant-time equality for two hashes.
pub fn eq(a: &Hash, b: &Hash) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_tokens_differ_and_have_expected_length() {
        let a = random(16);
        assert_eq!(a.len(), 22);
        assert_ne!(a, random(16));
        assert_eq!(random(32).len(), 43);
    }

    #[test]
    fn hash_eq() {
        assert!(eq(&hash("x"), &hash("x")));
        assert!(!eq(&hash("x"), &hash("y")));
    }
}
