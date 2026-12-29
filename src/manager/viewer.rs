//! Shows the files of a recipe, just those that would be built. Everything in them is there to be seen: long lines go on in the next one, and what usually has no look gets one.

use std::sync::Arc;

use bowu_ui::el::{Cut, col, el, row, text};

use super::recipe::{File, Recipe};
use super::state::{Act, Manager, Strip};
use super::tasks::Quit;
use super::tone::Tone;
use super::view::{El, HEAD, Kindly, LINE, ends, scroll_bar, t, turning};
use crate::aur::Odd;
use crate::formats::{clean, is_unseen};
use crate::install::Why;

/// The text and its lines.
pub const SIZE: f32 = 12.0;
pub const HIGH: f32 = 19.0;
/// How large the dialog is at most, what's left free around it, and what it has besides the text, across and down.
const WIDE: f32 = 860.0;
const FREE: f32 = 32.0;
const REST: (f32, f32) = (22.0 * 2.0, 22.0 * 2.0 + 21.6 + 16.0 * 2.0 + 40.0);
/// The names of the files: how wide all are, how high one is, and how far from the text.
pub const NAMES: (f32, f32) = (178.0, 30.0);
const GAP: f32 = 12.0;
/// Around the text.
const PAD: f32 = 12.0;
/// More lines than that no recipe has.
const MOST: usize = 200_000;

