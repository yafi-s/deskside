//! A page on the helper's own PC that shows the friend's screen live.
//!
//! It listens on this PC only, behind an unguessable address, and can only
//! look: there is no way to click or type through it.

use std::sync::Arc;
use std::time::Duration;

use deskside_core::hex;
use deskside_core::protocol::Request;
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

use crate::link::{Friend, Stage};
use crate::picture;

const PAGE: &str = include_str!("live.html");

/// Starts serving and returns the page's address.
pub async fn serve(friend: Friend) -> std::io::Result<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let host = format!("127.0.0.1:{}", listener.local_addr()?.port());
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(std::io::Error::other)?;
    let secret = hex(&raw);
    let address = format!("http://{host}/{secret}/");
    let slots = Arc::new(Semaphore::new(8));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
                continue;
            };
            let (friend, host, secret) = (friend.clone(), host.clone(), secret.clone());
            tokio::spawn(async move {
                let _slot = slot;
                let _ = answer(stream, &friend, &host, &secret).await;
            });
        }
    });
    Ok(address)
}

async fn answer(mut stream: TcpStream, friend: &Friend, host: &str, secret: &str) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 2_048];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .map_err(std::io::Error::other)??;
        if n == 0 || head.len() > 16_384 {
            return Ok(());
        }
        head.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&head);
    let (status, kind, body) = match route(&head, host, secret) {
        Some("") => ("200 OK", "text/html; charset=utf-8", PAGE.as_bytes().to_vec()),
        Some("state") => ("200 OK", "application/json", state(friend).into_bytes()),
        Some("frame") => match frame(friend).await {
            Ok(picture) => ("200 OK", "image/jpeg", picture),
            Err(why) => ("503 Service Unavailable", "text/plain; charset=utf-8", why.into_bytes()),
        },
        _ => ("404 Not Found", "text/plain; charset=utf-8", b"not found".to_vec()),
    };
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nX-Frame-Options: DENY\r\n\
         Content-Security-Policy: default-src 'none'; img-src blob:; connect-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.shutdown().await
}

/// The part of the address after the secret, if the request is genuine. The
/// Host check stops other websites from reaching this page by DNS tricks.
fn route<'a>(head: &'a str, host: &str, secret: &str) -> Option<&'a str> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    if first.next()? != "GET" {
        return None;
    }
    let path = first.next()?;
    let named = lines.find_map(|l| {
        l.split_once(':')
            .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
            .map(|(_, v)| v.trim())
    })?;
    if named != host {
        return None;
    }
    let (given, rest) = path.strip_prefix('/')?.split_once('/')?;
    // Compare every byte, so timing reveals nothing.
    let same = given.len() == secret.len() && given.bytes().zip(secret.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0;
    same.then_some(rest)
}

async fn frame(friend: &Friend) -> Result<Vec<u8>, String> {
    if !matches!(friend.stage(), Stage::Connected { .. }) {
        return Err("not connected".into());
    }
    let request = Request::Screenshot {
        display: None,
        window: None,
        max_edge: Some(1_600),
        region: None,
        live: true,
        settled: false,
    };
    let answer = timeout(Duration::from_secs(20), friend.ask(request, &[], None))
        .await
        .map_err(|_| "no picture arrived in time")?
        .map_err(|f| f.message)?;
    let picture = tokio::task::spawn_blocking(move || picture::sanitise(&answer.body, true))
        .await
        .map_err(|e| e.to_string())??;
    Ok(picture.bytes)
}

fn state(friend: &Friend) -> String {
    let (kind, detail) = match friend.stage() {
        Stage::Idle => ("idle", String::new()),
        Stage::Dialing => ("dialing", String::new()),
        Stage::Asking { number } => ("asking", number),
        Stage::Connected { computer } => ("connected", computer),
        Stage::Reconnecting { computer } => ("reconnecting", computer),
        Stage::Over { why } => ("over", why),
    };
    let link = friend
        .network()
        .map(|l| json!({ "direct": l.direct, "ms": l.round_trip.as_millis() as u64 }));
    let events: Vec<_> = friend
        .events()
        .iter()
        .rev()
        .take(200)
        .map(|e| json!({ "id": e.id, "text": e.text, "state": e.state }))
        .collect();
    json!({ "stage": kind, "detail": detail, "link": link, "events": events }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_address_answers() {
        let request = |path: &str, host: &str| format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        assert_eq!(
            route(&request("/s3cret/state", "127.0.0.1:5"), "127.0.0.1:5", "s3cret"),
            Some("state")
        );
        assert_eq!(
            route(&request("/s3cret/", "127.0.0.1:5"), "127.0.0.1:5", "s3cret"),
            Some("")
        );
        assert_eq!(
            route(&request("/wrong!/state", "127.0.0.1:5"), "127.0.0.1:5", "s3cret"),
            None
        );
        assert_eq!(
            route(&request("/s3cret/state", "evil.example"), "127.0.0.1:5", "s3cret"),
            None
        );
        assert_eq!(
            route(
                "POST /s3cret/state HTTP/1.1\r\nHost: 127.0.0.1:5\r\n\r\n",
                "127.0.0.1:5",
                "s3cret"
            ),
            None
        );
        assert_eq!(
            route("GET /s3cret/state HTTP/1.1\r\n\r\n", "127.0.0.1:5", "s3cret"),
            None
        );
    }
}
