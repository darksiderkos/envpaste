import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { MAX_PLAINTEXT, b64urlDecode, b64urlEncode, checkCode, encryptValues, x25519Supported } from "../../web/crypto.js";
import { decryptValues, newRecipient } from "./helpers.mjs";

test("base64url round trip without padding", () => {
  for (const len of [0, 1, 2, 3, 31, 32, 33]) {
    const bytes = Uint8Array.from({ length: len }, (_, i) => (i * 37 + 250) % 256);
    const text = b64urlEncode(bytes);
    assert.doesNotMatch(text, /[+/=]/);
    assert.deepEqual(b64urlDecode(text), bytes);
  }
});

test("check code is the first 4 bytes of SHA-256, as XXXX-XXXX", async () => {
  const key = new Uint8Array(32).fill(7);
  const hex = createHash("sha256").update(key).digest("hex").slice(0, 8).toUpperCase();
  assert.equal(await checkCode(key), `${hex.slice(0, 4)}-${hex.slice(4)}`);
});

test("X25519 is available", async () => assert.equal(await x25519Supported(), true));

test("encrypt then decrypt", async () => {
  const r = await newRecipient();
  const values = { STRIPE_SECRET_KEY: "sk_test_123", PEM: "-----BEGIN-----\nabc\n-----END-----", UNI: "пароль 🔑" };
  const payload = await encryptValues({ id: "req-1", publicKey: r.publicKey, values });
  assert.equal(b64urlDecode(payload.ephemeral_public_key).length, 32);
  assert.equal(b64urlDecode(payload.nonce).length, 12);
  assert.deepEqual(await decryptValues(r, "req-1", payload), values);
  await assert.rejects(decryptValues(r, "req-2", payload), "bound to the request id");
  const other = await newRecipient();
  await assert.rejects(decryptValues({ ...other, publicKeyBytes: r.publicKeyBytes }, "req-1", payload));
});

test("every encryption uses a fresh key and nonce", async () => {
  const r = await newRecipient();
  const a = await encryptValues({ id: "x", publicKey: r.publicKey, values: { A: "1" } });
  const b = await encryptValues({ id: "x", publicKey: r.publicKey, values: { A: "1" } });
  assert.notEqual(a.ephemeral_public_key, b.ephemeral_public_key);
  assert.notEqual(a.nonce, b.nonce);
});

test("size limit", async () => {
  const r = await newRecipient();
  const big = { A: "x".repeat(MAX_PLAINTEXT) };
  await assert.rejects(encryptValues({ id: "x", publicKey: r.publicKey, values: big }), /too large/);
});
