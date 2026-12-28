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
/// What makepkg itself runs of a recipe.
const RUN: [&str; 6] = ["pkgver", "verify", "prepare", "build", "check", "package"];

/// What changes the program in a recipe with these files. None if it's only packed.
pub fn changes(files: &[(String, Vec<u8>)]) -> Option<String> {
    for (name, b) in files {
        let text = String::from_utf8_lossy(b);
        let bare = || text.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
        if let Some(w) = LOADED.iter().find(|w| bare().contains(**w)) { return Some(format!("{name}: {w}")); }
        if name == "PKGBUILD" { if let Some(w) = Script::read(&text).map_or(Some("?".into()), |s| s.changes()) { return Some(w); } continue; }
        let low = name.to_ascii_lowercase();
        let end = low.rsplit(['.', '/']).next().unwrap_or("");
        let is_patch = matches!(end, "patch" | "diff") || text.lines().any(|l| l.starts_with("+++ ")) && text.lines().any(|l| l.starts_with("@@ "));
        let ok = if is_patch { let mut t = text.lines().filter_map(|l| l.strip_prefix("+++ ")).peekable(); t.peek().is_some() && t.all(|t| is_menu(t.split('\t').next().unwrap_or("").trim())) }
            else { BESIDE.contains(&end) || ["license", "copying", "eula", "copyright"].iter().any(|w| low.starts_with(w)) || (end == "sh" || !low.contains('.')) && ["#!/bin/sh", "#!/bin/bash", "#!/usr/bin/sh", "#!/usr/bin/bash", "#!/usr/bin/env sh", "#!/usr/bin/env bash"].contains(&text.lines().next().unwrap_or("").trim_end().trim_end_matches(" -e")) };
        if !ok { return Some(name.clone()); }
    }
    None
}
/// Only read by a menu or the like.
fn is_menu(file: &str) -> bool { [".desktop", ".desktop.in", ".service", ".xml", ".appdata", ".png", ".svg"].iter().any(|e| file.ends_with(e)) }

/// One command: its words without quotes, and the files it writes to.
#[derive(Default, Debug, Clone, PartialEq)]
struct Command { words: Vec<String>, to: Vec<String> }
/// The commands of a shell script: those of each function, and the others under "".
struct Script { all: HashMap<String, Vec<Command>> }

