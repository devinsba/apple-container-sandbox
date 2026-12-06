//! Egress policy: deny by default, block rules beat allow rules, and secrets
//! are bound to the host they were configured for.
use hudsucker::hyper::header::{HeaderName, HeaderValue};
use sandbox_config::BlockRule;

pub struct Cred {
    pub host: String,
    pub header: HeaderName,
    pub value: HeaderValue,
}

pub struct Policy {
    allow: Vec<String>,
    block: Vec<BlockRule>,
    creds: Vec<Cred>,
}

fn norm(h: &str) -> String {
    h.trim_end_matches('.').to_ascii_lowercase()
}

/// `*.x.com` matches subdomains only; a `:port` in the pattern pins the port.
pub fn host_matches(pattern: &str, host: &str, port: u16) -> bool {
    let pattern = norm(pattern);
    let (pat, pat_port) = match pattern.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, p.parse::<u16>().ok()),
        _ => (pattern.as_str(), None),
    };
    if pat_port.is_some_and(|p| p != port) {
        return false;
    }
    let host = norm(host);
    match pat.strip_prefix("*.") {
        Some(suffix) => host.len() > suffix.len() + 1 && host.ends_with(&format!(".{suffix}")),
        None => pat == host,
    }
}

/// Percent-decode, then collapse `//`, `.` and `..` so `/%61dmin`, `//admin`, `/./admin` can't dodge a prefix rule.
fn normalize_path(path: &str) -> String {
    let b = path.as_bytes();
    let (mut raw, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let dec = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match dec {
            Some(c) => (raw.push(c), i += 3),
            None => (raw.push(b[i]), i += 1),
        };
    }
    let mut parts: Vec<&str> = vec![];
    let decoded = String::from_utf8_lossy(&raw).into_owned();
    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => { parts.pop(); }
            s => parts.push(s),
        }
    }
    format!("/{}", parts.join("/")).to_ascii_lowercase()
}

impl Policy {
    pub fn new(allow: Vec<String>, block: Vec<BlockRule>, creds: Vec<Cred>) -> Self {
        Self { allow, block, creds }
    }

    fn allowed(&self, host: &str, port: u16) -> bool {
        self.allow.iter().any(|p| host_matches(p, host, port))
    }

    /// Err carries the denial reason.
    pub fn check_connect(&self, host: &str, port: u16) -> Result<(), &'static str> {
        let whole_host_blocked = self
            .block
            .iter()
            .any(|b| b.method.is_none() && b.path_prefix.is_none() && host_matches(&b.host, host, port));
        if whole_host_blocked {
            return Err("host blocked");
        }
        self.allowed(host, port).then_some(()).ok_or("host not in allowlist")
    }

    pub fn check_request(&self, method: &str, host: &str, port: u16, path: &str) -> Result<(), &'static str> {
        let path = normalize_path(path);
        let blocked = self.block.iter().any(|b| {
            host_matches(&b.host, host, port)
                && b.method.as_deref().is_none_or(|m| m.eq_ignore_ascii_case(method))
                && b.path_prefix.as_deref().is_none_or(|p| path.starts_with(&p.to_ascii_lowercase()))
        });
        if blocked {
            return Err("request blocked");
        }
        self.allowed(host, port).then_some(()).ok_or("host not in allowlist")
    }

    /// Path/method rules and credential injection need decrypted traffic;
    /// everything else is tunnelled untouched.
    pub fn needs_mitm(&self, host: &str, port: u16) -> bool {
        self.creds.iter().any(|c| host_matches(&c.host, host, port))
            || self.block.iter().any(|b| {
                (b.method.is_some() || b.path_prefix.is_some()) && host_matches(&b.host, host, port)
            })
    }

    pub fn creds_for<'a>(&'a self, host: &'a str, port: u16) -> impl Iterator<Item = &'a Cred> {
        self.creds.iter().filter(move |c| host_matches(&c.host, host, port))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(host: &str, method: Option<&str>, path: Option<&str>) -> BlockRule {
        BlockRule { host: host.into(), method: method.map(Into::into), path_prefix: path.map(Into::into) }
    }

    #[test]
    fn matcher() {
        assert!(host_matches("example.com", "EXAMPLE.com.", 443));
        assert!(host_matches("*.example.com", "a.b.example.com", 443));
        assert!(!host_matches("*.example.com", "example.com", 443));
        assert!(!host_matches("*.example.com", "evilexample.com", 443));
        assert!(!host_matches("example.com", "example.com.evil.com", 443));
        assert!(host_matches("localhost:8080", "localhost", 8080));
        assert!(!host_matches("localhost:8080", "localhost", 80));
        assert!(host_matches("10.0.0.1", "10.0.0.1", 80));
        assert!(!host_matches("10.0.0.1", "10.0.0.10", 80));
    }

    #[test]
    fn deny_by_default_and_block_beats_allow() {
        let p = Policy::new(
            vec!["*.github.com".into()],
            vec![rule("api.github.com", Some("DELETE"), None), rule("gist.github.com", None, None), rule("api.github.com", None, Some("/admin"))],
            vec![],
        );
        assert!(p.check_connect("evil.com", 443).is_err());
        assert!(p.check_connect("api.github.com", 443).is_ok());
        assert!(p.check_connect("gist.github.com", 443).is_err());
        assert!(p.check_request("GET", "api.github.com", 443, "/repos").is_ok());
        assert!(p.check_request("delete", "api.github.com", 443, "/repos").is_err());
        assert!(p.check_request("GET", "api.github.com", 443, "/admin/x").is_err());
        for evil in ["//admin", "/%61dmin", "/./admin", "/x/../ADMIN"] {
            assert!(p.check_request("GET", "api.github.com", 443, evil).is_err(), "{evil}");
        }
        assert!(p.needs_mitm("api.github.com", 443));
        assert!(!p.needs_mitm("www.github.com", 443));
    }
}
