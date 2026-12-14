//! A small argument parser: positionals, `--flag value`, `--flag=value` and switches.

use crate::{Failure, Result};

#[derive(Debug, Default)]
pub struct Parsed {
    pub positional: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

/// `with_value`: flags that take a value. `switches`: flags that don't.
pub fn parse(args: &[String], with_value: &[&str], switches: &[&str]) -> Result<Parsed> {
    let mut out = Parsed::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--" {
            out.positional.extend(it.by_ref().cloned());
            break;
        }
        let Some(flag) = arg.strip_prefix("--") else {
            out.positional.push(arg.clone());
            continue;
        };
        let (name, inline) = match flag.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (flag, None),
        };
        if with_value.contains(&name) {
            let value = match inline {
                Some(v) => v,
                None => it.next().cloned().ok_or_else(|| Failure::usage(format!("--{name} needs a value")))?,
            };
            out.flags.push((name.to_string(), Some(value)));
        } else if switches.contains(&name) {
            if inline.is_some() {
                return Err(Failure::usage(format!("--{name} takes no value")));
            }
            out.flags.push((name.to_string(), None));
        } else {
            return Err(Failure::usage(format!("unknown option --{name}")));
        }
    }
    Ok(out)
}

impl Parsed {
    /// The last value given for `name`.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.flags.iter().rev().find(|(n, _)| n == name).and_then(|(_, v)| v.as_deref())
    }

    pub fn values(&self, name: &str) -> Vec<&str> {
        self.flags.iter().filter(|(n, _)| n == name).filter_map(|(_, v)| v.as_deref()).collect()
    }

    pub fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == name)
    }

    /// Exactly one positional argument, e.g. a request id.
    pub fn one(&self, what: &str) -> Result<&str> {
        match self.positional.as_slice() {
            [one] => Ok(one),
            [] => Err(Failure::usage(format!("missing {what}"))),
            _ => Err(Failure::usage(format!("expected one {what}, got {}", self.positional.len()))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn mixes_flags_and_positionals() {
        let p = parse(
            &s(&["A", "--title", "t", "B?:hint x", "--ttl=10m", "--json", "--pattern", "A=^a"]),
            &["title", "ttl", "pattern"],
            &["json"],
        )
        .unwrap();
        assert_eq!(p.positional, ["A", "B?:hint x"]);
        assert_eq!(p.value("title"), Some("t"));
        assert_eq!(p.value("ttl"), Some("10m"));
        assert!(p.has("json"));
        assert_eq!(p.values("pattern"), ["A=^a"]);
    }

    #[test]
    fn errors() {
        assert!(parse(&s(&["--nope"]), &[], &[]).is_err());
        assert!(parse(&s(&["--title"]), &["title"], &[]).is_err());
        assert!(parse(&s(&["--json=1"]), &[], &["json"]).is_err());
    }

    #[test]
    fn double_dash_ends_flags() {
        let p = parse(&s(&["--", "--not-a-flag"]), &[], &[]).unwrap();
        assert_eq!(p.positional, ["--not-a-flag"]);
    }

    #[test]
    fn last_value_wins() {
        let p = parse(&s(&["--ttl", "1m", "--ttl", "2m"]), &["ttl"], &[]).unwrap();
        assert_eq!(p.value("ttl"), Some("2m"));
    }
}
