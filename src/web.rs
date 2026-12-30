//! Fetching from the network with curl, which pacman needs too, so it's always there.

use std::path::Path;
use std::process::{Command, Stdio};

/// What came instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Miss { /** The server says there's no such thing. */ Gone, /** It answers, but with nothing of use. */ Server, /** Nobody answers. */ Down }

/// Nothing about the user: no configuration of theirs, no name of ours that would tell more than what this is.
fn curl(safe: bool) -> Command {
    let mut c = Command::new("/usr/bin/curl");
    c.args(["-q", "-gfsSL", "--max-redirs", "8", "--connect-timeout", "8", "--proto", if safe { "=https" } else { "=http,https" }, "--proto-redir", if safe { "=https" } else { "=http,https" }]).stdin(Stdio::null());
    c
}
/// Whatever comes out of it, no file gets larger than `most`. What's sent packed may be small and still have no end.
fn bounded(c: &mut Command, most: usize) -> &mut Command {
    use std::os::unix::process::CommandExt;
    let most = libc::rlimit { rlim_cur: most as u64, rlim_max: most as u64 };
    // SAFETY: only system calls. It's told that it can't write any more, and isn't killed for trying.
    unsafe { c.pre_exec(move || { libc::signal(libc::SIGXFSZ, libc::SIG_IGN); if libc::setrlimit(libc::RLIMIT_FSIZE, &most) == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) } }) }
}
/// A small file, in at most `seconds`.
pub fn get(url: &str, most: usize, seconds: u32) -> Result<Vec<u8>, Miss> {
    let mut c = curl(true);
    // It ends with the window.
    qingqi::process::die_with_us(&mut c);
    let o = c.args(["-A", "simi", "--max-time", &seconds.to_string(), "--max-filesize", &most.to_string(), "-w", "%{stderr}%{http_code}", "--url", url]).stderr(Stdio::piped()).output().map_err(|_| Miss::Down)?;
    if o.status.success() && o.stdout.len() <= most { return Ok(o.stdout); }
    Err(missed(&String::from_utf8_lossy(&o.stderr)))
}
/// Something larger, into a file. With `seen` it comes only if it's another than the one that's noted there, and otherwise nothing does. Which one it is goes into `tag`.
pub fn list(url: &str, to: &Path, most: usize, seconds: u32, seen: Option<&Path>, tag: Option<&Path>) -> Result<(), Miss> {
    let mut c = curl(true);
    qingqi::process::die_with_us(&mut c);
    if let Some(s) = seen { c.arg("--etag-compare").arg(s); }
    if let Some(t) = tag { c.arg("--etag-save").arg(t); }
    bounded(&mut c, most);
    // A server that has stopped isn't waited for as long as a slow network.
    c.args(["--compressed", "-A", "simi", "--speed-limit", "1024", "--speed-time", "30", "--max-time", &seconds.to_string(), "--max-filesize", &most.to_string(), "-w", "%{stderr}%{http_code}", "-o"]).arg(to).args(["--url", url]);
    let o = c.stdout(Stdio::null()).stderr(Stdio::piped()).output().map_err(|_| Miss::Down)?;
    if o.status.success() { Ok(()) } else { Err(missed(&String::from_utf8_lossy(&o.stderr))) }
}
/// Several small ones at once over one connection, each into its own file. All of them or an error.
pub fn several(all: &[(String, std::path::PathBuf)], most: usize, seconds: u32) -> Result<(), Miss> {
    let mut c = curl(true);
    qingqi::process::die_with_us(&mut c);
    c.args(["--compressed", "-A", "simi", "--parallel", "--parallel-max", "5", "--fail-early", "--max-time", &seconds.to_string(), "--max-filesize", &most.to_string(), "-w", "%{stderr}%{http_code}"]);
    for (url, to) in all { c.arg("-o").arg(to).args(["--url", url]); }
    bounded(&mut c, most);
    let o = c.stdout(Stdio::null()).stderr(Stdio::piped()).output().map_err(|_| Miss::Down)?;
    if o.status.success() { Ok(()) } else { Err(missed(&String::from_utf8_lossy(&o.stderr))) }
}
/// How large a file is, without fetching it. That's all some servers say about whether it's still the same.
pub fn size(url: &str, seconds: u32) -> Option<u64> {
    let mut c = curl(true);
    qingqi::process::die_with_us(&mut c);
    // It gives up as soon as the server has said that it's more than nothing.
    let o = c.args(["-A", "simi", "--max-time", &seconds.to_string(), "--max-filesize", "1", "-D", "-", "-o", "/dev/null", "--url", url]).stderr(Stdio::null()).output().ok()?;
    long(&String::from_utf8_lossy(&o.stdout))
}
/// An answer to a question with these values, which are sent as a form would.
pub fn ask(url: &str, values: &[(&str, &str)], most: usize, seconds: u32) -> Result<Vec<u8>, Miss> {
    use std::io::Write;
    let mut c = curl(true);
    qingqi::process::die_with_us(&mut c);
    let mut p = c.args(["-A", "simi", "--max-time", &seconds.to_string(), "--max-filesize", &most.to_string(), "-w", "%{stderr}%{http_code}", "--data-binary", "@-", "--url", url]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|_| Miss::Down)?;
    let plain = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let body = values.iter().map(|(k, v)| format!("{}={}", plain(k), plain(v))).collect::<Vec<_>>().join("&");
    // curl reads all of it before it says anything.
    if let Some(mut i) = p.stdin.take() { i.write_all(body.as_bytes()).ok(); }
    let o = p.wait_with_output().map_err(|_| Miss::Down)?;
    if o.status.success() && o.stdout.len() <= most { return Ok(o.stdout); }
    Err(missed(&String::from_utf8_lossy(&o.stderr)))
}
/// By the status at the end, which is 000 if there was no answer.
fn missed(e: &str) -> Miss { match e.get(e.len().saturating_sub(3)..).unwrap_or("") { "404" | "410" => Miss::Gone, s if s >= "400" && s <= "599" => Miss::Server, _ => Miss::Down } }
/// What a download is missing, by what curl says when it failed.
pub fn failed(out: &str) -> Miss {
    let Some(s) = out.lines().rev().find_map(|l| l.split_once("returned error: ")).and_then(|x| x.1.get(..3)) else { return Miss::Down };
    // Too many at once, or it took too long to ask: it may work later.
    if s.starts_with('4') && !matches!(s, "408" | "425" | "429") { Miss::Gone } else { Miss::Server }
}
/// A large one, into `to`, with what the servers say about it in `head`. Recipes are tried with plain curl, so that comes first: some servers send a browser something else. Others only serve one. Some send everybody to another machine each time, and not all of those answer.
pub fn load(url: &str, to: &Path, head: &Path, browser: bool) -> Command {
    let mut c = curl(url.starts_with("https:"));
    if browser { c.args(["-A", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36"]); }
    c.args(["--speed-limit", "1024", "--speed-time", "45", "--retry", "6", "--retry-delay", "1", "--retry-connrefused", "-D"]).arg(head).arg("-o").arg(to).args(["--url", url]);
    c
}
/// How large it will be, by the last answer in `head`.
pub fn length(head: &Path) -> Option<u64> { long(&std::fs::read_to_string(head).ok()?) }
fn long(head: &str) -> Option<u64> { head.lines().rev().find_map(|l| { let (k, v) = l.split_once(':')?; k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok())? }).filter(|n| *n > 0) }

/// Values of a list of texts in the AUR's answer, just as much of JSON as that needs.
#[derive(Clone, Debug, PartialEq)]
pub enum Json { Null, Bool(bool), Number(f64), Text(String), List(Vec<Json>), Map(Vec<(String, Json)>) }
impl Json {
    pub fn read(s: &str) -> Option<Json> {
        let mut at = s.trim_start();
        let v = value(&mut at, 0)?;
        at.trim_start().is_empty().then_some(v)
    }
    pub fn get(&self, k: &str) -> Option<&Json> { if let Json::Map(m) = self { m.iter().find(|e| e.0 == k).map(|e| &e.1) } else { None } }
    pub fn text(&self, k: &str) -> Option<&str> { if let Some(Json::Text(t)) = self.get(k) { Some(t) } else { None } }
    pub fn number(&self, k: &str) -> Option<f64> { if let Some(Json::Number(t)) = self.get(k) { Some(*t) } else { None } }
    pub fn list(&self, k: &str) -> &[Json] { if let Some(Json::List(l)) = self.get(k) { l } else { &[] } }
}
impl Json {
    /// As text again.
    pub fn write(&self) -> String {
        let list = |v: Vec<String>| v.join(",");
        match self {
            Json::Null => "null".into(), Json::Bool(b) => b.to_string(), Json::Number(n) => n.to_string(), Json::Text(t) => quoted(t),
            Json::List(v) => format!("[{}]", list(v.iter().map(Json::write).collect())), Json::Map(v) => format!("{{{}}}", list(v.iter().map(|(k, v)| format!("{}:{}", quoted(k), v.write())).collect())),
        }
    }
}
fn quoted(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() { match c { '"' => o += "\\\"", '\\' => o += "\\\\", '\n' => o += "\\n", c if c < ' ' || c == '\u{7f}' => o += &format!("\\u{:04x}", c as u32), c => o.push(c) } }
    o.push('"');
    o
}
fn value(s: &mut &str, deep: u8) -> Option<Json> {
    fn eat(s: &mut &str, c: char) -> bool { *s = s.trim_start(); s.strip_prefix(c).map(|r| *s = r).is_some() }
    if deep > 32 { return None; }
    *s = s.trim_start();
    for (w, v) in [("null", Json::Null), ("true", Json::Bool(true)), ("false", Json::Bool(false))] { if let Some(r) = s.strip_prefix(w) { *s = r; return Some(v); } }
    if s.starts_with('"') { return word(s).map(Json::Text); }
    if eat(s, '[') {
        let mut v = vec![];
        if eat(s, ']') { return Some(Json::List(v)); }
        loop { v.push(value(s, deep + 1)?); if eat(s, ',') { continue; } return eat(s, ']').then_some(Json::List(v)); }
    }
    if eat(s, '{') {
        let mut v = vec![];
        if eat(s, '}') { return Some(Json::Map(v)); }
        loop {
            *s = s.trim_start();
            let k = word(s)?;
            if !eat(s, ':') { return None; }
            v.push((k, value(s, deep + 1)?));
            if eat(s, ',') { continue; }
            return eat(s, '}').then_some(Json::Map(v));
        }
    }
    let n = s.find(|c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E')).unwrap_or(s.len());
    let v = s[..n].parse().ok()?;
    *s = &s[n..];
    Some(Json::Number(v))
}
fn word(s: &mut &str) -> Option<String> {
    let r = s.strip_prefix('"')?;
    // Nearly all of them are as they are.
    let end = r.bytes().position(|b| matches!(b, b'"' | b'\\'))?;
    if r.as_bytes()[end] == b'"' { *s = &r[end + 1..]; return Some(r[..end].into()); }
    let (mut out, mut i) = (String::new(), r.char_indices());
    while let Some((at, c)) = i.next() {
        match c {
            '"' => { *s = &r[at + 1..]; return Some(out); }
            '\\' => match i.next()?.1 {
                'n' => out.push('\n'), 't' => out.push('\t'), 'r' => out.push('\r'), 'b' | 'f' => {},
                'u' => {
                    let mut hex = || (0..4).try_fold(0u32, |a, _| Some(a * 16 + i.next()?.1.to_digit(16)?));
                    let a = hex()?;
                    let c = if (0xd800..0xdc00).contains(&a) { i.next().filter(|c| c.1 == '\\')?; i.next().filter(|c| c.1 == 'u')?; let b = (0..4).try_fold(0u32, |a, _| Some(a * 16 + i.next()?.1.to_digit(16)?))?; 0x10000 + ((a - 0xd800) << 10) + b.checked_sub(0xdc00)? } else { a };
                    out.push(char::from_u32(c).unwrap_or('\u{fffd}'));
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_file_gets_larger() {
        let d = tempfile::tempdir().unwrap();
        let of = |n: u32| { let f = d.path().join("f"); let ok = bounded(Command::new("sh").args(["-c", &format!("head -c {n} /dev/zero > \"$0\"")]).arg(&f).stderr(Stdio::null()), 4096).status().unwrap().success(); (ok, f.metadata().unwrap().len()) };
        assert_eq!((of(4096), of(100_000)), ((true, 4096), (false, 4096)));
    }
    #[test]
    fn reads_json() {
        let j = Json::read(r#" {"a":[1,-2.5e1,null,true],"b":"x\"\u4e2d\ud83d\ude00\/","c":{},"d":[]} "#).unwrap();
        assert_eq!((j.text("b"), j.list("a").len(), j.list("a")[1].clone(), j.get("c")), (Some("x\"中😀/"), 4, Json::Number(-25.0), Some(&Json::Map(vec![]))));
        for bad in ["", "{", "[1,", "\"", "{\"a\"}", "[1]x", "\"\\ud83d\"", "\"\\u12\"", "nul", &"[".repeat(9999)] { assert_eq!(Json::read(bad), None, "{bad:.20}"); }
    }
    #[test]
    fn why_nothing_came() {
        for (s, m) in [("curl: (22) The requested URL returned error: 404\n404", Miss::Gone), ("curl: (22) x\n502", Miss::Server), ("curl: (22) x\n403", Miss::Server), ("curl: (6) Could not resolve host: x\n000", Miss::Down), ("curl: (28) Operation timed out\n200", Miss::Down), ("", Miss::Down)] { assert_eq!(missed(s), m, "{s}"); }
        for (s, m) in [("curl: (22) The requested URL returned error: 403\n", Miss::Gone), ("curl: (22) The requested URL returned error: 404 Not Found", Miss::Gone), ("curl: (22) The requested URL returned error: 503", Miss::Server), ("curl: (22) The requested URL returned error: 429", Miss::Server), ("curl: (7) Failed to connect to x port 443", Miss::Down)] { assert_eq!(failed(s), m, "{s}"); }
    }
    #[test]
    fn how_large_a_download_is() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("h");
        std::fs::write(&p, "HTTP/2 302\r\ncontent-length: 0\r\n\r\nHTTP/2 200\r\nContent-Length: 1234\r\n\r\n").unwrap();
        assert_eq!(length(&p), Some(1234));
        assert_eq!(length(&d.path().join("no")), None);
    }
}
