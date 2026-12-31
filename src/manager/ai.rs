//! Asks the AI the user has chosen: one of the command line tools that are installed, or a server with a key. What it's asked and what it answers is up to others here. None of them gets any tools, so whatever is in the files it's to look at, it can only answer.
//!
//! A key is in no command line, no file but our own and no message.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use qingqi::{lang::{self, tr}, trf};
use qingqi::process::Progress;
use qingqi::process;

use super::prefs::Review;
use crate::formats::{clean, clean_lines};
use crate::view::{ahead, behind};
use crate::web::Json;

/// How long an answer may take, and how long it is at most.
const LONG: Duration = Duration::from_secs(600);
const ANSWER: usize = 1 << 20;
/// How much of what a tool complains about is kept.
const NOISE: usize = 8 << 10;
/// How much one that has to be told may answer.
const WORDS: f64 = 8192.0;
/// Where DeepSeek is.
const DEEPSEEK: &str = "https://api.deepseek.com";

/// Who is asked: a key and an address only count for a server. Without a model it's the one that the tool has chosen.
#[derive(Clone, PartialEq, Default)]
pub struct Who { pub review: Review, pub model: String, pub place: String, pub key: String }
impl Who {
    /// Nothing is missing that it can't do without.
    pub fn is_whole(&self) -> bool {
        let fine = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic());
        match self.review { Review::DeepSeek => fine(&self.key), Review::Own => fine(&self.key) && fine(&self.model) && is_place(&self.place), Review::Off => false, _ => true }
    }
}
fn is_place(s: &str) -> bool { s.bytes().all(|b| b.is_ascii_graphic()) && s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '[')) }

/// Where a tool is, by its name. A desktop doesn't always know about the folder that some of them install themselves to.
fn tool(r: Review) -> Option<PathBuf> {
    let n = match r { Review::Claude => "claude", Review::Codex => "codex", Review::Miyu => "litemiyu", _ => return None };
    let own = qingqi::home().join(".local/bin");
    std::env::var_os("PATH").iter().flat_map(std::env::split_paths).chain([own]).filter(|d| d.is_absolute()).map(|d| d.join(n)).find(|p| { use std::os::unix::fs::PermissionsExt; p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) })
}
/// Whether it can be chosen here.
pub fn is_there(r: Review) -> bool { matches!(r, Review::DeepSeek | Review::Own | Review::Off) || tool(r).is_some() }

/// An empty folder for a tool to run in. Some send along where that is, so its path says nothing about the user.
fn nowhere() -> std::io::Result<process::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    let own = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_absolute() && !d.starts_with(qingqi::home()) && d.is_dir());
    let d = own.and_then(|d| process::TempDir::new(&d).ok()).map_or_else(|| process::TempDir::new(Path::new("/tmp")), Ok)?;
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700))?;
    Ok(d)
}

