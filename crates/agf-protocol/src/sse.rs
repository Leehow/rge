//! Incremental AGF event-stream decoding. Only a blank line dispatches an event.
use super::Envelope;
use anyhow::{Result, ensure};

pub struct Event {
    pub message: Envelope,
    pub data_bytes: usize,
}
pub struct Decoder {
    limit: usize,
    line: Vec<u8>,
    data: String,
    id: String,
    kind: String,
    after_cr: bool,
    first_line: bool,
    activity: bool,
}
impl Decoder {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            line: Vec::new(),
            data: String::new(),
            id: String::new(),
            kind: String::new(),
            after_cr: false,
            first_line: true,
            activity: false,
        }
    }
    /// A complete comment or valid event confirms the connection is still active.
    pub fn take_activity(&mut self) -> bool {
        std::mem::take(&mut self.activity)
    }
    pub fn push(&mut self, byte: u8) -> Result<Option<Event>> {
        if self.after_cr {
            self.after_cr = false;
            if byte == b'\n' {
                return Ok(None);
            }
        }
        if byte != b'\n' && byte != b'\r' {
            ensure!(self.line.len() < self.limit + 8, "SSE line limit exceeded");
            self.line.push(byte);
            return Ok(None);
        }
        self.after_cr = byte == b'\r';
        let mut line = std::str::from_utf8(&self.line)?;
        if self.first_line {
            self.first_line = false;
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        if line.is_empty() {
            self.line.clear();
            let event = if self.data.is_empty() {
                None
            } else {
                self.data.pop();
                ensure!(self.kind == "agf", "expected SSE agf event");
                let message = Envelope::decode(&self.data)?;
                ensure!(
                    self.id == format!("{}:{}", message.epoch, message.seq),
                    "SSE id and envelope disagree"
                );
                Some(Event {
                    message,
                    data_bytes: self.data.len(),
                })
            };
            self.data.clear();
            self.kind.clear();
            self.id.clear();
            self.activity |= event.is_some();
            return Ok(event);
        }
        self.activity |= line.starts_with(':');
        let (field, raw) = line.split_once(':').unwrap_or((line, ""));
        let value = raw.strip_prefix(' ').unwrap_or(raw);
        match field {
            "data" => {
                ensure!(
                    self.data.len() + value.len() <= self.limit,
                    "SSE data limit exceeded"
                );
                self.data.push_str(value);
                self.data.push('\n');
            }
            "id" => {
                ensure!(
                    value.len() <= 160 && !value.contains('\0'),
                    "invalid SSE id"
                );
                self.id.clear();
                self.id.push_str(value);
            }
            "event" => {
                ensure!(value.len() <= 32, "invalid SSE event name");
                self.kind.clear();
                self.kind.push_str(value);
            }
            _ => {}
        }
        self.line.clear();
        Ok(None)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_mixed_newlines_bom_and_truncated_stream() -> Result<()> {
        let data = include_str!("../../../examples/valid/01b-sync-complete.json");
        let mut text = String::from(
            "\u{feff}: 心跳\r\nevent: agf\rid: 2b65442c-2d8d-4d16-9916-2bbac7f10001:2\n",
        );
        for line in data.lines() {
            text.push_str(&format!("data: {line}\r\n"));
        }
        let mut d = Decoder::new(2048);
        for b in text.bytes() {
            assert!(d.push(b)?.is_none());
        }
        assert_eq!(d.push(b'\r')?.unwrap().message.seq, 2);
        Ok(())
    }
    #[test]
    fn real_trace_checks_ids_and_bounds() {
        let s = include_str!("../../../examples/happy-path.sse.txt");
        let read = |text: &str, n| -> Result<usize> {
            let mut d = Decoder::new(n);
            let mut count = 0;
            for b in text.bytes() {
                count += usize::from(d.push(b)?.is_some());
            }
            Ok(count)
        };
        assert_eq!(read(s, 8192).unwrap(), 7);
        assert!(read(s, 120).is_err());
        assert!(read(&s.replacen("10001:1", "10001:9", 1), 8192).is_err());
    }
}
