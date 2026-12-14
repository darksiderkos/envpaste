//! Reading and writing dotenv files. The reader follows the same rules as `web/dotenv.js`.

use envpaste_protocol::valid_key_name;

/// One `NAME=value` assignment and the lines it spans (0-based, inclusive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub value: String,
    pub first_line: usize,
    pub last_line: usize,
}

fn closing_quote(body: &str, quote: char) -> Option<usize> {
    let mut chars = body.char_indices();
    while let Some((i, c)) = chars.next() {
        if quote == '"' && c == '\\' {
            chars.next();
        } else if c == quote {
            return Some(i);
        }
    }
    None
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

pub fn parse_entries(text: &str) -> Vec<Entry> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let first = i;
        let mut line = lines[i].trim();
        i += 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim_start();
        }
        let Some(eq) = line.find('=').filter(|&eq| eq > 0) else { continue };
        let name = line[..eq].trim();
        if !valid_key_name(name) {
            continue;
        }
        let rest = line[eq + 1..].trim_start();
        let value = match rest.chars().next() {
            Some(q @ ('"' | '\'' | '`')) => {
                let mut body = rest[1..].to_string();
                let raw = loop {
                    if let Some(end) = closing_quote(&body, q) {
                        break body[..end].to_string();
                    }
                    if i >= lines.len() {
                        break body;
                    }
                    body.push('\n');
                    body.push_str(lines[i]);
                    i += 1;
                };
                if q == '"' { unescape(&raw) } else { raw }
            }
            _ => {
                let end = rest.find(" #").or_else(|| rest.find("\t#")).unwrap_or(rest.len());
                rest[..end].trim().to_string()
            }
        };
        out.push(Entry { name: name.to_string(), value, first_line: first, last_line: i - 1 });
    }
    out
}

/// `(name, value)` pairs in file order. Later duplicates come later.
pub fn parse(text: &str) -> Vec<(String, String)> {
    parse_entries(text).into_iter().map(|e| (e.name, e.value)).collect()
}

/// A value as it should appear after `NAME=`.
///
/// Plain values stay bare, values without `'` or newlines go in single quotes (literal in every
/// dotenv dialect), anything else goes in double quotes with `\n`, `\"` and `\\` escapes.
pub fn encode(value: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || "_-./:@+=,%~^".contains(c);
    if value.chars().all(bare) {
        value.to_string()
    } else if !value.contains(['\'', '\n', '\r']) {
        format!("'{value}'")
    } else {
        let mut out = String::from("\"");
        for c in value.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
}

pub fn line(name: &str, value: &str) -> String {
    format!("{name}={}", encode(value))
}

/// POSIX shell single-quoting, safe for `eval` and `source`.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Sets `values` in an existing dotenv text. A name already present is replaced where it first
/// appears (later duplicates are removed); new names are appended. Everything else is kept.
pub fn merge(existing: &str, values: &[(String, String)]) -> String {
    let nl = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = existing.lines().collect();
    let entries = parse_entries(existing);
    let mut replace: Vec<(usize, usize, String)> = Vec::new(); // first, last, new line
    let mut drop: Vec<(usize, usize)> = Vec::new();
    let mut append: Vec<String> = Vec::new();
    for (name, value) in values {
        let mut found = entries.iter().filter(|e| &e.name == name);
        match found.next() {
            Some(first) => {
                replace.push((first.first_line, first.last_line, line(name, value)));
                drop.extend(found.map(|e| (e.first_line, e.last_line)));
            }
            None => append.push(line(name, value)),
        }
    }

    let mut out: Vec<String> = Vec::with_capacity(lines.len() + append.len());
    let mut i = 0;
    while i < lines.len() {
        if let Some((_, last, new)) = replace.iter().find(|(first, _, _)| *first == i) {
            out.push(new.clone());
            i = last + 1;
        } else if let Some((_, last)) = drop.iter().find(|(first, _)| *first == i) {
            i = last + 1;
        } else {
            out.push(lines[i].to_string());
            i += 1;
        }
    }
    out.extend(append);
    let mut text = out.join(nl);
    if !text.is_empty() {
        text.push_str(nl);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn parses_like_the_page() {
        let text = "# c\n\nA=1\nexport B=two\n  C = 3  \nD=4 # note\nE=a#b\nF=\"x\\ny\"\nG='lit\\n'\nH=\"multi\nline\"\n1X=no\n";
        assert_eq!(
            parse(text),
            pairs(&[
                ("A", "1"),
                ("B", "two"),
                ("C", "3"),
                ("D", "4"),
                ("E", "a#b"),
                ("F", "x\ny"),
                ("G", "lit\\n"),
                ("H", "multi\nline")
            ])
        );
        let e = parse_entries(text);
        let h = e.iter().find(|e| e.name == "H").unwrap();
        assert_eq!((h.first_line, h.last_line), (9, 10));
    }

    #[test]
    fn encoding_round_trips_through_the_parser() {
        for v in [
            "",
            "plain",
            "sk_live_abc123",
            "a=b==",
            "with space",
            "has'quote",
            "has\"dq",
            "pa$$word",
            "#hash",
            "multi\nline\n",
            "tab\there",
            "back\\slash 'q'",
            "пароль",
        ] {
            let text = format!("{}\n", line("K", v));
            assert_eq!(parse(&text), pairs(&[("K", v)]), "{v:?} encoded as {text:?}");
        }
        assert_eq!(encode("sk_live_abc"), "sk_live_abc");
        assert_eq!(encode("a b"), "'a b'");
        assert_eq!(encode("it's"), "\"it's\"");
        assert_eq!(encode("pa$$"), "'pa$$'", "single quotes stop $ interpolation");
    }

    #[test]
    fn merge_replaces_appends_and_keeps_the_rest() {
        let existing = "# app config\nPORT=8080\nSTRIPE_KEY=old\n\nPEM=\"-----BEGIN-----\nold\n-----END-----\"\nSTRIPE_KEY=dup\nLAST=1";
        let merged = merge(existing, &pairs(&[("STRIPE_KEY", "sk_new"), ("PEM", "new\npem"), ("NEW_ONE", "a b")]));
        assert_eq!(merged, "# app config\nPORT=8080\nSTRIPE_KEY=sk_new\n\nPEM=\"new\\npem\"\nLAST=1\nNEW_ONE='a b'\n");
        let parsed = parse(&merged);
        assert_eq!(parsed.iter().filter(|(n, _)| n == "STRIPE_KEY").count(), 1);
    }

    #[test]
    fn merge_into_empty_and_crlf() {
        assert_eq!(merge("", &pairs(&[("A", "1")])), "A=1\n");
        assert_eq!(merge("X=1\r\nA=0\r\n", &pairs(&[("A", "1")])), "X=1\r\nA=1\r\n");
    }

    #[test]
    fn shell_quoting() {
        assert_eq!(shell_quote("a'b"), r"'a'\''b'");
        assert_eq!(shell_quote("$(rm -rf /)"), "'$(rm -rf /)'");
    }
}
