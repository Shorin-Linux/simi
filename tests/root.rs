//! The part that runs as root, really started: as root of a room of its own, where there's nothing of the system's to reach.

use std::io::{BufRead, BufReader, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

/// Starts this in there with something open that isn't its own. Whether it still has that once it has said its first word, or None where there are no such rooms.
fn keeps(what: &[&str]) -> Option<bool> {
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_simi-root"));
    let jail = |a: &[&str]| { let mut c = Command::new("bwrap"); c.args(["--unshare-all", "--die-with-parent", "--new-session", "--uid", "0", "--gid", "0", "--clearenv", "--setenv", "PATH", "/usr/bin", "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib", "/lib64", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/run", "--tmpfs", "/var", "--ro-bind"]).arg(bin).arg("/simi-root").arg("--").args(a); c };
    if !jail(&["true"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) { return None; }
    let mut p = [0; 2];
    // SAFETY: a pipe of this test's own. Both ends go away with it.
    let (from, to) = unsafe { assert_eq!(libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC), 0); (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
    let mut c = jail(what);
    let n = to.as_raw_fd();
    // SAFETY: only a system call between fork and exec: the end that's written to stays open in the program.
    unsafe { c.pre_exec(move || if libc::dup2(n, 77) == 77 { Ok(()) } else { Err(std::io::Error::last_os_error()) }); }
    let mut c = c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    drop(to);
    let mut line = String::new();
    BufReader::new(c.stdout.take().unwrap()).read_line(&mut line).unwrap();
    assert_eq!(line, "ready\n");
    let mut f = libc::pollfd { fd: from.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // Nobody has the other end any more as soon as there's an end to read.
    // SAFETY: one descriptor of this test's own.
    let over = unsafe { libc::poll(&mut f, 1, 700) } == 1 && std::fs::File::from(from).read(&mut [0; 1]).is_ok_and(|n| n == 0);
    std::thread::sleep(Duration::from_millis(20));
    assert!(c.try_wait().unwrap().is_none(), "it's still waiting for a job");
    // Without a job it ends.
    drop(c.stdin.take());
    assert!(c.wait().unwrap().success());
    Some(!over)
}
#[test]
fn keeps_nothing_it_was_given() {
    let Some(other) = keeps(&["sh", "-c", "echo ready; read x; true"]) else { return };
    assert!(other, "any other program would keep it");
    assert_eq!(keeps(&["/simi-root", "manage"]), Some(false));
}
