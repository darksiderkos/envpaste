import assert from "node:assert/strict";
import { test } from "node:test";
import { parseDotenv } from "../../web/dotenv.js";

const parse = (text) => Object.fromEntries(parseDotenv(text));

test("plain, export, comments and blanks", () => {
  assert.deepEqual(parse("# comment\n\nA=1\nexport B=two\n  C = 3  \nD=4 # note\nE=a#b\n"), { A: "1", B: "two", C: "3", D: "4", E: "a#b" });
});

test("quotes", () => {
  assert.deepEqual(parse(`A="x y"\nB='x # y'\nC=\`z\`\nD="a\\nb\\"c\\\\d"\nE='a\\nb'`), {
    A: "x y",
    B: "x # y",
    C: "z",
    D: 'a\nb"c\\d',
    E: "a\\nb",
  });
});

test("quoted values across lines", () => {
  const text = 'KEY="-----BEGIN KEY-----\nabc\n-----END KEY-----"\nNEXT=1';
  assert.deepEqual(parse(text), { KEY: "-----BEGIN KEY-----\nabc\n-----END KEY-----", NEXT: "1" });
});

test("skips junk and invalid names, keeps the last duplicate, handles CRLF", () => {
  assert.deepEqual(parse("junk\n=x\n1A=no\nA-B=no\nA=1\r\nA=2\r\n"), { A: "2" });
});

test("empty values", () => {
  assert.deepEqual(parse('A=\nB=""\n'), { A: "", B: "" });
});
