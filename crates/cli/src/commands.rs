//! The `envpaste` subcommands.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use envpaste_protocol::crypto::KeyPair;
use envpaste_protocol::{
    CreateRequest, KeySpec, RequestState, b64_decode, b64_encode, check_code, parse_duration, valid_key_name,
};
use serde_json::{Value, json};

use crate::client::{self, Client, Pickup, Status};
use crate::config::Settings;
use crate::state::{self, Saved};
use crate::{Failure, Result, args, dotenv, exit, files, human_duration, unix_now};

const DEFAULT_WAIT: Duration = Duration::from_secs(10 * 60);

pub fn help(settings: &Settings) -> String {
    format!(
        "\
envpaste {version}: ask a human for secrets through a one-time web form.
Values are encrypted in the human's browser and decrypted here. They never pass through the chat.

Usage:
  envpaste request NAME[?][:hint] ... [--title TEXT] [--ttl 30m] [--reads 3]
                   [--pattern NAME=REGEX] [--notify URL] [--notify-format text|ntfy|json]
                   [--no-notify] [--json]
      Ask for values. NAME? marks an optional one. Prints a link and a check code for the human.
  envpaste wait ID [--timeout 10m] [--json]
      Wait until the human submits. Exit 0 when filled, 2 when gone, 3 on timeout.
  envpaste status ID [--json]
  envpaste pull ID --out FILE
      Decrypt the values and merge them into a dotenv file (created with mode 0600).
  envpaste pull ID --stdout [--format env|export|json|raw] [--key NAME]
      For piping into another program. Never print values where an agent can read them.
  envpaste cancel ID
  envpaste gen NAME ... --out FILE [--length 32] [--charset alnum|hex|base64url] [--force]
      Write random values (database passwords, signing keys) without asking anyone.

Settings, from the environment or KEY=value lines in {config}:
  ENVPASTE_URL            server, e.g. https://envpaste.example.com
  ENVPASTE_TOKEN          agent token
  ENVPASTE_NOTIFY         optional webhook that gets each new link
  ENVPASTE_NOTIFY_FORMAT  text (default), ntfy or json
",
        version = env!("CARGO_PKG_VERSION"),
        config = settings.config_path.display()
    )
}

