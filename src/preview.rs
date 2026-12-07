//! The UI in a normal browser, on the invented demo library: `set-o-meter --preview [port]`. (preview.py)
//!
//! For screenshots and quick UI work only; the app itself runs in its window. The page talks to the same `Api` over
//! HTTP instead of the window's bridge. Add `?force=<state>` to the URL to show a state the design draws that the demo
//! can't reach by itself (see FORCE in ui/app.js). It binds to 127.0.0.1, reads only the demo library and never
//! writes the clipboard. Like Python's http.server it speaks HTTP/1.0: one request per connection, one thread each.

use crate::api::{dispatch, Api, NoShell, NOT_IN_PREVIEW};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// shortcut: the page is read from the source tree, so the preview runs from a checkout only; embed it if a built app
/// ever needs the preview.
const UI: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/set_o_meter/ui");

/// Stands in for the window's bridge: window.pywebview.api.<method>(...args) becomes POST /api/<method>.
const SHIM: &str = "<script>
window.pywebview = {api: new Proxy({}, {get: (_, name) => async (...args) => {
  const r = await fetch('/api/' + name, {method: 'POST', body: JSON.stringify(args)});
  if (!r.ok) throw new Error(await r.text());
  return r.json();
}})};
</script>";

pub fn serve(port: u16) -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    println!("Set-o-meter preview on http://127.0.0.1:{port}/ (demo library)");
    run(listener)
}

fn run(listener: TcpListener) -> io::Result<()> {
    let api = Arc::new(Api::new(true, None, Box::new(NoShell)));
    for stream in listener.incoming() {
        let api = api.clone();
        let stream = stream?;
        std::thread::spawn(move || {
            let _ = handle(&api, stream); // a browser that hangs up mid-answer is no error of ours
        });
    }
    Ok(())
}

struct Request {
    method: String,
    path: String,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> io::Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, path) = (
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("/").to_string(),
    );
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Request { method, path, body })
}

fn handle(api: &Api, mut stream: TcpStream) -> io::Result<()> {
    let request = read_request(&stream)?;
    let (code, kind, body) = answer(api, &request);
    let reason = match code {
        200 => "OK",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    write!(
        stream,
        "HTTP/1.0 {code} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)
}

fn answer(api: &Api, request: &Request) -> (u16, &'static str, Vec<u8>) {
    let path = request.path.split('?').next().unwrap_or("/");
    if request.method == "POST" {
        let name = path.strip_prefix("/api/").unwrap_or(path);
        if NOT_IN_PREVIEW.contains(&name) {
            return (404, "text/plain", b"not in the preview".to_vec());
        }
        let args: Vec<serde_json::Value> = match serde_json::from_slice(&request.body) {
            _ if request.body.is_empty() => vec![],
            Ok(args) => args,
            Err(e) => return (500, "text/plain", e.to_string().into_bytes()),
        };
        return match dispatch(api, name, &args) {
            Ok(value) => (200, "application/json", value.to_string().into_bytes()),
            Err(e) => (500, "text/plain", e.into_bytes()),
        };
    }
    if path == "/" || path == "/index.html" {
        let html = std::fs::read_to_string(Path::new(UI).join("index.html")).unwrap_or_default();
        let html = html.replace("<script src=\"app.js\">", &format!("{SHIM}<script src=\"app.js\">"));
        return (200, "text/html; charset=utf-8", html.into_bytes());
    }
    match static_file(path) {
        Some((file, kind)) => match std::fs::read(file) {
            Ok(bytes) => (200, kind, bytes),
            Err(_) => (404, "text/plain", b"not found".to_vec()),
        },
        None => (404, "text/plain", b"not found".to_vec()),
    }
}

/// A file of the page, never one outside its folder.
fn static_file(path: &str) -> Option<(PathBuf, &'static str)> {
    let relative = Path::new(path.trim_start_matches('/'));
    if !relative.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let kind = match relative.extension()?.to_str()? {
        "js" => "text/javascript",
        "css" => "text/css",
        "woff2" => "font/woff2",
        "txt" => "text/plain",
        "html" => "text/html",
        _ => "application/octet-stream",
    };
    Some((Path::new(UI).join(relative), kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(port: u16, raw: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).unwrap();
        out
    }

    fn post(port: u16, method: &str, body: &str) -> String {
        request(
            port,
            &format!(
                "POST /api/{method} HTTP/1.1\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
    }

    #[test]
    fn serves_the_page_with_the_shim_and_answers_the_api() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || run(listener));
        let page = request(port, "GET /?force=stale HTTP/1.1\r\n\r\n");
        assert!(page.starts_with("HTTP/1.0 200") && page.contains("window.pywebview = {api"));
        assert!(request(port, "GET /app.css HTTP/1.1\r\n\r\n").contains("Content-Type: text/css"));
        assert!(request(port, "GET /../Cargo.toml HTTP/1.1\r\n\r\n").starts_with("HTTP/1.0 404"));
        assert!(post(port, "read_playlist", r#"["1"]"#).contains(r#""defaultCut":12"#));
        assert!(post(port, "start", "").starts_with("HTTP/1.0 200"));
        assert!(post(port, "choose_file", r#"["rekordbox"]"#).starts_with("HTTP/1.0 404"));
        assert!(post(port, "open_releases", "[]").starts_with("HTTP/1.0 404"));
        assert!(post(port, "nope", "[]").starts_with("HTTP/1.0 500"));
    }
}
