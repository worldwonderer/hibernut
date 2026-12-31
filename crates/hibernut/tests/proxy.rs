//! Which way hibernut goes to the network: the real binary, with a stand-in
//! for the proxy that notes what it is asked for.
#![cfg(feature = "remote")]

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

const RELEASE: &str = r#"{"tag_name":"v999.0.0","html_url":"https://example.invalid/r"}"#;

/// Answers every request with a release, and notes its first line.
struct Listener {
    addr: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Listener {
    fn new() -> Listener {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let asked = Arc::new(Mutex::new(vec![]));
        let notes = asked.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut head = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
                let Some(first) = head.next() else { continue };
                notes.lock().unwrap().push(first);
                head.for_each(drop);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{RELEASE}", RELEASE.len());
            }
        });
        Listener { addr, asked }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

/// Runs hibernut with only these variables about proxies.
fn run(args: &[&str], vars: &[(&str, &str)]) -> (bool, String) {
    let tmp = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_hibernut"));
    c.args(args).stdin(Stdio::null()).env("HIBERNUT_HOME", tmp.path().join("home")).env("HIBERNUT_LANG", "en").env("HIBERNUT_PASSPHRASE", "test passphrase");
    for dir in ["CLAUDE", "CODEX", "AGY_CLI", "AGY_IDE", "MODEL"] {
        c.env(format!("HIBERNUT_{dir}_DIR"), tmp.path().join(dir));
    }
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
        c.env_remove(name).env_remove(name.to_lowercase());
    }
    let out = c.envs(vars.iter().copied()).output().unwrap();
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn updates_go_through_the_proxy_in_the_environment() {
    const URL: &str = "http://updates.example.invalid/latest";
    let proxy = Listener::new();
    let check = |vars: &[(&str, &str)]| run(&["update", "--check"], &[&[("HIBERNUT_UPDATE_URL", URL)], vars].concat());
    for name in ["HTTP_PROXY", "http_proxy", "ALL_PROXY"] {
        let (ok, said) = check(&[(name, &proxy.url())]);
        assert!(ok && said.contains("999.0.0"), "{name}: {said}");
        assert_eq!(proxy.asked(), [format!("GET {URL} HTTP/1.1")], "{name}");
    }
    let (_, said) = check(&[("HTTP_PROXY", &proxy.url()), ("NO_PROXY", "example.invalid")]);
    assert!(proxy.asked().is_empty(), "{said}");
    // Nobody has that name, and what is said about it names the proxy.
    assert!(said.contains("Couldn't reach GitHub") && said.contains("prox"), "{said}");
}

/// A proxy set for the internet has no way to what is on this computer or next
/// to it.
#[test]
fn near_servers_are_asked_directly() {
    let (proxy, server) = (Listener::new(), Listener::new());
    let vars = [("HTTP_PROXY", proxy.url()), ("HTTPS_PROXY", proxy.url()), ("ALL_PROXY", proxy.url())];
    let mut vars: Vec<(&str, &str)> = vars.iter().map(|v| (v.0, v.1.as_str())).collect();
    let url = format!("{}/latest", server.url());
    vars.push(("HIBERNUT_UPDATE_URL", &url));
    let (ok, said) = run(&["update", "--check"], &vars);
    assert!(ok && said.contains("999.0.0"), "{said}");
    assert_eq!(server.asked(), ["GET /latest HTTP/1.1"]);

    // Backups have a client of their own.
    let s3 = |endpoint: &str| run(&["dest", "add", "s3", endpoint, "bucket", "--access-key-id", "id", "--secret-access-key", "secret"], &vars);
    let webdav = |endpoint: &str| run(&["dest", "add", "webdav", endpoint, "--username", "u", "--password", "p"], &vars);
    for (name, add) in [("s3", &s3 as &dyn Fn(&str) -> (bool, String)), ("webdav", &webdav)] {
        let said = add(&server.url()).1;
        let asked = server.asked();
        assert!(!asked.is_empty() && asked.iter().all(|l| l.contains(" /")) && proxy.asked().is_empty(), "{name}: {asked:?} {said}");
        let said = add("http://backup.example.invalid").1;
        let asked = proxy.asked();
        assert!(!asked.is_empty() && asked.iter().all(|l| l.contains(" http://backup.example.invalid/")), "{name}: {asked:?} {said}");
        // Nothing answers there, and a proxy may be why.
        let said = add("http://127.0.0.1:1").1;
        assert!(said.contains("(check address, proxy and access)"), "{name}: {said}");
    }
}
