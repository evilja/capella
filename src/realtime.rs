//! Binding-friendly real-time transports used by AnimeciX and OpenAnime.
//!
//! This module implements the portions of RFC 6455, Engine.IO 4/Socket.IO,
//! and Server-Sent Events needed by the documented production clients.  A
//! connection is cloneable, has an async event queue, and is therefore usable
//! directly from Rust as well as through Capella's Node and C adapters.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::{Mutex, mpsc};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        http::{HeaderName, HeaderValue},
    },
};

/// Errors produced by a live connection.
#[derive(Debug, Error)]
pub enum Error {
    #[error("real-time transport failed: {0}")]
    WebSocket(#[source] Box<tokio_tungstenite::tungstenite::Error>),

    #[error("real-time HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("real-time endpoint returned HTTP {status}: {message}")]
    Status { status: StatusCode, message: String },

    #[error("invalid real-time request: {0}")]
    InvalidInput(String),

    #[error("real-time protocol error: {0}")]
    Protocol(String),

    #[error("real-time connection is closed")]
    Closed,
}

impl From<tokio_tungstenite::tungstenite::Error> for Error {
    fn from(error: tokio_tungstenite::tungstenite::Error) -> Self {
        Self::WebSocket(Box::new(error))
    }
}

/// Transport represented by a [`Connection`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Transport {
    WebSocket,
    SocketIo,
    Sse,
}

/// One event received from a real-time service.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub transport: Transport,
    /// Socket.IO or SSE event name. Raw WebSocket JSON has no event name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    /// JSON value, text string, or `{ "base64": "..." }` for binary frames.
    pub data: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl Event {
    fn protocol_error(transport: Transport, message: impl Into<String>) -> Self {
        Self {
            transport,
            event: Some("error".to_owned()),
            data: Value::String(message.into()),
            id: None,
        }
    }
}

enum Command {
    Text(String),
    Binary(Vec<u8>),
    Close,
}

struct Inner {
    transport: Transport,
    outgoing: mpsc::Sender<Command>,
    incoming: Mutex<mpsc::Receiver<Event>>,
}

/// Cloneable asynchronous real-time connection.
#[derive(Clone)]
pub struct Connection {
    inner: Arc<Inner>,
}

impl Connection {
    pub fn transport(&self) -> Transport {
        self.inner.transport
    }

    /// Receive the next event, or `None` after a clean close.
    pub async fn next(&self) -> Option<Event> {
        self.inner.incoming.lock().await.recv().await
    }

    /// Receive one event, returning `None` if the timeout expires or the
    /// connection closes.
    pub async fn next_timeout(&self, timeout: Duration) -> Option<Event> {
        tokio::time::timeout(timeout, self.next())
            .await
            .ok()
            .flatten()
    }

    /// Send a raw text frame. For Socket.IO, prefer [`Self::emit`].
    pub async fn send_text(&self, text: impl Into<String>) -> Result<(), Error> {
        self.inner
            .outgoing
            .send(Command::Text(text.into()))
            .await
            .map_err(|_| Error::Closed)
    }

    /// Send a raw binary WebSocket frame.
    pub async fn send_binary(&self, bytes: Vec<u8>) -> Result<(), Error> {
        if self.inner.transport == Transport::Sse {
            return Err(Error::InvalidInput(
                "SSE connections are receive-only".to_owned(),
            ));
        }
        self.inner
            .outgoing
            .send(Command::Binary(bytes))
            .await
            .map_err(|_| Error::Closed)
    }

    /// Send a JSON value as one raw WebSocket text frame.
    pub async fn send_json(&self, value: &Value) -> Result<(), Error> {
        self.send_text(value.to_string()).await
    }

    /// Emit a Socket.IO event with positional JSON arguments.
    pub async fn emit(&self, event: &str, args: &[Value]) -> Result<(), Error> {
        if self.inner.transport != Transport::SocketIo {
            return Err(Error::InvalidInput(
                "emit is only valid for Socket.IO connections".to_owned(),
            ));
        }
        if event.trim().is_empty() {
            return Err(Error::InvalidInput(
                "Socket.IO event name cannot be empty".to_owned(),
            ));
        }
        let mut packet = Vec::with_capacity(args.len() + 1);
        packet.push(Value::String(event.to_owned()));
        packet.extend_from_slice(args);
        self.send_text(format!("42{}", Value::Array(packet))).await
    }

