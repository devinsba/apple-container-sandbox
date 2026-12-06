//! `<name>.sandbox.svc` -> sandbox: a tiny DNS answerer (everything under the domain is
//! ::1) plus a Host-header HTTP router on [::]:80 (IPv6 only, so it can sit next to an IPv4 :80 owner) that forwards to the sandbox's
//! first published guest port. Sandboxes are discovered from <data>/*/state.json.
use crate::state;
use anyhow::{Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const DOMAIN: &str = "sandbox.svc";
pub const DNS_PORT: u16 = 5354;

/// "paperclip.sandbox.svc:80" -> "paperclip"
fn route(host: &str) -> Option<&str> {
    let h = host.split(':').next()?.strip_suffix(DOMAIN)?.strip_suffix('.')?;
    (!h.is_empty() && !h.contains('.')).then_some(h)
}

/// DNS reply: AAAA ::1 (plus A 127.0.0.1 when `v4`, i.e. we own IPv4 :80) for names under DOMAIN, NXDOMAIN elsewhere.
fn dns_reply(q: &[u8], v4: bool) -> Option<Vec<u8>> {
    let (mut i, mut name) = (12, String::new());
    while *q.get(i)? != 0 {
        let n = *q.get(i)? as usize;
        name.push_str(std::str::from_utf8(q.get(i + 1..i + 1 + n)?).ok()?);
        name.push('.');
        i += n + 1;
    }
    let qtype = u16::from_be_bytes([*q.get(i + 1)?, *q.get(i + 2)?]);
    let ours = name.trim_end_matches('.').to_ascii_lowercase().ends_with(DOMAIN);
    let answer = ours && (qtype == 28 || (qtype == 1 && v4));
    let mut r = q.get(..i + 5)?.to_vec();
    r[2] = 0x81; // QR, RD
    r[3] = 0x80 | if ours { 0 } else { 3 }; // RA, rcode
    r[6..12].copy_from_slice(&[0, answer as u8, 0, 0, 0, 0]);
    if answer {
        let (t, data): (u8, &[u8]) = if qtype == 1 { (1, &[127, 0, 0, 1]) } else { (28, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]) };
        r.extend([0xc0, 0x0c, 0, t, 0, 1, 0, 0, 0, 5, 0, data.len() as u8]);
        r.extend(data);
    }
    Some(r)
}

async fn proxy(mut c: tokio::net::TcpStream) -> Result<()> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = c.read(&mut chunk).await?;
        anyhow::ensure!(n > 0 && buf.len() < 65536, "bad request head");
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf);
    let host = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("host")).map(|(_, v)| v.trim().to_string()));
    let target = host.as_deref().and_then(route).and_then(|n| state::list().into_iter().find(|s| s.name == n)).and_then(|s| Some(format!("{}:{}", s.ip?, s.ports.first()?)));
    let Some(target) = target else {
        c.write_all(b"HTTP/1.1 502 Bad Gateway\r\nconnection: close\r\ncontent-length: 24\r\n\r\nno such sandbox/port yet").await?;
        return Ok(());
    };
    let mut u = tokio::net::TcpStream::connect(&target).await.with_context(|| format!("connect {target}"))?;
    u.write_all(&buf).await?;
    // shortcut: one upstream per connection; a keep-alive connection can't switch Host mid-stream.
    tokio::io::copy_bidirectional(&mut c, &mut u).await?;
    Ok(())
}

pub async fn serve(http_port: u16) -> Result<()> {
    // macOS lets unprivileged processes bind :80 only on the wildcard address; v6-only avoids clashing with other :80 owners.
    let sock = tokio::net::TcpSocket::new_v6()?;
    let on: libc::c_int = 1;
    // SAFETY: valid fd and a c_int-sized option value.
    unsafe { libc::setsockopt(std::os::fd::AsRawFd::as_raw_fd(&sock), libc::IPPROTO_IPV6, libc::IPV6_V6ONLY, &on as *const _ as *const _, 4) };
    sock.bind(std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, http_port)))?;
    let http = sock.listen(1024).with_context(|| format!("binding [::]:{http_port}"))?;
    // IPv4 is best-effort: if another process owns it, DNS answers AAAA only so clients don't land there.
    let v4 = tokio::net::TcpListener::bind(("0.0.0.0", http_port)).await.ok();
    let has_v4 = v4.is_some();
    if let Some(l) = v4 {
        tokio::spawn(accept_loop(l));
    }
    let dns = tokio::net::UdpSocket::bind(("127.0.0.1", DNS_PORT)).await.with_context(|| format!("binding udp 127.0.0.1:{DNS_PORT}"))?;
    println!("sandbox gateway: http://<name>.{DOMAIN}/ (http :{http_port}, ipv4 {}, dns :{DNS_PORT})", if has_v4 { "yes" } else { "no: port taken, AAAA only" });
    tokio::spawn(async move {
        let mut b = [0u8; 512];
        while let Ok((n, from)) = dns.recv_from(&mut b).await {
            if let Some(r) = dns_reply(&b[..n], has_v4) {
                let _ = dns.send_to(&r, from).await;
            }
        }
    });
    accept_loop(http).await
}

