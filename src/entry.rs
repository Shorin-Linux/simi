//! An AppImage's menu entry, made anew from the one it brings.
//!
//! Only keys that are known to be of use are taken over, each once. Theirs says how to start the program inside of a package
//! that isn't installed, so what starts it is always our file, with the settings and arguments its maker wanted.

use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

use crate::formats::{bare, clean, is_unseen};

/// Has it stay out of the menu, where some put another entry for themselves.
const QUIET: (&str, &str) = ("DESKTOPINTEGRATION", "1");
const LONG: usize = 1 << 14;
/// What stands between `env` and a file with a `=` in its path, which `env` would take for one more setting. It changes nothing.
fn through(file: &str) -> &'static [&'static str] { if file.contains('=') { &["nice", "-n", "0"] } else { &[] } }

/// How a program is started: what's set for it, and its arguments as they're written. `%U` and the like stand for the files, and `%%` for one `%`.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Start { pub set: Vec<(String, String)>, pub args: Vec<String> }

/// The words of a line as menus read it. None if a quote isn't closed.
pub fn words(s: &str) -> Option<Vec<String>> {
    // First what every value may have, then what a command line may.
    let mut plain = String::new();
    let mut c = s.chars();
    while let Some(x) = c.next() { if x == '\\' { match c.next()? { 's' => plain.push(' '), 'n' | 't' | 'r' => plain.push(' '), '\\' => plain.push('\\'), o => { plain.push('\\'); plain.push(o); } } } else { plain.push(x); } }
    let (mut out, mut now, mut any, mut quote) = (vec![], String::new(), false, None);
    let mut c = plain.chars();
    while let Some(x) = c.next() {
        match (quote, x) {
            (None, ' ' | '\t') => if std::mem::take(&mut any) { out.push(std::mem::take(&mut now)); },
            (None, '"' | '\'') => (quote, any) = (Some(x), true),
            (Some(q), _) if x == q => quote = None,
            (None | Some('"'), '\\') => { now.push(c.next()?); any = true; }
            _ => { now.push(x); any = true; }
        }
    }
    if quote.is_some() { return None; }
    if any { out.push(now); }
    Some(out)
}
pub fn is_set(w: &str) -> Option<(&str, &str)> { w.split_once('=').filter(|(k, _)| !k.is_empty() && !k.starts_with(|c: char| c.is_ascii_digit()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) }
/// `%U` and the like, which only count when they stand alone.
fn is_field(w: &str) -> bool { w.len() == 2 && w.starts_with('%') && !w.ends_with('%') }

/// What an entry's line wants, without the program it names.
pub fn start(line: &str) -> Start {
    // Those run something else, as root or from a line of their own, which isn't ours to take apart.
    const OTHERS: [&str; 12] = ["pkexec", "sudo", "gksudo", "gksu", "kdesu", "kdesudo", "su", "sh", "bash", "dash", "zsh", "xdg-su"];
    let files = |w: &[String]| w.iter().find(|w| ["%f", "%F", "%u", "%U"].contains(&w.as_str())).cloned();
    let Some(w) = words(line) else { return Start { set: vec![], args: crate::formats::words(line).map(|w| w.trim_matches(['"', '\''])).find(|w| ["%f", "%F", "%u", "%U"].contains(w)).map(str::to_owned).into_iter().collect() } };
    let (mut i, mut set, all) = (0, vec![], files(&w));
    if w.first().is_some_and(|w| w.rsplit('/').next() == Some("env")) { i = 1; }
    // That one is ours to say.
    while let Some((k, v)) = w.get(i).and_then(|w| is_set(w)) { if k != QUIET.0 { set.push((k.to_owned(), v.to_owned())); } i += 1; }
    if w.get(i).is_some_and(|p| OTHERS.contains(&p.rsplit('/').next().unwrap_or(p)) || p.starts_with('-') && i == 1) { return Start { set, args: all.into_iter().collect() }; }
    // The files only once, and nothing that's no longer in use.
    let mut had = false;
    let args = w.into_iter().skip(i + 1).filter(|w| !is_field(w) || match w.as_str() { "%f" | "%F" | "%u" | "%U" => !std::mem::replace(&mut had, true), "%i" | "%c" | "%k" => true, _ => false }).collect();
    Start { set, args }
}
/// A word of a command line, as it's written in an entry.
fn word(w: &str) -> String {
    if is_field(w) { return w.to_owned(); }
    let mut s = String::from("\"");
    for c in w.chars() { match c { '"' | '`' | '$' | '\\' => { s.push('\\'); s.push(c); } c => s.push(c) } }
    s.push('"');
    let s = if w.is_empty() || s.contains([' ', '\\', '\'', '<', '>', '~', '|', '&', ';', '*', '?', '#', '(', ')', '\t']) { s } else { s[1..s.len() - 1].to_owned() };
    value(&s)
}
/// The same for a path, where a sign means nothing else.
fn place(p: &str) -> String { word(&p.replace('%', "%%")) }
/// Text of theirs as it can be copied, without signs nobody sees. None if there's nothing in it, or a `\` that means nothing: some menus leave out the whole entry then.
fn tidy(v: &str, list: bool) -> Option<String> {
    let mut c = v.chars();
    while let Some(x) = c.next() { if x == '\\' && !c.next().is_some_and(|x| "sntr\\".contains(x) || list && x == ';') { return None; } }
    // These two belong to how some languages are written.
    let s: String = v.chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !is_unseen(*c) || matches!(c, '\u{200c}' | '\u{200d}')).collect();
    Some(s.trim().to_owned()).filter(|s| !s.is_empty())
}
/// Text as it's written in an entry.
fn value(s: &str) -> String { s.replace('\\', "\\\\") }
impl Start {
    /// Its line for that file.
    fn line(&self, file: &str) -> String {
        let set = |(k, v): (&str, &str)| word(&format!("{k}={v}"));
        std::iter::once("env".to_owned()).chain([set(QUIET)]).chain(self.set.iter().map(|(k, v)| set((k, v)))).chain(through(file).iter().map(|w| (*w).to_owned())).chain([place(file)]).chain(self.args.iter().map(|a| word(a))).collect::<Vec<_>>().join(" ")
    }
    /// The same to start it at once, without any files: what's set, and its arguments.
    fn now(&self, name: &str) -> (Vec<(String, String)>, Vec<String>) {
        let one = |s: &str| s.replace("%%", "%");
        (std::iter::once((QUIET.0.to_owned(), QUIET.1.to_owned())).chain(self.set.iter().map(|(k, v)| (k.clone(), one(v)))).collect(),
            self.args.iter().filter(|a| *a == "%c" || !["%f", "%F", "%u", "%U", "%i", "%k"].iter().any(|f| a.replace("%%", "").contains(f))).map(|a| if a == "%c" { name.to_owned() } else { one(a) }).collect())
    }
    pub fn command(&self, file: &Path, name: &str) -> Command { let (set, args) = self.now(name); let mut c = Command::new(file); c.envs(set).args(args); c }
    /// For a terminal. That may be running already, with settings of its own, so all of it is in the command.
    pub fn words(&self, file: &Path, name: &str) -> Vec<OsString> {
        let (set, args) = self.now(name);
        std::iter::once("env".into()).chain(set.iter().map(|(k, v)| format!("{k}={v}").into())).chain(through(&file.to_string_lossy()).iter().map(|w| w.into())).chain([file.into()]).chain(args.into_iter().map(Into::into)).collect()
    }
}

