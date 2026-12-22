//! CDP over `--remote-debugging-pipe` (SP7 §7): Chrome reads commands on its fd 3 and writes replies and events on
//! its fd 4, one JSON message per NUL byte. A reader thread routes replies to the waiting call by `id` and sends events
//! to one channel. Sessions are flattened: a command for a page carries the `sessionId` from
//! `Target.attachToTarget {flatten: true}`, and so does every event from that page.

use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::browser::ComError;
use crate::browser::cdp::{self, CdpError, Method};

/// The largest message accepted from Chrome. A screencast frame at 2560×1600 is a few MB of base64; anything near
/// this is a broken stream, and the pipe is closed rather than buffered without end.
pub const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// How long a call waits for its reply.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Cuts Chrome's byte stream into messages at each NUL. A message may arrive across several reads, and one read may
/// hold several messages. JSON text never contains a raw NUL (it is escaped inside strings), so NUL is a safe end.
#[derive(Debug, Default)]
pub struct Splitter {
    buffer: Vec<u8>,
}

/// A message grew past [`MAX_MESSAGE`] before its NUL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

impl Splitter {
    /// Adds the bytes of one read and returns the messages they complete, in order. Empty messages are skipped.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, TooLong> {
        let mut messages = Vec::new();
        for part in bytes.split_inclusive(|byte| *byte == 0) {
            let (body, ended) = match part.split_last() {
                Some((0, body)) => (body, true),
                _ => (part, false),
            };
            self.buffer.extend_from_slice(body);
            if self.buffer.len() > MAX_MESSAGE {
                self.buffer = Vec::new();
                return Err(TooLong);
            }
            if ended && !self.buffer.is_empty() {
                messages.push(std::mem::take(&mut self.buffer));
            }
        }
        Ok(messages)
    }
}

/// An event from Chrome. `session_id` names the attached page it came from; browser-wide events have none.
#[derive(Debug, Clone, PartialEq)]
pub struct PipeEvent {
    pub method: String,
    pub params: Value,
    pub session_id: Option<String>,
}

/// One message from Chrome.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// The answer to the command with this `id`: its `result`, or the text of its `error`.
    Reply {
        id: u64,
        result: Result<Value, String>,
    },
    Event(PipeEvent),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMessage {
    id: Option<u64>,
    result: Option<Value>,
    error: Option<RawError>,
    method: Option<String>,
    params: Option<Value>,
    session_id: Option<String>,
}

#[derive(Deserialize)]
struct RawError {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    message: String,
}

/// Reads one message. A reply has an `id`; an event has a `method` and no `id`.
pub fn parse(bytes: &[u8]) -> Result<Incoming, String> {
    let raw: RawMessage =
        serde_json::from_slice(bytes).map_err(|error| format!("bad CDP message: {error}"))?;
    match (raw.id, raw.method) {
        (Some(id), _) => {
            let result = match (raw.error, raw.result) {
                (Some(error), _) => Err(format!("{} ({})", error.message, error.code)),
                (None, result) => Ok(result.unwrap_or_else(empty_object)),
            };
            Ok(Incoming::Reply { id, result })
        }
        (None, Some(method)) => Ok(Incoming::Event(PipeEvent {
            method,
            params: raw.params.unwrap_or_else(empty_object),
            session_id: raw.session_id,
        })),
        (None, None) => Err("CDP message with neither id nor method".into()),
    }
}

