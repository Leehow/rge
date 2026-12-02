//! Stop the old stream as soon as either backlog bound is reached. A pending
//! event owns its byte reservation until the replica has processed that event.
use super::StreamEnd;
use agf_protocol::sse::{Decoder, Event};
use anyhow::{Context, Result};
use reqwest::Response;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    task::JoinSet,
    time::Instant,
};

const EVENTS: usize = 256;
const BYTES: usize = 16 * 1024 * 1024;

pub(super) struct Pending {
    pub event: Event,
    pub received: std::time::Instant,
    _bytes: OwnedSemaphorePermit,
}
pub(super) struct Inbound {
    pub events: mpsc::Receiver<Pending>,
    overflow: Arc<OnceLock<String>>,
    reader: JoinSet<Result<StreamEnd>>,
}
impl Inbound {
    pub fn open(mut response: Response, message_limit: usize, idle: Duration) -> Self {
        let (tx, events) = mpsc::channel(EVENTS);
        let budget = Arc::new(Semaphore::new(BYTES));
        let overflow = Arc::new(OnceLock::new());
        let issue = overflow.clone();
        let mut reader = JoinSet::new();
        reader.spawn(async move {
            let mut decoder = Decoder::new(message_limit);
            let mut deadline = Instant::now() + idle;
            loop {
                let chunk = match tokio::time::timeout_at(deadline, response.chunk()).await {
                    Ok(Ok(Some(chunk))) => chunk,
                    Ok(Ok(None)) => return Ok(StreamEnd::Lost("事件流已断开".into())),
                    Ok(Err(error)) => return Ok(StreamEnd::Lost(error.to_string())),
                    Err(_) => return Ok(StreamEnd::Lost("事件流心跳超时".into())),
                };
                for byte in chunk {
                    let Some(event) = decoder.push(byte)? else { continue };
                    let received = std::time::Instant::now();
                    let bytes = u32::try_from(event.data_bytes).context("event size overflow")?;
                    let overload = || {
                        let messages = EVENTS - tx.capacity();
                        let reserved = BYTES - budget.available_permits();
                        let note = format!("INBOUND_QUEUE_LIMIT: {messages} queued events, {reserved} reserved bytes, {bytes} incoming bytes");
                        let _ = issue.set(note.clone());
                        StreamEnd::Snapshot(note)
                    };
                    let Ok(permit) = Arc::clone(&budget).try_acquire_many_owned(bytes) else {
                        return Ok(overload());
                    };
                    match tx.try_send(Pending { event, received, _bytes: permit }) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Closed(_)) => return Ok(StreamEnd::Closed),
                        Err(mpsc::error::TrySendError::Full(pending)) => {
                            drop(pending);
                            return Ok(overload());
                        }
                    }
                }
                if decoder.take_activity() { deadline = Instant::now() + idle; }
            }
        });
        Self {
            events,
            overflow,
            reader,
        }
    }
    pub fn overload(&self) -> Option<StreamEnd> {
        self.overflow.get().map(|s| StreamEnd::Snapshot(s.clone()))
    }
    pub async fn finished(&mut self) -> Result<StreamEnd> {
        self.reader
            .join_next()
            .await
            .context("missing stream reader")??
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };
    #[tokio::test]
    async fn real_stream_stops_at_message_or_decoded_byte_budget() -> Result<()> {
        for padding in [0, 2 * 1024 * 1024] {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            let url = format!("http://{}", listener.local_addr()?);
            let host = std::thread::spawn(move || -> Result<()> {
                let (mut socket, _) = listener.accept()?;
                for line in BufReader::new(&socket).lines() {
                    if line?.is_empty() {
                        break;
                    }
                }
                socket.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: text/event-stream\r\n\r\n")?;
                let mut notice: Value = serde_json::from_str(include_str!(
                    "../../../../examples/valid/01b-sync-complete.json"
                ))?;
                let spaces = " ".repeat(padding);
                for seq in 1..=EVENTS + 1 {
                    notice["seq"] = seq.into();
                    let event = format!(
                        "id: {}:{seq}\nevent: agf\ndata: {notice}{spaces}\n\n",
                        notice["epoch"].as_str().unwrap()
                    );
                    if socket.write_all(event.as_bytes()).is_err() {
                        break;
                    }
                }
                Ok(())
            });
            let response = reqwest::Client::builder()
                .no_proxy()
                .build()?
                .get(url)
                .send()
                .await?;
            let mut stream = Inbound::open(response, 8 * 1024 * 1024, Duration::from_secs(20));
            // A gated consumer models a stalled replica at the production limits.
            let end = tokio::time::timeout(Duration::from_secs(30), stream.finished()).await??;
            assert!(
                matches!(end,StreamEnd::Snapshot(ref why) if why.contains("INBOUND_QUEUE_LIMIT"))
            );
            let mut count = 0;
            let mut total = 0;
            while let Ok(p) = stream.events.try_recv() {
                count += 1;
                total += p.event.data_bytes;
            }
            assert!(total <= BYTES && count <= EVENTS);
            if padding == 0 {
                assert_eq!(count, EVENTS);
            } else {
                assert!(total > BYTES - padding && count < EVENTS);
            }
            eprintln!(
                "bounded SSE backlog: {count} messages, {total} bytes, resynchronization requested"
            );
            host.join().expect("stream fixture panicked")?;
        }
        Ok(())
    }
}
