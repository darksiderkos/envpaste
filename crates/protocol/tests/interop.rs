//! Decrypts vectors made by the page's own crypto (web/crypto.js), see tests/interop/gen-vectors.mjs.
//! `ENVPASTE_VECTORS=path` reads another file (CI regenerates them on every run).
#![cfg(feature = "crypto")]

use std::collections::BTreeMap;

use envpaste_protocol::crypto::{CryptoError, KeyPair};
use envpaste_protocol::{EncryptedPayload, b64_decode, check_code};
use serde_json::Value;

fn vectors() -> Value {
    let path = std::env::var("ENVPASTE_VECTORS")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/interop/vectors.json").into());
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap()
}

#[test]
fn rust_decrypts_what_the_page_encrypts() {
    let v = vectors();
    let secret: [u8; 32] = b64_decode(v["recipient_secret"].as_str().unwrap()).unwrap().try_into().unwrap();
    let kp = KeyPair::from_secret(secret);
    assert_eq!(kp.public_b64(), v["recipient_public"], "same public key from the same secret");
    assert_eq!(check_code(&kp.public_bytes()), v["check_code"], "same check code as the page shows");

    let cases = v["vectors"].as_array().unwrap();
    assert!(cases.len() >= 4);
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let payload: EncryptedPayload = serde_json::from_value(case["payload"].clone()).unwrap();
        let plain = kp.decrypt(id, &payload).unwrap_or_else(|e| panic!("{id}: {e}"));
        let got: BTreeMap<String, String> = serde_json::from_slice(&plain).unwrap();
        let want: BTreeMap<String, String> = serde_json::from_value(case["values"].clone()).unwrap();
        assert_eq!(got, want, "{id}");
        assert_eq!(kp.decrypt(&format!("{id}x"), &payload), Err(CryptoError::Decrypt), "{id}: bound to the id");
    }
}
