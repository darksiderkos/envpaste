use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use envpaste_protocol::{b64_encode, check_code};
use envpaste_server::config::Config;
use envpaste_server::store::Store;
use envpaste_server::{AppState, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const AGENT: &str = "test-token-0123456789";

struct T {
    app: Router,
    store: Arc<Store>,
}

fn setup(extra: &[(&str, &str)]) -> T {
    let mut env: HashMap<&str, &str> = HashMap::from([
        ("ENVPASTE_PUBLIC_URL", "https://paste.test"),
        ("ENVPASTE_AGENT_TOKENS", "ci:test-token-0123456789,other:other-token-0123456789"),
    ]);
    env.extend(extra.iter().copied());
    let cfg = Config::from_lookup(|k| env.get(k).map(|v| v.to_string())).unwrap();
    let store = Arc::new(Store::new(&cfg));
    let app = router(AppState { store: store.clone(), cfg: Arc::new(cfg) });
    T { app, store }
}

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value, HeaderMap) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = bearer {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let req = b.body(body.map_or_else(Body::empty, |v| Body::from(v.to_string()))).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (res.status(), res.headers().clone());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let v = serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
    (status, v, headers)
}

fn b64(n: usize, byte: u8) -> String {
    b64_encode(&vec![byte; n])
}

fn create_body() -> Value {
    json!({
        "title": "shop-api",
        "keys": [
            {"name": "STRIPE_SECRET_KEY", "hint": "Stripe → Developers → API keys", "pattern": "^sk_(test|live)_"},
            {"name": "STRIPE_WEBHOOK_SECRET", "optional": true}
        ],
        "public_key": b64(32, 7)
    })
}

fn submit_body(filled: &[&str]) -> Value {
    json!({"ephemeral_public_key": b64(32, 1), "nonce": b64(12, 2), "ciphertext": b64(48, 3), "filled": filled})
}

struct Created {
    id: String,
    fill: String,
    pickup: String,
}

async fn create(app: &Router, body: Value) -> Created {
    let (s, v, _) = call(app, "POST", "/api/requests", Some(AGENT), Some(body)).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let url = v["fill_url"].as_str().unwrap();
    Created {
        id: v["id"].as_str().unwrap().into(),
        fill: url.strip_prefix("https://paste.test/f/").expect("fill url uses the public URL").into(),
        pickup: v["pickup_token"].as_str().unwrap().into(),
    }
}

