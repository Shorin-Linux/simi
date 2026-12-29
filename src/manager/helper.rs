//! Our own helpers for what comes from elsewhere. Each is this program once more, shut in, and none of them goes on for ever,
//! whatever it was given to read.

use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Even a slow computer is through with everything there is long before that.
pub const LONGEST: Duration = Duration::from_secs(60);

/// Not by its path: an update may have put another version there.
pub fn us(what: &str) -> Command {
    let own = "/proc/self/exe".into();
    // The tests' own program can't.
    #[cfg(test)]
    let own = std::env::var_os("SIMI").unwrap_or(own);
    let mut c = Command::new::<std::ffi::OsString>(own);
    bowu_core::process::die_with_us(c.arg(what).stdin(Stdio::null()).stderr(Stdio::null()));
    c
}

/// Waits until it's over, but no longer than that. True if all went well.
pub fn ends(c: &mut Child, limit: Duration) -> bool {
    // SAFETY: only system calls, on a process that's ours and hasn't been waited for yet.
    let over = unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, c.id(), 0) as i32;
        let end = Instant::now() + limit;
        if fd < 0 { false } else {
            let fd = OwnedFd::from_raw_fd(fd);
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let mut p = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
                match libc::poll(&mut p, 1, left.as_millis() as i32) { n if n > 0 => break true, 0 if left.is_zero() || Instant::now() >= end => break false, _ => {} }
            }
        }
    };
    if !over { c.kill().ok(); }
    c.wait().is_ok_and(|s| s.success())
}
/// All that it writes. None if it isn't through in time, fails, or has more to say than that.
pub fn said(c: Command, most: usize, limit: Duration) -> Option<Vec<u8>> { hear(c, most, limit).filter(|(v, well)| *well && v.len() <= most).map(|(v, _)| v) }
/// As much as that of what it writes, even if it has more to say.
pub fn begins(c: Command, most: usize, limit: Duration) -> Option<Vec<u8>> { hear(c, most, limit).filter(|(v, well)| *well || v.len() > most).map(|(mut v, _)| { v.truncate(most); v }) }
fn hear(mut c: Command, most: usize, limit: Duration) -> Option<(Vec<u8>, bool)> {
    let end = Instant::now() + limit;
    let mut c = c.stdout(Stdio::piped()).spawn().ok()?;
    let mut from = crate::pictures::Timed::new(c.stdout.take()?);
    from.start(limit, None);
    let mut v = vec![];
    let fine = from.take(most as u64 + 1).read_to_end(&mut v).is_ok() && v.len() <= most;
    let well = ends(&mut c, if fine { end.saturating_duration_since(Instant::now()) } else { Duration::ZERO });
    Some((v, fine && well))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn none_goes_on_for_ever() {
        let sh = |s: &str| { let mut c = Command::new("sh"); c.args(["-c", s]).stderr(Stdio::null()); c };
        let few = Duration::from_millis(300);
        assert_eq!(said(sh("printf abc"), 3, LONGEST), Some(b"abc".to_vec()));
        for (what, most) in [("printf abcd", 3), ("printf abc; exit 1", 9), ("exec sleep 30", 9), ("printf a; exec sleep 30", 9), ("exec yes", 1 << 20), ("exec >&-; exec sleep 30", 9)] {
            let t = Instant::now();
            assert_eq!((said(sh(what), most, few), t.elapsed() < Duration::from_secs(5)), (None, true), "{what}");
        }
        for (what, all) in [("printf abc", Some("abc")), ("printf abcdef", Some("abcd")), ("exec yes a", Some("a\na\n")), ("printf a; exit 1", None), ("printf a; exec sleep 30", None)] { assert_eq!(begins(sh(what), 4, few), all.map(|s| s.as_bytes().to_vec()), "{what}"); }
        assert!(ends(&mut sh("exit 0").spawn().unwrap(), LONGEST) && !ends(&mut sh("exec sleep 30").spawn().unwrap(), few));
    }
}
