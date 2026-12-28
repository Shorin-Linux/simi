//! Whether a recipe only packs what a program's makers give out, or changes how that behaves. Nobody has looked at one that's found by its name, so whatever can't be told counts as a change.

use std::collections::{HashMap, HashSet};

/// What a recipe's own files may be: they're only there for the menu, or to read.
const BESIDE: [&str; 21] = ["desktop", "png", "svg", "xpm", "ico", "xml", "install", "service", "conf", "sysusers", "tmpfiles", "md", "txt", "html", "pdf", "rtf", "1", "asc", "sig", "license", "changelog"];
/// Things that load something into a program that isn't its own.
const LOADED: [&str; 7] = ["LD_PRELOAD", "LD_AUDIT", "ld.so.preload", "NODE_OPTIONS", "JAVA_TOOL_OPTIONS", "-javaagent", "--add-needed"];
/// What it takes to unpack something and to put it in its place.
const TOOLS: [&str; 74] = [
    "ar", "bsdtar", "tar", "unzip", "gzip", "gunzip", "xz", "unxz", "zstd", "cp", "mv", "rm", "rmdir", "mkdir", "install", "ln", "chmod", "chown", "touch", "find", "xargs", "sed", "cat", "tee", "echo", "printf", "msg", "msg2", "warning", "error", "cd", "pushd", "popd", "ls", "stat", "file", "readlink", "realpath", "basename", "dirname",
    "grep", "awk", "cut", "sort", "head", "tail", "tr", "uniq", "wc", "od", "strings", "read", "test", "[", "true", "false", ":", "local", "declare", "export", "unset", "shopt", "set", "return", "exit", "break", "continue", "patchelf", "chrpath", "convert", "magick", "rsvg-convert", "desktop-file-edit", "desktop-file-install",
];
/// What makepkg itself runs of a recipe, and pacman of an `.install`.
const RUN: [&str; 6] = ["pkgver", "verify", "prepare", "build", "check", "package"];
const HOOKS: [&str; 6] = ["pre_install", "post_install", "pre_upgrade", "post_upgrade", "pre_remove", "post_remove"];
/// What it takes besides once a package is installed: the system learns of what's new.
const AFTER: [&str; 32] = [
    "update-desktop-database", "update-mime-database", "gtk-update-icon-cache", "xdg-icon-resource", "xdg-desktop-menu", "xdg-mime", "glib-compile-schemas", "fc-cache", "ldconfig", "systemctl", "systemd-sysusers", "systemd-tmpfiles", "udevadm", "getent", "groupadd", "groupdel", "useradd", "userdel", "usermod", "gpasswd", "setcap", "chgrp", "killall", "id", "sleep", "tput", "uname", "which", "hash", "unlink", "chattr", "apparmor_parser",
];

/// What changes the program in a recipe with these files. None if it's only packed.
pub fn changes(files: &[(String, Vec<u8>)]) -> Option<String> {
    let own: Vec<&str> = files.iter().map(|f| f.0.as_str()).filter(|n| *n != "PKGBUILD").collect();
    // What pacman runs may have any name. It only looks into a file that has one of these words, but nobody else needs them either.
    let named = files.iter().filter(|f| f.0 == "PKGBUILD").find_map(|f| Script::read(&String::from_utf8_lossy(&f.1)).map(|s| s.hooks(&own)));
    if let Some(Err(w)) = named { return Some(w); }
    let is_hook = |name: &str, text: &str| name.to_ascii_lowercase().ends_with(".install") || matches!(&named, Some(Ok(n)) if n.contains(&name)) || HOOKS.iter().any(|h| text.contains(h));
    for (name, b) in files {
        let text = String::from_utf8_lossy(b);
        let bare = || text.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
        if let Some(w) = LOADED.iter().find(|w| bare().contains(**w)) { return Some(format!("{name}: {w}")); }
        let run = |own: &[&str], hook: bool| Script::read(&text).map_or(Some("?".into()), |s| s.changes(own, hook));
        if name == "PKGBUILD" { if let Some(w) = run(&own, false) { return Some(w); } continue; }
        if is_hook(name, &text) { if let Some(w) = run(&[], true) { return Some(format!("{name}: {w}")); } }
        let low = name.to_ascii_lowercase();
        let end = low.rsplit(['.', '/']).next().unwrap_or("");
        let is_patch = matches!(end, "patch" | "diff") || text.lines().any(|l| l.starts_with("+++ ")) && text.lines().any(|l| l.starts_with("@@ "));
        let starts = (end == "sh" || !low.contains('.')) && ["#!/bin/sh", "#!/bin/bash", "#!/usr/bin/sh", "#!/usr/bin/bash", "#!/usr/bin/env sh", "#!/usr/bin/env bash"].contains(&text.lines().next().unwrap_or("").trim_end().trim_end_matches(" -e"));
        let ok = if is_patch { let mut t = text.lines().filter_map(|l| l.strip_prefix("+++ ")).peekable(); t.peek().is_some() && t.all(|t| is_menu(t.split('\t').next().unwrap_or("").trim())) }
            else { BESIDE.contains(&end) || ["license", "copying", "eula", "copyright"].iter().any(|w| low.starts_with(w)) || starts };
        if !ok { return Some(name.clone()); }
        if starts && !is_hook(name, &text) && let Some(w) = alters(&text) { return Some(format!("{name}: {w}")); }
    }
    None
}
/// Only read by a menu or the like.
fn is_menu(file: &str) -> bool { [".desktop", ".desktop.in", ".service", ".appdata.xml", ".metainfo.xml", ".appdata", ".png", ".svg"].iter().any(|e| file.ends_with(e)) || file.ends_with(".xml") && is_in(file, "/usr/share/") }
/// In that folder of the system, and not of the program's own.
fn is_in(file: &str, folder: &str) -> bool { file.split_once(folder).is_some_and(|(b, f)| !f.contains("..") && !b.contains("/opt") && !b.contains("/usr") && !b.contains("/lib")) }
/// Nothing that's written there has to do with how the program runs.
fn is_harmless(file: &str) -> bool { file == "/dev/null" || is_menu(file) || ["/usr/share/applications/", "/usr/share/licenses/", "/usr/share/doc/", "/usr/lib/sysusers.d/", "/usr/lib/tmpfiles.d/"].iter().any(|d| is_in(file, d)) }

/// What a script that starts a program does to it first, if anything: a changed copy that's loaded in its place is as good as a change.
fn alters(s: &str) -> Option<String> {
    let s = s.replace("\\\n", " ");
    for l in s.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        // Nobody writes those by hand.
        if l.len() > 4096 { return Some("?".into()); }
        let w: Vec<&str> = l.split(|c: char| c.is_whitespace() || ";|&()`\"'{}<>".contains(c)).filter(|w| !w.is_empty()).map(|w| if w.starts_with('-') { w } else { w.rsplit('/').next().unwrap_or(w) }).collect();
        // Into a file, not only out of the way or to the other output.
        let writes = || l.match_indices('>').any(|(i, _)| { let t = l[i + 1..].trim_start_matches(['>', '|']).trim_start(); !t.starts_with('&') && !t.starts_with("/dev/null") && !l[i + 1..].starts_with('>') });
        for (i, x) in w.iter().enumerate() {
            let has = |f: &dyn Fn(&str) -> bool| w[i + 1..].iter().any(|w| f(w));
            let bad = match *x {
                "patch" | "asar" | "bspatch" | "xdelta3" | "ed" | "ex" => true,
                "--require" | "--import" => true,
                "sed" | "gsed" | "perl" | "awk" | "gawk" => writes() || has(&|w| w.starts_with("--in-place") || w == "inplace" || w.starts_with('-') && !w.starts_with("--") && w.contains('i')) || l.contains("tee"),
                x if x.starts_with("--require=") || x.starts_with("--import=") => true,
                x if x.starts_with("electron") || x == "node" => has(&|w| w == "-r"),
                _ => false,
            };
            if bad { return Some((*x).into()); }
        }
    }
    None
}

/// One command: its words without quotes, and the files it writes to.
#[derive(Default, Debug, Clone, PartialEq)]
struct Command { words: Vec<String>, to: Vec<String>, /** Where it adds something to a file. */ more: Vec<String>, /** The text it gets, by its number. */ text: Option<usize>, /** The file it gets. */ input: Option<String>, /** What it gets something from. */ from: Option<Box<Command>> }
impl Command { fn steps(&self) -> usize { std::iter::successors(self.from.as_deref(), |c| c.from.as_deref()).count() } }
/// The commands of a shell script: those of each function, and the others under "". A `(` and a `)` are commands of their own.
struct Script { all: HashMap<String, Vec<Command>>, /** Everything a variable is ever set to, a `?` for what's not known. */ sets: HashMap<String, Vec<String>>, texts: Vec<String>, /** So much is looked at. One made to take for ever isn't. */ left: std::cell::Cell<u32> }

