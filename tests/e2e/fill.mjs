// Fills a real request in headless Chromium against a running server, then decrypts the result
// as the agent would. Run through scripts/e2e.sh. Env: ENVPASTE_URL, ENVPASTE_TOKEN, SHOT_DIR (optional).
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync } from "node:fs";
import { chromium } from "playwright";
import { checkCode } from "../../web/crypto.js";
import { decryptValues, newRecipient } from "../web/helpers.mjs";

const base = process.env.ENVPASTE_URL;
const agentToken = process.env.ENVPASTE_TOKEN;
const shots = process.env.SHOT_DIR;

async function api(path, { method = "GET", bearer, body } = {}) {
  const res = await fetch(base + path, {
    method,
    headers: bearer ? { authorization: `Bearer ${bearer}` } : {},
    body: body && JSON.stringify(body),
  });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null };
}

async function createRequest(recipient, title, keys) {
  const res = await api("/api/requests", { method: "POST", bearer: agentToken, body: { title, keys, public_key: recipient.publicKey } });
  assert.equal(res.status, 201, JSON.stringify(res.json));
  return res.json;
}

const recipient = await newRecipient();
const req = await createRequest(recipient, "shop-api: Stripe and database", [
  { name: "STRIPE_SECRET_KEY", hint: "Stripe dashboard → Developers → API keys → Secret key", pattern: "^sk_(test|live)_" },
  { name: "DATABASE_URL", hint: "Postgres connection string for the app user" },
  { name: "TLS_KEY_PEM", hint: "Private key in PEM format", optional: true },
  { name: "SENTRY_DSN", optional: true },
]);
assert.equal(req.check_code, await checkCode(recipient.publicKeyBytes));

const browser = await chromium.launch();
const problems = [];
// `expected` lists HTTP statuses the page is meant to get (Chrome logs those as console errors too).
const watch = (page, expected = []) => {
  const fine = (text) => expected.some((code) => text.includes(`status of ${code}`));
  page.on("console", (m) => ["error", "warning"].includes(m.type()) && !fine(m.text()) && problems.push(m.text()));
  page.on("pageerror", (e) => problems.push(e.message));
  return page;
};
if (shots) mkdirSync(shots, { recursive: true });

const page = watch(await browser.newPage({ viewport: { width: 800, height: 1100 } }));
await page.goto(req.fill_url);
await page.getByRole("heading", { name: "shop-api: Stripe and database" }).waitFor();
assert.equal(await page.textContent("#code"), req.check_code, "page computes the same check code");
assert.equal(await page.textContent("#requester"), process.env.ENVPASTE_REQUESTER ?? "e2e");
assert.match(await page.textContent("#expires"), /^(4 h 0|3 h 59) min$/);

// The format warning shows for a wrong value and goes away for a right one.
const stripe = page.locator("#value-STRIPE_SECRET_KEY");
await stripe.fill("pk_live_wrong");
await page.locator(".warn:visible").waitFor();
await stripe.fill("sk_test_51HxE2E");
assert.equal(await page.locator(".warn:visible").count(), 0);

// The paste box fills matching fields, switches multi-line values to a textarea, ignores the rest.
await page.getByText("Paste a .env block instead").click();
await page.fill(
  "#paste",
  'export DATABASE_URL="postgres://app:p@ss w0rd@db:5432/app"\nTLS_KEY_PEM="-----BEGIN PRIVATE KEY-----\nMIIEvQ\n-----END PRIVATE KEY-----"\nUNRELATED=1\n',
);
await page.click("#paste-fill");
assert.match(await page.textContent("#paste-result"), /Filled DATABASE_URL, TLS_KEY_PEM\. Not requested, ignored: UNRELATED/);
assert.equal(await page.inputValue("#paste"), "", "the paste box is cleared");
assert.equal(await page.locator("textarea#value-TLS_KEY_PEM").count(), 1);

// Required fields are enforced before anything is sent.
await stripe.fill("");
await page.click("#send");
assert.match(await page.textContent("#form-error"), /STRIPE_SECRET_KEY is required/);
await stripe.fill("sk_test_51HxE2E");
assert.equal(await page.locator("#form-error").isVisible(), false, "the error clears once the field is filled");
if (shots) await page.screenshot({ path: `${shots}/form-desktop-light.png`, fullPage: true });