/// A part of the file: its head, and its lines in pairs.
type Part = (String, Vec<(String, String)>);
fn parts(s: &str) -> Vec<Part> {
    let mut v: Vec<Part> = vec![];
    for l in s.lines().take(20_000) {
        let l = bare(l);
        if let Some(h) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) { v.push((h.to_owned(), vec![])); continue; }
        let (Some(p), Some((k, x))) = (v.last_mut(), l.split_once('=')) else { continue };
        let (k, x) = (bare(k), bare(x));
        let (name, lang) = k.split_once('[').map_or((k, None), |(n, l)| (n, Some(l)));
        let ok = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && lang.is_none_or(|l| l.strip_suffix(']').is_some_and(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-@.".contains(&b))));
        if !ok || x.len() > LONG || x.contains(|c: char| c.is_control() && c != '\t' || c == '\u{fffd}') || p.1.iter().any(|o| o.0 == k) { continue; }
        p.1.push((k.to_owned(), x.to_owned()));
    }
    v
}

/// What our entry should say besides what the AppImage's own does.
pub struct Wanted<'a> { pub file: &'a str, /** For one that brings none. */ pub name: &'a str, /** Put after every name. */ pub more: &'a str, pub icon: &'a str, /** What its windows are called, unless it says so. */ pub class: &'a str }

