//! Runs the real `envpaste` binary against an in-process server. A stand-in for the browser
//! encrypts the values the way the fill page does.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::Arc;

use envpaste_protocol::crypto::encrypt;
use envpaste_protocol::{FillInfo, FillSubmit, b64_decode};
use envpaste_server::config::Config;
use envpaste_server::store::Store;
use envpaste_server::{AppState, router};
use serde_json::{Value, json};

const AGENT: &str = "cli-test-token-0123456789";

fn start_server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{addr}");
    let public = base.clone();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async move {
            let cfg = Config::from_lookup(|k| match k {
                "ENVPASTE_PUBLIC_URL" => Some(public.clone()),
                "ENVPASTE_AGENT_TOKENS" => Some(format!("cli:{AGENT}")),
                _ => None,
            })
            .unwrap();
            let store = Arc::new(Store::new(&cfg));
            let app = router(AppState { store, cfg: Arc::new(cfg) });
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app).await.unwrap();
        });
    });
    base
}

struct Env {
    server: String,
    dir: PathBuf,
}

impl Env {
    fn new(tag: &str) -> Env {
        let dir = std::env::temp_dir().join(format!("envpaste-cli-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Env { server: start_server(), dir }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_envpaste"))
            .args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("ENVPASTE_URL", &self.server)
            .env("ENVPASTE_TOKEN", AGENT)
            .env("ENVPASTE_STATE_DIR", self.dir.join("state"))
            .env("ENVPASTE_CONFIG", self.dir.join("no-config"))
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    fn request(&self, args: &[&str]) -> Value {
        let mut all = vec!["request", "--json"];
        all.extend_from_slice(args);
        serde_json::from_str(&self.ok(&all)).unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

/// What the browser does: load the form, encrypt, submit.
fn fill(fill_url: &str, values: Value) {
    let (base, token) = fill_url.split_once("/f/").unwrap();
    let info: FillInfo = ureq::get(format!("{base}/api/fill/{token}")).call().unwrap().body_mut().read_json().unwrap();
    let public: [u8; 32] = b64_decode(&info.public_key).unwrap().try_into().unwrap();
    let filled: Vec<String> = values.as_object().unwrap().keys().cloned().collect();
    let payload = encrypt(&public, &info.id, values.to_string().as_bytes()).unwrap();
    let res = ureq::post(format!("{base}/api/fill/{token}")).send_json(FillSubmit { payload, filled }).unwrap();
    assert_eq!(res.status().as_u16(), 204);
}

fn code(out: &Output) -> i32 {
    out.status.code().unwrap()
}

#[test]
fn request_wait_pull_into_dotenv() {
    let env = Env::new("flow");
    std::fs::write(env.path(".env"), "# app\nPORT=8080\nSTRIPE_SECRET_KEY=old\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(env.path(".env"), std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let r = env.request(&[
        "--title",
        "shop-api",
        "STRIPE_SECRET_KEY:Stripe → API keys",
        "DATABASE_URL",
        "SENTRY_DSN?",
        "--pattern",
        "STRIPE_SECRET_KEY=^sk_",
    ]);
    let id = r["id"].as_str().unwrap();
    assert_eq!(r["keys"], json!(["STRIPE_SECRET_KEY", "DATABASE_URL", "SENTRY_DSN"]));

    // The private key and pickup token stay in local state, never in the output.
    let saved = std::fs::read_to_string(env.dir.join("state").join(format!("{id}.json"))).unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert!(r.to_string().find(saved["pickup_token"].as_str().unwrap()).is_none());
    assert!(r.to_string().find(saved["secret"].as_str().unwrap()).is_none());

    assert!(env.ok(&["status", id]).starts_with("Pending"));
    let early = env.run(&["pull", id, "--out", ".env"]);
    assert_eq!(code(&early), 1);
    assert!(String::from_utf8_lossy(&early.stderr).contains("not filled yet"));

    fill(
        r["fill_url"].as_str().unwrap(),
        json!({"STRIPE_SECRET_KEY": "sk_test_new", "DATABASE_URL": "postgres://u:p w@db/app"}),
    );
    let waited = env.ok(&["wait", id, "--timeout", "30s"]);
    assert!(waited.contains("Filled: STRIPE_SECRET_KEY, DATABASE_URL"), "{waited}");
    assert!(waited.contains("Not filled (optional): SENTRY_DSN"));

    let pulled = env.ok(&["pull", id, "--out", ".env"]);
    assert!(pulled.starts_with("Wrote STRIPE_SECRET_KEY, DATABASE_URL to "), "{pulled}");
    assert!(!pulled.contains("sk_test_new"), "values never printed");
    assert_eq!(
        std::fs::read_to_string(env.path(".env")).unwrap(),
        "# app\nPORT=8080\nSTRIPE_SECRET_KEY=sk_test_new\nDATABASE_URL='postgres://u:p w@db/app'\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(env.path(".env")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644, "an existing file keeps its mode");
    }

    // Other formats, through stdout.
    assert_eq!(env.ok(&["pull", id, "--stdout", "--format", "raw", "--key", "STRIPE_SECRET_KEY"]), "sk_test_new");
    // Default 3 reads: the third read wipes the request.
    let exported = env.ok(&["pull", id, "--stdout", "--format", "export"]);
    assert_eq!(exported, "export STRIPE_SECRET_KEY='sk_test_new'\nexport DATABASE_URL='postgres://u:p w@db/app'\n");
    assert_eq!(code(&env.run(&["pull", id, "--stdout"])), 2, "gone after the last read");
}

#[test]
fn pull_refuses_to_print_by_default_and_checks_flags() {
    let env = Env::new("flags");
    let r = env.request(&["A"]);
    let id = r["id"].as_str().unwrap();
    for args in [
        vec!["pull", id],
        vec!["pull", id, "--out", "x", "--stdout"],
        vec!["pull", id, "--out", "x", "--format", "json"],
        vec!["pull", id, "--stdout", "--format", "yaml"],
        vec!["pull", "../etc", "--stdout"],
        vec!["request"],
        vec!["request", "bad-name"],
        vec!["request", "A", "--pattern", "B=x"],
        vec!["nope"],
        vec!["gen", "A"],
    ] {
        assert_eq!(code(&env.run(&args)), 64, "{args:?}");
    }
    let early = env.run(&["pull", id, "--stdout", "--format", "json"]);
    assert_eq!((code(&early), early.stdout.len()), (1, 0), "pull before fill fails without printing");
}

#[test]
fn json_and_env_formats_and_optional_only() {
    let env = Env::new("formats");
    let r = env.request(&["A", "B?"]);
    let id = r["id"].as_str().unwrap();
    fill(r["fill_url"].as_str().unwrap(), json!({"A": "it's \"x\"\nline2"}));
    env.ok(&["wait", id]);
    let j: Value = serde_json::from_str(&env.ok(&["pull", id, "--stdout", "--format", "json"])).unwrap();
    assert_eq!(j, json!({"A": "it's \"x\"\nline2"}));
    assert_eq!(env.ok(&["pull", id, "--stdout"]), "A=\"it's \\\"x\\\"\\nline2\"\n");
}

#[test]
fn cancel_and_timeouts() {
    let env = Env::new("cancel");
    let r = env.request(&["A"]);
    let id = r["id"].as_str().unwrap();
    let out = env.run(&["wait", id, "--timeout", "1s"]);
    assert_eq!(code(&out), 3, "{}", String::from_utf8_lossy(&out.stderr));
    assert!(env.ok(&["cancel", id]).contains("Cancelled"));
    assert_eq!(code(&env.run(&["status", id])), 64, "local record removed");
    let r = env.request(&["A"]);
    let id = r["id"].as_str().unwrap();
    ureq::delete(format!("{}/api/requests/{id}", env.server)).header("Authorization", "Bearer wrong").call().ok();
    assert_eq!(code(&env.run(&["status", id])), 0, "a wrong token can't cancel it");
}

#[test]
fn wrong_agent_token_is_reported() {
    let env = Env::new("token");
    let out = Command::new(env!("CARGO_BIN_EXE_envpaste"))
        .args(["request", "A"])
        .env_clear()
        .env("ENVPASTE_URL", &env.server)
        .env("ENVPASTE_TOKEN", "wrong-token-0123456789")
        .env("ENVPASTE_STATE_DIR", env.dir.join("state"))
        .env("ENVPASTE_CONFIG", env.dir.join("none"))
        .output()
        .unwrap();
    assert_eq!(code(&out), 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("refused the agent token"));
}

#[test]
fn config_file_is_used() {
    let env = Env::new("config");
    let cfg = env.path("config.env");
    std::fs::write(&cfg, format!("ENVPASTE_URL={}\nENVPASTE_TOKEN={AGENT}\n", env.server)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_envpaste"))
        .args(["request", "--json", "A"])
        .env_clear()
        .env("ENVPASTE_CONFIG", &cfg)
        .env("ENVPASTE_STATE_DIR", env.dir.join("state"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn gen_writes_without_printing_and_protects_existing_values() {
    let env = Env::new("gen");
    let out = env.ok(&["gen", "DB_PASSWORD", "JWT_SECRET", "--out", "app.env", "--length", "40"]);
    assert!(out.starts_with("Wrote DB_PASSWORD, JWT_SECRET to "));
    let text = std::fs::read_to_string(env.path("app.env")).unwrap();
    let parsed = envpaste_cli::dotenv::parse(&text);
    assert_eq!(parsed.len(), 2);
    for (name, value) in &parsed {
        assert_eq!(value.len(), 40, "{name}");
        assert!(!out.contains(value.as_str()), "value printed");
    }
    let again = env.run(&["gen", "DB_PASSWORD", "--out", "app.env"]);
    assert_eq!(code(&again), 1);
    assert_eq!(std::fs::read_to_string(env.path("app.env")).unwrap(), text, "nothing changed");
    env.ok(&["gen", "DB_PASSWORD", "--out", "app.env", "--force"]);
    assert_ne!(std::fs::read_to_string(env.path("app.env")).unwrap(), text);
}