    /// Ask the background transport task to close cleanly.
    pub async fn close(&self) -> Result<(), Error> {
        self.inner
            .outgoing
            .send(Command::Close)
            .await
            .map_err(|_| Error::Closed)
    }

    /// Connect a raw RFC 6455 WebSocket.
    pub async fn websocket(url: &str, headers: &BTreeMap<String, String>) -> Result<Self, Error> {
        let request = websocket_request(url, headers)?;
        let (socket, _) = connect_async(request).await?;
        Ok(spawn_websocket(socket, Transport::WebSocket))
    }

    /// Connect the root Socket.IO namespace using Engine.IO 4 WebSocket
    /// transport. `base_url` may be an HTTPS origin or a full Socket.IO URL.
    pub async fn socket_io(
        base_url: &str,
        headers: &BTreeMap<String, String>,
    ) -> Result<Self, Error> {
        let url = socket_io_url(base_url)?;
        let request = websocket_request(&url, headers)?;
        let (mut socket, _) = connect_async(request).await?;

        let mut namespace_requested = false;
        loop {
            let message = tokio::time::timeout(Duration::from_secs(20), socket.next())
                .await
                .map_err(|_| Error::Protocol("Socket.IO handshake timed out".to_owned()))?
                .ok_or_else(|| Error::Protocol("Socket.IO closed during handshake".to_owned()))??;
            match message {
                Message::Text(text) => {
                    for packet in text.split('\u{1e}') {
                        if packet.starts_with('0') && !namespace_requested {
                            socket.send(Message::Text("40".to_owned())).await?;
                            namespace_requested = true;
                        } else if packet == "2" {
                            socket.send(Message::Text("3".to_owned())).await?;
                        } else if packet.starts_with("40") {
                            return Ok(spawn_websocket(socket, Transport::SocketIo));
                        } else if let Some(error) = packet.strip_prefix("44") {
                            return Err(Error::Protocol(format!(
                                "Socket.IO namespace rejected connection: {error}"
                            )));
                        }
                    }
                }
                Message::Ping(value) => socket.send(Message::Pong(value)).await?,
                Message::Close(frame) => {
                    return Err(Error::Protocol(format!(
                        "Socket.IO closed during handshake: {frame:?}"
                    )));
                }
                _ => {}
            }
        }
    }