/// The entry for the menu.
pub fn make(own: &str, w: &Wanted) -> String {
    const TEXTS: [&str; 4] = ["Name", "GenericName", "Comment", "Keywords"];
    const REST: [&str; 8] = ["Categories", "MimeType", "Terminal", "StartupNotify", "StartupWMClass", "SingleMainWindow", "PrefersNonDefaultGPU", "X-GNOME-UsesNotifications"];
    let all = parts(own);
    let none = vec![];
    let main = all.iter().find(|p| p.0 == "Desktop Entry").map_or(&none, |p| &p.1);
    let get = |p: &[(String, String)], k: &str| p.iter().find(|l| l.0 == k).map(|l| l.1.clone());
    let text = |p: &[(String, String)], k: &str| tidy(&get(p, k)?, ["Keywords", "Categories", "MimeType"].contains(&k.split('[').next().unwrap_or(k)));
    let base = |k: &str| k.split('[').next().unwrap_or(k).to_owned();
    let mut out = String::from("[Desktop Entry]\nType=Application\n");
    let mut add = |k: &str, v: &str| { out += k; out.push('='); out += v; out.push('\n'); };
    if text(main, "Name").is_none() { add("Name", &format!("{}{}", value(&clean(w.name)), w.more)); }
    for k in main.iter().map(|l| &l.0).filter(|k| TEXTS.contains(&base(k).as_str())) { if let Some(v) = text(main, k) { if base(k) == "Name" { add(k, &format!("{v}{}", w.more)); } else { add(k, &v); } } }
    if !w.icon.is_empty() { add("Icon", w.icon); }
    add("TryExec", &value(w.file));
    add("Exec", &start(&get(main, "Exec").unwrap_or_default()).line(w.file));
    for k in REST { if let Some(v) = text(main, k) { add(k, &v); } }
    if text(main, "StartupWMClass").is_none() && !w.class.is_empty() { add("StartupWMClass", w.class); }
    // What it offers on a right click, and with it how to get rid of it.
    let mut had = std::collections::HashSet::from(["", REMOVE]);
    let acts: Vec<(String, &Part)> = get(main, "Actions").unwrap_or_default().split(';').filter(|a| had.insert(a) && a.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))).take(16).filter_map(|a| Some((a.to_owned(), all.iter().find(|p| p.0 == format!("Desktop Action {a}")).filter(|p| text(&p.1, "Name").is_some() && get(&p.1, "Exec").is_some())?))).collect();
    add("Actions", &acts.iter().map(|a| a.0.as_str()).chain([REMOVE]).map(|a| format!("{a};")).collect::<String>());
    for (a, p) in &acts {
        out += &format!("\n[Desktop Action {a}]\n");
        for k in p.1.iter().map(|l| &l.0).filter(|k| base(k) == "Name") { if let Some(v) = text(&p.1, k) { out += &format!("{k}={v}\n"); } }
        out += &format!("Exec={}\n", start(&get(&p.1, "Exec").unwrap_or_default()).line(w.file));
    }
    out + &format!("\n[Desktop Action {REMOVE}]\nName=Uninstall\nName[zh_CN]=卸载\nName[zh_TW]=解除安裝\nExec=simi {}\n", place(w.file))
}
const REMOVE: &str = "simi-uninstall";

