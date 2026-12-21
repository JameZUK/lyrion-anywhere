//! JSON nested far past the parser's depth limit is refused, and the gateway lives on.
//!
//! `serde_json` stops at 128 levels, but until 1.0.157 (RUSTSEC-2026-0650) an object with
//! the key it uses for raw values restarted the count: JSON inside that object's string was
//! parsed with a fresh limit, on the same stack. axum turns that code path on
//! (`raw_value`), so a body as large as `/v1/plays` or `/v1/me/ratings` takes could nest
//! thousands deep and overflow the stack, which ends the whole process: every player and
//! every user, not one request. (The smaller limits kept it out elsewhere; they are tried
//! here all the same.) Each endpoint that parses JSON gets the deepest such body its size limit lets
//! in, and the gateway must answer the next request.

mod common;
use common::*;

use serde_json::json;

/// The deepest hostile JSON of at most `max` bytes: 120 arrays (under the limit), then a raw
/// value whose text is 120 more, and so on.
fn nested(max: usize) -> String {
    let mut out = "1".to_string();
    loop {
        let text = format!("{}{out}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        let next = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
        if next.len() > max {
            return out;
        }
        out = next;
    }
}

/// Nested the ordinary way, `levels` deep: refused by the depth limit alone.
fn arrays(levels: usize) -> String {
    format!("{}{}", "[".repeat(levels), "]".repeat(levels))
}

async fn post(h: &Harness, path: &str, token: Option<&str>, body: String) -> u16 {
    let mut req = reqwest::Client::new()
        .post(h.url(path))
        .header("content-type", "application/json")
        .header("x-anywhere-client", "1")
        .body(body);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    tokio::time::timeout(Duration::from_secs(20), req.send())
        .await
        .expect("no answer in time")
        .expect("the gateway went away")
        .status()
        .as_u16()
}

async fn alive(h: &Harness) {
    let r = reqwest::get(h.url("/healthz"))
        .await
        .expect("the gateway went away");
    assert_eq!(r.status().as_u16(), 200);
}

#[test]
fn the_hostile_body_is_as_deep_as_its_limit_allows() {
    let b = nested(96 * 1024);
    assert!(b.len() <= 96 * 1024 && b.len() > 90 * 1024, "{}", b.len());
    // Thousands of levels in all, though no string in it is deeper than the parser allows.
    assert!(b.matches('[').count() > 5000);
    serde_json::from_str::<serde_json::Value>(&arrays(120)).unwrap();
    serde_json::from_str::<serde_json::Value>(&arrays(200)).unwrap_err();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_signed_in_user_cannot_overflow_the_stack() {
    let h = harness().await;
    // (path, the most it reads)
    for (path, max) in [
        ("/v1/rpc", 8 * 1024),
        ("/v1/diagnostics", 32 * 1024),
        ("/v1/plays", 96 * 1024),
        ("/v1/me/ratings", 128 * 1024),
    ] {
        for body in [nested(max), arrays(max / 2)] {
            assert!(body.len() <= max);
            let status = post(&h, path, Some(&h.tok_a), body).await;
            assert!((400..500).contains(&status), "{path}: {status}");
            alive(&h).await;
        }
    }
    // Inside a request that is otherwise well formed.
    let body = format!(r#"{{"player":"","cmd":["players",0,{}]}}"#, nested(8000));
    let status = post(&h, "/v1/rpc", Some(&h.tok_a), body).await;
    assert!((400..500).contains(&status), "{status}");
    alive(&h).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_signed_out_can_either() {
    let h = harness().await;
    for path in ["/v1/auth/login", "/v1/auth/refresh", "/v1/auth/pair"] {
        for body in [
            nested(4096),
            arrays(2048),
            format!(r#"{{"username":{},"password":"x"}}"#, nested(4000)),
        ] {
            let status = post(&h, path, None, body).await;
            assert!((400..500).contains(&status), "{path}: {status}");
            alive(&h).await;
        }
    }
    // The player socket's sign-in message.
    let form = json!({"token": "x"}).to_string();
    let deep = format!(
        r#"{},"grace":{}}}"#,
        form.strip_suffix('}').unwrap(),
        nested(900)
    );
    let mut ws = h.dial().await;
    ws.send(Message::Text(deep.into())).await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), next(&mut ws)).await;
    alive(&h).await;
}
