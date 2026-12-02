use agf_protocol::wire::{self, Session};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, RequestBuilder, Response, StatusCode, Url, header};
use serde_json::Value;
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Http {
    client: Client,
    base: Url,
}
impl Http {
    pub fn new(base: &str, token: &str) -> Result<Self> {
        let base = Url::parse(base)?;
        ensure!(
            matches!(base.scheme(), "http" | "https")
                && base.host().is_some()
                && base.username().is_empty()
                && base.password().is_none()
                && base.query().is_none()
                && base.fragment().is_none(),
            "expected HTTP(S) backend URL without credentials, query or fragment"
        );
        let loopback = base.host_str().is_some_and(|h| {
            h == "localhost"
                || h.trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
        ensure!(
            base.scheme() == "https" || loopback,
            "remote backends require HTTPS"
        );
        ensure!(!token.is_empty(), "AGF_BACKEND_TOKEN is empty");
        let mut authorization = header::HeaderValue::from_str(&format!("Bearer {token}"))
            .context("invalid authorization header")?;
        authorization.set_sensitive(true);
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, authorization);
        let mut builder = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .default_headers(headers);
        if loopback {
            builder = builder.no_proxy();
        }
        Ok(Self {
            client: builder.build()?,
            base,
        })
    }
    fn url(&self, parts: &[&str]) -> Url {
        let mut u = self.base.clone();
        u.path_segments_mut()
            .expect("HTTP base")
            .pop_if_empty()
            .extend(["v0", "sessions"])
            .extend(parts.iter().copied());
        u
    }
    pub async fn handshake(&self, offer: &Value) -> Result<Session> {
        let mut delays = [200, 500, 1000, 2000].into_iter();
        loop {
            match request_json(self.client.post(self.url(&[])).json(offer)).await {
                Ok(value) => return Session::accept(value, offer),
                Err(err) => {
                    // Only retry failure to establish a connection. If a POST
                    // reached the server, its outcome may already exist there.
                    if err
                        .downcast_ref::<reqwest::Error>()
                        .is_some_and(|e| e.is_connect())
                        && let Some(ms) = delays.next()
                    {
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
    }
    pub async fn stream(
        &self,
        session: &Session,
        cursor: Option<String>,
        force: bool,
    ) -> Result<Response> {
        let mut u = self.url(&[&session.session_id, "events"]);
        if force {
            u.query_pairs_mut().append_pair("mode", "snapshot");
        }
        let mut request = self
            .client
            .get(u)
            .header(header::ACCEPT, "text/event-stream");
        if !force && let Some(id) = cursor {
            request = request.header("Last-Event-ID", id);
        }
        Ok(tokio::time::timeout(Duration::from_secs(10), request.send()).await??)
    }
    pub async fn submit(&self, s: &Session, id: &str, document: Value) -> Result<Value> {
        let response = request_json(
            self.client
                .post(self.url(&[&s.session_id, "commands"]))
                .json(&document),
        )
        .await?;
        ensure!(
            response["type"] == "command.receipt"
                && response["command_id"] == id
                && response["session_id"] == s.session_id,
            "invalid command receipt"
        );
        Ok(response)
    }
    pub async fn query(&self, s: &Session, id: &str) -> Result<Value> {
        let value =
            request_json(self.client.get(self.url(&[&s.session_id, "commands", id]))).await?;
        ensure!(
            value["type"] == "command.status"
                && value["session_id"] == s.session_id
                && value["command_id"] == id,
            "invalid command status"
        );
        if value["status"] == "terminal" {
            ensure!(value["result"]["command_id"] == id, "mismatched result id");
        }
        Ok(value)
    }
}
pub(super) fn id() -> String {
    Uuid::new_v4().to_string()
}
async fn request_json(request: RequestBuilder) -> Result<Value> {
    let mut response = request.timeout(Duration::from_secs(10)).send().await?;
    let code = response.status();
    let mut buf = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            buf.len() + chunk.len() <= 256 * 1024,
            "oversized JSON response"
        );
        buf.extend_from_slice(&chunk);
    }
    ensure!(code.is_success(), "backend HTTP {}", code.as_u16());
    let value: Value = serde_json::from_slice(&buf)?;
    wire::validate(&value)?;
    Ok(value)
}
pub(super) fn fatal_http(status: StatusCode) -> bool {
    status.is_client_error() && status != StatusCode::TOO_MANY_REQUESTS
}