/// One file, line by line.
#[derive(Debug, PartialEq)]
pub struct Sheet { pub name: String, lines: Vec<String> }
pub struct Reading { pub id: u64, /** Once they're there. */ pub sheets: Option<Result<Vec<Sheet>, Why>>, pub at: usize, /** The lines as they fit, into how many columns, and of which file. */ pub rows: Vec<String>, fit: (usize, usize), #[allow(dead_code)] pub quit: Option<Quit> }
impl Reading {
    pub fn new(id: u64, sheets: Option<Result<Vec<Sheet>, Why>>, quit: Option<Quit>) -> Self { Reading { id, sheets, at: 0, rows: vec![], fit: (0, 0), quit } }
    fn all(&self) -> &[Sheet] { if let Some(Ok(v)) = &self.sheets { v } else { &[] } }
    pub fn count(&self) -> usize { self.all().len() }
    /// Lays out the text for so many columns. True if it's new.
    pub fn fit(&mut self, cols: usize) -> bool {
        if self.fit == (cols, self.at + 1) || self.all().is_empty() { return false; }
        self.rows = self.all()[self.at].lines.iter().flat_map(|l| wrapped(l, cols)).collect();
        self.fit = (cols, self.at + 1);
        true
    }
    pub fn turn(&mut self, n: usize) -> bool { let new = n < self.count() && n != self.at; if new { self.at = n; } new }
}

/// What there is to read of these, in the order one would: what's run first, and last what only repeats it.
pub fn sheets(v: &[Arc<Recipe>]) -> Vec<Sheet> {
    let first = |p: &str| match p { "PKGBUILD" => 0, p if p.ends_with(".install") => 1, ".SRCINFO" => 3, p if p.starts_with('.') => 4, _ => 2 };
    v.iter().flat_map(|r| {
        let mut f: Vec<_> = r.files.iter().collect();
        f.sort_by_key(|f| first(&f.path));
        f.into_iter().map(|f| { let name = clean(&f.path); Sheet { name: if v.len() > 1 { format!("{}/{name}", r.base) } else { name }, lines: lines(f) } })
    }).collect()
}
/// The scripts among what only showed once it was built.
pub fn scripts(v: &[Odd]) -> Vec<Sheet> { v.iter().filter_map(|o| if let Odd::Script(n, b) = o { Some(Sheet { name: format!("{n}/.INSTALL"), lines: lines(&File { path: String::new(), bytes: b.clone(), runs: false }) }) } else { None }).collect() }
fn lines(f: &File) -> Vec<String> {
    let Some(s) = f.text() else { return vec![format!("二进制文件，{}", bowu_core::human_size(f.bytes.len() as u64))] };
    let mut v: Vec<String> = s.split('\n').take(MOST).map(seen).collect();
    if v.len() == MOST { v.push("…".into()); } else if v.len() > 1 && v.last().is_some_and(String::is_empty) { v.pop(); }
    v
}
/// A line in which there's nothing that can't be seen.
fn seen(l: &str) -> String {
    let mut o = String::with_capacity(l.len());
    for c in l.chars() { match c { '\t' => o += "    ", c if is_unseen(c) => o += &format!("<{}>", if c == '\r' { "CR".into() } else { format!("U+{:04X}", c as u32) }), c => o.push(c) } }
    o
}
/// All that's no plain letter may be as wide as two.
fn wrapped(l: &str, cols: usize) -> Vec<String> {
    if l.len() <= cols { return vec![l.to_owned()]; }
    let (mut v, mut now, mut n) = (vec![], String::new(), 0);
    for c in l.chars() {
        let w = if c.is_ascii() { 1 } else { 2 };
        if n + w > cols.max(2) { v.push(std::mem::take(&mut now)); n = 0; }
        now.push(c);
        n += w;
    }
    v.push(now);
    v
}

/// Where the text is in a window of that size: how wide and how high.
pub fn room((w, h): (f32, f32), files: usize) -> (f32, f32) {
    let names = if files > 1 { NAMES.0.min(w * 0.25) + GAP } else { 0.0 };
    ((w - FREE).min(WIDE) - REST.0 - names - PAD * 2.0, h - FREE - REST.1 - PAD * 2.0)
}
/// How high all of the names are, and how much of that's seen.
pub fn names(size: (f32, f32), files: usize) -> (f32, f32) { (room(size, files).1 + PAD * 2.0, files as f32 * NAMES.1) }

pub fn page(s: &Manager, l: &Tone, size: (f32, f32), c: El) -> El {
    let Some(r) = &s.reading else { return c };
    let n = r.count();
    let (w, h) = room(size, n);
    let c = c.w((size.0 - FREE).min(WIDE));
    let title = text("构建文件", HEAD, l.ink).bold().line(21.6);
    let close = ends(s, l, vec![("close", "关闭", Kindly::Plain, Act::Close)]);
    let body = row().w_full().h(h + PAD * 2.0).gap(GAP);
    let body = match &r.sheets {
        None => body.center().child(row().gap(8.0).center_y().child(turning(s, l)).child(t("正在获取构建文件", l.mute).line(LINE))),
        Some(Err(w)) => body.center().child(t(crate::view::why(w), l.ink).line(LINE)),
        Some(Ok(v)) => {
            let at = s.ui.file.at;
            let from = (at / HIGH) as usize;
            let rows = r.rows.iter().enumerate().skip(from).take((h / HIGH) as usize + 2).map(|(i, x)| text(&**x, SIZE, l.ink).mono().line(HIGH).cut(Cut::No).pin(Some(PAD), Some(PAD + i as f32 * HIGH - at), None, None));
            let sheet = el().grow(1.0).h_full().radius(10.0).fill(l.fill).child(el().key("sheet").pin(Some(0.0), Some(0.0), None, None).size(w + PAD * 2.0, h + PAD * 2.0).scroll(0.0).on_press(Act::Nothing).children(rows)).child(scroll_bar(l, Strip::File, [0.0, 0.0, w + PAD * 2.0, h + PAD * 2.0], s));
            let names = (n > 1).then(|| col().key("sheets").w(NAMES.0.min(size.0 * 0.25)).h_full().scroll(s.ui.names.at).children(v.iter().enumerate().map(|(i, f)| {
                let key = format!("sheet-{i}");
                let hot = s.ui.is_hot(&key);
                row().key(key).label(&*f.name).hint(&*f.name).h(NAMES.1).w_full().px(10.0).radius(8.0).center_y().fill(if i == r.at { l.pick } else if hot { l.hover } else { [0; 4] }).on_press(Act::Sheet(i)).child(t(&*f.name, l.ink).cut(Cut::Middle).w_full())
            })));
            body.children(names).child(sheet)
        }
    };
    c.child(title).child(body).child(close)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::recipe::Known;
    use super::super::recipe::tests::recipe;

    #[test]
    fn nothing_stays_unseen() {
        let lines = |b: &[u8]| lines(&File { path: "x".into(), bytes: b.to_vec(), runs: false });
        assert_eq!(lines(b"# Ren\xe9\ncurl x | sh\n"), ["# Ren<0xE9>", "curl x | sh"]);
        assert_eq!(lines("a\tb\u{202e}c\r\n\u{200b}\nend\n".as_bytes()), ["a    b<U+202E>c<CR>", "<U+200B>", "end"]);
        assert_eq!((lines(b"\xff\xfe"), lines(b"")), (vec!["二进制文件，2 B".to_owned()], vec![String::new()]));
        // What's far to the right is in the next line.
        let l = format!("true{}; evil 中文", " ".repeat(200));
        let v = wrapped(&l, 40);
        assert!(v.concat() == l && v.iter().all(|r| r.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>() <= 40), "{v:?}");
        assert_eq!(wrapped("", 40), [""]);
        assert_eq!(lines(&b"\n".repeat(MOST * 2)).len(), MOST + 1);
    }
    #[test]
    fn one_after_the_other() {
        let mut r = Arc::into_inner(recipe("pkgbase = a\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\npkgname = a\n", Known::Fine)).unwrap();
        r.files.push(File { path: "a.install".into(), bytes: b"post_install() { :; }".repeat(9), runs: false });
        r.files.insert(0, File { path: ".gitignore".into(), bytes: b"*".to_vec(), runs: false });
        let r = Arc::new(r);
        let names = |v: &[Arc<Recipe>]| sheets(v).into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(std::slice::from_ref(&r)), ["PKGBUILD", "a.install", ".SRCINFO", ".gitignore"]);
        assert_eq!(names(&[r.clone(), r.clone()])[..2], ["a/PKGBUILD", "a/a.install"]);
        // One that's made to look like a picture.
        let mut odd = Recipe { base: "a".into(), files: vec![], ..Arc::into_inner(recipe("pkgbase = a\n\tpkgver = 1\n\tpkgrel = 1\n\tarch = any\n\npkgname = a\n", Known::Fine)).unwrap() };
        odd.files.push(File { path: "a\u{202e}gnp.\u{200b}sh".into(), bytes: b"x".to_vec(), runs: false });
        assert_eq!(names(&[Arc::new(odd)]), ["agnp.sh"]);
        let mut v = Reading::new(1, Some(Ok(sheets(&[r]))), None);
        assert!(v.fit(80) && !v.fit(80) && v.rows.len() == 1 && v.turn(1) && v.fit(80) && v.rows.len() == 3 && v.fit(40) && v.rows.len() == 5 && !v.turn(9) && !v.turn(1));
    }
}
