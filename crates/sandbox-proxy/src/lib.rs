mod ca;
pub mod policy;

use anyhow::Result;
use hudsucker::{
    certificate_authority::RcgenAuthority,
    hyper::{header::{HeaderName, HeaderValue, HOST, PROXY_AUTHENTICATE, PROXY_AUTHORIZATION}, Method, Request, Response, StatusCode},
    rustls::crypto::aws_lc_rs,
    Body, HttpContext, HttpHandler, Proxy, RequestOrResponse,
};
pub use ca::load_or_create as load_or_create_ca;
use policy::Policy;
use base64::Engine;
use std::{collections::HashSet, future::Future, net::IpAddr, path::Path, sync::{Arc, Mutex}};
use tokio::net::TcpListener;
use tracing::info;

#[derive(Clone)]
struct Handler {
    policy: Arc<Policy>,
    /// Required `Proxy-Authorization` password. Without it any VM on the shared
    /// bridge could use this sandbox's injected credentials.
    token: Option<Arc<str>>,
    /// Guest IPs that authenticated; MITM'd inner requests carry no proxy auth.
    authed: Arc<Mutex<HashSet<IpAddr>>>,
}

fn deny(why: &str) -> RequestOrResponse {
    let mut r = Response::new(Body::from(format!("blocked by sandbox policy: {why}\n")));
    *r.status_mut() = StatusCode::FORBIDDEN;
    r.into()
}

/// (host, port) of the request target; port defaults from the scheme.
fn target(req: &Request<Body>) -> Option<(String, u16)> {
    let uri = req.uri();
    let default = if uri.scheme_str() == Some("http") { 80 } else { 443 };
    let auth = uri.authority().map(|a| a.as_str()).or_else(|| req.headers().get(HOST)?.to_str().ok())?;
    let (h, p) = match auth.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => (h, p.parse::<u16>().ok()?),
        _ => (auth, default),
    };
    Some((h.trim_matches(['[', ']']).to_string(), p))
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl HttpHandler for Handler {
    async fn handle_request(&mut self, ctx: &HttpContext, mut req: Request<Body>) -> RequestOrResponse {
        if let Some(token) = &self.token {
            let ip = ctx.client_addr.ip();
            let given = req
                .headers_mut()
                .remove(PROXY_AUTHORIZATION)
                .and_then(|v| base64::engine::general_purpose::STANDARD.decode(v.as_bytes().strip_prefix(b"Basic ")?).ok());
            if given.is_some_and(|g| g == format!("sandbox:{token}").as_bytes()) {
                self.authed.lock().unwrap().insert(ip);
            } else if !self.authed.lock().unwrap().contains(&ip) {
                let mut r = Response::new(Body::from("proxy authentication required\n"));
                *r.status_mut() = StatusCode::PROXY_AUTHENTICATION_REQUIRED;
                r.headers_mut().insert(PROXY_AUTHENTICATE, HeaderValue::from_static("Basic realm=\"sandbox\""));
                return r.into();
            }
        }
        let Some((host, port)) = target(&req) else { return deny("no target host") };
        let method = req.method().clone();
        let path = req.uri().path().to_string();
        let verdict = if method == Method::CONNECT {
            self.policy.check_connect(&host, port)
        } else {
            self.policy.check_request(method.as_str(), &host, port, &path)
        };
        // Never log headers: they carry secrets.
        info!(%method, %host, port, %path, allowed = verdict.is_ok());
        if let Err(why) = verdict {
            return deny(why);
        }
        if method != Method::CONNECT {
            let tls = req.uri().scheme_str() != Some("http");
            let mut creds = self.policy.creds_for(&host, port).peekable();
            if creds.peek().is_some() {
                if !tls && !is_loopback(&host) {
                    return deny("refusing to send a credential over plaintext http");
                }
                for c in creds {
                    req.headers_mut().insert(c.header.clone(), c.value.clone());
                }
            }
        }
        req.into()
    }

    async fn should_intercept_connect(&mut self, _ctx: &HttpContext, req: &Request<Body>) -> bool {
        target(req).is_some_and(|(h, p)| self.policy.needs_mitm(&h, p))
    }
}

pub async fn serve(
    listener: TcpListener,
    policy: Policy,
    token: Option<String>,
    ca_dir: &Path,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let ca = RcgenAuthority::new(load_or_create_ca(ca_dir)?, 1_000, aws_lc_rs::default_provider());
    Proxy::builder()
        .with_listener(listener)
        .with_ca(ca)
        .with_rustls_connector(aws_lc_rs::default_provider())
        .with_http_handler(Handler { policy: Arc::new(policy), token: token.map(Into::into), authed: Default::default() })
        .with_graceful_shutdown(shutdown)
        .build()?
        .start()
        .await?;
    Ok(())
}

fn resolve_secret(source: &str) -> Result<String> {
    if let Some(var) = source.strip_prefix("env:") {
        return std::env::var(var).map_err(|_| anyhow::anyhow!("env var {var} is not set"));
    }
    if source.starts_with("op://") {
        return op_read("op", source, std::time::Duration::from_secs(60));
    }
    let svc = source.strip_prefix("keychain:").ok_or_else(|| anyhow::anyhow!("bad source {source}"))?;
    let out = std::process::Command::new("security").args(["find-generic-password", "-s", svc, "-w"]).output()?;
    anyhow::ensure!(out.status.success(), "keychain item {svc} not found");
    Ok(String::from_utf8(out.stdout)?.trim_end().to_string())
}