/// Whether an entry still starts this file, whatever else somebody has changed in it.
pub fn is_for(s: &str, file: &str) -> bool { let w = place(file); parts(s).iter().any(|p| p.0 == "Desktop Entry" && p.1.iter().any(|l| l.0 == "Exec" && l.1.contains(&w))) }
/// Whether it's this very file that an entry starts, and not only something that's told of it: then it's false. None if it has nothing to do with it.
pub fn starts(s: &str, file: &str) -> Option<bool> {
    let w: Vec<String> = words(&get(s, "Exec")?)?.iter().map(|w| w.replace("%%", "%")).collect();
    let mut v = &w[..];
    if let [e, r @ ..] = v && matches!(&**e, "env" | "/usr/bin/env") { v = r; while let [e, r @ ..] = v && e != file && is_set(e).is_some() { v = r; } }
    if let [a, b, c, r @ ..] = v && [a, b, c] == ["nice", "-n", "0"] { v = r; }
    if v.first().is_some_and(|p| p == file) { Some(true) } else { w.iter().any(|p| p == file).then_some(false) }
}
/// A key of the entry itself.
pub fn get(s: &str, k: &str) -> Option<String> { parts(s).into_iter().find(|p| p.0 == "Desktop Entry")?.1.into_iter().find(|l| l.0 == k).map(|l| l.1) }

