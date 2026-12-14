// Fill page: loads the request, draws one field per key, encrypts in the browser and sends ciphertext.
import { b64urlDecode, checkCode, encryptValues, x25519Supported } from "./crypto.js";
import { parseDotenv } from "./dotenv.js";

const $ = (id) => document.getElementById(id);
const token = location.pathname.startsWith("/f/") ? location.pathname.slice(3) : "";
const fillUrl = `/api/fill/${encodeURIComponent(decodeURIComponent(token))}`;
const controls = new Map(); // name → control
const ENDED = {
  404: "This link has expired, was cancelled, or never existed. Ask your agent for a new one.",
  410: "This link was already used. If you need to send again, ask your agent for a new link.",
};
let info;
let timer;
let clockSkew = 0; // server time minus local time, in ms

function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text != null) e.textContent = text;
  return e;
}

function show(screen) {
  for (const s of document.querySelectorAll("[data-screen]")) s.hidden = s.dataset.screen !== screen;
}

function clearAll() {
  for (const c of controls.values()) c.clear();
  $("paste").value = "";
}

function fail(text) {
  clearInterval(timer);
  clearAll();
  $("error-text").textContent = text;
  show("error");
}

async function load() {
  if (!token) return show("about");
  if (!window.isSecureContext || !globalThis.crypto?.subtle) {
    return fail("This page has to be opened over HTTPS. Whoever runs this server needs to put it behind TLS.");
  }
  if (!(await x25519Supported())) {
    return fail("This browser can't encrypt the values. Use a current Chrome (133+), Firefox (130+) or Safari (17+).");
  }
  let res;
  try {
    res = await fetch(fillUrl);
  } catch {
    return fail("Can't reach the server. Check your connection and reload the page.");
  }
  if (ENDED[res.status]) return fail(ENDED[res.status]);
  if (!res.ok) return fail(`The server answered with an error (${res.status}).`);
  const serverNow = Date.parse(res.headers.get("date") ?? "");
  if (!Number.isNaN(serverNow)) clockSkew = serverNow - Date.now();
  info = await res.json();
  render(await checkCode(b64urlDecode(info.public_key)));
}

function render(code) {
  document.title = `${info.title || "Secrets"} · envpaste`;
  $("title").textContent = info.title || "Secrets requested";
  $("requester").textContent = info.requester;
  $("code").textContent = code;
  const box = $("fields");
  for (const key of info.keys) box.append(field(key));
  tick();
  timer = setInterval(tick, 1000);
  show("form");
}

function tick() {
  const left = info.expires_at * 1000 - (Date.now() + clockSkew);
  if (left <= 0) return fail("This link has expired. Ask your agent for a new one.");
  const s = Math.floor(left / 1000);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  $("expires").textContent = h ? `${h} h ${m} min` : `${m}:${String(s % 60).padStart(2, "0")}`;
}

function singleLine(id, key) {
  const i = el("input");
  Object.assign(i, { type: "password", id, name: key.name, autocomplete: "off", spellcheck: false });
  i.setAttribute("autocapitalize", "off");
  i.setAttribute("autocorrect", "off");
  return i;
}

function multiLine(id, key) {
  const t = el("textarea");
  Object.assign(t, { id, name: key.name, rows: 5, autocomplete: "off", spellcheck: false });
  t.setAttribute("autocapitalize", "off");
  return t;
}

function field(key) {
  const id = `value-${key.name}`;
  const wrap = el("div", "field");
  const head = el("div", "field-head");
  const label = el("label", "name", key.name);
  label.htmlFor = id;
  head.append(label);
  if (key.optional) head.append(el("span", "badge", "optional"));
  wrap.append(head);
  if (key.hint) wrap.append(el("p", "hint", key.hint));

  let input = singleLine(id, key);
  const reveal = el("button", "ghost", "Show");
  const lines = el("button", "ghost", "Multi-line");
  reveal.type = lines.type = "button";
  const row = el("div", "input-row");
  row.append(input, reveal, lines);
  const warn = el("p", "warn");
  warn.hidden = true;
  wrap.append(row, warn);

  let pattern = null;
  try {
    if (key.pattern) pattern = new RegExp(key.pattern);
  } catch {
    pattern = null; // an invalid pattern only loses the format hint
  }
  const isArea = () => input.tagName === "TEXTAREA";
  const read = () => (isArea() ? input.value.replace(/\n+$/, "") : input.value.trim());
  const check = () => {
    const value = read();
    warn.hidden = !(pattern && value && !pattern.test(value));
    warn.textContent = warn.hidden ? "" : "This doesn't look like the expected format. You can still send it.";
  };
  const swap = () => {
    const next = isArea() ? singleLine(id, key) : multiLine(id, key);
    next.value = input.value;
    input.replaceWith(next);
    input = next;
    input.addEventListener("input", check);
    lines.textContent = isArea() ? "Single line" : "Multi-line";
    reveal.hidden = isArea();
    reveal.textContent = "Show";
  };

  input.addEventListener("input", check);
  reveal.addEventListener("click", () => {
    const masked = input.type === "password";
    input.type = masked ? "text" : "password";
    reveal.textContent = masked ? "Hide" : "Show";
  });
  lines.addEventListener("click", () => {
    swap();
    input.focus();
  });

  controls.set(key.name, {
    key,
    read,
    set(value) {
      if (value.includes("\n") && !isArea()) swap();
      input.value = value;
      check();
    },
    clear() {
      input.value = "";
      check();
    },
    focus: () => input.focus(),
  });
  return wrap;
}

$("paste-fill").addEventListener("click", () => {
  const filled = [];
  const ignored = [];
  for (const [name, value] of parseDotenv($("paste").value)) {
    const c = controls.get(name);
    if (c) {
      c.set(value);
      filled.push(name);
    } else {
      ignored.push(name);
    }
  }
  $("paste").value = "";
  let msg = filled.length ? `Filled ${filled.join(", ")}.` : "None of the requested names were in the block.";
  if (ignored.length) msg += ` Not requested, ignored: ${ignored.join(", ")}.`;
  $("paste-result").textContent = msg;
});

$("form").addEventListener("input", () => {
  $("form-error").hidden = true;
});

$("form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const error = $("form-error");
  error.hidden = true;
  const values = {};
  const filled = [];
  for (const [name, c] of controls) {
    const value = c.read();
    if (value) {
      values[name] = value;
      filled.push(name);
    } else if (!c.key.optional) {
      error.textContent = `${name} is required.`;
      error.hidden = false;
      return c.focus();
    }
  }
  const send = $("send");
  send.disabled = true;
  send.textContent = "Encrypting…";
  try {
    const payload = await encryptValues({ id: info.id, publicKey: info.public_key, values });
    const res = await fetch(fillUrl, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ ...payload, filled }),
    });
    if (ENDED[res.status]) return fail(ENDED[res.status]);
    if (!res.ok) {
      const body = await res.json().catch(() => ({}));
      throw new Error(body.error || `The server answered with an error (${res.status}).`);
    }
    clearInterval(timer);
    clearAll();
    show("done");
  } catch (e) {
    error.textContent = e.message || String(e);
    error.hidden = false;
  } finally {
    send.disabled = false;
    send.textContent = "Encrypt and send";
  }
});

load().catch((e) => fail(`Something went wrong: ${e.message || e}`));
