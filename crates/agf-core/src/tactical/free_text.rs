//! Outbound verbatim TRPG free-text interface (`FreeTextSink`) and a local JSONL log
//! implementation (`JsonlFreeTextSink`).
//!
//! Per `AGENTS.md` and `agf-interaction/0.1` §0, free-text input is delivered verbatim without
//! trimming, keyword rewriting, or menu substitution. This module defines only the client-side
//! outbound seam and local logging sink; real backend DTOs and transports belong to a separate
//! ticket after backend confirmation.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};

/// One verbatim player free-text submission with local tactical context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreeTextSubmission {
    /// Monotonic client-side submission id; retries reuse the exact same id.
    pub submission_id: String,
    /// Fixed simulation tick at which the player submitted the text.
    pub tick: u64,
    /// Currently selected party actor ids at submission time.
    pub selected_actor_ids: Vec<String>,
    /// Exact UTF-8 text entered by the player (never trimmed or rewritten).
    pub text: String,
}

/// Outbound sink for verbatim TRPG free-text player submissions.
pub trait FreeTextSink: Send {
    /// Deliver one verbatim submission. Returning `Err` leaves the submission buffered for retry
    /// with the same `submission_id`.
    fn submit(&mut self, submission: &FreeTextSubmission) -> Result<()>;

    /// Flush any buffered writes to the underlying destination.
    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

/// In-memory [`FreeTextSink`] that records every delivered submission in order.
#[derive(Clone, Debug, Default)]
pub struct MemoryFreeTextSink {
    pub submissions: Vec<FreeTextSubmission>,
}

impl FreeTextSink for MemoryFreeTextSink {
    fn submit(&mut self, submission: &FreeTextSubmission) -> Result<()> {
        self.submissions.push(submission.clone());
        Ok(())
    }
}

/// Local JSON Lines (`.jsonl`) implementation of [`FreeTextSink`].
///
/// Appends one serialized [`FreeTextSubmission`] JSON object per line and flushes after each
/// submission so records survive crashes and are immediately readable.
pub struct JsonlFreeTextSink {
    path: PathBuf,
    writer: BufWriter<File>,
    written_count: u64,
}

impl JsonlFreeTextSink {
    /// Open or create a JSONL log file in append mode, creating missing parent directories.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .with_context(|| format!("create parent dir for free-text log {}", path.display()))?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("open free-text JSONL log {}", path.display()))?;
        Ok(Self {
            path,
            writer: BufWriter::new(file),
            written_count: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn written_count(&self) -> u64 {
        self.written_count
    }
}

impl FreeTextSink for JsonlFreeTextSink {
    fn submit(&mut self, submission: &FreeTextSubmission) -> Result<()> {
        let line = serde_json::to_string(submission)
            .context("serialize FreeTextSubmission to JSONL")?;
        writeln!(self.writer, "{line}")
            .with_context(|| format!("write free-text JSONL line to {}", self.path.display()))?;
        self.writer
            .flush()
            .with_context(|| format!("flush free-text JSONL log {}", self.path.display()))?;
        self.written_count += 1;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        self.writer
            .flush()
            .with_context(|| format!("flush free-text JSONL log {}", self.path.display()))
    }
}

/// Read all [`FreeTextSubmission`] records from a JSONL log file.
pub fn read_jsonl_log(path: &Path) -> Result<Vec<FreeTextSubmission>> {
    let file = File::open(path)
        .with_context(|| format!("open free-text JSONL log {}", path.display()))?;
    let reader = BufReader::new(file);
    let mut out = Vec::new();
    for (idx, line) in reader.lines().enumerate() {
        let line = line.with_context(|| {
            format!("read line {} of free-text JSONL log {}", idx + 1, path.display())
        })?;
        if line.is_empty() {
            continue;
        }
        let entry: FreeTextSubmission = serde_json::from_str(&line).with_context(|| {
            format!("parse line {} of free-text JSONL log {}", idx + 1, path.display())
        })?;
        out.push(entry);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_log_path(tag: &str) -> PathBuf {
        let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!("agf-free-text-{}-{n}", std::process::id()))
            .join(format!("{tag}.jsonl"))
    }

    #[test]
    fn jsonl_sink_preserves_verbatim_cjk_whitespace_and_escapes_one_line_per_record() {
        let path = temp_log_path("verbatim");
        let dir = path.parent().unwrap().to_path_buf();
        let _ = fs::remove_dir_all(&dir);

        let first = FreeTextSubmission {
            submission_id: "ft-000001".into(),
            tick: 42,
            selected_actor_ids: vec!["hero".into(), "companion".into()],
            text: "  盾卫举盾掩护，\"趁飞龙转身\"时沿\\石墙阴影靠近城门！  ".into(),
        };
        let second = FreeTextSubmission {
            submission_id: "ft-000002".into(),
            tick: 99,
            selected_actor_ids: vec!["companion".into()],
            text: "line1\nline2\t(raw 123)".into(),
        };

        let mut sink = JsonlFreeTextSink::open(&path).expect("open jsonl sink");
        assert_eq!(sink.path(), path.as_path());
        sink.submit(&first).expect("submit first");
        sink.submit(&second).expect("submit second");
        sink.flush().expect("flush");
        assert_eq!(sink.written_count(), 2);

        let raw = fs::read_to_string(&path).expect("read raw jsonl");
        let lines: Vec<&str> = raw.lines().collect();
        assert_eq!(lines.len(), 2, "each submission must be exactly one JSON line");

        let parsed = read_jsonl_log(&path).expect("parse jsonl");
        assert_eq!(parsed, vec![first, second]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn jsonl_sink_appends_across_reopens_without_truncating() {
        let path = temp_log_path("append");
        let dir = path.parent().unwrap().to_path_buf();
        let _ = fs::remove_dir_all(&dir);

        let a = FreeTextSubmission {
            submission_id: "ft-000001".into(),
            tick: 1,
            selected_actor_ids: vec!["hero".into()],
            text: "第一条指令".into(),
        };
        let b = FreeTextSubmission {
            submission_id: "ft-000002".into(),
            tick: 2,
            selected_actor_ids: vec!["hero".into()],
            text: "第二条指令".into(),
        };

        {
            let mut s1 = JsonlFreeTextSink::open(&path).unwrap();
            s1.submit(&a).unwrap();
        }
        {
            let mut s2 = JsonlFreeTextSink::open(&path).unwrap();
            s2.submit(&b).unwrap();
            assert_eq!(s2.written_count(), 1);
        }

        let parsed = read_jsonl_log(&path).unwrap();
        assert_eq!(parsed, vec![a, b]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn jsonl_sink_open_rejects_directory_path() {
        let dir = std::env::temp_dir().join(format!(
            "agf-free-text-dir-err-{}-{}",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        let err = JsonlFreeTextSink::open(&dir).err();
        assert!(err.is_some(), "opening a directory as a JSONL file must fail");
        let _ = fs::remove_dir_all(&dir);
    }
}