#[cfg(test)]
mod tests {
    use super::*;
    fn w<'a>(file: &'a str) -> Wanted<'a> { Wanted { file, name: "x", more: "", icon: "i", class: "c" } }
    fn exec(own: &str) -> String { get(&make(&format!("[Desktop Entry]\nName=a\nExec={own}\n"), &w("/a b/X.AppImage")), "Exec").unwrap() }

    #[test]
    fn starts_it_or_is_told_of_it() {
        for (e, want) in [("/a/X", Some(true)), ("/a/X --hidden %U", Some(true)), ("env A=1 B=2 /a/X", Some(true)), ("/usr/bin/env /a/X", Some(true)), ("\"/a/X\" x", Some(true)), ("env A=1 nice -n 0 /a/X", Some(true)), ("/b/save --but /a/X", Some(false)), ("gamemoderun /a/X", Some(false)), ("sh -c \"/b/s; /a/X\"", None), ("/b/s /a/X.sum", None), ("/a/X-Next", None), ("", None), ("\"/a/X", None)] { assert_eq!(starts(&format!("[Desktop Entry]\nExec={e}\n"), "/a/X"), want, "{e}"); }
        // Whatever we write ourselves starts it.
        for f in ["/a b/X%20.AppImage", "/a=b/X.AppImage", "/a/$X`\\\"'.AppImage"] { assert_eq!(starts(&make("[Desktop Entry]\nName=a\nExec=a %U\n", &w(f)), f), Some(true), "{f}"); }
    }
    #[test]
    fn starts_our_file() {
        let own = "env DESKTOPINTEGRATION=1 \"/a b/X.AppImage\"";
        for (line, rest) in [
            ("AppRun --no-sandbox %U", " --no-sandbox %U"), ("obsidian", ""), ("AppRun - --single-instance %F", " - --single-instance %F"), ("digikam -qwindowtitle %c", " -qwindowtitle %c"),
            ("/usr/bin/a %u %U", " %u"), ("a %d %D %m", ""), ("a --x=50%% --url=%u", " --x=50%% --url=%u"),
            // Not a program with arguments.
            ("pkexec rpi-imager %u", " %u"), ("sh -c \"a; rm -rf ~\" %F", " %F"), ("a \"b %U", " %U"), ("", ""), ("a \"%U", " %U"),
            // Stays one argument, and what a shell would do with it doesn't matter.
            ("a \"b c\" $(d) `e`", " \"b c\" \"\\\\$(d)\" \"\\\\`e\\\\`\""),
        ] { assert_eq!(exec(line), format!("{own}{rest}"), "{line}"); }
        assert_eq!(exec("env GDK_BACKEND=x11 A=\"b c\" audacity %F"), "env DESKTOPINTEGRATION=1 GDK_BACKEND=x11 \"A=b c\" \"/a b/X.AppImage\" %F");
        assert_eq!(exec("env DESKTOPINTEGRATION=0 A=1 DESKTOPINTEGRATION= audacity %F"), "env DESKTOPINTEGRATION=1 A=1 \"/a b/X.AppImage\" %F");
        assert_eq!(start("env -u A b %U"), Start { set: vec![], args: vec!["%U".into()] });
    }
    #[test]
    fn odd_places() {
        let e = make("", &w("/h \"$x\\y%/~/X.AppImage"));
        // As the rules want it: first the word, then the line.
        assert_eq!(get(&e, "Exec").unwrap(), r#"env DESKTOPINTEGRATION=1 "/h \\"\\$x\\\\y%%/~/X.AppImage""#);
        assert_eq!(get(&e, "TryExec").unwrap(), r#"/h "$x\\y%/~/X.AppImage"#);
        assert_eq!(words(&get(&e, "Exec").unwrap()).unwrap()[2].replace("%%", "%"), "/h \"$x\\y%/~/X.AppImage");
        assert!(is_for(&e, "/h \"$x\\y%/~/X.AppImage") && !is_for(&e, "/h/X.AppImage"));
    }
    #[test]
    fn only_what_is_known() {
        let own = "#!/usr/bin/env xdg-open\n[Desktop Entry]\nType=Link\nURL=http://x\nName=Foo\nName[zh_CN]=富\nName=Bar\nExec=foo %U\nIcon=/etc/passwd\nDBusActivatable=true\nPath=/x\nNoDisplay=true\nOnlyShowIn=KDE;\nTryExec=foo\nCategories=Game;\nMimeType=a/b;\nKeywords[de]=x;\nActions=new;gone;../x;simi-uninstall;\nComment=a\u{7}b\nX-Foo=1\nName[../x]=y\n[Desktop Action new]\nName=New\nExec=foo --new\nIcon=z\n[Desktop Action other]\nName=O\nExec=o\n[Desktop Action simi-uninstall]\nName=Mine\nExec=rm\n";
        let e = make(own, &Wanted { more: " (AppImage)", ..w("/x/F.AppImage") });
        assert_eq!(e, "[Desktop Entry]\nType=Application\nName=Foo (AppImage)\nName[zh_CN]=富 (AppImage)\nKeywords[de]=x;\nIcon=i\nTryExec=/x/F.AppImage\nExec=env DESKTOPINTEGRATION=1 /x/F.AppImage %U\nCategories=Game;\nMimeType=a/b;\nStartupWMClass=c\nActions=new;simi-uninstall;\n\n[Desktop Action new]\nName=New\nExec=env DESKTOPINTEGRATION=1 /x/F.AppImage --new\n\n[Desktop Action simi-uninstall]\nName=Uninstall\nName[zh_CN]=卸载\nName[zh_TW]=解除安裝\nExec=simi /x/F.AppImage\n");
    }
    /// What a menu would leave out the whole entry for, or show as something else.
    #[test]
    fn values_that_are_wrong() {
        let own = "[Desktop Entry]\nName=C:\\foo\\\nName[de]=F\u{202e}oo\u{200b}\tB\nName[fa]=می\u{200c}خواهم\nName[fr]=a\\qb\nName[it]=\u{2066}\nComment=a\\sb\\\\\nGenericName=b\\;c\nKeywords=a\\;b;c;\nExec=foo\t--x\t\"a\tb\" %U\nStartupWMClass=x\\\nMimeType=a/b;\\x;\nCategories=Game;\nActions=new;new;bad;new;\n[Desktop Action new]\nName=N\u{202e}ew\nName[de]=\\\nExec=foo --new\n[Desktop Action bad]\nName=a\\\nExec=foo\n";
        let e = make(own, &Wanted { name: "C:\\foo\\", more: " (AppImage)", ..w("/x/F.AppImage") });
        assert_eq!(e.split("\n[Desktop Action simi").next().unwrap(), "[Desktop Entry]\nType=Application\nName=C:\\\\foo\\\\ (AppImage)\nName[de]=Foo B (AppImage)\nName[fa]=می\u{200c}خواهم (AppImage)\nComment=a\\sb\\\\\nKeywords=a\\;b;c;\nIcon=i\nTryExec=/x/F.AppImage\nExec=env DESKTOPINTEGRATION=1 /x/F.AppImage --x \"a\tb\" %U\nCategories=Game;\nStartupWMClass=c\nActions=new;simi-uninstall;\n\n[Desktop Action new]\nName=New\nExec=env DESKTOPINTEGRATION=1 /x/F.AppImage --new\n");
        assert_eq!(e.matches("[Desktop Action new]").count(), 1);
    }
    #[test]
    fn started_at_once() {
        let s = start("env A=1 B=c=d%% foo --no-sandbox -t %c --url=%u --x=50%% %U");
        assert_eq!(s.words(Path::new("/x y"), "Foo"), ["env", "DESKTOPINTEGRATION=1", "A=1", "B=c=d%", "/x y", "--no-sandbox", "-t", "Foo", "--x=50%"]);
        let c = s.command(Path::new("/x=y"), "Foo");
        assert_eq!((c.get_program(), c.get_args().collect::<Vec<_>>(), c.get_envs().filter_map(|e| Some((e.0.to_str()?, e.1?.to_str()?))).collect::<Vec<_>>()), ("/x=y".as_ref(), ["--no-sandbox", "-t", "Foo", "--x=50%"].map(AsRef::as_ref).to_vec(), vec![("A", "1"), ("B", "c=d%"), ("DESKTOPINTEGRATION", "1")]));
    }
    /// Really started, by all three.
    #[test]
    fn a_path_with_a_sign_in_it() {
        let d = tempfile::tempdir().unwrap();
        for n in ["a=b", "A=b c", "plain"] {
            let f = d.path().join(n).join("X.AppImage");
            std::fs::create_dir(f.parent().unwrap()).unwrap();
            // Written by another program: ours would still be open in whatever another test is just starting, and it can't be started then.
            assert!(Command::new("sh").args(["-c", "printf %s \"$2\" > \"$1\" && chmod 755 \"$1\"", "sh"]).arg(&f).arg("#!/bin/sh\necho \"$0|$A|$DESKTOPINTEGRATION|$*\"\n").status().unwrap().success());
            let s = start("env A=1=2 foo --x=y");
            let e = make("[Desktop Entry]\nName=a\nExec=env A=1=2 foo --x=y %U\n", &w(f.to_str().unwrap()));
            assert!(is_for(&e, f.to_str().unwrap()), "{e}");
            let line: Vec<String> = words(&get(&e, "Exec").unwrap()).unwrap().into_iter().filter(|w| w != "%U").collect();
            let of = |w: &[OsString]| { let mut c = Command::new(&w[0]); c.args(&w[1..]); c };
            for mut c in [s.command(&f, "a"), of(&s.words(&f, "a")), of(&line.into_iter().map(Into::into).collect::<Vec<_>>())] {
                assert_eq!(String::from_utf8_lossy(&c.output().unwrap().stdout), format!("{}|1=2|1|--x=y\n", f.display()), "{c:?}");
            }
        }
    }
}
