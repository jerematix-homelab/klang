//! Tests only: a small HTTP server on 127.0.0.1 that answers each request
//! with whatever the test's handler says (binary bodies and headers too).

use std::io::{Read, Write};
use std::sync::Arc;

/// A request as the handler sees it: "GET /rest/getCoverArt.view?…" and its headers.
pub struct Request {
    pub line: String,
    pub head: String,
}

impl Request {
    /// The value of a query parameter in the request line.
    pub fn query(&self, key: &str) -> Option<String> {
        let target = self.line.split_whitespace().nth(1)?;
        let query = target.split_once('?')?.1;
        query.split('&').find_map(|pair| {
            let (name, value) = pair.split_once('=')?;
            (name == key).then(|| value.to_owned())
        })
    }

    pub fn path(&self) -> &str {
        let target = self.line.split_whitespace().nth(1).unwrap_or("");
        target.split('?').next().unwrap_or("")
    }

    /// A header's value (name in any case).
    pub fn header(&self, name: &str) -> Option<String> {
        let wanted = format!("{}:", name.to_lowercase());
        self.head.lines().find_map(|line| line.to_lowercase().starts_with(&wanted).then(|| line[wanted.len()..].trim().to_owned()))
    }
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self { status, headers: Vec::new(), body: body.into() }
    }

    pub fn json(body: &str) -> Self {
        Self { status: 200, headers: vec![("Content-Type".into(), "application/json".into())], body: body.as_bytes().to_vec() }
    }

    /// Part of `file` for a "Range: bytes=a-b" request (206), or all of it.
    pub fn ranged(request: &Request, file: &[u8]) -> Self {
        let Some(range) = request.header("range").and_then(|value| value.strip_prefix("bytes=").map(str::to_owned)) else {
            return Self::new(200, file.to_vec());
        };
        let (from, to) = range.split_once('-').unwrap_or((&range, ""));
        let from: usize = from.parse().unwrap_or(0);
        if from >= file.len() {
            return Self::new(416, Vec::new());
        }
        let to: usize = to.parse().map_or(file.len() - 1, |to: usize| to.min(file.len() - 1));
        Self {
            status: 206,
            headers: vec![("Content-Range".into(), format!("bytes {from}-{to}/{}", file.len()))],
            body: file[from..=to].to_vec(),
        }
    }
}

pub type Handler = dyn Fn(&Request) -> Response + Send + Sync;

/// Serve on a free port; the base URL ("http://127.0.0.1:…").
pub fn serve(handler: Arc<Handler>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let handler = handler.clone();
            std::thread::spawn(move || {
                let mut data = Vec::new();
                let mut buffer = [0u8; 4096];
                let head = loop {
                    let count = stream.read(&mut buffer).unwrap_or(0);
                    if count == 0 {
                        return;
                    }
                    data.extend_from_slice(&buffer[..count]);
                    if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        break String::from_utf8_lossy(&data[..end]).to_string();
                    }
                };
                let line = head.lines().next().unwrap_or("").to_owned();
                let response = handler(&Request { line, head });
                let mut out = format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n", response.status, response.body.len());
                for (name, value) in &response.headers {
                    out.push_str(&format!("{name}: {value}\r\n"));
                }
                out.push_str("\r\n");
                let _ = stream.write_all(out.as_bytes());
                let _ = stream.write_all(&response.body);
            });
        }
    });
    format!("http://{address}")
}
