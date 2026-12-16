//! Client of the engine's Remote API: unary calls over HTTP, streams over one WebSocket, both on the loopback listener.
//!
//! The wire format is the one the app's window uses (`packages/client/connection`, `packages/api/gateway`).
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig};
use uuid::Uuid;

use crate::lang::tr;

/// One item of a stream, or the reason it ended before the caller closed it.
#[derive(Debug)]
pub enum Item {
    Value(Value),
    Failed(String),
}

type Streams = Arc<Mutex<HashMap<String, UnboundedSender<Item>>>>;

#[derive(Clone)]
pub struct Remote {
    base: String,
    cookie: String,
    http: reqwest::Client,
    outgoing: UnboundedSender<String>,
    streams: Streams,
    client_id: String,
}

/// An open stream. Dropping it cancels the stream on the engine.
pub struct Stream {
    id: String,
    items: UnboundedReceiver<Item>,
    outgoing: UnboundedSender<String>,
    streams: Streams,
}

impl Stream {
    /// The next item; `None` once the stream or the connection ended.
    pub async fn next(&mut self) -> Option<Item> {
        self.items.recv().await
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if lock(&self.streams).remove(&self.id).is_some() {
            let _ = self.outgoing.send(json!({ "type": "cancel", "streamId": self.id }).to_string());
        }
    }
}

