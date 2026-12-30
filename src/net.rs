//! HTTPS requests to WallpapersWide.com (ureq + rustls/ring), with the headers the site expects
//! and its daily limit (`DSMsg` header).

use std::time::Duration;

const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const MAX_FEED: u64 = 2 << 20;
const MAX_IMAGE: u64 = 48 << 20;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum NetError {
    /// The site's daily download limit (text of `DSMsg`).
    Limited(String),
    /// No connection, DNS, timeout…
    Offline(String),
    Status(u16),
    NotJpeg,
}

impl NetError {
    pub fn describe(&self) -> String {
        match self {
            NetError::Limited(m) if m.is_empty() => tr!("err.limited"),
            NetError::Limited(m) => format!("{} ({m})", tr!("err.limited")),
            NetError::Offline(m) => format!("{} ({m})", tr!("err.offline")),
            NetError::Status(s) => tr!("err.status", code = s),
            NetError::NotJpeg => tr!("err.not_jpeg"),
        }
    }
}

pub fn install_tls() {
    // same as wapi: ring builds with a C compiler only (aws-lc needs cmake)
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn call(
    url: &str,
    dsid: &str,
    family: ureq::config::IpFamily,
) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .timeout_connect(Some(Duration::from_secs(8)))
        .ip_family(family)
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .build()
        .into();
    agent.get(url).header("DSID", dsid).call()
}

fn get(url: &str, dsid: &str, limit: u64) -> Result<(String, Vec<u8>), NetError> {
    use ureq::config::IpFamily;
    // IPv4 first: ureq tries the addresses one after the other (no happy eyeballs), and a
    // network without a route for IPv6 waits for the timeout on every request
    let resp = match call(url, dsid, IpFamily::Ipv4Only) {
        Ok(r) => r,
        Err(
            ureq::Error::Io(_)
            | ureq::Error::ConnectionFailed
            | ureq::Error::HostNotFound
            | ureq::Error::Timeout(_),
        ) => call(url, dsid, IpFamily::Any).map_err(|e| NetError::Offline(e.to_string()))?,
        Err(e) => return Err(NetError::Offline(e.to_string())),
    };
    let head = |k: &str| {
        resp.headers()
            .get(k)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).trim().to_string())
    };
    if let Some(m) = head("DSMsg").filter(|m| !m.is_empty()) {
        return Err(NetError::Limited(m));
    }
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(NetError::Status(status));
    }
    let ctype = head("content-type")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let body = resp
        .into_body()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| NetError::Offline(e.to_string()))?;
    Ok((ctype, body))
}

pub fn feed(url: &str, dsid: &str) -> Result<String, NetError> {
    let (_, body) = get(url, dsid, MAX_FEED)?;
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// A JPEG picture (checked: type and the SOI marker).
pub fn jpeg(url: &str, dsid: &str) -> Result<Vec<u8>, NetError> {
    let (ctype, body) = get(url, dsid, MAX_IMAGE)?;
    if !ctype.contains("image/jpeg") || body.len() < 2 || body[0] != 0xFF || body[1] != 0xD8 {
        return Err(NetError::NotJpeg);
    }
    Ok(body)
}
