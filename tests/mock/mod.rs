//! Std-only local HTTP mock server for integration tests (127.0.0.1 only).
//!
//! API (shared with QaGcc / QaProv / Net):
//! - `Mock::start() -> Mock`; `mock.url(path) -> "http://127.0.0.1:<port><path>"`.
//! - `mock.serve(path, Route)` registers a route (replaces existing).
//! - `mock.requests() -> Vec<Recorded>` returns every request seen, in order.
//! - Unknown path -> 404.
//! - `Route::Page { html }`: 200 text/html.
//! - `Route::Bytes { body, content_type, range: bool }`: 200, or 206 for `Range: bytes=N-[M]` when `range`.
//! - `Route::Redirect { status, to }`: 301/302/307/308 with Location (`to` may be relative).
//! - `Route::BrowserOnly { inner }`: 403 unless User-Agent contains "Mozilla" (+ Accept/Referer not checked).
//! - `Route::Slow { inner, delay_ms }`: sleeps before sending the response.
//! - `Route::Truncated { body, declared_len }`: Content-Length = declared_len, sends only `body`, then closes.
//! - `Route::Status { code }`: bare status with empty body.
//!
//! Loopback http URLs are allowed only under `cfg(test)` in http.rs, which the test crates have.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum Route {
    Page { html: String },
    Bytes { body: Vec<u8>, content_type: String, range: bool },
    Redirect { status: u16, to: String },
    BrowserOnly { inner: Box<Route> },
    Slow { inner: Box<Route>, delay_ms: u64 },
    Truncated { body: Vec<u8>, declared_len: usize },
    Status { code: u16 },
}

#[derive(Clone, Debug)]
pub struct Recorded {
    pub path: String,
    pub user_agent: String,
    pub range: Option<String>,
    pub referer: Option<String>,
    pub accept: Option<String>,
}

pub struct Mock {
    port: u16,
    routes: Arc<Mutex<HashMap<String, Route>>>,
    log: Arc<Mutex<Vec<Recorded>>>,
}

impl Mock {
    pub fn start() -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind 127.0.0.1:0");
        let port = listener.local_addr().expect("local_addr").port();
        let routes: Arc<Mutex<HashMap<String, Route>>> = Arc::new(Mutex::new(HashMap::new()));
        let log: Arc<Mutex<Vec<Recorded>>> = Arc::new(Mutex::new(Vec::new()));
        let (r2, l2) = (routes.clone(), log.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (r, l) = (r2.clone(), l2.clone());
                thread::spawn(move || {
                    let _ = handle(stream, &r, &l);
                });
            }
        });
        Mock { port, routes, log }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{}", self.port, path)
    }

    pub fn serve(&self, path: &str, route: Route) {
        self.routes.lock().unwrap().insert(path.to_string(), route);
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.log.lock().unwrap().clone()
    }
}

fn handle(
    mut stream: TcpStream,
    routes: &Mutex<HashMap<String, Route>>,
    log: &Mutex<Vec<Recorded>>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (mut ua, mut range, mut referer, mut accept) = (String::new(), None, None, None);
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            let v = v.trim().to_string();
            match k.trim().to_ascii_lowercase().as_str() {
                "user-agent" => ua = v,
                "range" => range = Some(v),
                "referer" => referer = Some(v),
                "accept" => accept = Some(v),
                _ => {}
            }
        }
    }
    log.lock().unwrap().push(Recorded {
        path: path.clone(),
        user_agent: ua.clone(),
        range: range.clone(),
        referer,
        accept,
    });
    let route = routes.lock().unwrap().get(&path).cloned();
    match route {
        None => write_simple(&mut stream, 404, "Not Found"),
        Some(r) => respond(&mut stream, r, &ua, range.as_deref()),
    }
}

fn respond(stream: &mut TcpStream, route: Route, ua: &str, range: Option<&str>) -> std::io::Result<()> {
    match route {
        Route::Page { html } => write_body(stream, 200, "text/html; charset=utf-8", html.as_bytes(), &[]),
        Route::Bytes { body, content_type, range: ranged } => {
            if ranged {
                if let Some(spec) = range.and_then(|r| r.strip_prefix("bytes=")) {
                    let (from, to) = spec.split_once('-').unwrap_or((spec, ""));
                    let from: usize = from.parse().unwrap_or(0);
                    if from >= body.len() {
                        return write_simple(stream, 416, "Range Not Satisfiable");
                    }
                    let to: usize = to.parse().unwrap_or(body.len() - 1).min(body.len() - 1);
                    let part = &body[from..=to];
                    let cr = format!("bytes {}-{}/{}", from, to, body.len());
                    return write_body(stream, 206, &content_type, part, &[("Content-Range", cr)]);
                }
            }
            write_body(stream, 200, &content_type, &body, &[("Accept-Ranges", "bytes".to_string())])
        }
        Route::Redirect { status, to } => write_body(stream, status, "text/plain", b"", &[("Location", to)]),
        Route::BrowserOnly { inner } => {
            if ua.contains("Mozilla") {
                respond(stream, *inner, ua, range)
            } else {
                write_simple(stream, 403, "Forbidden")
            }
        }
        Route::Slow { inner, delay_ms } => {
            thread::sleep(Duration::from_millis(delay_ms));
            respond(stream, *inner, ua, range)
        }
        Route::Truncated { body, declared_len } => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                declared_len
            );
            stream.write_all(head.as_bytes())?;
            stream.write_all(&body)?;
            stream.flush()
        }
        Route::Status { code } => write_simple(stream, code, "Status"),
    }
}

fn write_simple(stream: &mut TcpStream, code: u16, reason: &str) -> std::io::Result<()> {
    write_body(stream, code, "text/plain", reason.as_bytes(), &[])
}

fn write_body(
    stream: &mut TcpStream,
    code: u16,
    content_type: &str,
    body: &[u8],
    extra: &[(&str, String)],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        code,
        reason_phrase(code),
        content_type,
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{}: {}\r\n", k, v));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn reason_phrase(code: u16) -> &'static str {
    match code {
        200 => "OK",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        403 => "Forbidden",
        404 => "Not Found",
        416 => "Range Not Satisfiable",
        _ => "Error",
    }
}

/// Reads the whole body of a `Read` (helper for tests that stream).
pub fn read_all(mut r: impl Read) -> Vec<u8> {
    let mut v = Vec::new();
    let _ = r.read_to_end(&mut v);
    v
}
