//! Has the desktop let somebody choose a package file, or a folder. Which window that is in is up to the portal.

use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use qingqi::lang::tr;
use qingqi::bus::{Bus, Msg, Took};

const DESK: [&std::ffi::CStr; 3] = [c"org.freedesktop.portal.Desktop", c"/org/freedesktop/portal/desktop", c"org.freedesktop.portal.FileChooser"];
/// What a package may be called.
const NAMES: [&str; 5] = ["*.deb", "*.rpm", "*.pkg.tar.*", "*.[aA]pp[iI]mage", "*.flatpakref"];

/// Where the answer comes to, who may give it, and what it is.
struct Asked { at: String, who: String, answer: Option<Option<String>> }

/// The file, or None if nobody wants one after all. An error if there's no portal that could ask.
///
/// A process of its own asks for it: the portal wants to look at who asks, and nobody may look at this one.
pub fn file() -> Result<Option<PathBuf>, String> { one(false) }
/// The same for a folder.
pub fn folder() -> Result<Option<PathBuf>, String> { one(true) }
fn one(folder: bool) -> Result<Option<PathBuf>, String> {
    let mut c = Command::new("/proc/self/exe");
    qingqi::process::die_with_us(&mut c);
    let o = c.arg("--choose").args(folder.then_some("folder")).stdin(Stdio::null()).stderr(Stdio::piped()).output().map_err(|e| e.to_string())?;
    if !o.status.success() { return Err(String::from_utf8_lossy(&o.stderr).trim().into()); }
    Ok(Some(o.stdout).filter(|p| !p.is_empty()).map(|p| std::ffi::OsString::from_vec(p).into()))
}
/// That process: what was chosen is written to its output, and nothing if nothing was.
pub fn serve(folder: bool) {
    match asked(folder) {
        Ok(p) => { std::io::stdout().write_all(p.unwrap_or_default().as_os_str().as_bytes()).ok(); }
        Err(e) => { eprintln!("{e}"); std::process::exit(1); }
    }
}
fn asked(folder: bool) -> Result<Option<PathBuf>, String> {
    let mut bus = Bus::new(c"/", Asked { at: String::new(), who: String::new(), answer: None }, took)?;
    let r = ask(&mut bus, folder);
    bus.close();
    r.map(|u| u.and_then(|u| qingqi::from_uri(&u)))
}
fn took(s: &mut Asked, m: Msg) -> Took {
    // The portal has gone, and nobody will answer any more.
    if m.interface() == "org.freedesktop.DBus" && m.sender() == "org.freedesktop.DBus" { s.answer.get_or_insert(None); return Took::Yes; }
    // Anybody on the bus can send us one.
    if m.member() != "Response" || m.path() != s.at || m.sender() != s.who { return Took::No; }
    let (chosen, mut uris) = (m.number() == Some(0), vec![]);
    m.options(|k, of| { if k != "uris" || of != "as" { return Some(false); } uris = m.list(c"s", || m.text())?; Some(true) });
    s.answer = Some(uris.into_iter().next().filter(|_| chosen));
    Took::Yes
}
fn ask(bus: &mut Bus<Asked>, folder: bool) -> Result<Option<String>, String> {
    // It's listened for before anything is asked, so that no answer is too quick.
    let token = "simi";
    let at = format!("/org/freedesktop/portal/desktop/request/{}/{token}", bus.name().trim_start_matches(':').replace('.', "_"));
    let _answer = bus.hear(&format!("type='signal',interface='org.freedesktop.portal.Request',member='Response',path='{at}'")).ok_or("D-Bus")?;
    let _gone = bus.watch("org.freedesktop.portal.Desktop");
    bus.state().at = at.clone();
    let [who, path, of] = DESK;
    let r = bus.ask([who, path, of, c"OpenFile"], |m| {
        m.put_text("");
        m.put_text(if folder { tr("Choose the folder for AppImages", "选择 AppImage 的安装位置") } else { tr("Choose a package", "选择安装包") });
        m.put_list(c"{sv}", || {
            m.put_option("handle_token", c"s", || m.put_text(token));
            if folder { return m.put_option("directory", c"b", || m.put_flag(true)); }
            m.put_option("filters", c"a(sa(us))", || m.put_list(c"(sa(us))", || for (n, v) in [(tr("Packages", "安装包"), &NAMES[..]), (tr("All files", "所有文件"), &["*"])] {
                m.put_tuple(c"sa(us)", || { m.put_text(n); m.put_list(c"(us)", || for g in v { m.put_tuple(c"us", || { m.put_number(0); m.put_text(g); }); }); });
            }));
        });
    })?;
    if r.text_of(b'o').is_some_and(|p| p != at) { return Err("portal".into()); }
    // By the name nobody else can have. Nothing that came meanwhile has been looked at yet.
    bus.state().who = r.sender();
    drop(r);
    loop {
        bus.process()?;
        if let Some(a) = bus.state().answer.take() { return Ok(a); }
        let (mut fd, _) = bus.wants();
        // SAFETY: one of ours, and the connection is open.
        unsafe { libc::poll(&mut fd, 1, -1); }
    }
}
