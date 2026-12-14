//! End-to-end encryption. Mirrors `web/crypto.js`, which encrypts in the browser.
//!
//! - The agent side holds an X25519 key pair per request.
//! - The page makes an ephemeral X25519 key pair and derives a shared secret.
//! - `key = HKDF-SHA256(ikm = shared, salt = ephemeral_pub || request_pub, info = PROTOCOL || id)`, 32 bytes.
//! - `AES-256-GCM(key, nonce = 12 random bytes, aad = PROTOCOL || id)`; the tag is appended to the ciphertext.
//! - The plaintext is a JSON object `{"NAME": "value", ...}`.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};

use crate::{EncryptedPayload, MAX_PLAINTEXT, NONCE_LEN, PROTOCOL, PUBLIC_KEY_LEN, b64_decode, b64_encode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    /// A field is not valid base64url or has the wrong length.
    Malformed(&'static str),
    /// The sender's key is a low-order point: the shared secret would be predictable.
    WeakKey,
    /// Wrong key, wrong request id, or the ciphertext was changed.
    Decrypt,
    TooLarge,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CryptoError::Malformed(field) => write!(f, "{field} is malformed"),
            CryptoError::WeakKey => write!(f, "the sender's key is not usable"),
            CryptoError::Decrypt => write!(f, "can't decrypt: wrong key, wrong request or tampered data"),
            CryptoError::TooLarge => write!(f, "plaintext is larger than {MAX_PLAINTEXT} bytes"),
        }
    }
}

impl std::error::Error for CryptoError {}

/// The agent side's key pair for one request.
pub struct KeyPair {
    secret: StaticSecret,
    public: [u8; PUBLIC_KEY_LEN],
}

impl KeyPair {
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("OS random number generator failed");
        Self::from_secret(bytes)
    }

    pub fn from_secret(bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret).to_bytes();
        KeyPair { secret, public }
    }

    pub fn secret_bytes(&self) -> [u8; 32] {
        self.secret.to_bytes()
    }

    pub fn public_bytes(&self) -> [u8; PUBLIC_KEY_LEN] {
        self.public
    }

    /// The public key as it goes on the wire.
    pub fn public_b64(&self) -> String {
        b64_encode(&self.public)
    }

    /// Decrypts a payload the page made for request `id`.
    pub fn decrypt(&self, id: &str, payload: &EncryptedPayload) -> Result<Vec<u8>, CryptoError> {
        let eph = fixed::<PUBLIC_KEY_LEN>(&payload.ephemeral_public_key, "ephemeral_public_key")?;
        let nonce = fixed::<NONCE_LEN>(&payload.nonce, "nonce")?;
        let ciphertext = b64_decode(&payload.ciphertext).ok_or(CryptoError::Malformed("ciphertext"))?;
        let shared = self.secret.diffie_hellman(&PublicKey::from(eph));
        if !shared.was_contributory() {
            return Err(CryptoError::WeakKey);
        }
        let key = derive_key(shared.as_bytes(), &eph, &self.public, id);
        cipher(&key)
            .decrypt(&Nonce::from(nonce), Payload { msg: &ciphertext, aad: &label(id) })
            .map_err(|_| CryptoError::Decrypt)
    }
}

/// Encrypts `plaintext` for the holder of `recipient_public`, as the page does.
/// The CLI never needs this; it exists for tests and tools.
pub fn encrypt(
    recipient_public: &[u8; PUBLIC_KEY_LEN],
    id: &str,
    plaintext: &[u8],
) -> Result<EncryptedPayload, CryptoError> {
    if plaintext.len() > MAX_PLAINTEXT {
        return Err(CryptoError::TooLarge);
    }
    let eph = KeyPair::generate();
    let shared = eph.secret.diffie_hellman(&PublicKey::from(*recipient_public));
    if !shared.was_contributory() {
        return Err(CryptoError::WeakKey);
    }
    let key = derive_key(shared.as_bytes(), &eph.public, recipient_public, id);
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).expect("OS random number generator failed");
    let ciphertext = cipher(&key)
        .encrypt(&Nonce::from(nonce), Payload { msg: plaintext, aad: &label(id) })
        .map_err(|_| CryptoError::Decrypt)?;
    Ok(EncryptedPayload {
        ephemeral_public_key: b64_encode(&eph.public),
        nonce: b64_encode(&nonce),
        ciphertext: b64_encode(&ciphertext),
    })
}