pub fn run(argv: &[String], settings: &Settings) -> Result<()> {
    let Some(cmd) = argv.first() else {
        print!("{}", help(settings));
        return Ok(());
    };
    let rest = &argv[1..];
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", help(settings));
        return Ok(());
    }
    if matches!(cmd.as_str(), "request" | "wait" | "status" | "pull" | "cancel") {
        state::cleanup(&settings.state_dir, unix_now());
    }
    match cmd.as_str() {
        "request" => request(rest, settings),
        "wait" => wait(rest, settings),
        "status" => status(rest, settings),
        "pull" => pull(rest, settings),
        "cancel" => cancel(rest, settings),
        "gen" => generate(rest),
        "help" | "--help" | "-h" => {
            print!("{}", help(settings));
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("envpaste {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        other => Err(Failure::usage(format!("unknown command {other:?}; run `envpaste help`"))),
    }
}

/// `NAME`, `NAME?`, `NAME:hint`, `NAME?:hint`.
pub fn parse_key_spec(spec: &str) -> Result<KeySpec> {
    let (head, hint) = match spec.split_once(':') {
        Some((head, hint)) => (head, Some(hint.trim().to_string()).filter(|h| !h.is_empty())),
        None => (spec, None),
    };
    let (name, optional) = match head.strip_suffix('?') {
        Some(name) => (name, true),
        None => (head, false),
    };
    if !valid_key_name(name) {
        return Err(Failure::usage(format!(
            "{name:?} is not a valid name (use letters, digits and _, not starting with a digit)"
        )));
    }
    Ok(KeySpec { name: name.to_string(), hint, pattern: None, optional })
}

fn warn_if_plain_http(url: &str) {
    let Some(rest) = url.strip_prefix("http://") else { return };
    let host = rest.split(['/', ':']).next().unwrap_or("");
    if !matches!(host, "localhost" | "127.0.0.1" | "[") {
        eprintln!(
            "envpaste: warning: {url} is plain HTTP, so tokens travel unencrypted (values stay end-to-end encrypted)"
        );
    }
}

fn request(argv: &[String], s: &Settings) -> Result<()> {
    let p =
        args::parse(argv, &["title", "ttl", "reads", "pattern", "notify", "notify-format"], &["json", "no-notify"])?;
    if p.positional.is_empty() {
        return Err(Failure::usage("name at least one value: envpaste request NAME [NAME?] [NAME:hint] ..."));
    }
    let mut keys = p.positional.iter().map(|spec| parse_key_spec(spec)).collect::<Result<Vec<_>>>()?;
    for pat in p.values("pattern") {
        let (name, re) = pat.split_once('=').ok_or_else(|| Failure::usage("--pattern looks like NAME=REGEX"))?;
        let key = keys
            .iter_mut()
            .find(|k| k.name == name)
            .ok_or_else(|| Failure::usage(format!("--pattern for {name}, which is not requested")))?;
        key.pattern = Some(re.to_string());
    }
    let ttl_seconds =
        p.value("ttl").map(|t| parse_duration(t).map(|d| d.as_secs()).map_err(Failure::usage)).transpose()?;
    let max_reads = p
        .value("reads")
        .map(|r| r.parse::<u32>().map_err(|_| Failure::usage("--reads must be a whole number")))
        .transpose()?;
    let server = s.url()?;
    let token = s.token()?;
    warn_if_plain_http(server);

    let kp = KeyPair::generate();
    let title = p.value("title").unwrap_or_default().to_string();
    let req =
        CreateRequest { title: title.clone(), keys: keys.clone(), public_key: kp.public_b64(), ttl_seconds, max_reads };
    let resp = Client::new(server).create(token, &req)?;
    let code = check_code(&kp.public_bytes());
    if resp.check_code != code {
        return Err(Failure::error("the server answered with a different check code; don't trust this server"));
    }
    let names: Vec<String> = keys.iter().map(|k| k.name.clone()).collect();
    state::save(
        &s.state_dir,
        &Saved {
            id: resp.id.clone(),
            server: server.to_string(),
            pickup_token: resp.pickup_token.clone(),
            secret: b64_encode(&kp.secret_bytes()),
            keys: names.clone(),
            title: title.clone(),
            check_code: code.clone(),
            fill_url: resp.fill_url.clone(),
            expires_at: resp.expires_at,
        },
    )?;

    let left = human_duration(resp.expires_at.saturating_sub(unix_now()));
    let mut notified = false;
    if !p.has("no-notify")
        && let Some(url) = p.value("notify").or(s.notify.as_deref())
    {
        let format = p.value("notify-format").or(s.notify_format.as_deref()).unwrap_or("text");
        let what = if title.is_empty() { "envpaste".to_string() } else { title.clone() };
        let text =
            format!("{what}: fill in {} at {} (check code {code}, expires in {left})", names.join(", "), resp.fill_url);
        let body = json!({
            "title": title, "url": resp.fill_url, "check_code": code,
            "expires_at": resp.expires_at, "keys": names,
        });
        match client::notify(url, format, &text, &body, &resp.fill_url) {
            Ok(()) => notified = true,
            Err(f) if f.code == exit::USAGE => return Err(f),
            Err(f) => eprintln!("envpaste: warning: {}", f.message),
        }
    }

    if p.has("json") {
        let out = json!({
            "id": resp.id, "fill_url": resp.fill_url, "check_code": code,
            "expires_at": resp.expires_at, "keys": names, "notified": notified,
        });
        println!("{out}");
    } else {
        println!("Fill in {} here:\n\n  {}\n", names.join(", "), resp.fill_url);
        println!("Check code: {code} (the page must show the same code)");
        println!("Expires in {left}.{}", if notified { " The link was also sent to the notify webhook." } else { "" });
        println!("\nRequest id: {id}. Next: envpaste wait {id}", id = resp.id);
    }
    Ok(())
}

fn wait(argv: &[String], s: &Settings) -> Result<()> {
    let p = args::parse(argv, &["timeout"], &["json"])?;
    let id = p.one("request id")?;
    let saved = state::load(&s.state_dir, id)?;
    let timeout = p.value("timeout").map(parse_duration).transpose().map_err(Failure::usage)?.unwrap_or(DEFAULT_WAIT);
    let deadline = Instant::now() + timeout;
    let client = Client::new(&saved.server);
    let mut failures = 0;
    loop {
        let left = deadline.saturating_duration_since(Instant::now()).as_secs();
        match client.status(id, &saved.pickup_token, left.min(60)) {
            Ok(Status::Gone) => return Err(Failure::gone(id)),
            Ok(Status::Live(st)) if st.state == RequestState::Filled => {
                print_filled(&saved, &st.filled, p.has("json"), id);
                return Ok(());
            }
            Ok(Status::Live(_)) if left == 0 => {
                return Err(Failure {
                    code: exit::TIMEOUT,
                    message: format!(
                        "not filled after {}; the link still works, run `envpaste wait {id}` again",
                        human_duration(timeout.as_secs())
                    ),
                });
            }
            Ok(Status::Live(_)) => failures = 0,
            Err(f) => {
                failures += 1;
                if failures >= 3 {
                    return Err(f);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

fn print_filled(saved: &Saved, filled: &[String], as_json: bool, id: &str) {
    // In the order they were requested, whatever order the page reported.
    let filled: Vec<&str> = saved.keys.iter().filter(|k| filled.contains(k)).map(String::as_str).collect();
    let skipped: Vec<&str> = saved.keys.iter().filter(|k| !filled.contains(&k.as_str())).map(String::as_str).collect();
    if as_json {
        println!("{}", json!({ "state": "filled", "filled": filled, "not_filled": skipped }));
        return;
    }
    println!("Filled: {}", if filled.is_empty() { "nothing".into() } else { filled.join(", ") });
    if !skipped.is_empty() {
        println!("Not filled (optional): {}", skipped.join(", "));
    }
    println!("Next: envpaste pull {id} --out .env");
}

fn status(argv: &[String], s: &Settings) -> Result<()> {
    let p = args::parse(argv, &[], &["json"])?;
    let id = p.one("request id")?;
    let saved = state::load(&s.state_dir, id)?;
    match Client::new(&saved.server).status(id, &saved.pickup_token, 0)? {
        Status::Gone => Err(Failure::gone(id)),
        Status::Live(st) if p.has("json") => {
            println!("{}", serde_json::to_string(&st).expect("serializable"));
            Ok(())
        }
        Status::Live(st) => {
            let left = human_duration(st.expires_at.saturating_sub(unix_now()));
            match st.state {
                RequestState::Pending => println!("Pending: waiting for {}. Expires in {left}.", saved.keys.join(", ")),
                RequestState::Filled => {
                    println!("Filled: {}. {} read(s) left, expires in {left}.", st.filled.join(", "), st.reads_left)
                }
            }
            Ok(())
        }
    }
}

fn decode_secret(saved: &Saved) -> Result<KeyPair> {
    let bytes: [u8; 32] = b64_decode(&saved.secret)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| Failure::error(format!("the local record of {} is damaged", saved.id)))?;
    Ok(KeyPair::from_secret(bytes))
}

fn pull(argv: &[String], s: &Settings) -> Result<()> {
    let p = args::parse(argv, &["out", "format", "key"], &["stdout"])?;
    let id = p.one("request id")?;
    let out = p.value("out");
    match (out, p.has("stdout")) {
        (None, false) => {
            return Err(Failure::usage("choose --out FILE or --stdout; values are never printed unless you ask"));
        }
        (Some(_), true) => return Err(Failure::usage("use --out or --stdout, not both")),
        _ => {}
    }
    let format = p.value("format").unwrap_or("env");
    if !matches!(format, "env" | "export" | "json" | "raw") {
        return Err(Failure::usage(format!("unknown format {format:?} (use env, export, json or raw)")));
    }
    if out.is_some() && format != "env" {
        return Err(Failure::usage("--out writes dotenv files; use --stdout for other formats"));
    }

    let saved = state::load(&s.state_dir, id)?;
    let kp = decode_secret(&saved)?;
    let payload = match Client::new(&saved.server).payload(id, &saved.pickup_token)? {
        Pickup::Ready(payload) => payload,
        Pickup::NotFilled => return Err(Failure::error(format!("not filled yet; run `envpaste wait {id}` first"))),
        Pickup::Gone => return Err(Failure::gone(id)),
    };
    let plain = kp.decrypt(id, &payload).map_err(|e| Failure::error(format!("can't decrypt the answer: {e}")))?;
    let map: serde_json::Map<String, Value> =
        serde_json::from_slice(&plain).map_err(|_| Failure::error("the decrypted answer is not a JSON object"))?;
    // Only names that were asked for, in the order they were asked for.
    let mut values: Vec<(String, String)> = saved
        .keys
        .iter()
        .filter_map(|k| map.get(k).and_then(Value::as_str).map(|v| (k.clone(), v.to_string())))
        .collect();
    if let Some(key) = p.value("key") {
        values.retain(|(name, _)| name == key);
        if values.is_empty() {
            return Err(Failure::error(format!("{key} was not filled")));
        }
    }
    if values.is_empty() {
        println!("Nothing to write: the human left every optional value empty.");
        return Ok(());
    }
    let names: Vec<&str> = values.iter().map(|(n, _)| n.as_str()).collect();

    if let Some(path) = out {
        let written = write_dotenv(Path::new(path), &values)?;
        println!("Wrote {} to {}", names.join(", "), written.display());
        return Ok(());
    }
    let text = match format {
        "env" => values.iter().map(|(n, v)| dotenv::line(n, v) + "\n").collect::<String>(),
        "export" => values.iter().map(|(n, v)| format!("export {n}={}\n", dotenv::shell_quote(v))).collect(),
        "json" => {
            let obj: serde_json::Map<String, Value> =
                values.iter().map(|(n, v)| (n.clone(), Value::String(v.clone()))).collect();
            format!("{}\n", Value::Object(obj))
        }
        _ => match values.as_slice() {
            [(_, v)] => v.clone(),
            _ => return Err(Failure::usage("--format raw prints one value; add --key NAME")),
        },
    };
    let mut stdout = std::io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .and_then(|_| stdout.flush())
        .map_err(|e| Failure::error(format!("can't write to stdout: {e}")))
}

fn write_dotenv(path: &Path, values: &[(String, String)]) -> Result<std::path::PathBuf> {
    let existing = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(Failure::error(format!("can't read {}: {e}", path.display()))),
    };
    files::write_atomic(path, dotenv::merge(&existing, values).as_bytes(), 0o600)
        .map_err(|e| Failure::error(format!("can't write {}: {e}", path.display())))
}

fn cancel(argv: &[String], s: &Settings) -> Result<()> {
    let p = args::parse(argv, &[], &[])?;
    let id = p.one("request id")?;
    let saved = state::load(&s.state_dir, id)?;
    let existed = Client::new(&saved.server).cancel(id, &saved.pickup_token)?;
    state::remove(&s.state_dir, id);
    println!(
        "{}",
        if existed { format!("Cancelled request {id}.") } else { format!("Request {id} was already gone.") }
    );
    Ok(())
}

const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

fn random_bytes(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).expect("OS random number generator failed");
    b
}

/// `length` characters from `charset`, without modulo bias.
pub fn random_string(length: usize, charset: &str) -> String {
    match charset {
        "hex" => random_bytes(length.div_ceil(2)).iter().map(|b| format!("{b:02x}")).collect::<String>()[..length]
            .to_string(),
        "base64url" => b64_encode(&random_bytes(length * 3 / 4 + 3))[..length].to_string(),
        _ => {
            let mut out = String::with_capacity(length);
            while out.len() < length {
                for b in random_bytes(length) {
                    // 248 = 4 * 62: bytes above it are dropped so every character is equally likely.
                    if b < 248 && out.len() < length {
                        out.push(ALNUM[(b % 62) as usize] as char);
                    }
                }
            }
            out
        }
    }
}

fn generate(argv: &[String]) -> Result<()> {
    let p = args::parse(argv, &["out", "length", "charset"], &["force"])?;
    if p.positional.is_empty() {
        return Err(Failure::usage("name at least one value: envpaste gen NAME ... --out FILE"));
    }
    let out =
        p.value("out").ok_or_else(|| Failure::usage("--out FILE is required; generated values are never printed"))?;
    let length = match p.value("length") {
        None => 32,
        Some(l) => l
            .parse::<usize>()
            .ok()
            .filter(|l| (8..=512).contains(l))
            .ok_or_else(|| Failure::usage("--length must be 8 to 512"))?,
    };
    let charset = p.value("charset").unwrap_or("alnum");
    if !matches!(charset, "alnum" | "hex" | "base64url") {
        return Err(Failure::usage("--charset must be alnum, hex or base64url"));
    }
    for name in &p.positional {
        if !valid_key_name(name) {
            return Err(Failure::usage(format!("{name:?} is not a valid name")));
        }
    }
    let path = Path::new(out);
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let present: Vec<String> =
        dotenv::parse(&existing).into_iter().map(|(n, _)| n).filter(|n| p.positional.contains(n)).collect();
    if !present.is_empty() && !p.has("force") {
        return Err(Failure::error(format!(
            "{} already set in {out}; add --force to replace (that changes a live secret)",
            present.join(", ")
        )));
    }
    let values: Vec<(String, String)> =
        p.positional.iter().map(|n| (n.clone(), random_string(length, charset))).collect();
    let written = write_dotenv(path, &values)?;
    println!("Wrote {} to {} ({length} random {charset} characters each)", p.positional.join(", "), written.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_specs() {
        let k = parse_key_spec("STRIPE_KEY?:Stripe → API keys: secret").unwrap();
        assert_eq!(
            (k.name.as_str(), k.optional, k.hint.as_deref()),
            ("STRIPE_KEY", true, Some("Stripe → API keys: secret"))
        );
        let k = parse_key_spec("A").unwrap();
        assert_eq!((k.optional, k.hint), (false, None));
        assert!(parse_key_spec("A:").unwrap().hint.is_none());
        for bad in ["", "?", "1A", "A-B", "A??"] {
            assert!(parse_key_spec(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn random_strings() {
        for charset in ["alnum", "hex", "base64url"] {
            for len in [8, 31, 32, 100] {
                let s = random_string(len, charset);
                assert_eq!(s.len(), len, "{charset} {len}");
                let ok = |c: char| match charset {
                    "alnum" => c.is_ascii_alphanumeric(),
                    "hex" => c.is_ascii_hexdigit() && !c.is_ascii_uppercase(),
                    _ => c.is_ascii_alphanumeric() || c == '-' || c == '_',
                };
                assert!(s.chars().all(ok), "{charset}: {s}");
            }
        }
        assert_ne!(random_string(32, "alnum"), random_string(32, "alnum"));
    }
}