/// What it answers to `text`, if it goes by `rules`. Otherwise why there's no answer, in a sentence.
pub fn ask(w: &Who, rules: &str, text: &str, p: &Progress) -> Result<String, String> {
    let who = w.review.title();
    let room = crate::aur::room().map_err(|e| e.to_string())?;
    let d = room.path();
    let put = |n: &str, s: &str| std::fs::write(d.join(n), s).map(|()| d.join(n)).map_err(|e| e.to_string());
    if matches!(w.review, Review::DeepSeek | Review::Own) { return server(w, d, rules, text, p); }
    let bin = tool(w.review).ok_or_else(|| trf!("{who} isn't installed", "没有安装 {who}"))?;
    let empty = nowhere().map_err(|e| e.to_string())?;
    let input = put("text", text)?;
    let out = d.join("answer");
    let rules_file = put("rules", rules)?;
    let mut unknown: Vec<&str> = vec![];
    let o = loop {
        let mut c = Command::new(&bin);
        c.current_dir(empty.path()).env("PWD", empty.path()).env_remove("OLDPWD");
        let model = |c: &mut Command, k: &str| if !w.model.is_empty() { c.args([k, &w.model]); };
        match w.review {
            Review::Claude => {
                // Nothing the user has set up for other work plays into this. An older one doesn't know about that, and goes on.
                c.env("CLAUDE_CODE_SAFE_MODE", "1").args(["-p", "--output-format", "text", "--no-session-persistence", "--strict-mcp-config", "--tools", "", "--system-prompt", rules]);
                model(&mut c, "--model");
            }
            Review::Codex => {
                c.args(["exec", "--ephemeral", "--ignore-user-config", "--skip-git-repo-check", "--color", "never", "-s", "read-only", "-C"]).arg(empty.path()).arg("-c").arg(format!("model_instructions_file={}", Json::Text(rules_file.display().to_string()).write()));
                for s in SHELL.iter().chain(CODEX.iter().filter(|s| !unknown.contains(s))) { c.args(["-c", s]); }
                model(&mut c, "-m");
                c.arg("-o").arg(&out).arg("-");
            }
            _ => { c.args(["ask", "--format", "text", "--bare", "--ephemeral", "--system-prompt", rules]); model(&mut c, "--model"); }
        }
        let file = std::fs::File::open(&input).map_err(|e| e.to_string())?;
        let o = run(c.stdin(file), None, p).map_err(|w| w.say(who))?;
        if w.review == Review::Codex && !o.well && let Some(s) = doubted(&String::from_utf8_lossy(&o.noise)) && !unknown.contains(&s) { unknown.push(s); continue; }
        break o;
    };
    let said = if w.review == Review::Codex { std::fs::File::open(&out).ok().and_then(|f| { let mut v = vec![]; f.take(ANSWER as u64).read_to_end(&mut v).ok()?; Some(v) }).unwrap_or_default() } else { o.said.clone() };
    let said = String::from_utf8_lossy(&said).into_owned();
    if o.well && !said.trim().is_empty() { return Ok(said); }
    // Some complain where the answer would be.
    let why = [&o.noise, &o.said].into_iter().find_map(|b| clean_lines(&String::from_utf8_lossy(b)).lines().rev().map(clean).find(|l| !l.is_empty()));
    let n = ahead(who);
    let failed = trf!("{who} failed", "{n}运行失败");
    Err(match why { Some(l) => lang::about(failed, l.chars().take(200).collect::<String>()), None => failed })
}
/// Without these it could read whatever the user can. One that doesn't know them isn't asked.
const SHELL: [&str; 2] = ["features.shell_tool=false", "features.unified_exec=false"];
/// What else it could do besides answering, and what it's told about that. A version that does not know one refuses to start, so that one is left out. What it still has changes nothing where it may only read.
const CODEX: [&str; 17] = ["project_doc_max_bytes=0", "web_search=\"disabled\"", "agents.enabled=false", "features.view_image=false", "features.apps=false", "features.plugins=false", "features.hooks=false", "features.multi_agent=false", "features.goals=false", "features.sleep_tool=false", "features.image_generation=false", "features.tool_suggest=false", "skills.include_instructions=false", "include_permissions_instructions=false", "include_environment_context=false", "include_apps_instructions=false", "include_collaboration_mode_instructions=false"];
/// Which of them it has refused.
fn doubted(noise: &str) -> Option<&'static str> { let k = noise.split_once("unknown configuration field `")?.1.split('`').next()?; CODEX.into_iter().find(|s| s.split('=').next() == Some(k)) }

/// Why nothing came back.
enum Fail { Stopped, Late, Start(std::io::Error) }
impl Fail { fn say(self, who: &str) -> String { match self { Fail::Stopped => String::new(), Fail::Late => { let n = ahead(who); trf!("No answer from {who} for a long time", "{n}长时间没有回答") } Fail::Start(e) => { let n = behind(who); trf!("Couldn't run {who}: {e}", "无法运行{n}：{e}") } } } }
struct Output { well: bool, said: Vec<u8>, noise: Vec<u8> }

/// Runs one of them to its end, or until it's no longer wanted or takes too long.
fn run(c: &mut Command, input: Option<&[u8]>, p: &Progress) -> Result<Output, Fail> {
    process::die_with_us(c);
    let mut k = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(Fail::Start)?;
    // It's short enough for the pipe to take it at once.
    if let (Some(b), Some(mut i)) = (input, k.stdin.take()) { i.write_all(b).ok(); }
    let (said, noise) = (hear(k.stdout.take(), ANSWER, false), hear(k.stderr.take(), NOISE, true));
    let well = wait(&mut k, p)?;
    // Something it has started may go on and never close these.
    let soon = |r: Receiver<Vec<u8>>| r.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    Ok(Output { well, said: soon(said), noise: soon(noise) })
}
fn wait(k: &mut Child, p: &Progress) -> Result<bool, Fail> {
    let end = Instant::now() + LONG;
    let mut nap = 5;
    loop {
        match k.try_wait() { Ok(Some(s)) => return Ok(s.success()), Ok(None) => {} Err(e) => return Err(Fail::Start(e)) }
        let off = p.cancel.load(Relaxed);
        if off || Instant::now() > end { k.kill().ok(); k.wait().ok(); return Err(if off { Fail::Stopped } else { Fail::Late }); }
        std::thread::sleep(Duration::from_millis(nap));
        nap = (nap * 2).min(100);
    }
}
/// Reads all of it, so that nobody waits for that, but keeps only so much: what comes first, or what comes last.
fn hear(r: Option<impl Read + Send + 'static>, most: usize, last: bool) -> Receiver<Vec<u8>> {
    let (to, from) = channel();
    if let Some(mut r) = r {
        std::thread::spawn(move || {
            let (mut all, mut b) = (vec![], vec![0; 16 << 10]);
            while let Ok(n @ 1..) = r.read(&mut b) {
                if last { all.extend_from_slice(&b[..n]); let over = all.len().saturating_sub(most); all.drain(..over); } else { all.extend_from_slice(&b[..n.min(most - all.len())]); }
            }
            to.send(all).ok();
        });
    }
    from
}

/// Whether a server is one that talks as Anthropic's does, which others offer below a path with that name.
fn is_claude(place: &str) -> bool { place.split('/').skip(2).any(|s| s == "anthropic" || s.split(':').next().is_some_and(|h| h == "anthropic.com" || h.ends_with(".anthropic.com"))) }
fn server(w: &Who, d: &Path, rules: &str, text: &str, p: &Progress) -> Result<String, String> {
    if !w.is_whole() { return Err(tr("The settings for AI review are incomplete", "AI 审查的设置不完整").into()); }
    let base = if w.review == Review::DeepSeek { DEEPSEEK } else { w.place.trim_end_matches('/') };
    let claude = is_claude(base);
    let t = |s: &str| Json::Text(s.into());
    let map = |v: Vec<(&str, Json)>| Json::Map(v.into_iter().map(|(k, v)| (k.to_owned(), v)).collect());
    let one = |who: &str, s: &str| map(vec![("role", t(who)), ("content", t(s))]);
    let ask = if claude { map(vec![("model", t(&w.model)), ("max_tokens", Json::Number(WORDS)), ("system", t(rules)), ("messages", Json::List(vec![one("user", text)]))]) } else { map(vec![("model", t(&w.model)), ("stream", Json::Bool(false)), ("messages", Json::List(vec![one("system", rules), one("user", text)]))]) };
    std::fs::write(d.join("ask"), ask.write()).map_err(|e| e.to_string())?;
    let (who, end) = (if w.review == Review::Own { tr("the AI service", "AI 服务") } else { w.review.title() }, if claude { "messages" } else { "chat/completions" });
    let has = base.ends_with("/v1");
    // Some leave it to the user to know that it's in there.
    let ways: Vec<String> = if has { vec![format!("{base}/{end}")] } else if claude { vec![format!("{base}/v1/{end}")] } else { vec![format!("{base}/{end}"), format!("{base}/v1/{end}")] };
    let mut o = (0, vec![]);
    for u in &ways { o = post(u, &if claude { vec![format!("x-api-key: {}", w.key), "anthropic-version: 2023-06-01".into()] } else { vec![format!("Authorization: Bearer {}", w.key)] }, &d.join("ask"), p).map_err(|e| e.say(who))?; if o.0 != 404 { break; } }
    let (a, b) = (ahead(who), behind(who));
    match o.0 { 200..=299 => {} 0 => return Err(trf!("Couldn't connect to {who}", "无法连接{b}")), 401 | 403 => return Err(trf!("The key was refused by {who}", "{a}拒绝了密钥")), 402 => return Err(trf!("Not enough credit left at {who}", "{a}余额不足")), 404 => return Err(trf!("Address or model unknown to {who}", "{a}没有这个地址或模型")), 429 => return Err(trf!("Too many requests to {who}, try again later", "{a}请求过多，请稍后重试")), n => return Err(trf!("Error {n} from {who}", "{a}返回错误 {n}")) }
    let j = Json::read(&String::from_utf8_lossy(&o.1)).ok_or_else(|| { let n = behind(&a); trf!("Couldn't understand the answer from {who}", "无法识别{n}的回答") })?;
    let said = if claude { j.list("content").iter().filter_map(|c| c.text("text")).collect::<String>() } else { j.list("choices").first().and_then(|c| c.get("message")?.text("content")).unwrap_or_default().to_owned() };
    if said.trim().is_empty() { Err(trf!("No answer from {who}", "{a}没有回答")) } else { Ok(said) }
}
/// Sends what's in that file. What it answers, with its number, which is 0 if nobody is there. It isn't sent on to anywhere else, as the key is in it.
fn post(url: &str, heads: &[String], body: &Path, p: &Progress) -> Result<(u32, Vec<u8>), Fail> {
    let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let set = std::iter::once(format!("url = {}\n", q(url))).chain(heads.iter().map(|h| format!("header = {}\n", q(h)))).collect::<String>();
    let mut c = Command::new("/usr/bin/curl");
    c.args(["-q", "-gsS", "-K", "-", "--proto", "=http,https", "--max-redirs", "0", "--connect-timeout", "15", "--max-time", &LONG.as_secs().to_string(), "--max-filesize", &ANSWER.to_string(), "-A", "simi", "-H", "Content-Type: application/json", "-H", "Accept: application/json", "-w", "\n%{http_code}", "--data-binary"]).arg(format!("@{}", body.display())).stdin(Stdio::piped());
    let o = run(&mut c, Some(set.as_bytes()), p)?;
    let i = o.said.iter().rposition(|b| *b == b'\n').unwrap_or(0);
    let n = String::from_utf8_lossy(&o.said[i..]).trim().parse().unwrap_or(0);
    Ok((if o.well { n } else { 0 }, o.said[..i].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    /// A server that says this to each that asks, and what it was asked: the first line and those above the text, and the text.
    fn serve(says: Vec<(u32, String)>) -> (String, Receiver<(String, Json)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let (to, from) = channel();
        std::thread::spawn(move || for (n, s) in says {
            let (c, _) = l.accept().unwrap();
            let mut r = BufReader::new(c);
            let (mut head, mut len) = (String::new(), 0);
            loop {
                let mut x = String::new();
                r.read_line(&mut x).unwrap();
                if x.trim().is_empty() { break; }
                if let Some(v) = x.to_lowercase().strip_prefix("content-length:") { len = v.trim().parse().unwrap(); }
                head += &x;
            }
            // It asks first whether so much is welcome.
            if head.to_lowercase().contains("100-continue") { r.get_mut().write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap(); }
            let mut b = vec![0; len];
            r.read_exact(&mut b).unwrap();
            to.send((head, Json::read(&String::from_utf8_lossy(&b)).unwrap())).ok();
            write!(r.get_mut(), "HTTP/1.1 {n} X\r\nContent-Length: {}\r\nLocation: http://127.0.0.1:1/\r\nConnection: close\r\n\r\n{s}", s.len()).unwrap();
        });
        (at, from)
    }
    fn own(place: String) -> Who { Who { review: Review::Own, model: "m".into(), place, key: "k\"e\\y".into() } }
    const OPEN: &str = r#"{"choices":[{"message":{"role":"assistant","content":"yes \"it\" is"}}]}"#;
    const CLAUDE: &str = r#"{"content":[{"type":"thinking"},{"type":"text","text":"a"},{"type":"text","text":"b"}]}"#;
    #[test]
    fn a_server_is_asked_in_its_way() {
        let p = Progress::default();
        let long = format!("\"\\ \u{202e}{}", "字".repeat(200_000));
        let (at, had) = serve(vec![(404, "{}".into()), (200, OPEN.into()), (200, CLAUDE.into())]);
        assert_eq!(ask(&own(format!("{at}/")), "rules", &long, &p).as_deref(), Ok("yes \"it\" is"));
        assert!(had.recv().unwrap().0.starts_with("POST /chat/completions "));
        let (head, j) = had.recv().unwrap();
        assert!(head.starts_with("POST /v1/chat/completions ") && head.contains("Authorization: Bearer k\"e\\y\r\n"), "{head}");
        assert_eq!((j.text("model"), j.list("messages")[0].text("content"), j.list("messages")[1].text("content"), j.get("tools")), (Some("m"), Some("rules"), Some(&*long), None));
        assert_eq!(ask(&own(format!("{at}/anthropic")), "rules", "text", &p).as_deref(), Ok("ab"));
        let (head, j) = had.recv().unwrap();
        assert!(head.starts_with("POST /anthropic/v1/messages ") && head.contains("x-api-key: k\"e\\y\r\n") && !head.contains("Bearer"), "{head}");
        assert_eq!((j.text("system"), j.list("messages")[0].text("content")), (Some("rules"), Some("text")));
    }
    #[test]
    fn why_there_is_no_answer() {
        let p = Progress::default();
        let says = [(401, "{}", "拒绝了密钥"), (402, "", "余额不足"), (429, "", "请求过多"), (500, "", "错误 500"), (302, "", "错误 302"), (200, "no", "无法识别"), (200, "{}", "没有回答")];
        let (at, _had) = serve(says.iter().map(|s| (s.0, s.1.to_owned())).collect());
        for (_, _, why) in says { let e = ask(&own(format!("{at}/v1")), "", "", &p).unwrap_err(); assert!(e.contains(why) && !e.contains("k\"e"), "{e}"); }
        assert!(ask(&own("http://127.0.0.1:1".into()), "", "", &p).unwrap_err().contains("无法连接"));
        for place in ["", "file:///etc/passwd", "https://", "-K/etc/passwd", "https://a b", "http://a\nheader = x"] { assert!(ask(&own(place.into()), "", "", &p).unwrap_err().contains("不完整"), "{place}"); }
        assert!([["https://api.anthropic.com", "yes"], ["https://anthropic.com.evil.org/v1", ""], ["https://api.deepseek.com/anthropic", "yes"], ["https://x.org/v1", ""]].iter().all(|v| is_claude(v[0]) != v[1].is_empty()));
    }
    #[test]
    fn what_a_codex_does_not_know_is_left_out() {
        let e = |k: &str| format!("Error: unknown configuration field `{k}` for -c/--config. Use a dedicated flag.\n");
        assert_eq!((doubted(&e("features.goals")), doubted(&e("features.shell_tool")), doubted(&e("features.unified_exec")), doubted("Error: goals"), doubted("unknown configuration field `")), (Some("features.goals=false"), None, None, None, None));
    }
    /// `WHO=claude`, where that's installed and talks to a server that only notes what it's sent.
    #[test]
    #[ignore = "needs the tool"]
    fn a_tool_answers() {
        let r = Review::ALL.iter().find(|r| std::env::var("WHO").as_deref() == Ok(r.1)).unwrap().0;
        let w = Who { review: r, model: super::super::prefs::Prefs::default().model(r).into(), ..Default::default() };
        println!("{:?}", ask(&w, "RULES-HERE", "TEXT-HERE", &Progress::default()));
    }
    #[test]
    fn where_it_runs_says_nothing() {
        let d = nowhere().unwrap();
        let p = d.path().to_owned();
        assert!(!p.starts_with(qingqi::home()) && std::fs::read_dir(&p).unwrap().next().is_none() && std::os::unix::fs::MetadataExt::mode(&p.metadata().unwrap()) & 0o777 == 0o700, "{p:?}");
        drop(d);
        assert!(!p.exists());
    }
    #[test]
    fn none_goes_on_unwanted() {
        let p = Progress::default();
        let sh = |s: &str| { let mut c = Command::new("sh"); c.args(["-c", s]).stdin(Stdio::null()); c };
        let o = run(&mut sh("echo no >&2; printf yes; exec 3>&1; sleep 30 & exit 3"), None, &p).ok().unwrap();
        assert!(!o.well);
        // One that never ends its line of words neither holds us up nor takes all there is.
        let o = run(&mut sh("head -c 3000000 /dev/zero; head -c 100000 /dev/zero >&2; echo end >&2"), None, &p).ok().unwrap();
        assert_eq!((o.well, o.said.len(), o.noise.len(), o.noise.ends_with(b"end\n")), (true, ANSWER, NOISE, true));
        p.cancel.store(true, Relaxed);
        let t = Instant::now();
        assert!(matches!(run(&mut sh("exec sleep 30"), None, &p), Err(Fail::Stopped)) && t.elapsed() < Duration::from_secs(5));
    }
}