    /// Convert a successful `text/event-stream` response into an SSE event
    /// queue. Service clients use this after adding their private auth headers.
    pub async fn sse(response: reqwest::Response) -> Result<Self, Error> {
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            return Err(Error::Status {
                status,
                message: compact(&text),
            });
        }
        let (outgoing_tx, mut outgoing_rx) = mpsc::channel(8);
        let (incoming_tx, incoming_rx) = mpsc::channel(64);
        let mut stream = response.bytes_stream();
        tokio::spawn(async move {
            let mut buffer = Vec::<u8>::new();
            let mut event_name = None;
            let mut event_id = None;
            let mut data = Vec::<String>::new();
            loop {
                tokio::select! {
                    command = outgoing_rx.recv() => {
                        if command.is_none() || matches!(command, Some(Command::Close)) {
                            break;
                        }
                    }
                    chunk = stream.next() => {
                        let Some(chunk) = chunk else {
                            if !buffer.is_empty() {
                                let line = String::from_utf8_lossy(&buffer).trim_end_matches('\r').to_owned();
                                if !line.is_empty() {
                                    data.push(line);
                                }
                            }
                            dispatch_sse(&incoming_tx, &mut event_name, &mut event_id, &mut data).await;
                            break;
                        };
                        match chunk {
                            Ok(chunk) => {
                                buffer.extend_from_slice(&chunk);
                                while let Some(index) = buffer.iter().position(|byte| *byte == b'\n') {
                                    let mut line = buffer.drain(..=index).collect::<Vec<_>>();
                                    if line.last() == Some(&b'\n') { line.pop(); }
                                    if line.last() == Some(&b'\r') { line.pop(); }
                                    let line = String::from_utf8_lossy(&line);
                                    if line.is_empty() {
                                        dispatch_sse(&incoming_tx, &mut event_name, &mut event_id, &mut data).await;
                                    } else if !line.starts_with(':') {
                                        if let Some((field, value)) = line.split_once(':') {
                                            let value = value.strip_prefix(' ').unwrap_or(value);
                                            match field {
                                                "event" => event_name = Some(value.to_owned()),
                                                "id" => event_id = Some(value.to_owned()),
                                                "data" => data.push(value.to_owned()),
                                                _ => {}
                                            }
                                        } else {
                                            // A few production streams use newline-delimited JSON
                                            // while retaining the same fetch streaming contract.
                                            data.push(line.into_owned());
                                            dispatch_sse(&incoming_tx, &mut event_name, &mut event_id, &mut data).await;
                                        }
                                    }
                                }
                            }
                            Err(error) => {
                                let _ = incoming_tx.send(Event::protocol_error(Transport::Sse, error.to_string())).await;
                                break;
                            }
                        }
                    }
                }
            }
        });
        Ok(Self {
            inner: Arc::new(Inner {
                transport: Transport::Sse,
                outgoing: outgoing_tx,
                incoming: Mutex::new(incoming_rx),
            }),
        })
    }
}

fn spawn_websocket<S>(
    socket: tokio_tungstenite::WebSocketStream<S>,
    transport: Transport,
) -> Connection
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sink, mut stream) = socket.split();
    let (outgoing_tx, mut outgoing_rx) = mpsc::channel(32);
    let (incoming_tx, incoming_rx) = mpsc::channel(128);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                command = outgoing_rx.recv() => {
                    match command {
                        Some(Command::Text(text)) => {
                            if let Err(error) = sink.send(Message::Text(text)).await {
                                let _ = incoming_tx.send(Event::protocol_error(transport, error.to_string())).await;
                                break;
                            }
                        }
                        Some(Command::Binary(bytes)) => {
                            if let Err(error) = sink.send(Message::Binary(bytes)).await {
                                let _ = incoming_tx.send(Event::protocol_error(transport, error.to_string())).await;
                                break;
                            }
                        }
                        Some(Command::Close) | None => {
                            let _ = sink.send(Message::Close(None)).await;
                            break;
                        }
                    }
                }
                message = stream.next() => {
                    let Some(message) = message else { break; };
                    match message {
                        Ok(Message::Text(text)) if transport == Transport::SocketIo => {
                            for packet in text.split('\u{1e}') {
                                if packet == "2" {
                                    if sink.send(Message::Text("3".to_owned())).await.is_err() {
                                        break;
                                    }
                                    continue;
                                }
                                if let Some(event) = parse_socket_io_packet(packet)
                                    && incoming_tx.send(event).await.is_err()
                                {
                                    break;
                                }
                            }
                        }
                        Ok(Message::Text(text)) => {
                            let data = serde_json::from_str(&text).unwrap_or(Value::String(text));
                            if incoming_tx.send(Event { transport, event: None, data, id: None }).await.is_err() { break; }
                        }
                        Ok(Message::Binary(bytes)) => {
                            let event = Event {
                                transport,
                                event: None,
                                data: json!({ "base64": STANDARD.encode(bytes) }),
                                id: None,
                            };
                            if incoming_tx.send(event).await.is_err() { break; }
                        }
                        Ok(Message::Ping(bytes)) => {
                            if sink.send(Message::Pong(bytes)).await.is_err() { break; }
                        }
                        Ok(Message::Close(frame)) => {
                            let _ = incoming_tx.send(Event {
                                transport,
                                event: Some("close".to_owned()),
                                data: Value::String(format!("{frame:?}")),
                                id: None,
                            }).await;
                            break;
                        }
                        Ok(_) => {}
                        Err(error) => {
                            let _ = incoming_tx.send(Event::protocol_error(transport, error.to_string())).await;
                            break;
                        }
                    }
                }
            }
        }
    });
    Connection {
        inner: Arc::new(Inner {
            transport,
            outgoing: outgoing_tx,
            incoming: Mutex::new(incoming_rx),
        }),
    }
}