fn empty_object() -> Value {
    Value::Object(serde_json::Map::new())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a, P: Serialize> {
    id: u64,
    method: &'a str,
    params: &'a P,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<&'a str>,
}

/// One command as it goes on the pipe, without the closing NUL. The buffer is wiped when it drops: a command may carry
/// a secret (a login being filled), as on Windows (`cdp::encode`).
pub fn encode_request<P: Serialize>(
    id: u64,
    method: &str,
    params: &P,
    session: Option<&str>,
) -> Result<zeroize::Zeroizing<Vec<u8>>, serde_json::Error> {
    cdp::encode(&Request {
        id,
        method,
        params,
        session_id: session,
    })
}

type Waiting = HashMap<u64, Sender<Result<Value, CdpError>>>;

/// The calls waiting for a reply, and whether the pipe has closed. One lock for both, so a call never starts waiting
/// after the reader has failed everything that was waiting.
#[derive(Default)]
struct Pending {
    waiting: Waiting,
    closed: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn failed(message: impl Into<String>) -> CdpError {
    CdpError::Call(ComError(message.into()))
}

/// The pipe to one Chrome. Calls may come from any thread. Dropping it closes Chrome's fd 3, and Chrome then exits
/// (SP7 §5: all its processes within 3 s).
pub struct Pipe {
    to_chrome: Mutex<File>,
    next_id: AtomicU64,
    pending: Arc<Mutex<Pending>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attached {
    session_id: String,
}

impl Pipe {
    /// Starts the reader thread on `from_chrome` (Chrome's fd 4) and returns the pipe and its events.
    pub fn start(
        to_chrome: File,
        from_chrome: File,
    ) -> std::io::Result<(Pipe, Receiver<PipeEvent>)> {
        let (events_sender, events) = mpsc::channel();
        let pending = Arc::new(Mutex::new(Pending::default()));
        let reader_pending = Arc::clone(&pending);
        std::thread::Builder::new()
            .name("chrome-pipe".into())
            .spawn(move || read_loop(from_chrome, &reader_pending, &events_sender))?;
        let pipe = Pipe {
            to_chrome: Mutex::new(to_chrome),
            next_id: AtomicU64::new(1),
            pending,
        };
        Ok((pipe, events))
    }

    /// Whether Chrome's end has closed.
    pub fn is_closed(&self) -> bool {
        lock(&self.pending).closed.is_some()
    }

    /// Sends `method` (to the page of `session`, or to the browser) and waits up to [`CALL_TIMEOUT`] for the reply.
    pub fn call(
        &self,
        method: &str,
        params: &Value,
        session: Option<&str>,
    ) -> Result<Value, CdpError> {
        self.call_within(method, params, session, CALL_TIMEOUT)
    }

    /// A typed call (`cdp::Method`), as WebView2's `cdp::call` takes.
    pub fn call_typed<M: Method>(
        &self,
        params: &M::Params,
        session: Option<&str>,
    ) -> Result<M::Reply, CdpError> {
        let reply = self.call_within(M::NAME, params, session, CALL_TIMEOUT)?;
        serde_json::from_value(reply)
            .map_err(|error| CdpError::Shape(format!("{}: {error}", M::NAME)))
    }

    /// Attaches to a target with a flattened session and returns its `sessionId`.
    pub fn attach(&self, target_id: &str) -> Result<String, CdpError> {
        let params = serde_json::json!({ "targetId": target_id, "flatten": true });
        let reply = self.call("Target.attachToTarget", &params, None)?;
        serde_json::from_value::<Attached>(reply)
            .map(|attached| attached.session_id)
            .map_err(|error| CdpError::Shape(format!("Target.attachToTarget: {error}")))
    }

    /// [`Pipe::call`] with its own time limit.
    pub fn call_within<P: Serialize>(
        &self,
        method: &str,
        params: &P,
        session: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, CdpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let bytes = encode_request(id, method, params, session)
            .map_err(|error| CdpError::Shape(format!("{method}: {error}")))?;
        let (sender, reply) = mpsc::channel();
        {
            let mut pending = lock(&self.pending);
            if let Some(reason) = &pending.closed {
                return Err(failed(reason.clone()));
            }
            pending.waiting.insert(id, sender);
        }
        let written = {
            let mut to_chrome = lock(&self.to_chrome);
            to_chrome
                .write_all(&bytes)
                .and_then(|()| to_chrome.write_all(&[0]))
        };
        if let Err(error) = written {
            lock(&self.pending).waiting.remove(&id);
            return Err(failed(format!("{method}: pipe write failed: {error}")));
        }
        match reply.recv_timeout(timeout) {
            Ok(result) => result,
            Err(_) => {
                lock(&self.pending).waiting.remove(&id);
                Err(failed(format!("{method}: no reply from Chrome")))
            }
        }
    }
}

/// Reads until Chrome closes its end (or sends something unreadable), then fails every call still waiting.
fn read_loop(mut from_chrome: File, pending: &Mutex<Pending>, events: &Sender<PipeEvent>) {
    let mut splitter = Splitter::default();
    let mut chunk = vec![0_u8; 64 * 1024];
    let reason = loop {
        let read = match from_chrome.read(&mut chunk) {
            Ok(0) => break "Chrome closed the pipe".to_string(),
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => break format!("Chrome pipe read failed: {error}"),
        };
        let Some(bytes) = chunk.get(..read) else {
            break "Chrome pipe read past its buffer".to_string();
        };
        let messages = match splitter.push(bytes) {
            Ok(messages) => messages,
            Err(TooLong) => break "Chrome sent a message over the size limit".to_string(),
        };
        for message in messages {
            match parse(&message) {
                Ok(Incoming::Reply { id, result }) => {
                    let waiter = lock(pending).waiting.remove(&id);
                    if let Some(waiter) = waiter {
                        // The caller may have timed out and gone; nothing to do then.
                        let _ = waiter.send(result.map_err(failed));
                    }
                }
                Ok(Incoming::Event(event)) => {
                    // No receiver means nobody listens for events; replies still flow.
                    let _ = events.send(event);
                }
                Err(error) => log::warn!("{error}"),
            }
        }
    };
    let mut pending = lock(pending);
    for (_, waiter) in pending.waiting.drain() {
        let _ = waiter.send(Err(failed(reason.clone())));
    }
    pending.closed = Some(reason);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::BufRead;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    #[test]
    fn splits_messages_across_and_within_reads() {
        let mut splitter = Splitter::default();
        assert_eq!(splitter.push(b"{\"a\":").unwrap(), Vec::<Vec<u8>>::new());
        assert_eq!(
            splitter.push(b"1}\0{\"b\":2}\0{\"c\"").unwrap(),
            vec![b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec()]
        );
        assert_eq!(
            splitter.push(b":3}\0").unwrap(),
            vec![b"{\"c\":3}".to_vec()]
        );
    }

    #[test]
    fn skips_empty_messages() {
        let mut splitter = Splitter::default();
        assert_eq!(splitter.push(b"\0\0{}\0\0").unwrap(), vec![b"{}".to_vec()]);
    }

    #[test]
    fn refuses_a_message_over_the_limit() {
        let mut splitter = Splitter::default();
        let big = vec![b' '; MAX_MESSAGE];
        assert_eq!(splitter.push(&big).unwrap(), Vec::<Vec<u8>>::new());
        assert_eq!(splitter.push(b"x"), Err(TooLong));
        // It starts clean after refusing.
        assert_eq!(splitter.push(b"{}\0").unwrap(), vec![b"{}".to_vec()]);
    }

    #[test]
    fn a_request_has_no_nul_even_with_one_in_its_text() {
        let params = json!({ "expression": "'a\u{0}b'" });
        let bytes = encode_request(7, "Runtime.evaluate", &params, Some("S1")).unwrap();
        assert!(!bytes.contains(&0));
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value,
            json!({ "id": 7, "method": "Runtime.evaluate", "params": params, "sessionId": "S1" })
        );
    }

    #[test]
    fn a_browser_request_has_no_session() {
        let bytes = encode_request(1, "Browser.getVersion", &json!({}), None).unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            value,
            json!({ "id": 1, "method": "Browser.getVersion", "params": {} })
        );
    }

    #[test]
    fn parses_replies_errors_and_events() {
        assert_eq!(
            parse(br#"{"id":3,"result":{"product":"Chrome/140"}}"#).unwrap(),
            Incoming::Reply {
                id: 3,
                result: Ok(json!({ "product": "Chrome/140" }))
            }
        );
        assert_eq!(
            parse(br#"{"id":4,"error":{"code":-32601,"message":"'X' wasn't found"}}"#).unwrap(),
            Incoming::Reply {
                id: 4,
                result: Err("'X' wasn't found (-32601)".into())
            }
        );
        assert_eq!(
            parse(br#"{"id":5}"#).unwrap(),
            Incoming::Reply {
                id: 5,
                result: Ok(json!({}))
            }
        );
        assert_eq!(
            parse(br#"{"method":"Page.loadEventFired","params":{"timestamp":1},"sessionId":"S"}"#)
                .unwrap(),
            Incoming::Event(PipeEvent {
                method: "Page.loadEventFired".into(),
                params: json!({ "timestamp": 1 }),
                session_id: Some("S".into()),
            })
        );
        assert!(parse(br#"{"params":{}}"#).is_err());
        assert!(parse(b"not json").is_err());
    }

    fn file(stream: UnixStream) -> File {
        File::from(OwnedFd::from(stream))
    }

    /// A pretend Chrome on the other end of two socket pairs: it answers each command with its own method name, after
    /// sending one event for the command's session.
    #[test]
    fn calls_get_their_replies_and_events_arrive() {
        let (ours_out, chrome_in) = UnixStream::pair().unwrap();
        let (chrome_out, ours_in) = UnixStream::pair().unwrap();
        let (pipe, events) = Pipe::start(file(ours_out), file(ours_in)).unwrap();
        let chrome = std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(chrome_in);
            let mut writer = chrome_out;
            loop {
                let mut message = Vec::new();
                if reader.read_until(0, &mut message).unwrap() == 0 {
                    return;
                }
                message.pop();
                let request: Value = serde_json::from_slice(&message).unwrap();
                let event = json!({ "method": "Test.seen", "params": {}, "sessionId": request["sessionId"] });
                let reply =
                    json!({ "id": request["id"], "result": { "method": request["method"] } });
                // Split the reply over two writes to exercise the reader.
                let mut bytes = serde_json::to_vec(&event).unwrap();
                bytes.push(0);
                bytes.extend(serde_json::to_vec(&reply).unwrap());
                let (first, second) = bytes.split_at(bytes.len() / 2);
                writer.write_all(first).unwrap();
                writer.flush().unwrap();
                writer.write_all(second).unwrap();
                writer.write_all(&[0]).unwrap();
            }
        });

        let reply = pipe.call("Page.enable", &json!({}), Some("S1")).unwrap();
        assert_eq!(reply, json!({ "method": "Page.enable" }));
        let event = events.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(event.method, "Test.seen");
        assert_eq!(event.session_id.as_deref(), Some("S1"));

        let reply = pipe.call("Browser.getVersion", &json!({}), None).unwrap();
        assert_eq!(reply, json!({ "method": "Browser.getVersion" }));

        drop(pipe);
        chrome.join().unwrap();
    }

    #[test]
    fn a_closed_pipe_fails_waiting_and_later_calls() {
        let (ours_out, chrome_in) = UnixStream::pair().unwrap();
        let (chrome_out, ours_in) = UnixStream::pair().unwrap();
        let (pipe, _events) = Pipe::start(file(ours_out), file(ours_in)).unwrap();
        let chrome = std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(chrome_in);
            let mut message = Vec::new();
            reader.read_until(0, &mut message).unwrap();
            // Chrome exits without answering.
            drop(chrome_out);
        });
        let error = pipe.call("Browser.close", &json!({}), None).unwrap_err();
        assert_eq!(error, failed("Chrome closed the pipe"));
        chrome.join().unwrap();
        assert!(pipe.is_closed());
        assert_eq!(
            pipe.call("Browser.getVersion", &json!({}), None)
                .unwrap_err(),
            failed("Chrome closed the pipe")
        );
    }
}