#[tokio::test]
async fn healthz_and_security_headers() {
    let t = setup(&[]);
    let (s, v, h) = call(&t.app, "GET", "/healthz", None, None).await;
    assert_eq!((s, v), (StatusCode::OK, Value::String("ok".into())));
    assert!(h["content-security-policy"].to_str().unwrap().contains("default-src 'none'"));
    assert_eq!(h["referrer-policy"], "no-referrer");
    assert_eq!(h["cache-control"], "no-store");
    assert_eq!(h["x-content-type-options"], "nosniff");

    let (s, v, h) = call(&t.app, "GET", "/nope", None, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert!(v["error"].is_string());
    assert_eq!(h["cache-control"], "no-store", "headers on errors too");
}

#[tokio::test]
async fn create_needs_a_valid_agent_token() {
    let t = setup(&[]);
    for bearer in [None, Some("wrong-token-0123456789"), Some("")] {
        let (s, _, _) = call(&t.app, "POST", "/api/requests", bearer, Some(create_body())).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{bearer:?}");
    }
    let (s, _, _) = call(&t.app, "POST", "/api/requests", Some("other-token-0123456789"), Some(create_body())).await;
    assert_eq!(s, StatusCode::CREATED);
}

#[tokio::test]
async fn create_validates_input() {
    let t = setup(&[]);
    let mut bad_name = create_body();
    bad_name["keys"][0]["name"] = json!("STRIPE-KEY");
    let mut short_ttl = create_body();
    short_ttl["ttl_seconds"] = json!(10);
    let mut long_ttl = create_body();
    long_ttl["ttl_seconds"] = json!(25 * 3600);
    let mut zero_reads = create_body();
    zero_reads["max_reads"] = json!(0);
    let mut many_reads = create_body();
    many_reads["max_reads"] = json!(11);
    let mut bad_key = create_body();
    bad_key["public_key"] = json!("not base64!");
    for body in [bad_name, short_ttl, long_ttl, zero_reads, many_reads, bad_key, json!({"keys": []})] {
        let (s, v, _) = call(&t.app, "POST", "/api/requests", Some(AGENT), Some(body.clone())).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{body} → {v}");
        assert!(v["error"].is_string());
    }
    let req = Request::post("/api/requests")
        .header("authorization", format!("Bearer {AGENT}"))
        .body(Body::from("{not json"))
        .unwrap();
    assert_eq!(t.app.clone().oneshot(req).await.unwrap().status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn full_flow() {
    let t = setup(&[]);
    let (s, v, _) = call(&t.app, "POST", "/api/requests", Some(AGENT), Some(create_body())).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(v["check_code"], check_code(&[7; 32]));
    let c = Created {
        id: v["id"].as_str().unwrap().into(),
        fill: v["fill_url"].as_str().unwrap().rsplit('/').next().unwrap().into(),
        pickup: v["pickup_token"].as_str().unwrap().into(),
    };
    let status_uri = format!("/api/requests/{}", c.id);
    let payload_uri = format!("/api/requests/{}/payload", c.id);
    let fill_uri = format!("/api/fill/{}", c.fill);

    // The page sees the form, never tokens.
    let (s, info, _) = call(&t.app, "GET", &fill_uri, None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(info["title"], "shop-api");
    assert_eq!(info["requester"], "ci");
    assert_eq!(info["id"], c.id);
    assert_eq!(info["public_key"], b64(32, 7));
    assert_eq!(info["check_code"], check_code(&[7; 32]));
    assert_eq!(info["keys"][0]["pattern"], "^sk_(test|live)_");
    assert_eq!(info["keys"][1]["optional"], true);
    assert!(info.get("pickup_token").is_none() && !info.to_string().contains(&c.pickup));

    let (s, v, _) = call(&t.app, "GET", &status_uri, Some(&c.pickup), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((v["state"].as_str(), v["reads_left"].as_u64()), (Some("pending"), Some(3)));
    assert_eq!(v["filled"], json!([]));

    let (s, _, _) = call(&t.app, "GET", &payload_uri, Some(&c.pickup), None).await;
    assert_eq!(s, StatusCode::CONFLICT, "nothing to read before the human submits");

    let (s, _, _) = call(&t.app, "POST", &fill_uri, None, Some(submit_body(&["STRIPE_SECRET_KEY"]))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);

    let (_, v, _) = call(&t.app, "GET", &status_uri, Some(&c.pickup), None).await;
    assert_eq!(v["state"], "filled");
    assert_eq!(v["filled"], json!(["STRIPE_SECRET_KEY"]));

    for left in [2, 1, 0] {
        let (s, v, _) = call(&t.app, "GET", &payload_uri, Some(&c.pickup), None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["ciphertext"], b64(48, 3));
        assert_eq!(v["nonce"], b64(12, 2));
        assert_eq!(v["ephemeral_public_key"], b64(32, 1));
        if left > 0 {
            let (_, st, _) = call(&t.app, "GET", &status_uri, Some(&c.pickup), None).await;
            assert_eq!(st["reads_left"], left);
        }
    }
    let (s, _, _) = call(&t.app, "GET", &payload_uri, Some(&c.pickup), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "wiped after the last read");
    assert_eq!(t.store.open(), 0);
}

#[tokio::test]
async fn max_reads_from_request() {
    let t = setup(&[]);
    let mut body = create_body();
    body["max_reads"] = json!(1);
    let c = create(&t.app, body).await;
    call(&t.app, "POST", &format!("/api/fill/{}", c.fill), None, Some(submit_body(&["STRIPE_SECRET_KEY"]))).await;
    let uri = format!("/api/requests/{}/payload", c.id);
    assert_eq!(call(&t.app, "GET", &uri, Some(&c.pickup), None).await.0, StatusCode::OK);
    assert_eq!(call(&t.app, "GET", &uri, Some(&c.pickup), None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn fill_link_works_once() {
    let t = setup(&[]);
    let c = create(&t.app, create_body()).await;
    let fill_uri = format!("/api/fill/{}", c.fill);
    let body = submit_body(&["STRIPE_SECRET_KEY", "STRIPE_WEBHOOK_SECRET"]);
    assert_eq!(call(&t.app, "POST", &fill_uri, None, Some(body.clone())).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&t.app, "POST", &fill_uri, None, Some(body)).await.0, StatusCode::GONE);
    assert_eq!(call(&t.app, "GET", &fill_uri, None, None).await.0, StatusCode::GONE);
}

#[tokio::test]
async fn bad_submit_leaves_the_request_open() {
    let t = setup(&[]);
    let c = create(&t.app, create_body()).await;
    let fill_uri = format!("/api/fill/{}", c.fill);
    let mut big = submit_body(&["STRIPE_SECRET_KEY"]);
    big["ciphertext"] = json!(b64(64 * 1024 + 17, 3));
    for body in [
        submit_body(&["STRIPE_WEBHOOK_SECRET"]),        // required key missing
        submit_body(&["STRIPE_SECRET_KEY", "UNKNOWN"]), // unknown key
        json!({"filled": ["STRIPE_SECRET_KEY"]}),       // no payload
        big,                                            // too large
    ] {
        let (s, v, _) = call(&t.app, "POST", &fill_uri, None, Some(body)).await;
        assert!(s == StatusCode::BAD_REQUEST || s == StatusCode::PAYLOAD_TOO_LARGE, "{s} {v}");
    }
    assert_eq!(call(&t.app, "GET", &fill_uri, None, None).await.0, StatusCode::OK, "still fillable");
    assert_eq!(
        call(&t.app, "POST", &fill_uri, None, Some(submit_body(&["STRIPE_SECRET_KEY"]))).await.0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn pickup_token_is_required() {
    let t = setup(&[]);
    let c = create(&t.app, create_body()).await;
    let other = create(&t.app, create_body()).await;
    for (method, uri) in [
        ("GET", format!("/api/requests/{}", c.id)),
        ("GET", format!("/api/requests/{}/payload", c.id)),
        ("DELETE", format!("/api/requests/{}", c.id)),
    ] {
        assert_eq!(call(&t.app, method, &uri, None, None).await.0, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(call(&t.app, method, &uri, Some(AGENT), None).await.0, StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(call(&t.app, method, &uri, Some(&other.pickup), None).await.0, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (s, _, _) = call(&t.app, "GET", "/api/requests/unknown", Some(&c.pickup), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(call(&t.app, "GET", "/api/fill/unknown", None, None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cancel_wipes_the_request() {
    let t = setup(&[]);
    let c = create(&t.app, create_body()).await;
    let uri = format!("/api/requests/{}", c.id);
    assert_eq!(call(&t.app, "DELETE", &uri, Some(&c.pickup), None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(call(&t.app, "GET", &uri, Some(&c.pickup), None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(call(&t.app, "GET", &format!("/api/fill/{}", c.fill), None, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.store.open(), 0);
}

#[tokio::test(start_paused = true)]
async fn requests_expire() {
    let t = setup(&[]);
    let mut body = create_body();
    body["ttl_seconds"] = json!(60);
    let c = create(&t.app, body).await;
    let keep = create(&t.app, create_body()).await; // default 30 min
    tokio::time::advance(Duration::from_secs(61)).await;

    assert_eq!(call(&t.app, "GET", &format!("/api/fill/{}", c.fill), None, None).await.0, StatusCode::NOT_FOUND);
    let (s, _, _) = call(&t.app, "GET", &format!("/api/requests/{}", c.id), Some(&c.pickup), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, _) = call(&t.app, "GET", &format!("/api/requests/{}", keep.id), Some(&keep.pickup), None).await;
    assert_eq!(s, StatusCode::OK);

    tokio::time::advance(Duration::from_secs(30 * 60)).await;
    assert_eq!(t.store.sweep(), 1);
    assert_eq!(t.store.open(), 0);
}

#[tokio::test(start_paused = true)]
async fn wait_returns_when_filled() {
    let t = setup(&[]);
    let c = create(&t.app, create_body()).await;
    let app = t.app.clone();
    let (id, pickup) = (c.id.clone(), c.pickup.clone());
    let waiter = tokio::spawn(async move {
        let start = tokio::time::Instant::now();
        let (s, v, _) = call(&app, "GET", &format!("/api/requests/{id}?wait=60"), Some(&pickup), None).await;
        (s, v, start.elapsed())
    });
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (s, _, _) =
        call(&t.app, "POST", &format!("/api/fill/{}", c.fill), None, Some(submit_body(&["STRIPE_SECRET_KEY"]))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, v, elapsed) = waiter.await.unwrap();
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["state"], "filled");
    assert!(elapsed < Duration::from_secs(10), "woke on fill, not on timeout: {elapsed:?}");
}

#[tokio::test(start_paused = true)]
async fn wait_times_out_and_is_capped() {
    let t = setup(&[]);
    let c = create(&t.app, create_body()).await;
    let start = tokio::time::Instant::now();
    let (s, v, _) = call(&t.app, "GET", &format!("/api/requests/{}?wait=9999", c.id), Some(&c.pickup), None).await;
    assert_eq!((s, v["state"].as_str()), (StatusCode::OK, Some("pending")));
    assert_eq!(start.elapsed().as_secs(), 120);
}

#[tokio::test(start_paused = true)]
async fn wait_ends_when_cancelled() {
    let t = setup(&[]);
    let c = create(&t.app, create_body()).await;
    let app = t.app.clone();
    let (id, pickup) = (c.id.clone(), c.pickup.clone());
    let waiter =
        tokio::spawn(
            async move { call(&app, "GET", &format!("/api/requests/{id}?wait=60"), Some(&pickup), None).await.0 },
        );
    tokio::time::sleep(Duration::from_secs(1)).await;
    call(&t.app, "DELETE", &format!("/api/requests/{}", c.id), Some(&c.pickup), None).await;
    assert_eq!(waiter.await.unwrap(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn open_request_limit() {
    let t = setup(&[("ENVPASTE_MAX_OPEN", "2")]);
    create(&t.app, create_body()).await;
    create(&t.app, create_body()).await;
    let (s, _, _) = call(&t.app, "POST", "/api/requests", Some(AGENT), Some(create_body())).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn serves_the_fill_page_and_assets() {
    let t = setup(&[]);
    for uri in ["/", "/f/some-token"] {
        let res = t.app.clone().oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        assert!(res.headers()["content-type"].to_str().unwrap().starts_with("text/html"));
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains(r#"src="/assets/app.js""#) && html.contains(r#"href="/assets/app.css""#));
    }
    for (name, ty) in [
        ("app.js", "text/javascript"),
        ("crypto.js", "text/javascript"),
        ("dotenv.js", "text/javascript"),
        ("app.css", "text/css"),
    ] {
        let (s, _, h) = call(&t.app, "GET", &format!("/assets/{name}"), None, None).await;
        assert_eq!(s, StatusCode::OK, "{name}");
        assert!(h["content-type"].to_str().unwrap().starts_with(ty), "{name}");
        assert!(h["content-security-policy"].to_str().unwrap().contains("script-src 'self'"));
    }
    for uri in ["/assets/nope.js", "/assets/..%2FCargo.toml", "/f/", "/assets/"] {
        assert_eq!(call(&t.app, "GET", uri, None, None).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[test]
fn page_assets_stay_within_budget() {
    let size = envpaste_server::web::total_size();
    assert!(
        size <= envpaste_server::web::BUDGET,
        "page assets are {size} bytes, budget {}",
        envpaste_server::web::BUDGET
    );
}
