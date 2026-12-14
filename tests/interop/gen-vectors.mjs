// Writes test vectors made by the page's own crypto (web/crypto.js) for the Rust side to decrypt.
// Usage: node tests/interop/gen-vectors.mjs [out.json]
import { writeFileSync } from "node:fs";
import { checkCode, encryptValues } from "../../web/crypto.js";
import { newRecipient } from "../web/helpers.mjs";

const r = await newRecipient();
const cases = [
  { id: "a", values: { A: "1" } },
  { id: "Zm9vYmFyYmF6cXV4MTIzNA", values: { STRIPE_SECRET_KEY: "sk_test_51Hx", STRIPE_WEBHOOK_SECRET: "whsec_abc" } },
  { id: "unicode", values: { PASSWORD: "пароль 🔑 \"quoted\" \\ back", PEM: "-----BEGIN KEY-----\nMIIB\n-----END KEY-----\n" } },
  { id: "empty", values: {} },
];
const vectors = [];
for (const c of cases) vectors.push({ ...c, payload: await encryptValues({ id: c.id, publicKey: r.publicKey, values: c.values }) });
const out = { recipient_secret: r.secret, recipient_public: r.publicKey, check_code: await checkCode(r.publicKeyBytes), vectors };
writeFileSync(process.argv[2] ?? new URL("./vectors.json", import.meta.url), JSON.stringify(out, null, 2) + "\n");
