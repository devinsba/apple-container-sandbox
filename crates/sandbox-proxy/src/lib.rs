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
    let svc = source.strip_prefix("keychain:").ok_or_else(|| anyhow::anyhow!("bad source {source}"))?;
    let out = std::process::Command::new("security").args(["find-generic-password", "-s", svc, "-w"]).output()?;
    anyhow::ensure!(out.status.success(), "keychain item {svc} not found");
    Ok(String::from_utf8(out.stdout)?.trim_end().to_string())
}

/// Builds the policy and resolves every credential reference on the host.
pub fn policy_from_config(c: &sandbox_config::Config) -> Result<Policy> {
    let creds = c
        .credentials
        .iter()
        .filter(|cr| credential_active(cr))
        .map(|cr| {
            let mut value = HeaderValue::from_str(&format!("{}{}", cr.prefix, resolve_secret(&cr.source)?))?;
            value.set_sensitive(true);
            Ok(policy::Cred { host: cr.host.clone(), header: HeaderName::from_bytes(cr.header.as_bytes())?, value })
        })
        .collect::<Result<_>>()?;
    Ok(Policy::new(c.network.allow.clone(), c.network.block.clone(), creds))
}

/// Optional credentials are only active when the host can resolve their secret.
pub fn credential_active(cr: &sandbox_config::Credential) -> bool {
    !cr.optional || resolve_secret(&cr.source).is_ok()
}
