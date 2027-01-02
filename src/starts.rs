//! Starting other programs: each once, on a thread of its own, and also if the window closes meanwhile. Their windows may come to the front, as `Focus` allows.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use qingqi::apps::{App, Busy, Focus, Started, installed};
use qingqi::lang::tr;

/// Does it away from the window's thread, as the compositor is asked first. `then` hears once it's on its way.
pub fn start(focus: &Focus, f: impl FnOnce(&Focus) -> Result<Started, String> + Send + 'static, then: impl FnOnce(Result<Started, String>) + Send + 'static) {
    let (focus, busy) = (focus.clone(), Busy::new());
    std::thread::spawn(move || { let r = f(&focus); drop(busy); then(r); });
}

/// The program of a menu entry.
pub fn program(entry: &Path, focus: &Focus) -> Result<Started, String> {
    let s = entry.to_string_lossy();
    let id = s.split_once("/applications/").map_or(&*s, |p| p.1).replace('/', "-");
    let name = std::fs::read_to_string(entry).ok().and_then(|s| crate::formats::entry(&s, &crate::formats::lang())).map_or(String::new(), |e| e.name);
    focus.open_with(&App { id, name, icon: String::new(), file: entry.into(), mimes: vec![] }, &[])
}

/// An AppImage without a menu entry.
pub fn image(file: &Path, name: &str, focus: &Focus) -> Result<Started, String> {
    if !file.exists() { return Err(tr("File not found", "文件不存在").into()); }
    focus.spawn(Command::new(file).env("DESKTOPINTEGRATION", "1").current_dir(qingqi::home()), name)
}
/// Asks whether an AppImage is to go, in the window where all of them are.
pub fn uninstall(id: &str, focus: &Focus) -> Result<Started, String> { focus.spawn(Command::new("/proc/self/exe").args(["--uninstall", id]), "") }

/// A page on the web, with the user's browser.
pub fn page(url: String, focus: &Focus) { start(focus, move |f| f.spawn(Command::new("gio").args(["open", &url]), ""), |_| {}); }

/// Shows all of a log, or its folder if nothing opens texts.
pub fn log(l: PathBuf, focus: &Focus) {
    start(focus, move |f| {
        let folder = l.parent().unwrap_or(&l);
        if let Some(a) = over_bus("text/x-log") { return f.open_by_default(&a, &l); }
        f.spawn(Command::new("sh").args(["-c", "gio open \"$1\" || exec gio open \"$2\"", "sh"]).args([&*l, folder]), "")
    }, |_| {});
}
/// The system's program for a type, if that's started over D-Bus: `gio` can't pass on to it that its window may come to the front.
fn over_bus(mime: &str) -> Option<App> {
    let o = Command::new("gio").args(["mime", mime]).env("LC_ALL", "C").env_remove("LANGUAGE").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let id = by_default(&String::from_utf8_lossy(&o.stdout))?.to_owned();
    installed().into_iter().find(|a| a.id == id && a.bus_name().is_some())
}
/// From what `gio mime` says.
fn by_default(s: &str) -> Option<&str> { Some(s.lines().next()?.strip_prefix("Default ")?.rsplit_once(": ")?.1.trim()) }

/// Gives a file to a program. Whether that could be started is only known once `gio` has tried.
pub fn pass_on(app: &App, path: &Path, token: Option<String>) -> bool {
    use std::os::unix::process::CommandExt;
    // One that's asked over D-Bus says nothing about that, and gets no token from `gio`.
    if app.bus_name().is_some() { return Focus::new(move |_| token.clone()).open_with(app, &[path.to_owned()]).is_ok(); }
    Command::new("gio").arg("launch").arg(&app.file).arg(path).envs(token.iter().flat_map(|t| ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].map(|k| (k, t))))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_gio_says() {
        assert_eq!(by_default("Default application for “text/x-log”: org.gnome.TextEditor.desktop\nRegistered applications:\n\tnvim.desktop\n"), Some("org.gnome.TextEditor.desktop"));
        assert!(["", "No default applications for “text/x-log”\n", "Registered applications:\n\ta: b.desktop"].iter().all(|s| by_default(s).is_none()));
    }
    fn entry(d: &Path, name: &str, exec: &str) -> PathBuf { let p = d.join(name); std::fs::write(&p, format!("[Desktop Entry]\nType=Application\nName=a\nExec={exec} %f\n")).unwrap(); p }
    fn app(file: PathBuf) -> App { App { id: "a.desktop".into(), name: "a".into(), icon: String::new(), file, mimes: vec![] } }
    #[test]
    fn what_cant_be_passed_on() {
        let d = tempfile::tempdir().unwrap();
        let of = |exec: &str| pass_on(&app(entry(d.path(), "a.desktop", exec)), Path::new("/a/b.zip"), None);
        assert!(of("true") && !of("/not/there") && !of("not-there-at-all") && !of("\"") && !pass_on(&app(d.path().join("b.desktop")), Path::new("/a/b.zip"), None));
    }
    /// Once each, with the token that's for it alone, and with none if there's none.
    #[test]
    fn once_and_with_its_token() {
        let d = tempfile::tempdir().unwrap();
        let said = d.path().join("said");
        std::fs::write(d.path().join("it"), format!("#!/bin/sh\necho \"$1 $XDG_ACTIVATION_TOKEN $DESKTOP_STARTUP_ID\" >> '{}'\n", said.display())).unwrap();
        let e = entry(d.path(), "a.desktop", &format!("sh {}", d.path().join("it").display()));
        let (to, from) = std::sync::mpsc::channel();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let a = asked.clone();
        for f in [Focus::new(move |id| { a.lock().unwrap().push(id.to_owned()); Some("one".into()) }), Focus::default()] { let (e, to) = (e.clone(), to.clone()); start(&f, move |f| program(&e, f), move |r| to.send(r.and_then(Started::outcome)).unwrap()); }
        assert_eq!([from.recv().unwrap(), from.recv().unwrap()], [Ok(()), Ok(())]);
        assert!(pass_on(&app(e), Path::new("/a/b.zip"), Some("two".into())));
        // What's started takes a moment to write that.
        let lines = || { let mut v: Vec<String> = std::fs::read_to_string(&said).unwrap_or_default().lines().map(str::to_owned).collect(); v.sort(); v };
        for _ in 0..3000 { if lines().len() >= 3 { break; } std::thread::sleep(std::time::Duration::from_millis(10)); }
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!((lines(), asked.lock().unwrap().clone()), (vec!["  ".to_owned(), " one one".into(), "/a/b.zip two two".into()], vec![d.path().join("a").to_string_lossy().replace('/', "-")]));
    }
}