fn lock(streams: &Streams) -> std::sync::MutexGuard<'_, HashMap<String, UnboundedSender<Item>>> {
    streams.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Remote {
    /// Connects with an engine launch URL. The returned stream carries forwarded engine events: approvals, questions and
    /// session status. Its end means the connection is gone.
    pub async fn connect(url: &str) -> Result<(Remote, Stream)> {
        let (base, query) = url.split_once("/?").context("invalid engine address")?;
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().build()?;
        // The address carries the launch token; an error must not repeat it on screen or in a log.
        let connect = http.get(format!("{base}/connect?{query}&interactions=answer"));
        let reply = connect.send().await.map_err(reqwest::Error::without_url)?;
        if reply.status() != reqwest::StatusCode::FOUND {
            bail!("{} ({})", tr("engine từ chối kết nối", "the engine refused the connection"), reply.status());
        }
        let cookie = reply
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok()?.split(';').next())
            .collect::<Vec<_>>()
            .join("; ");

        let mut request = format!("{}/api/remote.mux", base.replacen("http", "ws", 1)).into_client_request()?;
        request.headers_mut().insert("cookie", cookie.parse()?);
        // A long session's opening snapshot exceeds the library's default frame limits.
        let limits = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
        let (socket, _) = tokio_tungstenite::connect_async_with_config(request, Some(limits), true).await?;
        let (mut sink, mut source) = socket.split();

        let (outgoing, mut pending) = unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(text) = pending.recv().await {
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
            }
        });
        let streams = Streams::default();
        let routes = streams.clone();
        tokio::spawn(async move {
            while let Some(Ok(message)) = source.next().await {
                if let Message::Text(text) = message {
                    route(&routes, &text);
                }
            }
            // Ends every open stream, which is how callers learn that the connection is gone.
            lock(&routes).clear();
        });

        let mut remote = Remote { base: base.into(), cookie, http, outgoing, streams, client_id: String::new() };
        let mut events = remote.open_raw("$events", json!({}));
        let Some(Item::Value(ready)) = events.next().await else {
            bail!("{}", tr("engine đóng kết nối", "the engine closed the connection"))
        };
        remote.client_id = ready["clientId"].as_str().context("unexpected engine reply")?.into();
        Ok((remote, events))
    }

    /// Opens a stream method. `args` maps parameter names to values.
    pub fn open(&self, method: &str, args: Value) -> Stream {
        self.open_raw(method, args)
    }

    fn open_raw(&self, method: &str, args: Value) -> Stream {
        let (sender, items) = unbounded_channel();
        let id = Uuid::new_v4().to_string();
        lock(&self.streams).insert(id.clone(), sender);
        let open = json!({ "type": "open", "streamId": id, "endpoint": method, "payload": { "args": args } });
        let _ = self.outgoing.send(open.to_string());
        Stream { id, items, outgoing: self.outgoing.clone(), streams: self.streams.clone() }
    }

    /// Calls a unary method. `args` maps parameter names to values.
    pub async fn call<T: DeserializeOwned>(&self, method: &str, args: Value) -> Result<T> {
        let id = Uuid::new_v4().to_string();
        let body = json!({ "type": "client-request", "rpcId": id, "method": method, "payload": { "args": args } });
        let reply = self
            .http
            .post(format!("{}/api/{method}", self.base))
            .header("cookie", &self.cookie)
            .timeout(Duration::from_secs(120))
            .json(&body)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)?;
        let mut reply: Value = reply.json().await.map_err(reqwest::Error::without_url)?;
        let result = &mut reply["result"];
        if result["ok"] != true {
            return Err(CallError {
                code: result["error"]["code"].as_str().unwrap_or_default().into(),
                message: result["error"]["message"].as_str().unwrap_or("?").into(),
            }
            .into());
        }
        serde_json::from_value(result["value"].take()).map_err(|error| anyhow!("{method}: {error}"))
    }

    /// Reads one route of the engine's web server as text, such as `/api/session.markdown?sessionId=…`.
    pub async fn text(&self, path: &str) -> Result<String> {
        let reply = self
            .http
            .get(format!("{}{path}", self.base))
            .header("cookie", &self.cookie)
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(reqwest::Error::without_url)?;
        Ok(reply.text().await.map_err(reqwest::Error::without_url)?)
    }

    /// Calls a JSON route outside the Remote API. The status is part of the answer.
    pub async fn route(&self, post: bool, path: &str) -> Result<(u16, Value)> {
        let address = format!("{}{path}", self.base);
        let request = if post { self.http.post(address) } else { self.http.get(address) };
        let reply = request
            .header("cookie", &self.cookie)
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        let status = reply.status().as_u16();
        let body = reply.text().await.map_err(reqwest::Error::without_url)?;
        Ok((status, serde_json::from_str(&body).unwrap_or_default()))
    }

    /// Answers a forwarded approval or question.
    pub async fn answer(&self, event_id: &str, value: Value) -> Result<()> {
        self.resolve(event_id, json!({ "kind": "result", "value": value })).await
    }

    /// Reports that the user dismissed a forwarded request.
    pub async fn dismiss(&self, event_id: &str) -> Result<()> {
        let error = json!({ "name": "Error", "message": "cancelled by the user", "code": "ASK_CANCELLED" });
        self.resolve(event_id, json!({ "kind": "rejected", "error": error })).await
    }

    async fn resolve(&self, event_id: &str, outcome: Value) -> Result<()> {
        let args = json!({ "clientId": self.client_id, "eventId": event_id, "outcome": outcome });
        self.call::<Value>("$events/result", args).await.map(drop)
    }
}

/// A failure the engine reported for one call.
#[derive(Debug)]
pub struct CallError {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for CallError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CallError {}

/// Delivers one mux frame to its stream.
fn route(streams: &Streams, text: &str) {
    let Ok(mut frame) = serde_json::from_str::<Value>(text) else { return };
    let Some(id) = frame["streamId"].as_str().map(str::to_string) else { return };
    let mut streams = lock(streams);
    match frame["type"].as_str() {
        Some("item") => {
            if let Some(stream) = streams.get(&id) {
                let _ = stream.send(Item::Value(frame["value"].take()));
            }
        }
        Some("error") => {
            if let Some(stream) = streams.remove(&id) {
                let _ = stream.send(Item::Failed(frame["error"]["message"].as_str().unwrap_or("?").into()));
            }
        }
        Some("end") => drop(streams.remove(&id)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_connection_does_not_repeat_the_launch_token() {
        // Port 9 (discard) is closed on Windows; nothing answers there.
        let Err(error) = Remote::connect("http://127.0.0.1:9/?token=secret-token").await else { panic!() };
        assert!(!format!("{error:#} {error:?}").contains("secret-token"));
    }
}