/// Reads a 1Password reference with the user's existing `op` sign-in.
/// Bounded wait so a stuck sign-in prompt cannot hang `sandbox run`; stderr is dropped
/// (it may echo item contents) so errors carry only the exit status and the reference.
fn op_read(program: &str, reference: &str, timeout: std::time::Duration) -> Result<String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = std::process::Command::new(program)
        .args(["read", "--no-newline", reference])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot run `{program}` for {reference}: {e} (is the 1Password CLI installed?)"))?;
    let mut stdout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        stdout.read_to_end(&mut buf).map(|_| buf)
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            // Reader is not joined: a grandchild could still hold the pipe open.
            anyhow::bail!("`op read {reference}` timed out after {}s", timeout.as_secs_f32());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    anyhow::ensure!(status.success(), "`op read {reference}` failed ({status})");
    let out = reader.join().map_err(|_| anyhow::anyhow!("reading op output panicked"))??;
    Ok(String::from_utf8(out)?)
}

/// Builds the policy and resolves every credential reference on the host, once each.
/// Also returns the placeholder env vars of the active credentials. An optional credential
/// that cannot be resolved is skipped with a stderr warning (never the value).
pub fn policy_from_config(c: &sandbox_config::Config) -> Result<(Policy, Vec<String>)> {
    build_policy(c, resolve_secret, |m| eprintln!("{m}"))
}

fn build_policy(
    c: &sandbox_config::Config,
    mut resolve: impl FnMut(&str) -> Result<String>,
    mut warn: impl FnMut(String),
) -> Result<(Policy, Vec<String>)> {
    let (mut creds, mut placeholders) = (Vec::new(), Vec::new());
    for cr in &c.credentials {
        let secret = match resolve(&cr.source) {
            Ok(v) => v,
            Err(e) if cr.optional => {
                warn(format!("warning: skipping optional credential for {} ({}): {e}", cr.host, cr.header));
                continue;
            }
            Err(e) => return Err(e),
        };
        let mut value = HeaderValue::from_str(&format!("{}{}", cr.prefix, secret))?;
        value.set_sensitive(true);
        creds.push(policy::Cred { host: cr.host.clone(), header: HeaderName::from_bytes(cr.header.as_bytes())?, value });
        placeholders.extend(cr.placeholder_env.clone());
    }
    Ok((Policy::new(c.network.allow.clone(), c.network.block.clone(), creds), placeholders))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(optional: bool) -> sandbox_config::Config {
        sandbox_config::Config::parse(&format!(
            "name='t'\nimage='i'\n[network]\nallow=['a.com']\n[[credentials]]\nhost='a.com'\nheader='h'\nsource='env:K'\nplaceholder_env='P'\noptional={optional}"
        ))
        .unwrap()
    }

    #[test]
    fn resolves_once_and_warns_on_skipped_optional() {
        let (mut calls, mut warns) = (0, vec![]);
        let (_, ph) = build_policy(&cfg(true), |_| { calls += 1; anyhow::bail!("nope") }, |m| warns.push(m)).unwrap();
        assert_eq!((calls, ph.len()), (1, 0));
        assert!(warns.len() == 1 && warns[0].contains("a.com") && warns[0].contains("nope"));
    }

    #[test]
    fn resolved_credential_is_active_once_without_warning() {
        let (mut calls, mut warns) = (0, vec![]);
        let (_, ph) = build_policy(&cfg(true), |_| { calls += 1; Ok("sekret".into()) }, |m| warns.push(m)).unwrap();
        assert_eq!((calls, ph), (1, vec!["P".to_string()]));
        assert!(warns.is_empty());
    }

    fn fake_op(body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("fake-op-{}-{n}", std::process::id()));
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn op_read_success_failure_and_missing_binary() {
        let ok = fake_op(r#"[ "$1" = read ] && printf 's3cret'"#);
        let t = std::time::Duration::from_secs(10);
        assert_eq!(op_read(&ok, "op://V/I/f", t).unwrap(), "s3cret");
        let bad = fake_op("echo 'item not found s3cret' >&2; exit 1");
        let e = op_read(&bad, "op://V/I/f", t).unwrap_err().to_string();
        assert!(e.contains("exit") && e.contains("op://V/I/f") && !e.contains("s3cret"), "{e}");
        let e = op_read("/nonexistent/op", "op://V/I/f", t).unwrap_err().to_string();
        assert!(e.contains("cannot run"));
    }

    #[test]
    fn op_read_times_out_on_stuck_prompt() {
        let slow = fake_op("sleep 30");
        let start = std::time::Instant::now();
        let e = op_read(&slow, "op://V/I/f", std::time::Duration::from_millis(300)).unwrap_err().to_string();
        assert!(e.contains("timed out") && start.elapsed().as_secs() < 10, "{e}");
    }

    #[test]
    fn required_failure_aborts() {
        assert!(build_policy(&cfg(false), |_| anyhow::bail!("nope"), |_| {}).is_err());
    }
}