const pending = await api(`/api/requests/${req.id}`, { bearer: req.pickup_token });
assert.equal(pending.json.state, "pending");

await page.click("#send");
await page.getByRole("heading", { name: "Sent" }).waitFor();
const leftovers = await page.locator("input, textarea").evaluateAll((els) => els.filter((e) => e.value).length);
assert.equal(leftovers, 0, "values are cleared from the page after sending");
if (shots) await page.screenshot({ path: `${shots}/sent.png` });

const status = await api(`/api/requests/${req.id}?wait=5`, { bearer: req.pickup_token });
assert.equal(status.json.state, "filled");
assert.deepEqual(status.json.filled, ["STRIPE_SECRET_KEY", "DATABASE_URL", "TLS_KEY_PEM"]);

const payload = await api(`/api/requests/${req.id}/payload`, { bearer: req.pickup_token });
assert.equal(payload.status, 200);
assert.deepEqual(await decryptValues(recipient, req.id, payload.json), {
  STRIPE_SECRET_KEY: "sk_test_51HxE2E",
  DATABASE_URL: "postgres://app:p@ss w0rd@db:5432/app",
  TLS_KEY_PEM: "-----BEGIN PRIVATE KEY-----\nMIIEvQ\n-----END PRIVATE KEY-----",
});

// A used link says so.
const again = watch(await browser.newPage(), [410]);
await again.goto(req.fill_url);
await again.getByRole("heading", { name: "This link can't be used" }).waitFor();
assert.match(await again.textContent("#error-text"), /already used/);

// Phone layout, dark mode.
if (shots) {
  const r2 = await newRecipient();
  const req2 = await createRequest(r2, "telegram-bot", [
    { name: "TELEGRAM_BOT_TOKEN", hint: "From @BotFather: /newbot, then copy the token" },
    { name: "OPENAI_API_KEY", hint: "platform.openai.com → API keys", pattern: "^sk-" },
  ]);
  const phone = watch(await browser.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, colorScheme: "dark" }));
  await phone.goto(req2.fill_url);
  await phone.getByRole("heading", { name: "telegram-bot" }).waitFor();
  await phone.locator("#value-OPENAI_API_KEY").fill("not-a-key");
  await phone.screenshot({ path: `${shots}/form-phone-dark.png`, fullPage: true });
}

// The real agent path: the envpaste CLI asks, the browser fills, the CLI writes the .env file.
if (process.env.ENVPASTE_CLI) {
  const cliEnv = { ENVPASTE_URL: base, ENVPASTE_TOKEN: agentToken, ENVPASTE_STATE_DIR: "/tmp/envpaste-e2e-state", ENVPASTE_CONFIG: "/nonexistent" };
  const cli = (...args) => execFileSync(process.env.ENVPASTE_CLI, args, { env: cliEnv, encoding: "utf8" });
  const r = JSON.parse(cli("request", "--json", "--title", "cli path", "API_KEY:From the provider dashboard", "WEBHOOK_SECRET?"));
  const tab = watch(await browser.newPage());
  await tab.goto(r.fill_url);
  await tab.getByRole("heading", { name: "cli path" }).waitFor();
  assert.equal(await tab.textContent("#code"), r.check_code, "page and CLI show the same check code");
  await tab.locator("#value-API_KEY").fill("key with 'quotes' and $dollar");
  await tab.click("#send");
  await tab.getByRole("heading", { name: "Sent" }).waitFor();
  assert.match(cli("wait", r.id, "--timeout", "30s"), /Filled: API_KEY\nNot filled \(optional\): WEBHOOK_SECRET/);
  const wrote = cli("pull", r.id, "--out", "/tmp/envpaste-e2e.env");
  assert.doesNotMatch(wrote, /quotes/, "the CLI never prints values");
  assert.equal(readFileSync("/tmp/envpaste-e2e.env", "utf8"), `API_KEY="key with 'quotes' and $dollar"\n`);
  console.log("cli path ok");
}

await browser.close();
assert.deepEqual(problems, [], "no console errors or CSP violations");
console.log("e2e ok");