fn parse_socket_io_packet(packet: &str) -> Option<Event> {
    if let Some(json) = packet.strip_prefix("42") {
        let mut values = serde_json::from_str::<Vec<Value>>(json).ok()?;
        let event = values.first()?.as_str()?.to_owned();
        values.remove(0);
        let data = match values.len() {
            0 => Value::Null,
            1 => values.remove(0),
            _ => Value::Array(values),
        };
        return Some(Event {
            transport: Transport::SocketIo,
            event: Some(event),
            data,
            id: None,
        });
    }
    if packet.starts_with("40") {
        return Some(Event {
            transport: Transport::SocketIo,
            event: Some("connect".to_owned()),
            data: Value::Null,
            id: None,
        });
    }
    if packet.starts_with("41") {
        return Some(Event {
            transport: Transport::SocketIo,
            event: Some("disconnect".to_owned()),
            data: Value::Null,
            id: None,
        });
    }
    packet.strip_prefix("44").map(|error| {
        Event::protocol_error(Transport::SocketIo, format!("Socket.IO error: {error}"))
    })
}

async fn dispatch_sse(
    sender: &mpsc::Sender<Event>,
    event_name: &mut Option<String>,
    event_id: &mut Option<String>,
    data: &mut Vec<String>,
) {
    if data.is_empty() && event_name.is_none() {
        *event_id = None;
        return;
    }
    let text = std::mem::take(data).join("\n");
    let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    let event = Event {
        transport: Transport::Sse,
        event: event_name.take(),
        data: value,
        id: event_id.take(),
    };
    let _ = sender.send(event).await;
}

fn websocket_request(
    url: &str,
    headers: &BTreeMap<String, String>,
) -> Result<tokio_tungstenite::tungstenite::http::Request<()>, Error> {
    let mut request = url
        .into_client_request()
        .map_err(|error| Error::InvalidInput(format!("invalid WebSocket URL: {error}")))?;
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| Error::InvalidInput(format!("invalid header `{name}`: {error}")))?;
        let value = HeaderValue::from_str(value)
            .map_err(|error| Error::InvalidInput(format!("invalid header value: {error}")))?;
        request.headers_mut().insert(name, value);
    }
    Ok(request)
}

fn socket_io_url(base_url: &str) -> Result<String, Error> {
    let mut url = reqwest::Url::parse(base_url)
        .map_err(|error| Error::InvalidInput(format!("invalid Socket.IO URL: {error}")))?;
    match url.scheme() {
        "http" => url.set_scheme("ws").expect("compatible scheme"),
        "https" => url.set_scheme("wss").expect("compatible scheme"),
        "ws" | "wss" => {}
        _ => {
            return Err(Error::InvalidInput(
                "Socket.IO URL must use HTTP(S) or WS(S)".to_owned(),
            ));
        }
    }
    if url.path() == "/" || url.path().is_empty() {
        url.set_path("/socket.io/");
    }
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("EIO", "4");
        query.append_pair("transport", "websocket");
    }
    Ok(url.to_string())
}

fn compact(value: &str) -> String {
    let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if value.is_empty() {
        "empty response".to_owned()
    } else {
        value.chars().take(1_000).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructs_engine_io_four_websocket_url() {
        let url = socket_io_url("https://socket.example").unwrap();
        assert!(url.starts_with("wss://socket.example/socket.io/"));
        assert!(url.contains("EIO=4"));
        assert!(url.contains("transport=websocket"));
    }

    #[test]
    fn parses_socket_io_positional_arguments() {
        let event = parse_socket_io_packet(r#"42["liveMessage",{"id":1},true]"#).unwrap();
        assert_eq!(event.event.as_deref(), Some("liveMessage"));
        assert_eq!(event.data, json!([{"id": 1}, true]));
    }
}
