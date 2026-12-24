//! Finds out why Deskside cannot get online, in words a person can act on.

use std::time::{Duration, SystemTime};

/// Windows' own "am I online" page. It uses plain HTTP, so it answers even
/// when the clock is wrong or something interferes with secure connections.
const PROBE: &str = "http://www.msftconnecttest.com/connecttest.txt";

pub async fn explain() -> String {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build();
    let Ok(client) = client else { return offline() };
    let Ok(reply) = client.get(PROBE).send().await else {
        return offline();
    };
    let clock = reply
        .headers()
        .get("date")
        .and_then(|d| d.to_str().ok())
        .and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok());
    let status = reply.status();
    let body = reply.text().await.unwrap_or_default();
    judge(status.as_u16(), &body, clock.map(SystemTime::from), SystemTime::now())
}

fn offline() -> String {
    "This PC is not online. Check the Wi-Fi or cable. Deskside keeps trying by itself.".into()
}

fn judge(status: u16, body: &str, server: Option<SystemTime>, here: SystemTime) -> String {
    if status != 200 || !body.contains("Microsoft Connect Test") {
        return "This Wi-Fi wants you to sign in first. Open any website, sign in, then come back here.".into();
    }
    if let Some(server) = server {
        let apart = server.duration_since(here).unwrap_or_else(|e| e.duration());
        if apart > Duration::from_secs(15 * 60) {
            return "This PC's clock is wrong, which blocks secure connections. Right-click the clock, choose \"Adjust date and time\", then \"Sync now\".".into();
        }
    }
    "Something on this network blocks Deskside. Work and school networks, VPNs and some antivirus programs do that. Try another network, such as your phone's hotspot.".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cause_gets_its_own_advice() {
        let now = SystemTime::now();
        let good = "Microsoft Connect Test";
        assert!(judge(200, good, Some(now - Duration::from_secs(86_400)), now).contains("clock"));
        assert!(judge(200, good, Some(now + Duration::from_secs(86_400)), now).contains("clock"));
        assert!(judge(302, "", None, now).contains("sign in"));
        assert!(judge(200, "<html>Welcome to CafeNet", None, now).contains("sign in"));
        assert!(judge(200, good, Some(now), now).contains("hotspot"));
    }
}