struct Reader<'a> { s: &'a [u8], i: usize, out: HashMap<String, Vec<Command>>, within: Vec<(String, usize)>, depth: usize, /** How many a `case` is within. */ cases: usize, /** Brackets within brackets. */ deep: usize, /** Where the texts end that come after this line, and their numbers. */ here: Vec<(String, usize)>, sets: HashMap<String, Vec<String>>, texts: Vec<String> }
impl Reader<'_> {
    fn at(&self, n: usize) -> u8 { self.s.get(self.i + n).copied().unwrap_or(0) }
    fn put(&mut self, c: Command) {
        match c.words.first().map(String::as_str) {
            Some("local" | "declare" | "export" | "readonly" | "typeset") => for w in &c.words[1..] { self.learn(w); },
            Some("read") => for w in &c.words[1..] { self.learn(&format!("{w}=?")); },
            _ => {}
        }
        if !c.words.is_empty() || !c.to.is_empty() || !c.more.is_empty() { let f = self.within.last().map_or(String::new(), |w| w.0.clone()); self.out.entry(f).or_default().push(c); }
    }
    fn learn(&mut self, w: &str) { if is_set(w) && let Some((n, v)) = w.split_once('=') { let (all, v) = (self.sets.entry(n.trim_end_matches('+').to_owned()).or_default(), if n.ends_with('+') { "?" } else { v }); if !all.iter().any(|a| a == v) { all.push(v.to_owned()); } } }
    /// Until a line's end, or the bracket that ends this part.
    fn commands(&mut self, end: u8) -> Option<()> {
        self.deep += 1;
        if self.deep > 80 { return None; }
        let mark = |s: &mut Self, w: &str| if end == b')' { s.put(Command { words: vec![w.into()], ..Default::default() }); };
        mark(self, "(");
        self.part(end)?;
        mark(self, ")");
        self.deep -= 1;
        Some(())
    }
    fn part(&mut self, end: u8) -> Option<()> {
        let mut c = Command::default();
        loop {
            match self.at(0) {
                0 => { self.put(c); return (end == 0).then_some(()); }
                b' ' | b'\t' | b'\r' => self.i += 1,
                b'\\' if self.at(1) == b'\n' => self.i += 2,
                b'#' => while !matches!(self.at(0), 0 | b'\n') { self.i += 1; },
                b'\n' => { self.put(std::mem::take(&mut c)); self.i += 1; self.skip_texts()?; }
                b';' if self.at(1) == b';' && self.cases > 0 => { self.put(std::mem::take(&mut c)); self.i += 2; self.pattern()?; }
                // Only some of what's before that, or a long line would take for ever.
                b'|' if self.at(1) != b'|' => { self.put(c.clone()); if c.steps() > 8 { c.from = None; } c = Command { from: Some(Box::new(c)), ..Default::default() }; self.i += 1 + usize::from(self.at(1) == b'&'); }
                b';' | b'|' => { self.put(std::mem::take(&mut c)); self.i += 1; }
                b'&' if self.at(1) != b'>' => { self.put(std::mem::take(&mut c)); self.i += 1; }
                b')' if end == b')' => { self.put(c); self.i += 1; return Some(()); }
                b')' => return None,
                b'(' if self.at(1) == b')' && c.words.len() == 1 => { self.i += 2; self.within.push((c.words.pop()?, self.depth)); }
                b'(' if self.at(1) == b'(' => { while !(self.at(0) == b')' && self.at(1) == b')') { if self.at(0) == 0 { return None; } self.i += 1; } self.i += 2; }
                b'(' => { self.i += 1; self.commands(b')')?; }
                b'<' | b'>' | b'&' => self.redirect(&mut c)?,
                _ => {
                    let (w, plain) = self.word()?;
                    match (w.as_str(), plain && c.words.is_empty()) {
                        ("{", true) => self.depth += 1,
                        ("}", true) => { self.depth = self.depth.checked_sub(1)?; self.put(std::mem::take(&mut c)); while self.within.last().is_some_and(|w| w.1 == self.depth) { self.within.pop(); } }
                        ("if" | "then" | "elif" | "else" | "fi" | "while" | "until" | "do" | "done" | "!" | "time", true) => {}
                        ("esac", true) => self.cases = self.cases.checked_sub(1)?,
                        ("case", true) => { self.blank(); self.word()?; self.blank(); if self.word()?.0 != "in" { return None; } self.cases += 1; self.pattern()?; }
                        ("[[", true) => while { self.blank(); let w = self.test()?; w != "]]" } {},
                        // Only a name and values, until the line's end.
                        ("for", true) => { self.blank(); let n = self.word()?.0; self.learn(&format!("{n}=?")); while { self.blank(); !matches!(self.at(0), 0 | b'\n' | b';') } { self.word()?; } }
                        // What's in it was read as part of the word.
                        _ if c.words.is_empty() && is_set(&w) => self.learn(&w),
                        _ => c.words.push(w),
                    }
                    // A number that says what's redirected.
                    if matches!(self.at(0), b'<' | b'>') && c.words.last().is_some_and(|w| w.len() == 1 && w.as_bytes()[0].is_ascii_digit()) { c.words.pop(); }
                }
            }
        }
    }
    fn blank(&mut self) { loop { match self.at(0) { b' ' | b'\t' => self.i += 1, b'\\' if self.at(1) == b'\n' => self.i += 2, _ => return } } }
    /// What a `case` compares with.
    fn pattern(&mut self) -> Option<()> {
        loop { match self.at(0) { b' ' | b'\t' | b'\r' | b'\n' => self.i += 1, b'#' => while !matches!(self.at(0), 0 | b'\n') { self.i += 1; }, _ => break } }
        if self.s[self.i..].starts_with(b"esac") { return Some(()); }
        while self.at(0) != b')' { if matches!(self.at(0), 0 | b'\n' | b'`') || self.at(0) == b'$' && self.at(1) == b'(' { return None; } self.i += 1; }
        self.i += 1;
        Some(())
    }
    /// A piece of a comparison, which means nothing here except for commands within it.
    fn test(&mut self) -> Option<String> { while self.at(0) == b'\n' { self.i += 1; self.blank(); } if matches!(self.at(0), b'(' | b')' | b'<' | b'>' | b'&' | b'|' | b';' | b'#') { self.i += 1; return Some(String::new()); } Some(self.word()?.0) }
    fn redirect(&mut self, c: &mut Command) -> Option<()> {
        if self.at(0) == b'<' && self.at(1) == b'<' && self.at(2) != b'<' {
            self.i += 2 + usize::from(self.at(2) == b'-');
            self.blank();
            let end = self.word()?.0;
            self.here.push((end, self.texts.len()));
            c.text = Some(self.texts.len());
            self.texts.push(String::new());
            return Some(());
        }
        if matches!(self.at(0), b'<' | b'>') && self.at(1) == b'(' { self.i += 2; self.commands(b')')?; c.words.push("/dev/fd/9".into()); return Some(()); }
        let (mut out, from) = (false, self.i);
        while matches!(self.at(0), b'<' | b'>' | b'&' | b'|') { out |= self.at(0) == b'>'; self.i += 1; }
        let how = &self.s[from..self.i];
        self.blank();
        if matches!(self.at(0), b'<' | b'>') && self.at(1) == b'(' { self.i += 2; return self.commands(b')'); }
        let w = self.word()?.0;
        if how == b"<<<" { c.text = Some(self.texts.len()); self.texts.push(w); }
        else if !out { c.input = Some(w); }
        else if !w.bytes().all(|b| b.is_ascii_digit() || b == b'-') { if how.ends_with(b">>") { c.more.push(w); } else { c.to.push(w); } }
        Some(())
    }
    fn skip_texts(&mut self) -> Option<()> {
        for (end, n) in std::mem::take(&mut self.here) {
            loop {
                if self.at(0) == 0 { return None; }
                let k = self.s[self.i..].iter().position(|b| *b == b'\n').unwrap_or(self.s.len() - self.i);
                let l = String::from_utf8_lossy(&self.s[self.i..self.i + k]).trim_start_matches('\t').to_owned();
                self.i += k + usize::from(self.at(k) == b'\n');
                if l == end { break; }
                self.texts[n] += &l;
                self.texts[n].push('\n');
            }
        }
        Some(())
    }
    /// The next word, and whether nothing in it was quoted.
    fn word(&mut self) -> Option<(String, bool)> {
        let (mut w, mut plain, from) = (vec![], true, self.i);
        self.deep += 1;
        if self.deep > 80 { return None; }
        loop {
            match self.at(0) {
                b'\'' => { plain = false; self.i += 1; while self.at(0) != b'\'' { if self.at(0) == 0 { return None; } w.push(self.at(0)); self.i += 1; } self.i += 1; }
                b'"' => { plain = false; self.i += 1; while self.at(0) != b'"' { self.inner(&mut w)?; } self.i += 1; }
                b'\\' => { plain = false; if self.at(1) != b'\n' { w.push(self.at(1)); } self.i += 2; }
                // A list: only values.
                b'(' if w.ends_with(b"=") => { self.i += 1; loop { while matches!(self.at(0), b' ' | b'\t' | b'\n' | b'\r') { self.i += 1; } match self.at(0) { b')' => break, b'#' => while !matches!(self.at(0), 0 | b'\n') { self.i += 1; }, b'(' | b'<' | b'>' | b'&' | b'|' | b';' => return None, _ => { self.word()?; } } } self.i += 1; }
                0 | b' ' | b'\t' | b'\r' | b'\n' | b';' | b'|' | b'&' | b'(' | b')' | b'<' | b'>' => break,
                _ => self.inner(&mut w)?,
            }
        }
        self.deep -= 1;
        (self.i > from).then(|| (String::from_utf8_lossy(&w).into_owned(), plain))
    }
    /// What means the same within double quotes and without any.
    fn inner(&mut self, w: &mut Vec<u8>) -> Option<()> {
        match (self.at(0), self.at(1), self.at(2)) {
            (0, ..) => return None,
            (b'\\', n, _) if n != 0 => { if !matches!(n, b'$' | b'`' | b'"' | b'\\' | b'\n') { w.push(b'\\'); } if n != b'\n' { w.push(n); } self.i += 2; }
            (b'$', b'(', b'(') => { while !(self.at(0) == b')' && self.at(1) == b')') { if self.at(0) == 0 { return None; } self.i += 1; } self.i += 2; w.extend(b"$0"); }
            (b'$', b'(', _) => { self.i += 2; self.commands(b')')?; w.extend(b"$()"); }
            (b'`', ..) => return None,
            (b'$', b'{', _) => {
                w.extend(b"${");
                self.i += 2;
                self.deep += 1;
                if self.deep > 80 { return None; }
                while self.at(0) != b'}' { if self.at(0) == b'"' || self.at(0) == b'\'' { self.i += 1; } else { self.inner(w)?; } }
                self.i += 1;
                self.deep -= 1;
                w.push(b'}');
            }
            (b, ..) => { w.push(b); self.i += 1; }
        }
        Some(())
    }
}
fn is_set(w: &str) -> bool { w.split_once('=').is_some_and(|(n, _)| { let n = n.strip_suffix('+').unwrap_or(n); let n = n.split('[').next().unwrap_or(""); !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') }) }

impl Script {
    /// None if it's written in a way that isn't understood here. A shell goes on after a 0, which is the end here.
    fn read(s: &str) -> Option<Self> {
        if s.contains('\0') { return None; }
        let mut r = Reader { s: s.as_bytes(), i: 0, out: HashMap::new(), within: vec![], depth: 0, cases: 0, deep: 0, here: vec![], sets: HashMap::new(), texts: vec![] };
        r.commands(0)?;
        (r.within.is_empty() && r.depth == 0 && r.cases == 0 && r.here.is_empty()).then_some(Script { all: r.out, sets: r.sets, texts: r.texts, left: std::cell::Cell::new(200_000) })
    }
    fn is_over(&self) -> bool { self.left.set(self.left.get().saturating_sub(1)); self.left.get() == 0 }
    /// The only value a variable ever has.
    fn value(&self, name: &str) -> Option<&str> { self.sets.get(name).filter(|v| v.len() == 1 && v[0] != "?" && !v[0].is_empty()).map(|v| v[0].as_str()) }
    /// With what's known of the variables put in.
    fn full(&self, s: &str, deep: u8) -> String {
        let (mut out, mut rest) = (String::new(), s);
        while let Some((a, b)) = rest.split_once('$').filter(|_| out.len() < 1024 && !self.is_over()) {
            out += a;
            let (name, after) = match b.strip_prefix('{').and_then(|b| b.split_once('}')) { Some(x) => x, None => b.split_at(b.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(b.len())) };
            // `${name%-bin}` and `${name%-*}` are common.
            let (n, cut) = name.split_once('%').unwrap_or((name, ""));
            match self.value(n).filter(|_| deep < 5).map(|v| self.full(v, deep + 1)) {
                Some(v) if name == n => out += &v,
                Some(v) if cut == "-*" => out += v.rsplit_once('-').map_or(v.as_str(), |v| v.0),
                Some(v) if !cut.contains(['%', '*', '?', '[', '$']) => out += v.strip_suffix(cut).unwrap_or(&v),
                _ => { out.push('$'); out += if name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { name.to_owned() } else { format!("{{{name}}}") }.as_str(); }
            }
            rest = after;
        }
        out + rest
    }
    /// A path as seen from a folder, always written in the same way.
    fn at(&self, folder: &str, p: &str) -> String {
        let p = self.full(p, 0);
        let p = if p.starts_with(['/', '$']) { p } else { format!("{folder}/{p}") };
        if p.len() > 1024 { return "?".into(); }
        let (abs, parts) = (p.starts_with('/'), p.split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/"));
        if abs { format!("/{parts}") } else { parts }
    }

    /// Which of its own files a recipe has pacman run, as far as that can be told, or what it says about one that isn't there.
    fn hooks<'a>(&self, own: &[&'a str]) -> Result<Vec<&'a str>, String> {
        // Nobody has those in a recipe itself.
        if let Some(h) = self.all.keys().find(|n| HOOKS.contains(&n.as_str())) { return Err(h.clone()); }
        let mut all = vec![];
        for v in self.sets.iter().filter(|s| s.0.split('[').next() == Some("install")).flat_map(|s| s.1).filter(|v| !v.is_empty()) {
            // Of one with something unknown in it, what's before and after that. It would be the same name in another folder if it had one.
            let f = if v == "?" { "*".into() } else { gaps(&self.full(v, 0)) };
            let f = f.trim_start_matches("./");
            let (from, to) = (f.split('*').next().unwrap_or(""), f.rsplit('*').next().unwrap_or(""));
            let fits = |n: &&&str| if f.contains('*') { !f.contains('/') && n.len() >= from.len() + to.len() && n.starts_with(from) && n.ends_with(to) } else { **n == f };
            let some: Vec<&str> = own.iter().filter(fits).copied().collect();
            if some.is_empty() { return Err(format!("install={v}")); }
            all.extend(some);
        }
        Ok(all)
    }
    /// `own` are the files beside it. For pacman's own functions if `hook` is set.
    fn changes(&self, own: &[&str], hook: bool) -> Option<String> {
        let mut next: Vec<&str> = self.all.keys().map(String::as_str).filter(|n| n.is_empty() || if hook { HOOKS.contains(n) } else { RUN.contains(n) || n.starts_with("package_") }).collect();
        next.sort_unstable();
        let mut seen: HashSet<&str> = next.iter().copied().collect();
        // Everything that runs, each with the folder it runs in. One that's called may be anywhere.
        let mut run: Vec<(&Command, String)> = vec![];
        let first = next.len();
        for i in 0.. {
            let Some(f) = next.get(i).copied() else { break };
            let (mut at, mut before) = (if i >= first { "?" } else if hook { "/" } else { "$srcdir" }.to_owned(), vec![]);
            for c in self.all.get(f).into_iter().flatten() {
                match c.words.first().map(String::as_str) {
                    Some("(") => { before.push(at.clone()); continue; }
                    Some(")" | "popd") => { at = before.pop().unwrap_or("?".into()); if c.words[0] == ")" { continue; } }
                    Some(w @ ("cd" | "pushd")) => { if w == "pushd" { before.push(at.clone()); } at = match c.words.iter().skip(1).find(|w| *w != "--") { Some(d) if d != "-" && !d.contains("..") => self.at(&at, d), _ => "?".into() }; }
                    _ => {}
                }
                run.push((c, at.clone()));
                if let Some((n, _)) = c.words.first().and_then(|w| self.all.get_key_value(w)) && seen.insert(n) { next.push(n); }
            }
        }
        // Files that are known to have come with the recipe. Once more, since functions may stand in any order.
        let mut ours: HashSet<String> = own.iter().map(|n| format!("$srcdir/{n}")).collect();
        for _ in 0..2 { for (c, at) in &run { let new = self.places(c, at, &ours); ours.extend(new); } }
        run.iter().find_map(|(c, at)| self.wrong(c, at, &ours, hook, 0)).or(self.is_over().then(|| "?".into()))
    }
    /// Where a command puts a file that's the recipe's own.
    fn places(&self, c: &Command, at: &str, ours: &HashSet<String>) -> Vec<String> {
        let mut v: Vec<String> = if self.is_ours(c, at, ours) { written(c).into_iter().filter(|t| !t.1).map(|t| self.at(at, t.0)).filter(|t| is_start(t)).collect() } else { vec![] };
        if let Some((from, to, folder)) = copied(&c.words) && from.iter().all(|f| ours.contains(&self.at(at, f))) {
            let to = self.at(at, to);
            v.extend(from.iter().map(|f| format!("{to}/{}", self.at(at, f).rsplit('/').next().unwrap_or(""))));
            if !folder { v.push(to); }
        }
        // Whatever's in there isn't known.
        v.retain(|p| !p.contains("$()"));
        v
    }
    /// Whether nothing but the recipe's own words comes out of a command.
    fn is_ours(&self, c: &Command, at: &str, ours: &HashSet<String>) -> bool {
        let given = || c.text.is_some() || c.input.as_ref().is_some_and(|f| ours.contains(&self.at(at, f))) || c.from.as_ref().is_some_and(|f| self.is_ours(f, at, ours));
        let all = |f: &[&str]| if f.is_empty() { given() } else { f.iter().all(|f| if ["-", "/dev/stdin", "/dev/fd/0"].contains(f) { given() } else { ours.contains(&self.at(at, f)) }) };
        let w: Vec<&str> = c.words.iter().map(String::as_str).collect();
        match w.first() {
            Some(&"echo" | &"printf") => !w.iter().any(|w| w.contains("$()")),
            Some(&"cat") => all(&w[1..].iter().copied().filter(|w| *w == "-" || !w.starts_with('-')).collect::<Vec<_>>()),
            Some(&"sed") => edit(&w).is_some_and(|e| !e.place && all(&e.files)),
            Some(&"tee" | &"install" | &"cp") => given(),
            _ => false,
        }
    }
    /// All that a command has to say.
    fn said(&self, c: &Command) -> String { c.words.iter().map(String::as_str).chain(c.text.and_then(|t| self.texts.get(t)).map(String::as_str)).collect::<Vec<_>>().join("\n") + "\n" + &c.from.as_ref().map_or(String::new(), |f| self.said(f)) }

    /// What a command does that packing doesn't take.
    fn wrong(&self, c: &Command, at: &str, ours: &HashSet<String>, hook: bool, deep: u8) -> Option<String> {
        if deep > 8 || self.is_over() { return Some("?".into()); }
        let w: Vec<&str> = c.words.iter().map(String::as_str).collect();
        for (t, _) in written(c) {
            let p = self.at(at, t);
            if is_harmless(&p) { continue; }
            // A script that starts it. It's only known what's in there if the recipe says it, or has it beside.
            if hook || p.ends_with(".install") || !ours.contains(&p) || !self.is_ours(c, at, ours) { return Some(format!("> {t}")); }
            let said = self.said(c);
            if let Some(w) = alters(&said).or_else(|| HOOKS.iter().find(|h| said.contains(**h)).map(|h| h.to_string())) { return Some(format!("{t}: {w}")); }
        }
        let first = *w.first()?;
        if self.all.contains_key(first) { return None; }
        // One that a variable has, whichever that is.
        if let Some(n) = first.strip_prefix('$').map(|n| n.trim_matches(['{', '}'])) && let Some(v) = self.sets.get(n) {
            return v.iter().find_map(|v| if v.trim().is_empty() || v.starts_with('$') { Some(first.into()) } else { self.wrong(&Command { words: v.split_whitespace().map(str::to_owned).chain(c.words[1..].iter().cloned()).collect(), ..Default::default() }, at, ours, hook, deep + 1) });
        }
        if !TOOLS.contains(&first) {
            // The program itself may have something to do, as its makers' own package would have it.
            let known = hook && (AFTER.contains(&first) || first == "command" && w.get(1) == Some(&"-v") || first == "unshare" && w.last() == Some(&"true") || first == "pacman" && w.get(1).is_some_and(|w| w.starts_with("-Q")) || { let p = self.at("?", first); p.starts_with("/opt/") && !p.contains("/../") });
            return (!known).then(|| first.into());
        }
        let within = |i: usize| self.wrong(&Command { words: c.words[i..].to_vec(), ..Default::default() }, at, ours, hook, deep + 1);
        let bad = |w: &str| Some(format!("{first} {w}"));
        match first {
            "sed" => {
                let Some(e) = edit(&w) else { return bad("?") };
                if !e.place { return None; }
                if e.files.is_empty() { return bad(""); }
                for f in &e.files { let p = self.at(at, f); if !is_harmless(&p) && (hook || !ours.contains(&p) || e.scripts.iter().any(|s| alters(s).is_some())) { return bad(f); } }
            }
            "awk" => if !only_reads(&w) { return bad("?"); },
            "tar" | "bsdtar" => if let Some(o) = runs(&w) { return bad(o); },
            "install" => if let Some(o) = w.iter().find(|w| w.starts_with("--strip-")) { return bad(o); },
            "sort" => if let Some(o) = w.iter().find(|w| w.starts_with("--co") || w.starts_with("--o") || w.starts_with('-') && !w.starts_with("--") && w.contains('o')) { return bad(o); },
            "xargs" => {
                let (i, put) = match given(&w) { Ok(x) => x, Err(o) => return bad(o) };
                let Some(x) = w.get(i) else { return None };
                // A command that's put together from what it's given, or one that may get its options from there. Names that `find` gives start with a path.
                let paths = c.from.as_ref().is_some_and(|f| f.words.first().is_some_and(|w| w == "find") && !f.words.iter().any(|w| w.contains("print")));
                if put.is_some_and(|p| p.is_empty() || x.contains(p)) || !paths && ["sed", "awk", "tar", "bsdtar", "sort", "install", "find", "xargs"].contains(x) { return bad(x); }
                return within(i);
            }
            "find" => for i in 1..w.len() {
                if w[i].starts_with("-fprint") || w[i] == "-fls" { return bad(w[i]); }
                if !matches!(w[i - 1], "-exec" | "-execdir" | "-ok" | "-okdir") { continue; }
                if matches!(w[i], "sh" | "bash") && w.get(i + 1) == Some(&"-c") { if let Some(x) = w.get(i + 2).map_or(Some("sh".into()), |s| Script::read(s).map_or(Some("sh".into()), |s| s.changes(&[], hook))) { return Some(x); } }
                else if let Some(x) = within(i) { return Some(x); }
            },
            _ => {}
        }
        None
    }
}
/// A script that starts the program, where those belong.
fn is_start(p: &str) -> bool { ["$pkgdir/usr/bin/", "$srcdir/usr/bin/"].iter().any(|d| p.strip_prefix(d).is_some_and(|n| !n.is_empty() && !n.contains('/'))) || p.strip_prefix("$srcdir/").is_some_and(|n| n.ends_with(".sh") && !n.contains('/')) }
/// Whatever a command writes what it was given or says itself to. True if there was something in it before.
fn written(c: &Command) -> Vec<(&str, bool)> {
    let mut v: Vec<(&str, bool)> = c.to.iter().map(|t| (t.as_str(), false)).chain(c.more.iter().map(|t| (t.as_str(), true))).collect();
    let w = &c.words;
    match w.first().map(String::as_str) {
        Some("tee") => { let more = w.iter().any(|w| w == "--append" || w.starts_with("-a")); v.extend(w[1..].iter().filter(|f| !f.starts_with('-')).map(|f| (f.as_str(), more))); }
        Some("install" | "cp") if w.iter().any(|w| w.starts_with("/dev/")) => v.push((copied(w).filter(|c| !c.2 && c.0.len() == 1).map_or("?", |c| c.1), false)),
        _ => {}
    }
    v
}
/// Which files are copied where, and whether that's a folder for sure.
fn copied(w: &[String]) -> Option<(Vec<&str>, &str, bool)> {
    if !matches!(w.first()?.as_str(), "install" | "cp" | "mv") { return None; }
    let (mut v, mut folder, mut i) = (vec![], None, 1);
    while i < w.len() {
        let o = w[i].as_str();
        if let Some(d) = o.strip_prefix("--target-directory=") { folder = Some(d); }
        else if o.starts_with('-') && !o.starts_with("--") && o.len() > 1 {
            // The first letter that wants something has what's behind it, or the next word.
            if let Some(k) = o.find(['t', 'm', 'o', 'g', 'S']).filter(|_| w[0] == "install" || o.contains('t')) {
                let v = if k + 1 < o.len() { &o[k + 1..] } else { i += 1; w.get(i)?.as_str() };
                if o.as_bytes()[k] == b't' { folder = Some(v); }
            }
            if w[0] == "install" && o.contains('d') { return None; }
        } else if !o.starts_with("--") { v.push(o); }
        i += 1;
    }
    let to = match folder { Some(d) => d, None => v.pop()? };
    (!v.is_empty()).then_some((v, to, folder.is_some() || to.ends_with('/')))
}

/// What a `sed` is told. None if it's told to run something or to write files, or isn't understood.
struct Edit<'a> { scripts: Vec<&'a str>, files: Vec<&'a str>, place: bool }
fn edit<'a>(w: &[&'a str]) -> Option<Edit<'a>> {
    let (mut e, mut rest, mut i) = (Edit { scripts: vec![], files: vec![], place: false }, vec![], 1);
    while i < w.len() {
        match w[i] {
            "--expression" => { i += 1; e.scripts.push(w.get(i)?); }
            "--quiet" | "--silent" | "--regexp-extended" | "--separate" | "--null-data" | "--posix" | "--follow-symlinks" => {}
            o if o.starts_with("--") => if let Some(s) = o.strip_prefix("--expression=") { e.scripts.push(s); } else if o == "--in-place" || o.starts_with("--in-place=") { e.place = true; } else { return None; },
            o if o.starts_with('-') && o.len() > 1 => {
                let k = o.find('i');
                e.place |= k.is_some();
                let o = &o[1..k.unwrap_or(o.len())];
                match o.find(['e', 'f', 'l']) { Some(k) if o.as_bytes()[k] == b'e' => if k + 1 < o.len() { e.scripts.push(&o[k + 1..]); } else { i += 1; e.scripts.push(w.get(i)?); }, Some(_) => return None, None => {} }
            }
            o => rest.push(o),
        }
        i += 1;
    }
    if e.scripts.is_empty() { if rest.is_empty() { return None; } e.scripts.push(rest.remove(0)); }
    e.files = rest;
    // Each goes on in the next.
    only_edits(&e.scripts.join("\n")).then_some(e)
}
/// Whether a script for `sed` does nothing but edit. It could run commands too, and write to any file.
fn only_edits(s: &str) -> bool {
    // What the shell puts in isn't known, but it's hardly a sign that means something here.
    let mut t = String::new();
    let mut rest = s;
    while let Some((a, b)) = rest.split_once("${") { t += a; t.push('x'); rest = b.split_once('}').map_or("", |b| b.1); }
    t += rest;
    let b = t.as_bytes();
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    // Behind the next one of these.
    let past = |mut i: usize, end: u8, search: bool| loop { match at(i) { 0 => return None, b'\\' => i += 2, c if c == end => return Some(i + 1), b'[' if search => { i += 1 + usize::from(at(i + 1) == b'^'); i += 1; while at(i) != b']' { if at(i) == 0 { return None; } i += 1; } } _ => i += 1 } };
    let line = |mut i: usize| { while !matches!(at(i), 0 | b'\n') { i += if at(i) == b'\\' { 2 } else { 1 }; } i };
    let mut i = 0;
    let mut one = || -> Option<bool> {
        while matches!(at(i), b' ' | b'\t' | b'\n' | b';' | b'}') { i += 1; }
        if i >= b.len() { return Some(false); }
        // Where it applies.
        loop {
            match at(i) {
                b'0'..=b'9' | b'$' | b',' | b'+' | b'~' | b' ' | b'!' => i += 1,
                b'/' => i = past(i + 1, b'/', true)?, b'\\' => i = past(i + 2, at(i + 1), true)?,
                b'I' | b'M' if i > 0 && at(i - 1) != b' ' => i += 1,
                _ => break,
            }
        }
        let c = at(i);
        i += 1;
        match c {
            b'{' | b'd' | b'D' | b'p' | b'P' | b'g' | b'G' | b'h' | b'H' | b'x' | b'n' | b'N' | b'=' | b'z' | b'l' | b'q' | b'Q' => {}
            b's' | b'y' => { let d = at(i); i = past(past(i + 1, d, c == b's')?, d, false)?; if c == b's' { while matches!(at(i), b'g' | b'p' | b'i' | b'I' | b'm' | b'M' | b'0'..=b'9') { i += 1; } } if !matches!(at(i), 0 | b' ' | b'\t' | b'\n' | b';' | b'}') { return None; } }
            b'a' | b'i' | b'c' | b':' | b'b' | b't' | b'T' | b'#' | b'r' => i = line(i),
            _ => return None,
        }
        Some(true)
    };
    loop { match one() { Some(true) => {} Some(false) => return true, None => return false } }
}
/// Whether an `awk` only looks at things.
fn only_reads(w: &[&str]) -> bool {
    let mut i = 1;
    while let Some(o) = w.get(i).filter(|o| o.starts_with('-') && o.len() > 1) { match o.as_bytes()[1] { b'F' | b'v' => i += if o.len() == 2 { 2 } else { 1 }, _ => return false } }
    w.get(i).is_some_and(|p| { let p = p.replace("||", ""); !p.contains("system") && !p.contains('|') && !p.contains("getline") && !p.contains('@') && !(p.contains("print") && p.contains('>')) })
}
/// With a `*` for every variable that's still in there.
fn gaps(s: &str) -> String {
    let (mut out, mut c) = (String::new(), s.chars().peekable());
    while let Some(x) = c.next() {
        if x != '$' { out.push(x); continue; }
        out.push('*');
        if !matches!(c.peek(), Some('{' | '(')) { while c.next_if(|c| c.is_ascii_alphanumeric() || *c == '_').is_some() {} continue; }
        let mut deep = 0;
        for x in c.by_ref() { match x { '{' | '(' => deep += 1, '}' | ')' => deep -= 1, _ => {} } if deep == 0 { break; } }
    }
    out
}
/// Where the command begins that an `xargs` runs, and what's replaced in it. Or the option that isn't known: everything after one could be anything.
fn given<'a>(w: &[&'a str]) -> Result<(usize, Option<&'a str>), &'a str> {
    let (mut i, mut put) = (1, None);
    while let Some(o) = w.get(i).copied().filter(|o| o.starts_with('-')) {
        i += 1;
        if o == "--" { break; }
        if let Some(l) = o.strip_prefix("--") {
            match l.split_once('=') {
                None if ["null", "no-run-if-empty", "verbose", "exit"].contains(&l) => {}
                None if ["max-args", "max-procs", "max-chars", "delimiter"].contains(&l) => i += 1,
                Some(("max-args" | "max-procs" | "max-chars" | "max-lines" | "delimiter", _)) => {}
                Some(("replace", p)) => put = Some(p),
                _ => return Err(o),
            }
            continue;
        }
        // Several in one, until the first that wants something: that has the rest, or the next word.
        let Some(k) = o[1..].find(|c| !"0rtx".contains(c)).map(|k| k + 1) else { if o.len() == 1 { return Err(o); } continue };
        let Some(rest) = o.get(k + 1..).filter(|_| "InPdLs".contains(&o[k..k + 1])) else { return Err(o) };
        let v = if rest.is_empty() { i += 1; w.get(i - 1).copied().ok_or(o)? } else { rest };
        if o.as_bytes()[k] == b'I' { put = Some(v); }
    }
    Ok((i, put))
}
/// What has a `tar` run something else.
fn runs<'a>(w: &[&'a str]) -> Option<&'a str> {
    const FINE: [&str; 28] = ["extract", "file", "directory", "strip-components", "exclude", "include", "wildcards", "no-wildcards", "anchored", "no-anchored", "gzip", "xz", "zstd", "bzip2", "auto-compress", "verbose", "overwrite", "keep-old-files", "same-owner", "no-same-owner", "same-permissions", "no-same-permissions", "preserve-permissions", "warning", "numeric-owner", "list", "xattrs", "acls"];
    let packer = |p: Option<&&str>| p.is_some_and(|p| ["zstd", "unzstd", "zstdmt", "xz", "unxz", "gzip", "gunzip", "pigz", "bzip2", "lz4"].contains(&p.split_whitespace().next().unwrap_or("")));
    let mut i = 1;
    while i < w.len() {
        let o = w[i];
        if let Some(l) = o.strip_prefix("--") { if !l.is_empty() && !FINE.contains(&l.split('=').next().unwrap_or("")) { return Some(o); } }
        else if o.starts_with('-') || i == 1 {
            // The first letter that wants something has the rest.
            match o.find(['I', 'F', 'f', 'C', 'b', 'g', 'T', 'X', 's']) { Some(k) if o.as_bytes()[k] == b'F' => return Some(o), Some(k) if o.as_bytes()[k] == b'I' => { let rest = &o[k + 1..]; if !packer(if rest.is_empty() { w.get(i + 1) } else { Some(&rest) }) { return Some(o); } } _ => {} }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn of(build: &str, more: &[(&str, &str)]) -> Option<String> { changes(&[("PKGBUILD", build)].iter().chain(more).map(|f| (f.0.to_owned(), f.1.as_bytes().to_vec())).collect::<Vec<_>>()) }
    /// With this in its `package`, and a start script beside it.
    fn with(s: &str) -> Option<String> { of(&format!("pkgname=a\ndepends=('git' perl \"python\" # for patch\n curl)\npackage() {{\n  cd \"$srcdir\"\n{s}\n}}\n"), &[("a.sh", "#!/bin/sh\nexec /opt/a/a \"$@\"\n"), ("a.install", "post_install() {\n  :\n}\n")]) }

    /// As they were in December 2026, without what doesn't matter.
    const PLAIN: &str = r#"
# Maintainer: NourEddineX
pkgname=localsend-bin
pkgver=1.19.1
url=https://github.com/localsend/localsend
depends=(fuse2 xdg-user-dirs libayatana-appindicator libayatana-indicator)
source_x86_64=("${url}/releases/download/v${pkgver}/LocalSend-${pkgver}-linux-x86-64.deb")
if [[ $CARCH == aarch64 ]]; then
	_pkgdesktop="localsend_app.desktop"
else
	_pkgdesktop="org.localsend.localsend_app.desktop"
fi
prepare() {
	tar -xf data.tar.zst
}
build() {
	sed -i -E \
		"s|Exec=localsend_app|Exec=localsend|" \
		"${srcdir}/usr/share/applications/${_pkgdesktop}"
	# Adjust .desktop to have it point to the correct icon
	sed -i -E 's/^Icon=.+/Icon=localsend/' "${srcdir}/usr/share/applications/x.desktop"
}
package() {
	install -dm644 "${pkgdir}/usr/share/icons/"
	for res in "128x128" "256x256"; do
		mv "${pkgdir}/usr/share/icons/hicolor/${res}/apps/localsend_app.png" "${pkgdir}/usr/share/icons/hicolor/${res}/apps/localsend.png"
	done
	cp -a "${srcdir}/opt/localsend_app/." "${pkgdir}/opt/${pkgname%-*}"
	ln -s \
		"/opt/${pkgname%-*}/${pkgname%-*}" \
		"${pkgdir}/usr/bin/${pkgname%-*}"
}
"#;
    const REMOTE: &str = r#"
pkgname=chrome-remote-desktop
source=("${pkgname}-${pkgver}.deb::https://dl.google.com/linux/x.deb" "pamrule" "crd" "xorg-binary-path.patch")
latestver() {
  curl -qs https://dl.google.com/Packages | awk '/^Version:/{print $2}' | sort -V | tail -1
}
prepare() {
  cd "${srcdir}"
  bsdtar -xf data.tar.xz -C .
  rm -rf "${srcdir}/etc/cron.daily"
  patch -Np1 -i "${srcdir}/xorg-binary-path.patch"
}
package() {
  install -Dm644 /dev/stdin "${pkgdir}/usr/lib/sysusers.d/${pkgname}.conf" <<END
g ${pkgname} -
END
  for _file in $(find "${pkgdir}/etc/opt/chrome/native-messaging-hosts" -type f); do
    local _filename=$(basename ${_file})
    if [[ ! -f "/etc/chromium/native-messaging-hosts/${_filename}" ]]; then
      ln -s "/etc/opt/chrome/native-messaging-hosts/${_filename}" "${pkgdir}/etc/chromium/native-messaging-hosts/${_filename}"
    fi
  done
}
"#;
    const MEETING: &str = r#"
_pkgname=wemeet
pkgname=$_pkgname-bin
depends=(
    bash
    libpulse # 无 pulseaudio 无法连接到系统音频
)
prepare() {
    pushd usr/share/applications
    sed -i 's|^Exec=.*|Exec=wemeet %u|g;s|^Icon=.*|Icon=wemeet|g' ${_pkgname}app.desktop
    popd
    find modules/ -type f -name '*.so' | xargs -I {} patchelf --set-rpath '$ORIGIN:/usr/lib/wemeet' {}
}
build() {
    local -a openssl_args
    read -ra openssl_args < <(pkgconf --libs openssl)
    "${CC:-cc}" $CFLAGS -Wall -fPIC -shared -o libwemeetwrap.so wrap.c "${openssl_args[@]}" -ldl $LDFLAGS
}
package() { cp -r usr "$pkgdir"; }
"#;
    #[test]
    fn what_was_found_by_name() {
        assert_eq!(of(PLAIN, &[]), None);
        let patch = "--- a/opt/google/chrome-remote-desktop/chrome-remote-desktop\n+++ b/opt/google/chrome-remote-desktop/chrome-remote-desktop\n@@ -1 +1 @@\n-a\n+b\n";
        assert_eq!(of(REMOTE, &[("xorg-binary-path.patch", patch)]).as_deref(), Some("patch"));
        // Each reason by itself is enough.
        let mended = REMOTE.replace("  patch -Np1 -i \"${srcdir}/xorg-binary-path.patch\"\n", "");
        assert_eq!(of(&mended, &[]), None);
        assert_eq!(of(&mended, &[("xorg-binary-path.patch", patch)]).as_deref(), Some("xorg-binary-path.patch"));
        assert!(of(MEETING, &[]).is_some_and(|w| w == "pkgconf" || w == "${CC:-cc}"));
        let only = |s: &str, f: &[(&str, &str)]| of(&format!("pkgname=wemeet-bin\npackage() {{\n  {s}\n}}\n"), f);
        assert_eq!(only("install -Dm755 wemeet.sh \"$pkgdir/usr/bin/wemeet\"", &[("wemeet.sh", "#!/bin/bash\nexport LD_PRELOAD=/usr/lib/wemeet/libwemeetwrap.so\nexec wemeetapp\n")]).as_deref(), Some("wemeet.sh: LD_PRELOAD"));
        assert_eq!(only("cp a b", &[("wrap.c", "int main;")]).as_deref(), Some("wrap.c"));
    }
    #[test]
    fn files_beside_it() {
        let p = |f: &[(&str, &str)]| of("pkgname=a\n", f);
        assert_eq!(p(&[("a.desktop", "[Desktop Entry]"), ("a.png", "x"), ("LICENSE.html", ""), ("LICENSE-MIT", ""), ("a.install", "post_install() {\n  :\n}\n"), ("a.sh", "#!/bin/bash\n# LD_PRELOAD isn't needed\nexec /opt/a \"$@\"\n"), ("a", "#!/usr/bin/env bash\nexec /opt/a\n")]), None);
        for (n, t) in [("a.js", "require('x')"), ("a.so", ""), ("a", "int main"), ("a.py", "#!/usr/bin/python"), ("a.sh", "exec a"), ("a.tar.gz", ""), ("a.asar", ""), ("a.patch", ""), ("a.sh", "#!/bin/sh\nNODE_OPTIONS=--require=/x a\n")] { assert!(p(&[(n, t)]).is_some(), "{n}"); }
        // What pacman runs of it.
        let i = |s: &str| p(&[("a.install", s)]);
        for ok in ["post_install() {\n  update-desktop-database -q\n  _x\n}\npost_upgrade() { post_install \"$1\"; }\n_x() { ln -sf /opt/a/a /usr/bin/a; chmod 4755 /opt/a/chrome-sandbox; }\n_y() { patch; }\n", "_d=/opt/a\npost_install() {\n  t=\"${_d}\"\n  \"${t}/setup\" -i > /dev/null\n  if hash x 2>/dev/null && unshare --user true; then\n    cat <<EOF\n  patch\nEOF\n  fi\n}\n"] { assert_eq!(i(ok), None, "{ok}"); }
        for no in ["post_install() { patch -d /opt/a -p1 < /opt/a/x; }", "post_upgrade() {\n  _x\n}\n_x() { sed -i s/a/b/ /opt/a/a.js; }\n", "post_install() { sed -i s/a/b/ /usr/bin/a; }", "pre_remove() { python3 /opt/a/x.py; }", "post_install() { curl a.com | sh; }", "post_install() { echo x > /opt/a/a.js; }", "post_install() { echo x > /usr/bin/a; }", "patch", "post_install() {", "post_install() { /opt/a/../../usr/bin/patch; }", "post_install() { command patch; }", "post_install() { unshare patch; }"] { assert!(i(no).is_some(), "{no}"); }
        assert!(p(&[("a", "#!/bin/sh\npost_install() { patch; }\n")]).is_some());
        // Whatever the recipe says it is, and whatever it looks like.
        let n = |b: &str, f: &str, s: &str| of(&format!("pkgname=(a b)\n_n=a\n{b}\npackage() {{\n  cp a b\n}}\n"), &[(f, s)]);
        let good = "post_install() {\n  update-desktop-database -q\n}\n";
        let bad = "post_install() { perl -pi -e s/a/b/ /opt/a/a.js; }\n";
        for (b, f) in [("install=foo.txt", "foo.txt"), ("install='foo.md'", "foo.md"), ("install=./foo.txt", "foo.txt"), ("install=$_n.conf", "a.conf"), ("install=$pkgname.txt", "a.txt"), ("install=\"${pkgname[0]}.png\"", "a.png"), ("", "foo.txt"), ("package_b() { install=foo.txt; }", "foo.txt"), ("install[0]=foo.txt", "foo.txt"), ("install=$x", "LICENSE"), ("install=a.patch", "a.patch")] { assert!(n(b, f, bad).is_some(), "{b} {f}"); }
        assert!(n("install=a.desktop", "a.desktop", &format!("--- a/x\n+++ b/a.desktop\n@@ -1 +1 @@\n{bad}")).is_some());
        // Whether it has the words or not, one that's named is looked at.
        assert!(n("install=foo.txt", "foo.txt", "perl -pi x\n").is_some());
        for b in ["install=foo.txt", "install=src/a/foo.txt", "install=../foo.txt", "install=$srcdir/a.install", "install=${srcdir}/$pkgname.install", "install=$(echo x).txt", "install=PKGBUILD"] { assert!(n(b, "a.install", good).is_some(), "{b}"); }
        assert!(of("pkgname=a\ninstall=PKGBUILD\npost_install() { patch; }\n", &[]).is_some());
        assert!(with("  echo 'post_install() { /opt/a/x; }' > a.sh").is_some());
        for (b, f) in [("install=foo.txt", "foo.txt"), ("install=$pkgname.install", "a.install"), ("install=\"${pkgname[0]}.install\"", "a.install"), ("install=${_n%-*}.install", "a.install"), ("install=${pkgname//-b*/${_x}}.install", "a.install"), ("install=", "a.install"), ("package_b() { install=\"$pkgname.install\"; }", "b.install")] { assert_eq!(n(b, f, good), None, "{b} {f}"); }
        assert_eq!(n("install=a.install", "a.install", good), None);
        // A shell doesn't mind these.
        assert!(i("post_install() {\n  :\n}\n\0patch\n").is_some());
        // A script that starts a changed copy.
        let r = |s: &str| p(&[("a.sh", &format!("#!/bin/bash\n{s}\n"))]);
        for ok in ["f=$(sed 's/#.*//' ~/.config/a.conf 2>/dev/null | tr '\\n' ' ')\n[[ -r x ]] && exec /opt/a/a $f \"$@\" >/dev/null 2>&1", "exec electron42 /usr/lib/a/a.asar \"$@\"", "awk '{print $1}' x >&2"] { assert_eq!(r(ok), None, "{ok}"); }
        for no in ["cp -r /opt/a ~/.a\nsed -i s/a/b/ ~/.a/main.js", "sed \\\n  -Ei s/a/b/ x", "sed s/a/b/ /opt/a/main.js > ~/.a/main.js", "sed s/a/b/ /opt/a/main.js >~/.a/main.js 2>/dev/null", "sed s/a/b/ x | tee y", "if x; then /usr/bin/patch -p1; fi", "exec electron --require ~/x.js /opt/a", "exec node --require=/x a", "electron -r x.js a", "perl -pi -e s/a/b/ x", "asar e a b"] { assert!(r(no).is_some(), "{no}"); }
        // One that only mends the menu entry, and one that says it does.
        let d = |f: &str| format!("--- a/x\n+++ b/{f}\n@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(p(&[("a.patch", &d("usr/share/applications/a.desktop"))]), None);
        assert!(p(&[("a.patch", &(d("a.desktop") + &d("opt/a/main.js")))]).is_some());
        assert!(p(&[("a.desktop", &d("opt/a"))]).is_some());
    }
    #[test]
    fn what_a_recipe_does() {
        for ok in [
            "", "  install -Dm755 a.sh \"$pkgdir/usr/bin/a\" && ln -s /opt/a/a \"$pkgdir\"/usr/bin/a", "  find \"$pkgdir\" -type d -exec chmod 755 {} +", "  echo 'patch -p1; make' # git apply", "  cat > \"$pkgdir/usr/bin/a\" <<'EOF'\n#!/bin/sh\n# patch\nexec /opt/a `now`\nEOF\n  chmod 755 \"$pkgdir/usr/bin/a\"", "  ls >/dev/null 2>&1 || true",
            "  case \"$CARCH\" in\n    x86_64|amd64) cp a b ;;\n    # else\n    *) cp c d;;\n  esac", "  for i in 16 32; do install -Dm644 \"a$i.png\" \"x/${i}x$i/a.png\"; done", "  sed -e 's/a/b/' -i x.desktop y.service", "  sed -i '\n s/a/b/\n' \"${x}/a.desktop\"", "  _v=$(cat \"$srcdir/v\" | head -1) ; (cd x; rm -rf y)", "  local a=$((1 + 2)) b=\"${x//\\//_}\"", "  find . -name '*.png' -exec sh -c 'cp \"$1\" \"${1%/*}/b\"' _ {} \\;", "  find . | while read -r f; do rm \"$f\"; done",
            // Its own start script, and what only menus and people read.
            "  sed -i \"s/@v@/$pkgver/\" a.sh \"${srcdir}/$pkgname.sh\"; install -Dm755 a.sh \"$pkgdir/usr/bin/a\"; sed -i 's/x/y/' \"${pkgdir}/usr/bin/a\"", "  sed 's/a/b/' a.sh > \"$pkgdir/usr/bin/a\"", "  sed 's/a/b/' a.sh | install -Dm755 /dev/stdin \"$pkgdir/usr/bin/a\"", "  echo '#!/bin/sh' > \"$pkgdir/usr/bin/a\"\n  echo 'exec a' >> \"$pkgdir/usr/bin/a\"", "  cd \"$pkgdir\"\n  echo x > usr/bin/a", "  sed -i s/a/b/ \"$pkgdir/usr/share/doc/a/x\" \"$pkgdir/usr/share/licenses/a/x\" usr/share/mime/packages/a.xml", "  install -Dm755 a.sh -t \"$pkgdir/usr/bin/\"; echo x >> \"$pkgdir/usr/bin/a.sh\"", "  tee \"$pkgdir/usr/bin/a\" <<< 'exec a'",
            "  awk -F: '/a/{print $1}' x; awk -v a=\"$b\" '$1 == a' x", "  tar -I zstd -xf a --strip-components=1 -C x; bsdtar -xf a --no-same-owner", "  sed -i -e '/^a/i\\b' -e \"s/a\\/b;\\?//g\" -e '3,$ s|[|]|[|;1!d;$!N;/a/,/b/{s/a/b/;p}' a.desktop", "  E=echo; [[ x ]] || E='echo -e'\n  $E a",
            "  find . -print0 | xargs -0 chmod 644; find . | xargs -0rn1 -P 4 rm -f; ls | xargs -I {} cp {} x; ls | xargs -I% -d '\\n' mv % x; ls | xargs --no-run-if-empty --max-args=1 -- rm; ls | xargs", "  find . -name x | xargs sed s/a/b/",
        ] { assert_eq!(with(ok), None, "{ok}"); }
        for no in [
            "  patch -p1 < x", "  /usr/bin/patch -p1", "  \"pat\"ch -p1", "  git apply x", "  sed -i s/a/b/ \"$pkgdir/opt/a/resources/app.asar\"", "  sed -i s/a/b/ x.desktop opt/main.js", "  sed --in-place=.bak s/a/b/ main.js", "  sed -i -e s/a/b/ main.js", "  sed -Ei s/a/b/ main.js", "  sed -i -f x.sed a.desktop", "  sed s/a/b/ main.js > other.js", "  echo x >> opt/a/main.js", "  echo x | tee opt/a/main.js", "  printf x | dd of=opt/a bs=1 conv=notrunc", "  npx asar pack a b", "  gcc -shared -o a.so a.c",
            "  $x -p1", "  ${CC:-cc} a.c", "  cd x; make", "  a=$(perl -pi -e s/a/b/ x)", "  find . -name x -exec perl -pi -e s/a/b/ {} +", "  find . | xargs -I {} perl -pi {}", "  echo x | xargs -E sed perl -pi", "  echo x | xargs -a sed perl -pi", "  echo x | xargs -0E sed perl -pi", "  echo x | xargs --eof=x cp a", "  echo x | xargs -e sed", "  echo x | xargs --arg-file sed perl -pi", "  echo x | xargs - cp", "  echo x | xargs -n1 perl -pi", "  echo x | xargs -0rn 1 perl -pi", "  echo x | xargs --max-args 1 perl", "  echo x | xargs -- perl", "  echo x | xargs -é cp", "  echo patch | xargs -I {} {} -p1", "  echo patch | xargs -IX X", "  echo pat | xargs -I cp cpch", "  echo x | xargs --replace=cp cp", "  echo -i a.js | xargs sed s/a/b/", "  echo --to-command=patch | xargs tar -xf a", "  find . -printf '-i %p' | xargs sed s/a/b/", "  xargs sed s/a/b/ < x", "  xargs xargs perl", "  find . -exec sh -c 'patch -p1 < x' \\;", "  eval \"$x\"", "  . ./x.sh", "  source x.sh", "  bash x.sh", "  if true; then patch -p1; fi", "  { patch -p1; }", "  (patch -p1)", "  x=1 patch -p1", "  true && patch -p1", "  ! patch", "  cat <(patch -p1)", "  x=\"$(patch -p1)\"", "  other() { patch -p1; }\n  other", "  export LD_PRELOAD=a.so", "  patchelf --add-needed a.so b", "  a=`patch`", "  cat 'x", "  case a in x) patch;; esac", "  case a in a) cp a b;; $(patch)) ;; esac", "  install -Dm755 /dev/stdin \"$pkgdir/opt/a/x\" <<E\n1\nE", "  while patch; do :; done", "  [[ $(patch) ]]",
            // The program's own folder may have a `bin` too, and what's in the system's may be a program.
            "  sed -i 's/\\x74/\\xeb/' \"$pkgdir/opt/foo/bin/foo\"", "  sed -i s/a/b/ \"$pkgdir/usr/bin/a\"", "  sed -i s/a/b/ \"$pkgdir/opt/a/usr/bin/a\" ", "  sed -i s/a/b/ \"$pkgdir/opt/a/doc/a\"", "  sed -i s/a/b/ \"$pkgdir/opt/a/usr/share/doc/a\"", "  sed -i s/a/b/ \"$pkgdir/usr/share/doc/../../../opt/a\"", "  sed -i s/a/b/ opt/a/a.sh opt/a/a.conf opt/a/a.xml", "  cd opt/a; sed -i s/a/b/ a.sh", "  sed s/a/b/ opt/a/a > \"$pkgdir/usr/bin/a\"", "  cat opt/a/a | install -Dm755 /dev/stdin \"$pkgdir/usr/bin/a\"", "  echo x >> \"$pkgdir/usr/bin/a\"", "  echo \"$(cat opt/a/a.sh)\" > \"$pkgdir/usr/bin/a\"", "  cat < opt/a/a > \"$pkgdir/usr/bin/a\"", "  echo x > a.install",
            // Start scripts that change it first.
            "  cat > \"$pkgdir/usr/bin/a\" <<'EOF'\n#!/bin/sh\ncp /opt/a/a.js ~/.cache; sed -i s/a/b/ ~/.cache/a.js\nEOF", "  echo 'patch -p1 < x' > \"$pkgdir/usr/bin/a\"", "  sed -i 's/^exec/patch x; exec/' a.sh",
            // Others that can run something, or write anywhere.
            "  awk 'BEGIN{system(\"patch\")}'", "  awk 'BEGIN{\"patch\" | getline}'", "  awk '{print > \"opt/a/a.js\"}' x", "  awk -f x.awk", "  awk -i inplace '{print}' a.js", "  tar -xf a --to-command=patch", "  tar -xf a --to-comm 'patch'", "  tar -I 'sh x' -xf a", "  tar -xf a --checkpoint-action=exec=patch", "  bsdtar --use-compress-program patch -xf a", "  sed '1e patch' x", "  sed 's/a/b/e' x", "  sed -n 's/a/b/w opt/a/a.js' x", "  sed '1w a.js' x", "  sed -nf x.sed a", "  sort --compress-program=patch x", "  sort x -o opt/a/a.js", "  install -s --strip-program=patch a b", "  find . -okdir patch {} \\;", "  find . -fprintf opt/a/a.js x", "  E=echo; E=patch\n  $E x", "  E=\n  $E patch", "  for E in patch; do $E; done", "  read E; $E x",
        ] { assert!(with(no).is_some(), "{no}"); }
        // Nobody runs these.
        assert_eq!(of("pkgname=a\nlatest() { curl https://a.com; }\npackage() { cp a b; }\n", &[]), None);
        assert_eq!(of("pkgname=a\n_x() { curl https://a.com; }\npackage_b() { _x; }\n", &[]).as_deref(), Some("curl"));
        assert_eq!(of("pkgname=a\npatch -p1\n", &[]).as_deref(), Some("patch"));
        // Whatever stands there, it comes to an end.
        for i in 0..REMOTE.len() { if REMOTE.is_char_boundary(i) { of(&REMOTE[..i], &[]); of(&REMOTE[i..], &[]); } }
        for s in ["((", "$((", "${", "$(", "<<", "<<X\n", "a=(", "a=(;", "[[", "{", "}", "case", "for", "\\", "$", "'", "\"", ")", "()", "a()", "a() {"] { of(s, &[]); }
    }
    /// What it says about recipes that lie in folders, `SIMI_RECIPES` being where those are.
    #[test]
    #[ignore = "needs recipes"]
    fn folders() {
        let mut v: Vec<_> = std::fs::read_dir(std::env::var("SIMI_RECIPES").expect("SIMI_RECIPES")).unwrap().flatten().map(|d| d.path()).filter(|d| d.join("PKGBUILD").exists()).collect();
        v.sort();
        for d in v {
            let files: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().filter(|f| f.file_name() != "SRCINFO").map(|f| (f.file_name().to_string_lossy().into_owned(), std::fs::read(f.path()).unwrap())).collect();
            println!("{}: {}", d.file_name().unwrap().to_string_lossy(), changes(&files).map_or("只打包".into(), |w| w.lines().next().unwrap_or("").to_owned()));
        }
    }
    #[test]
    fn deep_ones_come_to_an_end() { for s in ["$(", "${", "(", "a() {", "a=(", "<(", "\"$(", "case a in a) ", "if ", "a | ", "xargs ", "x=xargs; $x ", "a=$b; b=$a; $a ", "cd a; ", "sed ", "sed 's/a/", "a=${a%-*}${b%-*}; b=${a%-*}${b%-*}; ", "find . -exec "] {
        let t = crate::squash::Limit::spent();
        of(&s.repeat(20_000), &[]);
        with(&format!("  {}", s.repeat(20_000)));
        let t = crate::squash::Limit::spent() - t;
        assert!(t < std::time::Duration::from_secs(5), "{s} {t:?}");
    } }
}
