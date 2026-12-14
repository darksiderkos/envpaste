// Test-only counterpart of web/crypto.js: the agent side, done with WebCrypto in Node.
import { PROTOCOL, b64urlDecode, b64urlEncode } from "../../web/crypto.js";

const subtle = globalThis.crypto.subtle;

export async function newRecipient() {
  const kp = await subtle.generateKey({ name: "X25519" }, true, ["deriveBits"]);
  const publicKeyBytes = new Uint8Array(await subtle.exportKey("raw", kp.publicKey));
  const jwk = await subtle.exportKey("jwk", kp.privateKey);
  return { privateKey: kp.privateKey, publicKeyBytes, publicKey: b64urlEncode(publicKeyBytes), secret: jwk.d };
}

export async function decryptValues(recipient, id, payload) {
  const ephPublic = b64urlDecode(payload.ephemeral_public_key);
  const ephKey = await subtle.importKey("raw", ephPublic, { name: "X25519" }, false, []);
  const shared = await subtle.deriveBits({ name: "X25519", public: ephKey }, recipient.privateKey, 256);
  const label = new TextEncoder().encode(PROTOCOL + id);
  const salt = new Uint8Array([...ephPublic, ...recipient.publicKeyBytes]);
  const hkdf = await subtle.importKey("raw", shared, "HKDF", false, ["deriveKey"]);
  const aes = await subtle.deriveKey(
    { name: "HKDF", hash: "SHA-256", salt, info: label },
    hkdf,
    { name: "AES-GCM", length: 256 },
    false,
    ["decrypt"],
  );
  const plain = await subtle.decrypt(
    { name: "AES-GCM", iv: b64urlDecode(payload.nonce), additionalData: label },
    aes,
    b64urlDecode(payload.ciphertext),
  );
  return JSON.parse(new TextDecoder().decode(plain));
}
