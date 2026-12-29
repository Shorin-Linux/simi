//! What pacman and makepkg say, in the user's language.
//!
//! Both are run in English, since what they say is also read here. They bring their own translations, and those are put in place line by line.

use std::path::Path;

/// Something they say. What's filled in stands between the pieces, and in the translation it's known by its number.
struct Phrase { pieces: Vec<String>, to: Vec<Piece>, /** How many letters of it are certain. */ sure: usize }
enum Piece { Text(String), Filled(usize) }

/// Takes a text for `printf` apart. None if it's no such thing.
fn apart(s: &str) -> Option<Vec<Piece>> {
    let (mut v, mut now, mut n, mut c) = (vec![], String::new(), 0, s.chars().peekable());
    while let Some(x) = c.next() {
        if x != '%' { now.push(x); continue; }
        let mut how = String::new();
        loop { let x = c.next()?; how.push(x); if x.is_ascii_alphabetic() && !"hlzjtL".contains(x) || x == '%' { break; } if how.len() > 12 { return None; } }
        if how == "%" { now.push('%'); continue; }
        v.push(Piece::Text(std::mem::take(&mut now)));
        v.push(Piece::Filled(how.split_once('$').and_then(|h| h.0.parse::<usize>().ok()?.checked_sub(1)).unwrap_or(n)));
        n += 1;
    }
    v.push(Piece::Text(now));
    Some(v)
}

#[derive(Default)]
pub struct Tongue(Vec<Phrase>);
impl Tongue {
    /// Of pacman and makepkg, or of flatpak.
    pub fn new(lang: &str, flat: bool) -> Self {
        let mut t = Tongue::default();
        let short = lang.split('_').next().unwrap_or("");
        if short.is_empty() || lang.contains(['/', '.']) { return t; }
        for f in if flat { &["flatpak"][..] } else { &["pacman", "libalpm", "pacman-scripts"] } {
            if let Some(b) = [lang, short].iter().find_map(|l| std::fs::read(Path::new("/usr/share/locale").join(l).join(format!("LC_MESSAGES/{f}.mo"))).ok()) { t.learn(&b); }
        }
        t
    }
    /// One of gettext's compiled files.
    fn learn(&mut self, b: &[u8]) -> Option<()> {
        let n = |at: usize| Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?) as usize);
        if n(0)? != 0x950412de { return None; }
        let (count, from, to) = (n(8)?, n(12)?, n(16)?);
        let text = |at: usize| std::str::from_utf8(b.get(n(at + 4)?..)?.get(..n(at)?)?).ok();
        for i in 0..count.min(5000) {
            let (Some(a), Some(b)) = (text(from + i * 8), text(to + i * 8)) else { continue };
            let a = a.split_once('\u{4}').map_or(a, |a| a.1);
            // One of something, and more than one. Some languages don't tell those apart.
            let forms: Vec<&str> = b.split('\0').collect();
            for (k, a) in a.split('\0').enumerate() {
                let (Some(p), Some(to)) = (apart(a.trim()), apart(forms[k.min(forms.len() - 1)].trim())) else { continue };
                let pieces: Vec<String> = p.into_iter().filter_map(|p| match p { Piece::Text(t) => Some(t), _ => None }).collect();
                let sure = pieces.iter().map(|p| p.chars().filter(|c| c.is_alphabetic()).count()).sum();
                if sure > 1 && !b.is_empty() { self.0.push(Phrase { pieces, to, sure }); }
            }
        }
        Some(())
    }
    /// What `s` is a case of, as completely as possible.
    fn put(&self, s: &str, deep: u8) -> Option<String> {
        let mut best: Option<(&Phrase, Vec<&str>)> = None;
        for p in &self.0 {
            if best.as_ref().is_some_and(|b| b.0.sure >= p.sure) { continue; }
            let Some(mut rest) = s.strip_prefix(p.pieces[0].as_str()) else { continue };
            let (mut v, last) = (vec![], p.pieces.len() - 1);
            let fits = p.pieces[1..].iter().enumerate().all(|(i, t)| {
                let at = if i + 1 == last { if t.is_empty() { Some(rest.len()) } else { rest.strip_suffix(t.as_str()).map(str::len) } } else { rest.find(t.as_str()) };
                at.is_some_and(|at| { v.push(&rest[..at]); rest = &rest[at + t.len()..]; true })
            });
            if fits && rest.is_empty() { best = Some((p, v)); }
        }
        let (p, v) = best?;
        // Reasons in brackets are phrases of their own.
        Some(p.to.iter().map(|t| match t { Piece::Text(t) => t.clone(), Piece::Filled(i) => v.get(*i).map_or(String::new(), |s| if deep == 0 { self.put(s, 1) } else { None }.unwrap_or_else(|| (*s).to_owned())) }).collect())
    }
    /// `Total Installed Size:  1.03 MiB` and `Packages (2) a-1  b-2`: only what's in front is a phrase.
    fn list(&self, l: &str) -> Option<String> {
        let number = |s: &str| s.trim_start_matches(['(', '-']).starts_with(|c: char| c.is_ascii_digit());
        let at = l.find(":  ").map(|i| i + 1).or_else(|| l.find(" (")).filter(|i| number(l[*i..].trim_start()))?;
        Some(self.put(&l[..at], 1)? + &l[at..])
    }
    /// A line of theirs, if they have it in the user's language.
    pub fn say(&self, l: &str) -> String {
        if self.0.is_empty() { return l.to_owned(); }
        // What stands before it is the same everywhere.
        let mut at = l.len() - l.trim_start().len();
        for m in ["==> ", "-> ", ":: "] { if l[at..].starts_with(m) { at += m.len(); } }
        if l[at..].starts_with('(') && let Some(i) = l[at..].find(") ") && l[at + 1..at + i].bytes().all(|b| b.is_ascii_digit() || b"/ ".contains(&b)) { at += i + 2; }
        let (before, l) = l.split_at(at);
        let mut head = String::new();
        let mut l = l.trim_end();
        for m in ["error: ", "warning: ", "ERROR: ", "WARNING: "] { if let Some(r) = l.strip_prefix(m) { head = self.put(m.trim_end(), 1).map_or(m.into(), |h| if h.is_ascii() { h + " " } else { h }); l = r; } }
        // A file that's been checked, and how that went.
        let l = match l.rsplit_once(" ... ") { Some((f, how)) if self.put(how, 1).is_some() => format!("{f} … {}", self.put(how, 1).unwrap_or_default()), _ => self.put(l, 0).or_else(|| self.list(l)).unwrap_or_else(|| l.to_owned()) };
        let l = format!("{before}{head}{l}");
        match l.trim_end_matches('.') { w if w.len() + 3 <= l.len() && !w.is_empty() => format!("{w}…"), _ => l }
    }
}

