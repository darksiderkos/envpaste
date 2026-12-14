// End-to-end encryption for the fill page. Mirrors crates/protocol/src/crypto.rs.
// X25519 → HKDF-SHA256 → AES-256-GCM, all through the browser's built-in WebCrypto.

export const PROTOCOL = "envpaste/v1";
export const MAX_PLAINTEXT = 64 * 1024;

const utf8 = new TextEncoder();

export function b64urlEncode(bytes) {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function b64urlDecode(text) {
  const b64 = text.replace(/-/g, "+").replace(/_/g, "/");
  const bin = atob(b64 + "=".repeat((4 - (b64.length % 4)) % 4));
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
}

function concat(a, b) {
  const out = new Uint8Array(a.length + b.length);
  out.set(a);
  out.set(b, a.length);
  return out;
}

/** Short fingerprint of a public key, e.g. "4F9A-21C7". Same as the CLI prints. */
export async function checkCode(publicKey) {
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", publicKey));
  const hex = Array.from(hash.slice(0, 4), (b) => b.toString(16).padStart(2, "0")).join("").toUpperCase();
  return `${hex.slice(0, 4)}-${hex.slice(4)}`;
}

/** True when this browser can do X25519 key agreement. */
export async function x25519Supported() {
  try {
    await crypto.subtle.generateKey({ name: "X25519" }, false, ["deriveBits"]);
    return true;
  } catch {
    return false;
  }
}

/**
 * Encrypts `values` ({NAME: value}) for request `id`, whose public key is `publicKey` (base64url).
 * Returns the wire payload: {ephemeral_public_key, nonce, ciphertext}.
 */
export async function encryptValues({ id, publicKey, values }) {
  const plaintext = utf8.encode(JSON.stringify(values));
  if (plaintext.length > MAX_PLAINTEXT) throw new Error("The values are too large (64 KB at most).");
  const recipient = b64urlDecode(publicKey);
  if (recipient.length !== 32) throw new Error("The request has a malformed public key.");

  const subtle = crypto.subtle;
  const recipientKey = await subtle.importKey("raw", recipient, { name: "X25519" }, false, []);
  const eph = await subtle.generateKey({ name: "X25519" }, true, ["deriveBits"]);
  const shared = await subtle.deriveBits({ name: "X25519", public: recipientKey }, eph.privateKey, 256);
  const ephPublic = new Uint8Array(await subtle.exportKey("raw", eph.publicKey));

  const label = utf8.encode(PROTOCOL + id);
  const hkdfKey = await subtle.importKey("raw", shared, "HKDF", false, ["deriveKey"]);
  const aesKey = await subtle.deriveKey(
    { name: "HKDF", hash: "SHA-256", salt: concat(ephPublic, recipient), info: label },
    hkdfKey,
    { name: "AES-GCM", length: 256 },
    false,
    ["encrypt"],
  );
  const nonce = crypto.getRandomValues(new Uint8Array(12));
  const ciphertext = new Uint8Array(
    await subtle.encrypt({ name: "AES-GCM", iv: nonce, additionalData: label }, aesKey, plaintext),
  );
  return {
    ephemeral_public_key: b64urlEncode(ephPublic),
    nonce: b64urlEncode(nonce),
    ciphertext: b64urlEncode(ciphertext),
  };
}
