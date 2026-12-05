//! A model that starts its answer and never ends it, for a run caught in
//! the middle of an answer: one that stops after its first words, or one
//! that goes on saying them.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};

use serde_json::json;

/// An OpenAI-compatible model on a local socket: each request gets the
/// answer's first words, then the connection is held open.
pub(crate) struct Stalled {
    url: String,
}

impl Stalled {
    /// A model whose every answer is `text` and then nothing more.
    pub(crate) fn new(text: &str) -> Self {
        Self::saying(text, None)
    }

    /// A model whose every answer is `text`, then `text` again each
    /// `every`, until haest hangs up: a turn whose answer streams on.
    pub(crate) fn chatty(text: &str, every: Duration) -> Self {
        Self::saying(text, Some(every))
    }

    fn saying(text: &str, every: Option<Duration>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let chunk = json!({"id": "c", "object": "chat.completion.chunk", "created": 0, "model": "m",
                           "choices": [{"index": 0, "delta": {"content": text}, "finish_reason": null}]});
        let event = format!("data: {chunk}\n\n");
        let piece = format!("{:x}\r\n{event}\r\n", event.len());
        std::thread::spawn(move || {
            // Each answer stays open as long as the test runs.
            let mut open = Vec::new();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                read_request(&mut stream);
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
                let _ = write!(stream, "{head}{piece}");
                let _ = stream.flush();
                let Some(every) = every else {
                    open.push(stream);
                    continue;
                };
                let piece = piece.clone();
                std::thread::spawn(move || {
                    while stream.write_all(piece.as_bytes()).is_ok() {
                        std::thread::sleep(every);
                    }
                });
            }
        });
        Self { url }
    }

    /// Its base URL.
    pub(crate) fn url(&self) -> String {
        self.url.clone()
    }
}

/// One request read off `stream`: its head, and the body its
/// `content-length` says.
fn read_request(stream: &mut TcpStream) {
    let mut reader = BufReader::new(stream);
    let (mut line, mut length) = (String::new(), 0);
    while reader.read_line(&mut line).is_ok_and(|n| n > 0) && line != "\r\n" {
        let lower = line.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        line.clear();
    }
    let _ = std::io::copy(&mut reader.take(length), &mut std::io::sink());
}
