//! GPU ticket hooks for shared machines: take the card late, give it back early.
//!
//! When `AGF_GPU_TICKET_CMD` is set, the first GPU device this process creates ([`acquire`], called from
//! `Graphics::request` before the adapter is requested) starts that command through the shell and blocks until it
//! prints a line starting with `ACQUIRED`. The helper keeps its slot while its stdin stays open; [`release`] closes
//! stdin and waits for it to exit. If this process dies, the helper sees end-of-file and frees the slot by itself.
//! Unset, both hooks do nothing. CPU work done before the first device (world build, asset decode) therefore never
//! holds the ticket, and a command releases it right after its last GPU readback, before writing reports.
//! Several devices in one process share one ticket: acquire is idempotent until release.
use anyhow::{Context, Result, bail};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

pub const ENV: &str = "AGF_GPU_TICKET_CMD";
/// Backend tag exported to the GPU ticket helper process (`dx12`, `vulkan`, `metal`, ...).
pub const BACKEND_ENV: &str = "AGF_GPU_TICKET_BACKEND";

struct ActiveTicket {
    child: Child,
    backend: String,
}

static TICKET: Mutex<Option<ActiveTicket>> = Mutex::new(None);

fn normalize_backend_tag(raw: &str) -> Result<String> {
    let norm = crate::normalize_backend_name(raw);
    if norm.is_empty() {
        bail!("GPU ticket backend tag must not be empty");
    }
    Ok(norm)
}

fn shell(cmd: &str) -> Command {
    #[cfg(windows)]
    {
        // Pass the line to cmd.exe verbatim: Rust's argument quoting (backslash-escaped quotes) is not what cmd
        // parses, so a helper path in quotes would break. /s strips exactly the outer quote pair.
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd");
        c.raw_arg(format!("/d /s /c \"{cmd}\""));
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("sh");
        c.args(["-c", cmd]);
        c
    }
}

/// Whether a lane ticket helper is configured (`AGF_GPU_TICKET_CMD` set). Renderer threads that normally overlap
/// device creation with the world build should then wait for the world build to finish before creating the device,
/// so the shared GPU slot is not held during CPU work (coordinator decision 2026-11-26); without it keep the overlap.
pub fn configured() -> bool {
    std::env::var(ENV).is_ok_and(|v| !v.trim().is_empty())
}

/// Take the ticket named by `AGF_GPU_TICKET_CMD` using the planned backend tag (no-op when unset
/// or already held for the same backend).
pub fn acquire() -> Result<()> {
    acquire_for_backend(&crate::planned_backend_tag())
}

/// Take the ticket named by `AGF_GPU_TICKET_CMD` tagged with `backend` (`dx12`, `vulkan`, ...).
/// Refuses to mix two different backends on a single held ticket.
pub fn acquire_for_backend(backend: &str) -> Result<()> {
    match std::env::var(ENV) {
        Ok(cmd) if !cmd.trim().is_empty() => acquire_with_backend(&cmd, backend),
        _ => Ok(()),
    }
}

fn is_held_locked(slot: &mut Option<ActiveTicket>) -> bool {
    if let Some(child) = slot.as_mut() {
        match child.child.try_wait() {
            Ok(Some(_status)) => {
                *slot = None;
                false
            }
            Ok(None) => true,
            Err(_) => {
                *slot = None;
                false
            }
        }
    } else {
        false
    }
}

/// Take the ticket with an explicit helper command using the planned backend tag (no-op when
/// already held for the same backend).
pub fn acquire_with(cmd: &str) -> Result<()> {
    acquire_with_backend(cmd, &crate::planned_backend_tag())
}

/// Take the ticket with an explicit helper command and explicit backend tag.
/// Propagates `AGF_GPU_TICKET_BACKEND=<tag>` to the helper process and refuses cross-backend reuse.
pub fn acquire_with_backend(cmd: &str, backend: &str) -> Result<()> {
    let backend = normalize_backend_tag(backend)?;
    let mut held = TICKET.lock().unwrap();
    is_held_locked(&mut held);
    if let Some(active) = held.as_ref() {
        if active.backend == backend {
            return Ok(());
        }
        bail!(
            "GPU ticket backend mismatch: currently holding `{}` cannot reuse for `{backend}`; release first",
            active.backend
        );
    }
    let mut child = shell(cmd)
        .env(BACKEND_ENV, &backend)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("start GPU ticket helper `{cmd}`"))?;
    let out = child.stdout.take().context("GPU ticket helper stdout")?;
    let mut line = String::new();
    let mut reader = BufReader::new(out);
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            let status = child.wait()?;
            bail!("GPU ticket helper exited ({status}) without ACQUIRED");
        }
        if line.trim_start().starts_with("ACQUIRED") {
            break;
        }
    }
    // Keep draining the helper's stdout so it never blocks on a full pipe.
    std::thread::spawn(move || for _ in reader.lines() {});
    *held = Some(ActiveTicket { child, backend });
    Ok(())
}

