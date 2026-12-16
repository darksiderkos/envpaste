use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use envpaste_server::config::Config;
use envpaste_server::store::Store;
use envpaste_server::{AppState, router, spawn_sweeper};

const USAGE: &str = "\
envpaste-server: one-time secret forms for coding agents

Usage: envpaste-server [--healthcheck | --version | --help]

Configuration comes from environment variables:
  ENVPASTE_PUBLIC_URL      required, base URL of fill links (https://...)
  ENVPASTE_AGENT_TOKENS    required, label:token[,label:token...] (tokens >= 16 chars)
  ENVPASTE_LISTEN          default 0.0.0.0:8080
  ENVPASTE_DEFAULT_TTL     default 4h       ENVPASTE_MAX_TTL    default 24h
  ENVPASTE_DEFAULT_READS   default 3        ENVPASTE_MAX_READS  default 10
  ENVPASTE_MAX_OPEN        default 100 open requests
";

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        None => {}
        Some("--healthcheck") => return healthcheck(),
        Some("--version" | "-V") => {
            println!("envpaste-server {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Some(other) => {
            eprintln!("envpaste-server: unknown argument {other:?}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    let cfg = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("envpaste-server: {e}");
            return ExitCode::from(2);
        }
    };
    tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime").block_on(serve(cfg))
}

async fn serve(cfg: Config) -> ExitCode {
    let listener = match tokio::net::TcpListener::bind(&cfg.listen).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("envpaste-server: can't listen on {}: {e}", cfg.listen);
            return ExitCode::FAILURE;
        }
    };
    eprintln!(
        "envpaste-server {} listening on {}, fill links at {}/f/...",
        env!("CARGO_PKG_VERSION"),
        cfg.listen,
        cfg.public_url
    );
    let store = Arc::new(Store::new(&cfg));
    spawn_sweeper(store.clone());
    let app = router(AppState { store, cfg: Arc::new(cfg) });

    // No graceful drain: open long-polls would hold a stop for up to two minutes, and
    // everything in memory is lost on exit anyway.
    tokio::select! {
        r = async { axum::serve(listener, app).await } => {
            if let Err(e) = r {
                eprintln!("envpaste-server: {e}");
                return ExitCode::FAILURE;
            }
        }
        _ = shutdown_signal() => eprintln!("envpaste-server: stopping"),
    }
    ExitCode::SUCCESS
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// `GET /healthz` on the local listener. For Docker HEALTHCHECK in an image without curl.
fn healthcheck() -> ExitCode {
    let listen = std::env::var("ENVPASTE_LISTEN").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let (host, port) = listen.rsplit_once(':').unwrap_or(("", "8080"));
    let host = match host {
        "" | "0.0.0.0" | "[::]" => "127.0.0.1",
        h => h,
    };
    let check = || -> std::io::Result<bool> {
        let addr =
            format!("{host}:{port}").to_socket_addrs()?.next().ok_or_else(|| std::io::Error::other("no address"))?;
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        s.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")?;
        let mut buf = Vec::new();
        s.read_to_end(&mut buf)?;
        Ok(buf.starts_with(b"HTTP/1.1 200") || buf.starts_with(b"HTTP/1.0 200"))
    };
    match check() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("healthcheck: unexpected response");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("healthcheck: {e}");
            ExitCode::FAILURE
        }
    }
}