async fn accept_loop(http: tokio::net::TcpListener) -> Result<()> {
    loop {
        let (c, peer) = http.accept().await?;
        if peer.ip().is_loopback() {
            tokio::spawn(proxy(c));
        }
    }
}

/// Start `sandbox gateway serve` in the background unless one already owns the DNS port.
/// shortcut: it keeps running after the sandbox exits (idle, loopback only); `pkill -f "sandbox gateway"` stops it.
pub fn ensure_running() {
    if plist_path().is_ok_and(|p| p.exists()) {
        return; // launchd supervises it
    }
    if std::net::UdpSocket::bind(("127.0.0.1", DNS_PORT)).is_err() {
        return;
    }
    use std::os::unix::process::CommandExt;
    let log = state::root().ok().and_then(|r| std::fs::OpenOptions::new().create(true).append(true).open(r.join("gateway.log")).ok());
    let Ok(exe) = std::env::current_exe() else { return };
    let mut c = std::process::Command::new(exe);
    c.args(["gateway", "serve"]).stdin(std::process::Stdio::null()).process_group(0);
    if let Some(l) = log {
        c.stdout(l.try_clone().unwrap_or_else(|_| l.try_clone().unwrap())).stderr(l);
    }
    let _ = c.spawn();
}

const LABEL: &str = "dev.sandbox.gateway";

fn plist_path() -> Result<std::path::PathBuf> {
    Ok(std::path::PathBuf::from(std::env::var("HOME")?).join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
}

fn launchctl(args: &[&str]) -> bool {
    std::process::Command::new("launchctl").args(args).status().is_ok_and(|s| s.success())
}

/// launchd runs `sandbox gateway serve` at login and restarts it whenever it exits.
/// shortcut: the plist pins this binary's current path; re-run `install` after moving or rebuilding elsewhere.
fn install_service() -> Result<()> {
    let (path, exe) = (plist_path()?, std::env::current_exe()?);
    let log = state::root()?.join("gateway.log");
    std::fs::create_dir_all(path.parent().context("no parent")?)?;
    std::fs::write(&path, format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>{LABEL}</string>\n\
<key>ProgramArguments</key><array><string>{}</string><string>gateway</string><string>serve</string></array>\n\
<key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>ThrottleInterval</key><integer>2</integer>\n\
<key>StandardOutPath</key><string>{}</string><key>StandardErrorPath</key><string>{}</string>\n</dict></plist>\n",
        exe.display(), log.display(), log.display()))?;
    let domain = format!("gui/{}", unsafe { libc::getuid() });
    let _ = launchctl(&["bootout", &format!("{domain}/{LABEL}")]);
    anyhow::ensure!(launchctl(&["bootstrap", &domain, &path.to_string_lossy()]), "launchctl bootstrap failed");
    println!("supervised by launchd: {LABEL} (restarts on exit)");
    Ok(())
}

pub fn uninstall() -> Result<()> {
    let path = plist_path()?;
    let _ = launchctl(&["bootout", &format!("gui/{}/{LABEL}", unsafe { libc::getuid() })]);
    let _ = std::fs::remove_file(path);
    println!("removed {LABEL}");
    Ok(())
}

/// One-time: run the gateway under launchd and send `*.sandbox.svc` lookups to it. The resolver
/// file needs admin rights, so macOS shows its password dialog (no `sudo sandbox ...` needed).
pub fn install() -> Result<()> {
    install_service()?;
    if std::path::Path::new(&format!("/etc/resolver/{DOMAIN}")).exists() {
        return Ok(());
    }
    let sh = format!("mkdir -p /etc/resolver && printf 'nameserver 127.0.0.1\\nport {DNS_PORT}\\n' > /etc/resolver/{DOMAIN}");
    let script = format!("do shell script \"{sh}\" with administrator privileges");
    let out = std::process::Command::new("osascript").args(["-e", &script]).output()?;
    anyhow::ensure!(out.status.success(), "elevation failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    println!("installed /etc/resolver/{DOMAIN}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_only_single_label_names() {
        assert_eq!(route("paperclip.sandbox.svc"), Some("paperclip"));
        assert_eq!(route("paperclip.sandbox.svc:80"), Some("paperclip"));
        assert_eq!(route("a.b.sandbox.svc"), None);
        assert_eq!(route("sandbox.svc"), None);
        assert_eq!(route("example.com"), None);
    }

    #[test]
    fn dns_answers_a_for_our_domain_only() {
        let q = |name: &str, t: u8| {
            let mut v = vec![0xab, 0xcd, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
            for l in name.split('.') {
                v.push(l.len() as u8);
                v.extend(l.bytes());
            }
            v.extend([0, 0, t, 0, 1]);
            v
        };
        let r = dns_reply(&q("paperclip.sandbox.svc", 28), false).unwrap();
        assert_eq!((r[7], r[r.len() - 1]), (1, 1));
        assert_eq!(dns_reply(&q("paperclip.sandbox.svc", 1), false).unwrap()[7], 0);
        let a = dns_reply(&q("paperclip.sandbox.svc", 1), true).unwrap();
        assert_eq!(&a[a.len() - 4..], &[127, 0, 0, 1]);
        assert_eq!(dns_reply(&q("example.com", 1), true).unwrap()[3] & 0xf, 3);
    }
}