/// Give the ticket back (no-op when not held): close the helper's stdin and wait for it to exit.
pub fn release() {
    let active = TICKET.lock().unwrap().take();
    if let Some(ActiveTicket { mut child, .. }) = active {
        drop(child.stdin.take());
        let _ = child.wait();
    }
}

/// Whether this process currently holds a live ticket (clears stale handles if the helper exited,
/// e.g. after an external watchdog reclaim).
pub fn held() -> bool {
    let mut slot = TICKET.lock().unwrap();
    is_held_locked(&mut slot)
}

/// PID of the active GPU ticket helper process, if held and alive.
pub fn helper_pid() -> Option<u32> {
    let mut slot = TICKET.lock().unwrap();
    if is_held_locked(&mut slot) {
        slot.as_ref().map(|active| active.child.id())
    } else {
        None
    }
}

/// Backend tag of the currently held live GPU ticket, if any.
pub fn held_backend() -> Option<String> {
    let mut slot = TICKET.lock().unwrap();
    if is_held_locked(&mut slot) {
        slot.as_ref().map(|active| active.backend.clone())
    } else {
        None
    }
}

#[cfg(test)]
fn wait_for_helper_exit() {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        // Observe exit without clearing the slot: each test chooses which API reaps it.
        let mut slot = TICKET.lock().unwrap();
        if slot.as_mut().unwrap().child.try_wait().unwrap().is_some() {
            return;
        }
        drop(slot);
        assert!(std::time::Instant::now() < deadline, "ticket helper did not exit");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn acquire_is_idempotent_and_release_closes_the_helper() {
        let dir = tempfile_dir();
        let log = dir.join("calls.log");
        // Fake lane helper: log acquire + backend tag, announce, block on stdin, log release.
        let cmd = format!(
            "echo acquire:$AGF_GPU_TICKET_BACKEND >> '{l}'; echo ACQUIRED; cat > /dev/null; echo release >> '{l}'",
            l = log.display()
        );
        release();
        assert!(!held());
        assert_eq!(held_backend(), None);
        acquire_with_backend(&cmd, "vulkan").unwrap();
        assert!(held());
        assert_eq!(held_backend().as_deref(), Some("vulkan"));
        acquire_with_backend(&cmd, "vulkan").unwrap(); // second device on same backend: idempotent
        // Mixing dx12 onto an active vulkan ticket must be refused.
        let err = acquire_with_backend(&cmd, "dx12").unwrap_err().to_string();
        assert!(err.contains("backend mismatch"), "{err}");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "acquire:vulkan\n");
        release();
        assert!(!held());
        assert_eq!(held_backend(), None);
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "acquire:vulkan\nrelease\n");
        release(); // releasing twice is harmless
        assert!(acquire_with_backend("echo nope", "vulkan").is_err());
        assert!(!held());

        // Simulate external watchdog reclaim (ticket helper exits on its own):
        // held() must observe exit and allow clean reacquire.
        acquire_with_backend("echo ACQUIRED", "vulkan").unwrap();
        wait_for_helper_exit();
        assert_eq!(held_backend(), None);
        assert_eq!(helper_pid(), None);
        assert!(!held(), "exited helper must not report as held");
        acquire_with_backend(&cmd, "dx12").unwrap();
        assert!(held());
        release();
        assert!(!held());

        let _ = std::fs::remove_dir_all(dir);
    }

    fn tempfile_dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("agf-gpu-ticket-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}

#[cfg(all(test, windows))]
mod tests_windows {
    use super::*;

    #[test]
    fn acquire_and_release_with_a_fake_helper() {
        let d = std::env::temp_dir().join(format!("agf-gpu-ticket-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let log = d.join("calls.log");
        let cmd = format!(
            "(echo acquire:%AGF_GPU_TICKET_BACKEND%>>\"{l}\") & echo ACQUIRED & more > nul & (echo release>>\"{l}\")",
            l = log.display()
        );
        release();
        acquire_with_backend(&cmd, "vulkan").unwrap();
        acquire_with_backend(&cmd, "vulkan").unwrap();
        assert!(held());
        assert_eq!(held_backend().as_deref(), Some("vulkan"));
        let err = acquire_with_backend(&cmd, "dx12").unwrap_err().to_string();
        assert!(err.contains("backend mismatch"), "{err}");
        release();
        assert!(!held());
        assert_eq!(held_backend(), None);
        let calls = std::fs::read_to_string(&log).unwrap().replace("\r\n", "\n");
        assert_eq!(calls, "acquire:vulkan\nrelease\n");
        assert!(acquire_with_backend("echo nope", "vulkan").is_err());

        // Simulate external watchdog reclaim (helper exits immediately after ACQUIRED):
        acquire_with_backend("echo ACQUIRED", "vulkan").unwrap();
        wait_for_helper_exit();
        // Acquisition itself must clear the stale Vulkan ticket before checking backend reuse.
        acquire_with_backend(&cmd, "dx12").unwrap();
        assert_eq!(held_backend().as_deref(), Some("dx12"));
        assert!(helper_pid().is_some());
        assert!(held());
        release();
        assert!(!held());

        let _ = std::fs::remove_dir_all(d);
    }
}
