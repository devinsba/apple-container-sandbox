use hudsucker::hyper::header::{HeaderName, HeaderValue};
use sandbox_config::BlockRule;
use sandbox_proxy::policy::{Cred, Policy};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}};

/// Plain-HTTP upstream that replies with the raw request it received.
async fn echo_upstream() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = vec![0; 8192];
                let n = s.read(&mut buf).await.unwrap();
                let body = String::from_utf8_lossy(&buf[..n]).to_string();
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    port
}

/// Reads until the peer closes or goes idle (the proxy may keep the connection alive).
async fn read_all(s: &mut TcpStream) -> String {
    let (mut out, mut buf) = (Vec::new(), [0u8; 4096]);
    while let Ok(Ok(n)) = tokio::time::timeout(std::time::Duration::from_millis(500), s.read(&mut buf)).await {
        if n == 0 { break }
        out.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn via_proxy(proxy: u16, host: &str, path: &str, hdr: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", proxy)).await.unwrap();
    s.write_all(format!("GET http://{host}{path} HTTP/1.1\r\nhost: {host}\r\n{hdr}connection: close\r\n\r\n").as_bytes()).await.unwrap();
    let out = read_all(&mut s).await;
    out
}

#[tokio::test]
async fn deny_inject_and_block() {
    let up = echo_upstream().await;
    let policy = Policy::new(
        vec![format!("127.0.0.1:{up}"), format!("localhost:{up}")],
        vec![BlockRule { host: format!("127.0.0.1:{up}"), method: None, path_prefix: Some("/admin".into()) }],
        vec![Cred {
            host: format!("127.0.0.1:{up}"),
            header: HeaderName::from_static("x-api-key"),
            value: HeaderValue::from_static("REAL-SECRET"),
        }],
    );
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = l.local_addr().unwrap().port();
    let dir = std::env::temp_dir().join(format!("sandbox-test-ca-{proxy}"));
    tokio::spawn(async move { sandbox_proxy::serve(l, policy, None, &dir, std::future::pending()).await });
    let ph = "x-api-key: sandbox-placeholder\r\n";

    // placeholder is replaced by the real secret for the configured host
    let r = via_proxy(proxy, &format!("127.0.0.1:{up}"), "/v1", ph).await;
    assert!(r.starts_with("HTTP/1.1 200") && r.contains("REAL-SECRET") && !r.contains("sandbox-placeholder"), "{r}");

    // same placeholder to another allowed host is passed through untouched
    let r = via_proxy(proxy, &format!("localhost:{up}"), "/v1", ph).await;
    assert!(r.contains("sandbox-placeholder") && !r.contains("REAL-SECRET"), "{r}");

    // host outside the allowlist: 403, never reaches upstream
    let r = via_proxy(proxy, &format!("example.invalid:{up}"), "/", ph).await;
    assert!(r.starts_with("HTTP/1.1 403"), "{r}");

    // block rule beats allow
    let r = via_proxy(proxy, &format!("127.0.0.1:{up}"), "/admin/x", ph).await;
    assert!(r.starts_with("HTTP/1.1 403"), "{r}");

    // CONNECT to a non-allowed host is refused
    let mut s = TcpStream::connect(("127.0.0.1", proxy)).await.unwrap();
    s.write_all(b"CONNECT evil.com:443 HTTP/1.1\r\nhost: evil.com:443\r\n\r\n").await.unwrap();
    let out = read_all(&mut s).await;
    assert!(out.starts_with("HTTP/1.1 403"), "{out}");
}

#[tokio::test]
async fn requires_proxy_token() {
    let up = echo_upstream().await;
    let policy = Policy::new(vec![format!("127.0.0.1:{up}")], vec![], vec![]);
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = l.local_addr().unwrap().port();
    let dir = std::env::temp_dir().join(format!("sandbox-test-ca-{proxy}"));
    tokio::spawn(async move { sandbox_proxy::serve(l, policy, Some("tok".into()), &dir, std::future::pending()).await });
    let host = format!("127.0.0.1:{up}");

    assert!(via_proxy(proxy, &host, "/", "").await.starts_with("HTTP/1.1 407"));
    let bad = "proxy-authorization: Basic c2FuZGJveDp3cm9uZw==\r\n"; // sandbox:wrong
    assert!(via_proxy(proxy, &host, "/", bad).await.starts_with("HTTP/1.1 407"));
    let good = "proxy-authorization: Basic c2FuZGJveDp0b2s=\r\n"; // sandbox:tok
    let r = via_proxy(proxy, &host, "/", good).await;
    assert!(r.starts_with("HTTP/1.1 200") && !r.to_lowercase().contains("proxy-authorization"), "{r}");
}

/// Real TLS: MITM injection, plain tunnel with real roots, denied CONNECT.
/// Needs network + curl: `cargo test -p sandbox-proxy -- --ignored`.
#[tokio::test(flavor = "multi_thread")] // curl blocks the test thread
#[ignore]
async fn https_mitm_and_tunnel() {
    let policy = Policy::new(
        vec!["httpbin.org".into(), "example.com".into()],
        vec![],
        vec![Cred { host: "httpbin.org".into(), header: HeaderName::from_static("x-api-key"), value: HeaderValue::from_static("REAL") }],
    );
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let dir = std::env::temp_dir().join(format!("sandbox-test-ca-{}", std::process::id()));
    let d2 = dir.clone();
    tokio::spawn(async move { sandbox_proxy::serve(l, policy, None, &d2, std::future::pending()).await });
    let curl = |args: Vec<String>| {
        let out = std::process::Command::new("curl").args(["-sS", "-m", "20", "-x", &proxy]).args(args).output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let s = |x: &str| x.to_string();
    let ca = dir.join("ca.crt").display().to_string();
    // may race with CA creation in serve(); retry once
    let mut r = curl(vec![s("--cacert"), ca.clone(), s("-H"), s("x-api-key: sandbox-placeholder"), s("https://httpbin.org/headers")]);
    if !r.0 { std::thread::sleep(std::time::Duration::from_secs(1)); r = curl(vec![s("--cacert"), ca, s("-H"), s("x-api-key: sandbox-placeholder"), s("https://httpbin.org/headers")]); }
    assert!(r.1.contains("REAL") && !r.1.contains("placeholder"), "{r:?}");
    let t = curl(vec![s("-o"), s("/dev/null"), s("-w"), s("%{http_code}"), s("https://example.com")]);
    assert_eq!(t.1, "200", "{t:?}");
    assert!(!curl(vec![s("https://evil.example")]).0);
}
