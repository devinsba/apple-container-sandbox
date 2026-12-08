use crate::state::{self, State};
use anyhow::{bail, Context, Result};
use sandbox_config::{Config, PLACEHOLDER};
use std::{fs, path::Path, process::Command};

const BUNDLE_SRC: &str = "/etc/ssl/cert.pem"; // macOS system roots

fn container() -> std::process::Command {
    // `container` installs to /usr/local/bin, which isn't always on PATH.
    let mut c = std::process::Command::new("container");
    c.env("PATH", format!("{}:/usr/local/bin", std::env::var("PATH").unwrap_or_default()));
    c
}

/// Each sandbox gets its own 10.a.b.0/24 network; a.b is a 16-bit hash of the name.
/// shortcut: two names can still collide (network create then fails); pick another name.
fn subnet(name: &str) -> String {
    let h = name.bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193));
    let h = (h >> 16) ^ (h & 0xffff);
    format!("10.{}.{}.0/24", h >> 8, h & 0xff)
}

/// Host-side bridge address of a `container` network (where the guest reaches the proxy).
fn gateway(net: &str) -> Result<String> {
    let out = container().args(["network", "inspect", net]).output()?;
    anyhow::ensure!(out.status.success(), "container network inspect {net} failed");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    v[0]["status"]["ipv4Gateway"].as_str().map(str::to_string).context("network has no ipv4Gateway")
}

fn clone_repos(c: &Config, repos_dir: &Path) -> Result<()> {
    fs::create_dir_all(repos_dir)?;
    for r in &c.repos {
        let dest = repos_dir.join(r.dir_name());
        if dest.exists() {
            continue;
        }
        let git = |args: &[&str], cwd: Option<&Path>| -> Result<()> {
            let mut cmd = Command::new("git");
            cmd.args(args).env("GIT_TERMINAL_PROMPT", "0");
            if let Some(d) = cwd {
                cmd.current_dir(d);
            }
            anyhow::ensure!(cmd.status()?.success(), "git {} failed", args.join(" "));
            Ok(())
        };
        git(&["clone", &r.url, dest.to_str().unwrap()], None)?;
        if let Some(rf) = &r.git_ref {
            git(&["checkout", rf], Some(&dest))?;
        }
    }
    Ok(())
}

/// Public CA + system roots, so SSL_CERT_FILE-style overrides keep working for
/// hosts the proxy only tunnels. The CA private key never leaves the host.
fn write_ca_bundle(ca_dir: &Path, out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    let ca = fs::read_to_string(ca_dir.join("ca.crt"))?;
    fs::write(out.join("ca.crt"), &ca)?;
    fs::write(out.join("bundle.pem"), format!("{ca}\n{}", fs::read_to_string(BUNDLE_SRC).unwrap_or_default()))?;
    Ok(())
}

