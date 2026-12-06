//! Running external programs with a deadline and an output limit.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// stdout was longer than the limit and got cut.
    pub truncated: bool,
}

fn read_limited(mut reader: impl Read, limit: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    let mut truncated = false;
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = limit.saturating_sub(out.len());
                out.extend_from_slice(&buf[..n.min(room)]);
                // Keep reading (and discarding) so the child never blocks on a full pipe.
                truncated |= n > room;
            }
        }
    }
    (out, truncated)
}

/// Runs `cmd` with stdin closed in its own process group. When it runs longer
/// than `timeout`, the whole group is killed (LaTeX starts helpers such as
/// `mktexpk`) and `None` is returned, as when it cannot be started.
pub fn run(mut cmd: Command, timeout: Duration, stdout_limit: usize) -> Option<Output> {
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let stderr = child.stderr.take()?;
    let (out_tx, out_rx) = mpsc::channel();
    let (err_tx, err_rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = out_tx.send(read_limited(stdout, stdout_limit));
    });
    thread::spawn(move || {
        let _ = err_tx.send(read_limited(stderr, 64 * 1024));
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                // Background descendants (`… &`) would keep the pipes open.
                kill_group(child.id());
                break Some(status);
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                kill_group(child.id());
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    // Descendants that left the group may keep the pipes open: never wait for
    // them longer than a moment after the deadline.
    let grace = deadline.max(Instant::now()) + Duration::from_secs(1);
    let wait = |rx: &mpsc::Receiver<(Vec<u8>, bool)>| {
        rx.recv_timeout(grace.saturating_duration_since(Instant::now()))
            .ok()
    };
    let (stdout, truncated) = wait(&out_rx).unwrap_or_default();
    let (stderr, _) = wait(&err_rx).unwrap_or_default();
    Some(Output {
        status: status?,
        stdout,
        stderr,
        truncated,
    })
}

fn kill_group(pid: u32) {
    if let Some(pid) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_limits_it() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "printf 'abcdef'; printf err >&2"]);
        let out = run(cmd, Duration::from_secs(5), 3).unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"abc");
        assert!(out.truncated);
        assert_eq!(out.stderr, b"err");
    }

    #[test]
    fn kills_on_timeout() {
        let mut cmd = Command::new("sleep");
        cmd.arg("5");
        let start = Instant::now();
        assert!(run(cmd, Duration::from_millis(100), 10).is_none());
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn missing_program_is_none() {
        let cmd = Command::new("/nonexistent/program");
        assert!(run(cmd, Duration::from_secs(1), 10).is_none());
    }
}