/// A line that some program printed for a terminal, as one that can be shown: without colours, and only how it was in the end if it was written over. What's asked for behind an address may be a key.
pub fn bare(l: &str) -> String {
    let l = l.trim_end_matches(['\r', '\n']).rsplit('\r').next().unwrap_or("");
    let (mut out, mut c) = (String::new(), l.chars().peekable());
    while let Some(x) = c.next() {
        if x != '\u{1b}' { out.push(x); continue; }
        match c.next() {
            Some('[') => while c.next().is_some_and(|x| !('@'..='~').contains(&x)) {},
            // A title or a link, up to its end.
            Some(']') => while let Some(x) = c.next() { if x == '\u{7}' { break; } if x == '\u{1b}' { c.next(); break; } },
            Some('(' | ')') => { c.next(); }
            _ => {}
        }
    }
    let far = out.len() - out.trim_start().len();
    let l = crate::formats::clean(&out);
    let l: Vec<&str> = l.split(' ').map(|w| if w.contains("://") { w.split(['?', '#']).next().unwrap_or(w) } else { w }).collect();
    format!("{}{}", " ".repeat(far.min(8)), l.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mo(v: &[(&str, &str)]) -> Vec<u8> {
        let n = v.len() as u32;
        let (mut heads, mut body) = ([vec![], vec![]], vec![]);
        for side in 0..2 { for p in v { let s = [p.0, p.1][side]; heads[side].extend([s.len() as u32, 28 + n * 16 + body.len() as u32].map(u32::to_le_bytes).concat()); body.extend(s.as_bytes()); body.push(0); } }
        [[0x950412de, 0, n, 28, 28 + n * 8, 0, 0].map(u32::to_le_bytes).concat(), heads.concat(), body].concat()
    }
    #[test]
    fn puts_it_in_place() {
        let mut t = Tongue::default();
        t.learn(&mo(&[("Retrieving sources...", "正在获取源码..."), ("upgrading %s...\n", "正在更新 %s...\n"), ("Found %s", "找到 %s"), ("Passed", "通过"), ("Passed:", "通过:"), ("%s: %s", "%s：%s"), ("failed to commit transaction (%s)\n", "无法提交处理 (%s)\n"), ("conflicting files", "有冲突的文件"), ("error: ", "错误："), ("%s exists in both '%s' and '%s'\n", "“%2$s”和“%3$s”里都有 %1$s\n"), ("%zu package\0%zu packages", "%zu 个软件包"), ("100%% of %s", "%s 的 100%%"), ("Using %s to unpack", "")])).unwrap();
        for (l, want) in [
            ("==> Retrieving sources...", "==> 正在获取源码…"), ("  -> Found wps-office.deb", "  -> 找到 wps-office.deb"), ("(1/12) upgrading simv...", "(1/12) 正在更新 simv…"), ("    a b.rpm ... Passed", "    a b.rpm … 通过"),
            ("error: failed to commit transaction (conflicting files)", "错误：无法提交处理 (有冲突的文件)"), ("/a exists in both 'x' and 'y'", "“x”和“y”里都有 /a"), ("2 packages", "2 个软件包"), ("1 package", "1 个软件包"), ("100% of a", "a 的 100%"),
            ("a: b", "a: b"), ("gcc -o a a.c", "gcc -o a a.c"), ("", ""), ("  ", "  "), ("(x) y", "(x) y"), ("==> ", "==> "), ("(1/2) ", "(1/2) "), ("Passed:  -1.5 MiB", "通过:  -1.5 MiB"), ("Passed (2) a-1  b-2", "通过 (2) a-1  b-2"), ("Passed:  x", "Passed:  x"), ("Passed (x) 1", "Passed (x) 1"), ("Using a to unpack", "Using a to unpack"),
        ] { assert_eq!(t.say(l), want, "{l}"); }
        // Whatever is in such a file, it does no harm.
        let b = mo(&[("a %s", "b %s"), ("%", "x"), ("%999999999999d x", "y"), ("%9$s aa", "%9$s bb %1$s")]);
        for i in 0..b.len() { let mut c = b.clone(); c[i] ^= 0xff; let mut t = Tongue::default(); t.learn(&c); t.say("a b"); t.say("xx aa"); t.learn(&b[..i]); }
        assert_eq!(Tongue::new("../../x", false).say("a"), "a");
        // The real ones, if they're there. Seen with `--nocapture`.
        let t = Tongue::new("zh_CN", false);
        for l in ["==> Making package: a 1-1 (now)", "==> Retrieving sources...", "  -> Found a.deb", "==> Validating source files with sha256sums...", "    a.deb ... Passed", "    b.deb ... FAILED", "==> ERROR: One or more files did not pass the validity check!", "==> Extracting sources...", "  -> Extracting a.deb with bsdtar", "==> Entering fakeroot environment...", "==> Starting package()...", "==> Tidying install...", "  -> Removing libtool files...", "==> Checking for packaging issues...", "==> Creating package \"a\"...", "  -> Generating .PKGINFO file...", "  -> Compressing package...", "==> Leaving fakeroot environment.", "loading packages...", "resolving dependencies...", "looking for conflicting packages...", "Packages (2) a-1  b-2", "Total Installed Size:  1.03 MiB", "Net Upgrade Size:      -0.50 MiB", ":: Processing package changes...", "installing a...", "upgrading simv...", ":: Running post-transaction hooks...", "(1/3) Arming ConditionNeedsUpdate...", "error: failed to commit transaction (conflicting files)", "a: /usr/bin/a exists in filesystem", "Errors occurred, no packages were upgraded.", "Optional dependencies for a", "warning: a-1-1 is up to date -- reinstalling"] { println!("SAY {}", t.say(l)); }
    }
    #[test]
    fn bare_lines() {
        for (l, want) in [("\u{1b}[1;32m==>\u{1b}[0m a\u{1b}(B", "==> a"), ("10%\r50%\r100% done\r\n", "100% done"), ("  -> x\ty", "  -> x y"), ("get https://a.b/c.deb?t=1&k=secret now", "get https://a.b/c.deb now"), ("\u{1b}]8;;http://x\u{1b}\\a\u{7}", "a"), ("\u{1b}[", ""), ("a\u{202e}b\u{0}", "ab")] { assert_eq!(bare(l), want, "{l:?}"); }
        assert!(bare(&"x".repeat(1 << 20)).len() < 1 << 13);
    }
}