fn random_token() -> Result<String> {
    use std::io::Read;
    let mut b = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

pub fn container_args(c: &Config, net: &str, proxy_url: &str, sandbox_dir: &Path, tty: bool, detached: bool, placeholders: &[String]) -> Vec<String> {
    let s = |x: &str| x.to_string();
    let mut a = vec![s("run"), s("--rm"), s("--name"), format!("sandbox-{}", c.name)];
    if tty {
        a.push(s("-it"));
    }
    if let Some(n) = c.cpus {
        a.extend([s("-c"), n.to_string()]);
    }
    if let Some(m) = &c.memory {
        a.extend([s("-m"), m.clone()]);
    }
    a.extend([s("--network"), s(net)]);
    for g in &c.persist {
        a.extend([s("-v"), format!("{}:{g}", sandbox_dir.join("state").join(g.trim_matches('/').replace('/', "_")).display())]);
    }
    let workdir = c.workdir.clone().unwrap_or_else(|| match c.repos.first() {
        Some(r) => format!("/work/{}", r.dir_name()),
        None => s("/work"),
    });
    a.extend([
        s("-v"), format!("{}:/work", sandbox_dir.join("repos").display()),
        s("-v"), format!("{}:/etc/sandbox:ro", sandbox_dir.join("ca").display()),
        s("-w"), workdir,
    ]);
    let mut env: Vec<(String, String)> = c.env.clone().into_iter().collect();
    let bundle = "/etc/sandbox/bundle.pem";
    // shortcut: proxy env vars are advisory, a guest can open sockets directly; see README (network.attach).
    for k in ["HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"] {
        env.push((s(k), s(proxy_url)));
    }
    env.push((s("NO_PROXY"), s("localhost,127.0.0.1")));
    for k in ["SSL_CERT_FILE", "REQUESTS_CA_BUNDLE", "CURL_CA_BUNDLE", "GIT_SSL_CAINFO"] {
        env.push((s(k), s(bundle)));
    }
    env.push((s("NODE_EXTRA_CA_CERTS"), s("/etc/sandbox/ca.crt")));
    for v in placeholders {
        env.push((v.clone(), s(PLACEHOLDER)));
    }
    if detached {
        env.push((s("SANDBOX_DETACHED"), s("1"))); // not a secret
    }
    for (k, v) in env {
        a.extend([s("-e"), format!("{k}={v}")]);
    }
    a.push(c.image.clone());
    a.extend(c.command.clone());
    a
}

/// The `container` commands `run` would execute (placeholders for the gateway address and token).
pub fn dry_run(config: &Path, tty: bool, detach: bool) -> Result<String> {
    let c = Config::load(config)?;
    let net = c.network.attach.clone().unwrap_or_else(|| format!("sandbox-{}", c.name));
    let url = format!("http://sandbox:{}@<gateway>:<port>", random_token()?);
    let (tty, pre) = if detach {
        let log = state::dir(&c.name)?.join("events.log");
        let (exe, args) = detached_command(config);
        (false, format!("# re-execs (new session via setsid(2), stdin /dev/null, stdout+stderr appended to {}): {} {}\n", log.display(), exe.display(), args.join(" ")))
    } else {
        (tty, String::new())
    };
    // Dry run never resolves secrets, so every Credential's placeholder is shown.
    let ph: Vec<String> = c.credentials.iter().filter_map(|cr| cr.placeholder_env.clone()).collect();
    Ok(format!("{pre}container network create --internal --subnet {} {net}\ncontainer {}", subnet(&c.name), container_args(&c, &net, &url, &state::dir(&c.name)?, tty, detach, &ph).join(" ")))
}

/// Whether this process's stdin is a terminal (the CLI and libsandbox both ask this to decide `tty`).
pub fn stdin_tty() -> bool {
    std::io::IsTerminal::is_terminal(&std::io::stdin())
}

fn abs(p: &Path) -> std::path::PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The command a detached launch re-execs: the foreground `run`, told it is detached.
fn detached_command(config: &Path) -> (std::path::PathBuf, Vec<String>) {
    // A host app isn't the `sandbox` binary, so fall back to PATH then.
    let exe = std::env::current_exe().ok().filter(|e| e.file_name().is_some_and(|n| n == "sandbox")).unwrap_or_else(|| "sandbox".into());
    (exe, ["run", "--detached-child", "-f"].iter().map(|x| x.to_string()).chain([abs(config).display().to_string()]).collect())
}

/// Re-execs `sandbox run` under setsid with no tty and stdio in the sandbox's log file
/// (events.log), and returns once it shows up in `sandbox ls`. The child outlives the caller.
pub fn start_detached(config: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let c = Config::load(config)?;
    if state::list().iter().any(|s| s.name == c.name) {
        bail!("sandbox {} is already running", c.name);
    }
    let dir = state::dir(&c.name)?;
    fs::create_dir_all(&dir)?;
    let logpath = dir.join("events.log");
    let log = fs::OpenOptions::new().create(true).append(true).open(&logpath)?;
    let (exe, args) = detached_command(config);
    let mut cmd = Command::new(exe);
    cmd.args(&args).stdin(std::process::Stdio::null()).stdout(log.try_clone()?).stderr(log);
    // SAFETY: setsid is async-signal-safe; it drops the controlling terminal and process group.
    unsafe { cmd.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }) };
    let mut child = cmd.spawn().context("starting detached `sandbox run`")?;
    // shortcut: fixed 120s wait (clones and image pulls count); raise if slow starts are common.
    for _ in 0..600 {
        if state::list().iter().any(|s| s.name == c.name) {
            return Ok(());
        }
        if let Some(st) = child.try_wait()? {
            bail!("sandbox {} exited during start ({st}); see {}", c.name, logpath.display());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    // SIGTERM lets the child tear down its network and state; SIGKILL only if it doesn't within ~10s.
    // SAFETY: plain kill(2) on our own child's pid.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    for _ in 0..50 {
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    if child.try_wait()?.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    bail!("sandbox {} did not start within 120s (stopped it); see {}", c.name, logpath.display())
}

/// Resolves on the first of SIGTERM (`sandbox stop`), SIGHUP (terminal closed) or SIGINT (Ctrl-C).
fn shutdown_signal() -> Result<impl std::future::Future<Output = ()>> {
    use tokio::signal::unix::{signal, SignalKind};
    let (mut a, mut b, mut c) = (signal(SignalKind::terminate())?, signal(SignalKind::hangup())?, signal(SignalKind::interrupt())?);
    Ok(async move {
        tokio::select! { _ = a.recv() => {}, _ = b.recv() => {}, _ = c.recv() => {} }
    })
}

/// Removes the per-sandbox network and state file on drop, so every exit path (signal, early `?`) cleans up.
struct Teardown {
    name: String,
    net: Option<String>,
}

impl Drop for Teardown {
    fn drop(&mut self) {
        if let Some(net) = &self.net {
            let _ = container().args(["network", "delete", net]).status();
        }
        state::remove(&self.name);
    }
}

/// Runs a sandbox until it exits; returns the guest command's exit code.
/// `tty` gives the guest a terminal; the CLI passes whether its stdin is one.
/// `detached` is set by the process `start_detached` re-execs; the guest sees SANDBOX_DETACHED=1.
pub async fn run(config: &Path, tty: bool, detached: bool) -> Result<i32> {
    let c = Config::load(config)?;
    let sandbox_dir = state::dir(&c.name)?;
    let root = state::root()?;
    if state::list().iter().any(|s| s.name == c.name) {
        bail!("sandbox {} is already running", c.name);
    }
    // Handlers go in before the first resource exists; the guard cleans up on any later exit.
    let mut term = Box::pin(shutdown_signal()?);
    let mut guard = Teardown { name: c.name.clone(), net: None };
    let (policy, placeholders) = sandbox_proxy::policy_from_config(&c)?;
    sandbox_proxy::load_or_create_ca(&root.join("ca"))?;
    write_ca_bundle(&root.join("ca"), &sandbox_dir.join("ca"))?;
    for g in &c.persist {
        fs::create_dir_all(sandbox_dir.join("state").join(g.trim_matches('/').replace('/', "_")))?;
    }
    clone_repos(&c, &sandbox_dir.join("repos"))?;

    // An --internal network has no route off the host, so the proxy is the only way out.
    // shortcut: egress is only as strict as this network; `network.attach` can weaken it.
    let net = c.network.attach.clone().unwrap_or_else(|| format!("sandbox-{}", c.name));
    let owns_net = c.network.attach.is_none();
    let token = random_token()?;
    // The bridge only exists while a container runs on the network, so the port is
    // fixed up front and the proxy binds once the VM is up.
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    if owns_net {
        let st = container().args(["network", "create", "--internal", "--subnet", &subnet(&c.name), &net]).status()?;
        anyhow::ensure!(st.success(), "creating network {net} failed (is `container system start` running?)");
        guard.net = Some(net.clone());
    }
    if !c.publish.is_empty() {
        crate::gateway::ensure_running();
    }
    let gw = gateway(&net)?;
    let proxy_url = format!("http://sandbox:{token}@{gw}:{port}");
    let args = container_args(&c, &net, &proxy_url, &sandbox_dir, tty, detached, &placeholders);

    let log = fs::OpenOptions::new().create(true).append(true).open(sandbox_dir.join("events.log"))?;
    let _ = tracing_subscriber::fmt().with_writer(std::sync::Mutex::new(log)).with_ansi(false).try_init(); // a host app may already have a subscriber

    let ca_dir = root.join("ca");
    let addr = format!("{gw}:{port}");
    let proxy = tokio::spawn(async move {
        let listener = loop {
            match tokio::net::TcpListener::bind(&addr).await {
                Ok(l) => break l,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            }
        };
        sandbox_proxy::serve(listener, policy, Some(token), &ca_dir, std::future::pending()).await
    });
    state::write(&State {
        name: c.name.clone(),
        pid: std::process::id(),
        image: c.image.clone(),
        proxy: format!("{gw}:{port}"),
        ip: None,
        ports: vec![],
        started: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs(),
    })?;

    // shortcut: setup steps block, so a signal during them is only noticed here (clone/container children also get terminal signals directly); upgrade by selecting each step against `term`.
    if tokio::time::timeout(std::time::Duration::ZERO, &mut term).await.is_ok() {
        bail!("interrupted during setup");
    }
    let mut child = tokio::process::Command::from(container()).args(&args).spawn().context("running `container` (installed?)")?;
    // `container run -p` doesn't forward on an --internal network, so forward from the host ourselves.
    let fwd = tokio::spawn(forward_ports(c.name.clone(), c.publish.clone()));
    let status = tokio::select! {
        s = child.wait() => Some(s?),
        _ = &mut term => None,
    };
    if status.is_none() {
        let _ = container().args(["stop", &format!("sandbox-{}", c.name)]).status();
        let _ = child.wait().await;
    }
    // shortcut: whether `container run --rm` removes the container when this process is SIGKILLed is unverified.
    proxy.abort();
    fwd.abort();
    drop(guard);
    Ok(status.map_or(0, |s| s.code().unwrap_or(1)))
}

/// 127.0.0.1:HOST -> guest-ip:GUEST for each `publish` entry (loopback only).
async fn forward_ports(name: String, publish: Vec<String>) {
    let container_name = format!("sandbox-{name}");
    if publish.is_empty() {
        return;
    }
    let mut ip = None;
    for _ in 0..300 {
        if let Ok(o) = container().args(["inspect", &container_name]).output() {
            let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap_or_default();
            ip = v[0]["status"]["networks"][0]["ipv4Address"].as_str().map(|a| a.split('/').next().unwrap_or(a).to_string());
        }
        if ip.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let Some(ip) = ip else { return };
    if let Some(mut st) = state::list().into_iter().find(|s| s.name == name) {
        st.ip = Some(ip.clone());
        st.ports = publish.iter().filter_map(|p| p.split_once(':')?.1.parse().ok()).collect();
        let _ = state::write(&st);
    }
    for p in publish {
        let Some((h, g)) = p.split_once(':') else { continue };
        let (Ok(listener), target) = (tokio::net::TcpListener::bind(format!("127.0.0.1:{h}")).await, format!("{ip}:{g}")) else {
            eprintln!("sandbox: cannot bind 127.0.0.1:{h} for publish {p}");
            continue;
        };
        tokio::spawn(async move {
            while let Ok((mut c, _)) = listener.accept().await {
                let target = target.clone();
                tokio::spawn(async move {
                    if let Ok(mut u) = tokio::net::TcpStream::connect(&target).await {
                        let _ = tokio::io::copy_bidirectional(&mut c, &mut u).await;
                    }
                });
            }
        });
    }
}

pub fn template_list() -> String {
    sandbox_config::TEMPLATES.iter().map(|k| format!("{k}\t{}\n", sandbox_config::template_image(k))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sighup_sigint_and_sigterm_trigger_teardown() {
        for sig in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
            let fut = shutdown_signal().unwrap();
            // SAFETY: the handler is installed, so the signal is delivered to it instead of killing the test.
            unsafe { libc::raise(sig) };
            tokio::time::timeout(std::time::Duration::from_secs(2), fut).await.unwrap_or_else(|_| panic!("signal {sig} ignored"));
        }
    }

    #[test]
    fn detached_marks_guest_and_dry_run_shows_invocation() {
        let c = Config::parse("name='t'\nimage='node'").unwrap();
        let a = container_args(&c, "n", "http://p", Path::new("/h"), false, true, &[]);
        assert!(a.contains(&"SANDBOX_DETACHED=1".to_string()));
        assert!(!container_args(&c, "n", "http://p", Path::new("/h"), false, false, &[]).join(" ").contains("SANDBOX_DETACHED"));
        let f = std::env::temp_dir().join(format!("sandbox-dry-{}.toml", std::process::id()));
        fs::write(&f, "name='dry-detached-test'\nimage='node'").unwrap();
        let out = dry_run(&f, true, true).unwrap();
        fs::remove_file(&f).unwrap();
        let first = out.lines().next().unwrap();
        assert!(first.contains("setsid(2)") && first.contains("run --detached-child -f ") && first.contains("events.log"), "{first}");
        assert!(out.contains("SANDBOX_DETACHED=1") && !out.contains(" -it "), "no tty when detached");
    }

    #[test]
    fn teardown_guard_removes_state_file() {
        let home = std::env::temp_dir().join(format!("sbx-teardown-{}", std::process::id()));
        std::env::set_var("HOME", &home);
        let st = State { name: "td".into(), pid: 1, image: "i".into(), proxy: "p".into(), ip: None, ports: vec![], started: 0 };
        state::write(&st).unwrap();
        let file = state::dir("td").unwrap().join("state.json");
        assert!(file.exists());
        drop(Teardown { name: "td".into(), net: None });
        assert!(!file.exists());
        let _ = fs::remove_dir_all(home);
    }

    #[test]
    fn tty_is_explicit() {
        let c = Config::parse("name='t'\nimage='node'").unwrap();
        let args = |tty| container_args(&c, "n", "http://p", Path::new("/h"), tty, false, &[]);
        assert!(args(true).contains(&"-it".to_string()) && !args(false).contains(&"-it".to_string()));
    }

    #[test]
    fn args_have_proxy_placeholder_and_no_real_secret() {
        let c = Config::parse(
            "name='t'\nimage='node'\ncommand=['claude']\n[network]\nallow=['api.anthropic.com']\n\
             [[credentials]]\nhost='api.anthropic.com'\nheader='x-api-key'\nsource='env:SANDBOX_TEST_UNSET'\nplaceholder_env='ANTHROPIC_API_KEY'",
        )
        .unwrap();
        let a = container_args(&c, "sandbox-t", "http://192.168.64.1:9", Path::new("/h/.sandbox/t"), false, false, &["ANTHROPIC_API_KEY".to_string()]).join(" ");
        assert!(a.contains("ANTHROPIC_API_KEY=sandbox-placeholder") && a.contains("HTTPS_PROXY=http://192.168.64.1:9"));
        assert!(a.ends_with("node claude") && a.contains("/h/.sandbox/t/repos:/work"));
    }
}
