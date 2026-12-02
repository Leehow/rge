//! Local play session log (never uploaded): launch args, focus, physical keys, mouse summary,
//! camera modes, actor state at 1 Hz, frame-time percentiles. Default directory
//! `$AGF_PLAY_LOG_DIR`, else the shared `logs/play-sessions/` next to the source checkout's
//! support tree when it exists, else the temp dir.
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

pub struct SessionLog {
    out: std::io::BufWriter<std::fs::File>,
    start: Instant,
    pub path: PathBuf,
    mouse: [f32; 3],
    last_flush: Instant,
}

impl SessionLog {
    pub fn open() -> Option<Self> {
        let dir = std::env::var_os("AGF_PLAY_LOG_DIR").map(PathBuf::from).unwrap_or_else(|| {
            let shared = PathBuf::from("../rge-support/logs");
            if shared.is_dir() { shared.join("play-sessions") } else { std::env::temp_dir().join("agf-play-sessions") }
        });
        std::fs::create_dir_all(&dir).ok()?;
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let path = dir.join(format!("play-{secs}-{}.log", std::process::id()));
        let f = std::fs::File::create(&path).ok()?;
        eprintln!("agf play: session log {}", path.display());
        Some(Self { out: std::io::BufWriter::new(f), start: Instant::now(), path, mouse: [0.0; 3], last_flush: Instant::now() })
    }
    pub fn line(&mut self, s: &str) {
        let _ = writeln!(self.out, "{:9.3} {s}", self.start.elapsed().as_secs_f64());
        if self.last_flush.elapsed().as_secs_f32() > 1.0 {
            let _ = self.out.flush();
            self.last_flush = Instant::now();
        }
    }
    /// Accumulate raw mouse motion; summarised once a second by `mouse_summary`.
    pub fn mouse(&mut self, dx: f32, dy: f32) {
        self.mouse[0] += dx.abs();
        self.mouse[1] += dy.abs();
        self.mouse[2] += 1.0;
    }
    pub fn mouse_summary(&mut self) {
        if self.mouse[2] > 0.0 {
            let m = self.mouse;
            self.line(&format!("mouse events={} |dx|={:.0}px |dy|={:.0}px", m[2], m[0], m[1]));
            self.mouse = [0.0; 3];
        }
    }
}
impl Drop for SessionLog {
    fn drop(&mut self) {
        let _ = self.out.flush();
    }
}
