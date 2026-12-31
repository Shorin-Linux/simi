//! What there is to fill in about the AI that looks at recipes: a key for a server, and for one of the user's own also where it is and what it's asked for. Keys are in a file of their own that only the user can read.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use qingqi::lang::tr;
use qingqi::edit::TextEdit;

use super::ai::Who;
use super::prefs::{Prefs, Review};

/// Longer than any key, address or name.
const LONG: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Line { Place, Key, Model }
impl Line {
    pub fn key(self) -> &'static str { match self { Line::Place => "line-place", Line::Key => "line-key", Line::Model => "line-model" } }
    pub fn title(self) -> &'static str { match self { Line::Place => tr("Address", "地址"), Line::Key => tr("Key", "密钥"), Line::Model => tr("Model", "模型") } }
    /// What has to be filled in for that one.
    pub fn of(r: Option<Review>) -> &'static [Line] { match r { Some(Review::DeepSeek) => &[Line::Key], Some(Review::Own) => &[Line::Place, Line::Key, Line::Model], _ => &[] } }
}
/// What's being typed, while it can be seen.
#[derive(Default)]
pub struct Setup { place: TextEdit, key: TextEdit, model: TextEdit, /** The one that's written into. */ pub on: Option<Line> }
impl Setup {
    /// As it is so far. It begins where something is missing.
    pub fn new(p: &Prefs) -> Self {
        let of = |s: &str| { let mut e = TextEdit::new(s); e.most = LONG; e };
        let mut s = Setup { place: of(&p.place), key: of(&p.ai.map_or(String::new(), key)).secure(), model: of(&p.model), on: None };
        s.on = Line::of(p.ai).iter().copied().find(|l| s.line(*l).text.is_empty());
        s
    }
    pub fn line(&self, l: Line) -> &TextEdit { match l { Line::Place => &self.place, Line::Key => &self.key, Line::Model => &self.model } }
    pub fn line_mut(&mut self, l: Line) -> &mut TextEdit { match l { Line::Place => &mut self.place, Line::Key => &mut self.key, Line::Model => &mut self.model } }
    /// Goes to the next one, or to the one before.
    pub fn next(&mut self, r: Option<Review>, back: bool) {
        let v = Line::of(r);
        let Some(n) = v.len().checked_sub(1) else { return };
        let i = self.on.and_then(|o| v.iter().position(|l| *l == o));
        let l = v[match i { None => 0, Some(i) if back => i.checked_sub(1).unwrap_or(n), Some(i) if i == n => 0, Some(i) => i + 1 }];
        self.on = Some(l);
        let e = self.line_mut(l);
        let n = e.text.len();
        e.set_selection(0, n);
    }
    /// Keeps what was typed.
    pub fn keep(&self, p: &mut Prefs, l: Line) {
        let s = self.line(l).text.trim();
        match l { Line::Place => p.place = s.into(), Line::Model => p.model = s.into(), Line::Key => { if let Some(r) = p.ai { put_key(r, s); } return; } }
        p.save();
    }
}

/// Who's asked, by what's set. None if nobody has been chosen, or it's off.
pub fn who(p: &Prefs) -> Option<Who> {
    let r = p.ai.filter(|r| *r != Review::Off)?;
    Some(Who { review: r, model: if r == Review::Own { p.model.clone() } else { p.model(r).into() }, place: p.place.clone(), key: if r.is_server() { key(r) } else { String::new() } })
}

// Tests have no business with anybody's keys.
fn file() -> Option<PathBuf> { (!cfg!(test)).then(|| qingqi::config_dir().join("simi/keys")) }
fn key(r: Review) -> String { if cfg!(test) { return "test".into(); } file().map_or(String::new(), |f| read(&f, r.key())) }
fn put_key(r: Review, key: &str) { if let Some(f) = file() && let Err(e) = write(&f, r.key(), key) { eprintln!("simi: {}: {e}", f.display()); } }
fn read(f: &Path, who: &str) -> String { std::fs::read_to_string(f).ok().and_then(|s| s.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == who).map(|(_, v)| v.trim().to_owned()))).unwrap_or_default() }
fn write(f: &Path, who: &str, key: &str) -> std::io::Result<()> {
    let old = match std::fs::read_to_string(f) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e), r => r.unwrap_or_default() };
    let mut s: String = old.lines().filter(|l| l.split_once('=').is_none_or(|(k, _)| k.trim() != who)).flat_map(|l| [l, "\n"]).collect();
    if !key.is_empty() { s += &format!("{who}={key}\n"); }
    std::fs::create_dir_all(f.parent().unwrap_or(Path::new("/")))?;
    let part = f.with_extension(format!("{}.part", std::process::id()));
    std::fs::remove_file(&part).ok();
    // Nobody else can read it at any time.
    let r = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part).and_then(|mut o| o.write_all(s.as_bytes())).and_then(|()| std::fs::rename(&part, f));
    if r.is_err() { std::fs::remove_file(&part).ok(); }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn only_the_user_reads_the_keys() {
        let d = qingqi::process::TempDir::new(&std::env::temp_dir()).unwrap();
        let f = d.path().join("simi/keys");
        write(&f, "own", "a=b c").unwrap();
        // Whatever it was before.
        std::fs::set_permissions(&f, PermissionsExt::from_mode(0o644)).unwrap();
        write(&f, "deepseek", "k1").unwrap();
        write(&f, "deepseek", "k2").unwrap();
        assert_eq!((f.metadata().unwrap().permissions().mode() & 0o777, read(&f, "own"), read(&f, "deepseek"), read(&f, "claude")), (0o600, "a=b c".into(), "k2".into(), String::new()));
        write(&f, "own", "").unwrap();
        assert_eq!((std::fs::read_to_string(&f).unwrap(), std::fs::read_dir(f.parent().unwrap()).unwrap().count()), ("deepseek=k2\n".into(), 1));
    }
    #[test]
    fn it_goes_from_one_to_the_next() {
        let p = Prefs { ai: Some(Review::Own), model: "m".into(), ..Default::default() };
        let mut s = Setup::new(&p);
        assert_eq!((s.on, s.line(Line::Key).secret), (Some(Line::Place), true));
        let mut to = |back| { s.next(p.ai, back); s.on };
        assert_eq!([to(false), to(false), to(true), to(true), to(false)], [Line::Key, Line::Model, Line::Key, Line::Place, Line::Key].map(Some));
        assert_eq!(Setup::new(&Prefs { ai: Some(Review::Claude), ..Default::default() }).on, None);
    }
}