fn fixed<const N: usize>(value: &str, field: &'static str) -> Result<[u8; N], CryptoError> {
    b64_decode(value).and_then(|v| v.try_into().ok()).ok_or(CryptoError::Malformed(field))
}

/// `PROTOCOL || id`: the HKDF info and the AES-GCM additional data.
fn label(id: &str) -> Vec<u8> {
    [PROTOCOL.as_bytes(), id.as_bytes()].concat()
}

fn derive_key(shared: &[u8; 32], eph_public: &[u8; 32], request_public: &[u8; 32], id: &str) -> [u8; 32] {
    let salt = [&eph_public[..], &request_public[..]].concat();
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&salt), shared)
        .expand(&label(id), &mut key)
        .expect("32 bytes is a valid HKDF-SHA256 length");
    key
}

fn cipher(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(key).expect("32-byte key")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let kp = KeyPair::generate();
        let p = encrypt(&kp.public_bytes(), "req1", br#"{"A":"secret"}"#).unwrap();
        assert_eq!(kp.decrypt("req1", &p).unwrap(), br#"{"A":"secret"}"#);
    }

    #[test]
    fn key_pair_from_secret_is_stable() {
        let kp = KeyPair::generate();
        let again = KeyPair::from_secret(kp.secret_bytes());
        assert_eq!(kp.public_bytes(), again.public_bytes());
    }

    #[test]
    fn wrong_key_or_request_fails() {
        let kp = KeyPair::generate();
        let p = encrypt(&kp.public_bytes(), "req1", b"x").unwrap();
        assert_eq!(KeyPair::generate().decrypt("req1", &p), Err(CryptoError::Decrypt));
        assert_eq!(
            kp.decrypt("req2", &p),
            Err(CryptoError::Decrypt),
            "a payload can't be replayed into another request"
        );
    }

    #[test]
    fn tampering_fails() {
        let kp = KeyPair::generate();
        let p = encrypt(&kp.public_bytes(), "req1", b"hello").unwrap();
        let mut ct = b64_decode(&p.ciphertext).unwrap();
        ct[0] ^= 1;
        let bad = EncryptedPayload { ciphertext: b64_encode(&ct), ..p.clone() };
        assert_eq!(kp.decrypt("req1", &bad), Err(CryptoError::Decrypt));
        let bad = EncryptedPayload { nonce: b64_encode(&[0; NONCE_LEN]), ..p.clone() };
        assert_eq!(kp.decrypt("req1", &bad), Err(CryptoError::Decrypt));
        let bad = EncryptedPayload { nonce: b64_encode(&[0; 11]), ..p };
        assert_eq!(kp.decrypt("req1", &bad), Err(CryptoError::Malformed("nonce")));
    }

    #[test]
    fn low_order_sender_key_is_rejected() {
        let kp = KeyPair::generate();
        let p = EncryptedPayload {
            ephemeral_public_key: b64_encode(&[0; 32]),
            nonce: b64_encode(&[0; NONCE_LEN]),
            ciphertext: b64_encode(&[0; 32]),
        };
        assert_eq!(kp.decrypt("req1", &p), Err(CryptoError::WeakKey));
    }

    #[test]
    fn size_limit() {
        let kp = KeyPair::generate();
        assert!(encrypt(&kp.public_bytes(), "r", &vec![b'a'; MAX_PLAINTEXT]).is_ok());
        assert_eq!(
            encrypt(&kp.public_bytes(), "r", &vec![b'a'; MAX_PLAINTEXT + 1]).unwrap_err(),
            CryptoError::TooLarge
        );
    }
}