struct Reader<'a> { s: &'a [u8], i: usize, out: HashMap<String, Vec<Command>>, within: Vec<(String, usize)>, depth: usize, /** How many a `case` is within. */ cases: usize, /** Brackets within brackets. */ deep: usize, /** Where the texts end that come after this line. */ here: Vec<String> }
impl Reader<'_> {
    fn at(&self, n: usize) -> u8 { self.s.get(self.i + n).copied().unwrap_or(0) }
    fn put(&mut self, c: Command) { if !c.words.is_empty() || !c.to.is_empty() { let f = self.within.last().map_or(String::new(), |w| w.0.clone()); self.out.entry(f).or_default().push(c); } }
    /// Until a line's end, or the bracket that ends this part.
    fn commands(&mut self, end: u8) -> Option<()> {
        self.deep += 1;
        if self.deep > 80 { return None; }
        self.part(end)?;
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
                        ("for", true) => while { self.blank(); !matches!(self.at(0), 0 | b'\n' | b';') } { self.word()?; },
                        // What's in it was read as part of the word.
                        _ if c.words.is_empty() && is_set(&w) => {}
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
            self.here.push(end);
            return Some(());
        }
        if matches!(self.at(0), b'<' | b'>') && self.at(1) == b'(' { self.i += 2; self.commands(b')')?; c.words.push("/dev/fd/9".into()); return Some(()); }
        let mut out = false;
        while matches!(self.at(0), b'<' | b'>' | b'&' | b'|') { out |= self.at(0) == b'>'; self.i += 1; }
        self.blank();
        if matches!(self.at(0), b'<' | b'>') && self.at(1) == b'(' { self.i += 2; return self.commands(b')'); }
        let w = self.word()?.0;
        if out && !w.bytes().all(|b| b.is_ascii_digit() || b == b'-') { c.to.push(w); }
        Some(())
    }
    fn skip_texts(&mut self) -> Option<()> {
        for end in std::mem::take(&mut self.here) {
            loop {
                if self.at(0) == 0 { return None; }
                let n = self.s[self.i..].iter().position(|b| *b == b'\n').unwrap_or(self.s.len() - self.i);
                let l = String::from_utf8_lossy(&self.s[self.i..self.i + n]).trim_start_matches('\t').to_owned();
                self.i += n + usize::from(self.at(n) == b'\n');
                if l == end { break; }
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
            (b'\\', n, _) if n != 0 => { if n != b'\n' { w.push(n); } self.i += 2; }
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
    /// None if it's written in a way that isn't understood here.
    fn read(s: &str) -> Option<Self> {
        let mut r = Reader { s: s.as_bytes(), i: 0, out: HashMap::new(), within: vec![], depth: 0, cases: 0, deep: 0, here: vec![] };
        r.commands(0)?;
        (r.within.is_empty() && r.depth == 0 && r.cases == 0 && r.here.is_empty()).then_some(Script { all: r.out })
    }
    fn changes(&self) -> Option<String> {
        let mut next: Vec<&str> = self.all.keys().map(String::as_str).filter(|n| n.is_empty() || RUN.contains(n) || n.starts_with("package_")).collect();
        let mut seen: HashSet<&str> = next.iter().copied().collect();
        while let Some(f) = next.pop() {
            for c in self.all.get(f).into_iter().flatten() {
                if let Some((n, _)) = c.words.first().and_then(|w| self.all.get_key_value(w)) { if seen.insert(n) { next.push(n); } continue; }
                if let Some(w) = wrong(c) { return Some(w); }
            }
        }
        None
    }
}
/// What a command does that packing doesn't take.
fn wrong(c: &Command) -> Option<String> {
    let w: Vec<&str> = c.words.iter().map(String::as_str).collect();
    // A file for the menu, or one that starts the program.
    let fits = |f: &str| is_menu(f) || f == "/dev/null" || ["/bin/", "/share/applications/", "/licenses/", "/doc/"].iter().any(|d| f.contains(d)) || [".sh", ".install", ".conf"].iter().any(|e| f.ends_with(e));
    if let Some(t) = c.to.iter().find(|t| !fits(t)) { return Some(format!("> {t}")); }
    let first = w.first()?;
    if !TOOLS.contains(first) { return Some((*first).into()); }
    let within = |i: usize| wrong(&Command { words: w[i..].iter().map(|s| (*s).to_owned()).collect(), to: vec![] });
    match *first {
        "sed" | "awk" => {
            let (mut files, mut script, mut place, mut i) = (vec![], false, *first == "awk" && w.contains(&"-i"), 1);
            while i < w.len() {
                match w[i] {
                    "-e" | "--expression" => { script = true; i += 1; }
                    "-f" | "--file" => return Some(format!("{first} -f")),
                    o if o.starts_with("--") => { place |= o.starts_with("--in-place"); script |= o.starts_with("--expression="); }
                    o if o.starts_with('-') && o.len() > 1 => { let i = o.find('i'); place |= i.is_some(); script |= o[..i.unwrap_or(o.len())].ends_with('e'); }
                    _ if !script => script = true,
                    f => files.push(f),
                }
                i += 1;
            }
            if place && (files.is_empty() || !files.iter().all(|f| fits(f))) { return Some(format!("{first} {}", files.first().unwrap_or(&""))); }
        }
        "install" | "cp" if w.iter().any(|w| w.starts_with("/dev/")) => return w.last().filter(|f| !fits(f)).map(|f| format!("{first} {f}")),
        "tee" => return w[1..].iter().find(|f| !f.starts_with('-') && !fits(f)).map(|f| format!("tee {f}")),
        "xargs" => { let i = (1..w.len()).find(|i| !w[*i].starts_with('-') && w[*i] != "{}" && !matches!(w[i - 1], "-I" | "-n" | "-P" | "-d")); return i.and_then(within); }
        "find" => for i in (1..w.len()).filter(|i| matches!(w[i - 1], "-exec" | "-execdir" | "-ok")) {
            if matches!(w[i], "sh" | "bash") && w.get(i + 1) == Some(&"-c") { if let Some(x) = w.get(i + 2).map_or(Some("sh".into()), |s| Script::read(s).map_or(Some("sh".into()), |s| s.changes())) { return Some(x); } }
            else if let Some(x) = within(i) { return Some(x); }
        },
        _ => {}
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn of(build: &str, more: &[(&str, &str)]) -> Option<String> { changes(&[("PKGBUILD", build)].iter().chain(more).map(|f| (f.0.to_owned(), f.1.as_bytes().to_vec())).collect::<Vec<_>>()) }
    /// With this in its `package`.
    fn with(s: &str) -> Option<String> { of(&format!("pkgname=a\ndepends=('git' perl \"python\" # for patch\n curl)\npackage() {{\n  cd \"$srcdir\"\n{s}\n}}\n"), &[]) }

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
        // One that only mends the menu entry, and one that says it does.
        let d = |f: &str| format!("--- a/x\n+++ b/{f}\n@@ -1 +1 @@\n-a\n+b\n");
        assert_eq!(p(&[("a.patch", &d("usr/share/applications/a.desktop"))]), None);
        assert!(p(&[("a.patch", &(d("a.desktop") + &d("opt/a/main.js")))]).is_some());
        assert!(p(&[("a.desktop", &d("opt/a"))]).is_some());
    }
    #[test]
    fn what_a_recipe_does() {
        for ok in [
            "", "  install -Dm755 a.sh \"$pkgdir/usr/bin/a\" && ln -s /opt/a/a \"$pkgdir\"/usr/bin/a", "  find \"$pkgdir\" -type d -exec chmod 755 {} +", "  echo 'patch -p1; make' # git apply", "  cat > \"$pkgdir/usr/bin/a\" <<'EOF'\n#!/bin/sh\npatch me `now`\nEOF\n  chmod 755 \"$pkgdir/usr/bin/a\"", "  ls >/dev/null 2>&1 || true",
            "  case \"$CARCH\" in\n    x86_64|amd64) cp a b ;;\n    # else\n    *) cp c d;;\n  esac", "  for i in 16 32; do install -Dm644 \"a$i.png\" \"x/${i}x$i/a.png\"; done", "  sed -e 's/a/b/' -i x.desktop y.service", "  sed -i '\n s/a/b/\n' \"${x}/a.desktop\"", "  _v=$(cat \"$srcdir/v\" | head -1) ; (cd x; rm -rf y)", "  local a=$((1 + 2)) b=\"${x//\\//_}\"", "  find . -name '*.png' -exec sh -c 'cp \"$1\" \"${1%/*}/b\"' _ {} \\;", "  find . | while read -r f; do rm \"$f\"; done",
        ] { assert_eq!(with(ok), None, "{ok}"); }
        for no in [
            "  patch -p1 < x", "  /usr/bin/patch -p1", "  \"pat\"ch -p1", "  git apply x", "  sed -i s/a/b/ \"$pkgdir/opt/a/resources/app.asar\"", "  sed -i s/a/b/ x.desktop opt/main.js", "  sed --in-place=.bak s/a/b/ main.js", "  sed -i -e s/a/b/ main.js", "  sed -Ei s/a/b/ main.js", "  sed -i -f x.sed a.desktop", "  sed s/a/b/ main.js > other.js", "  echo x >> opt/a/main.js", "  echo x | tee opt/a/main.js", "  printf x | dd of=opt/a bs=1 conv=notrunc", "  npx asar pack a b", "  gcc -shared -o a.so a.c",
            "  $x -p1", "  ${CC:-cc} a.c", "  cd x; make", "  a=$(perl -pi -e s/a/b/ x)", "  find . -name x -exec perl -pi -e s/a/b/ {} +", "  find . | xargs -I {} perl -pi {}", "  find . -exec sh -c 'patch -p1 < x' \\;", "  eval \"$x\"", "  . ./x.sh", "  source x.sh", "  bash x.sh", "  if true; then patch -p1; fi", "  { patch -p1; }", "  (patch -p1)", "  x=1 patch -p1", "  true && patch -p1", "  ! patch", "  cat <(patch -p1)", "  x=\"$(patch -p1)\"", "  other() { patch -p1; }\n  other", "  export LD_PRELOAD=a.so", "  patchelf --add-needed a.so b", "  a=`patch`", "  cat 'x", "  case a in x) patch;; esac", "  case a in a) cp a b;; $(patch)) ;; esac", "  install -Dm755 /dev/stdin \"$pkgdir/opt/a/x\" <<E\n1\nE", "  while patch; do :; done", "  [[ $(patch) ]]",
        ] { assert!(with(no).is_some(), "{no}"); }
        // Nobody runs these.
        assert_eq!(of("pkgname=a\nlatest() { curl https://a.com; }\npackage() { cp a b; }\n", &[]), None);
        assert_eq!(of("pkgname=a\n_x() { curl https://a.com; }\npackage_b() { _x; }\n", &[]).as_deref(), Some("curl"));
        assert_eq!(of("pkgname=a\npatch -p1\n", &[]).as_deref(), Some("patch"));
        // Whatever stands there, it comes to an end.
        for i in 0..REMOTE.len() { if REMOTE.is_char_boundary(i) { of(&REMOTE[..i], &[]); of(&REMOTE[i..], &[]); } }
        for s in ["((", "$((", "${", "$(", "<<", "<<X\n", "a=(", "a=(;", "[[", "{", "}", "case", "for", "\\", "$", "'", "\"", ")", "()", "a()", "a() {"] { of(s, &[]); }
    }
    #[test]
    fn deep_ones_come_to_an_end() { for s in ["$(", "${", "(", "a() {", "a=(", "<(", "\"$(", "case a in a) ", "if "] { of(&s.repeat(20_000), &[]); with(&format!("  {}", s.repeat(20_000))); } }
}
