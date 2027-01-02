//! simi. With a file or a link it's 安装软件包, which installs a package somebody has downloaded, or what fits this system in its place.
//! Without one it's 软件, for all the software there is.

mod app;
mod audit;
mod aur;
mod brush;
mod check;
mod entry;
mod find;
mod flat;
mod formats;
mod home;
mod image;
mod install;
mod jail;
mod look;
mod makers;
mod manager;
mod pacman;
mod pick;
mod pinyin;
mod plain;
mod read;
mod spare;
mod squash;
mod stage;
mod starts;
mod table;
mod tongue;
mod trash;
mod turn;
mod thumb;
mod unpack;
mod versions;
mod view;
mod warn;
mod web;

use qingqi::{lang::{Tr, tr}, trf};
use qingqi::{pictures, shut};

use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

qingqi::tests_in_chinese! {}

/// How large the window is with an ordinary font.
const START: (i32, i32) = (view::SIZE.0 as i32, view::SIZE.1 as i32);

/// Pictures from this program in a process of its own. What a stranger's icon wants to have drawn may take for ever, so one that isn't done soon counts as one that can't be drawn.
fn drawing(how: &'static str, done: impl Fn(pictures::Got) + Send + 'static) -> pictures::Pictures {
    #[cfg(not(test))]
    let own = move || { let mut c = std::process::Command::new("/proc/self/exe"); c.arg(how); c };
    // The tests' own program can't.
    #[cfg(test)]
    let (own, _) = (home::tests::painter, how);
    pictures::Pictures::with(own, |_| std::time::Duration::from_millis(1500), done)
}

/// In both languages.
const HELP: Tr = Tr("\
simi, a package manager and installer

Usage:
  simi [options] [package]

Without a package it opens the package manager.
A package can be an Arch package, a deb, rpm, AppImage or flatpakref file, or an install link from Flathub's website.

Options:
  -h, --help     Show this help
  -V, --version  Show the version
  --             Take what follows as a file, for names that begin with -
", "\
simi，软件管理和软件安装器

用法：
  simi [选项] [软件包]

不给软件包时，打开主窗口。
软件包可以是 Arch 软件包、deb、rpm、AppImage 或 flatpakref 文件，也可以是 Flathub 网页上的安装链接。

选项：
  -h, --help     显示这份帮助
  -V, --version  显示版本
  --             后面的内容当作文件，用于以 - 开头的名字
");

fn main() {
    qingqi::set_name("simi");
    // Before there are threads, or programs that would find it too.
    let token = qingqi::apps::own_token();
    let Some(mut a) = std::env::args_os().nth(1) else { return manager::run(token, None) };
    match a.to_str() {
        Some("-h" | "--help") => { use std::io::Write; std::io::stdout().write_all(HELP.get().as_bytes()).ok(); return }
        Some("--read") => return read::serve(&std::env::args_os().nth(2).unwrap_or_default().to_string_lossy()),
        Some("--list") => return read::serve_list(),
        Some("--settings") => return read::serve_settings(),
        Some("--gather") => return manager::gather::serve(&std::env::args_os().nth(2).unwrap_or_default().to_string_lossy()),
        Some("--sift") => return manager::fetch::sift(),
        Some("--choose") => return manager::choose::serve(std::env::args_os().nth(2).is_some()),
        // Asks whether that one is to go, in the window where all of them are.
        Some("--uninstall") => return manager::run(token, std::env::args_os().nth(2).map(|i| i.to_string_lossy().into_owned())),
        Some("--spare") => std::process::exit(spare::serve(std::env::args().skip(2))),
        Some("--drop") => std::process::exit(spare::drop(std::env::args().skip(2))),
        Some("--pictures") => return pictures::serve(true, |_| None),
        // One that can't even start programs, which only the rarest pictures take.
        Some("--icon") => { shut::shut_in(shut::Needs::Nothing); return pictures::serve(true, |_| None) }
        Some("--thumbnail") => std::process::exit(thumb::make(std::env::args_os().skip(2)).map_or(1, |()| 0)),
        Some("-V" | "--version") => return println!("simi {}", option_env!("SIMI_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))),
        Some("--") => { let Some(f) = std::env::args_os().nth(2) else { return manager::run(token, None) }; a = f; }
        _ if a.as_encoded_bytes().starts_with(b"-") => { eprintln!("{}", trf!("simi: no such option: {}\nSee simi --help for the usage.", "simi: 没有这个选项：{}\n用 simi --help 查看用法。", a.to_string_lossy())); std::process::exit(2) }
        _ => {}
    }
    let link = flat::link(&a.to_string_lossy());
    // Kept to the end, whatever is still going on without a window.
    let _place = if link.is_some() { let Some(p) = flat::place_for(&a.to_string_lossy()) else { return }; p } else { None };
    let path = a.to_str().and_then(qingqi::from_uri).unwrap_or_else(|| PathBuf::from(&a));
    let path = if link.is_some() { path } else { std::path::absolute(&path).unwrap_or(path) };
    // Nobody else of this user's may look over our shoulder, or into the pipe that leads to root.
    // SAFETY: only tells the kernel.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0); }
    let began = std::time::Instant::now();
    let (to, from) = mpsc::channel();
    // There's no window to wake yet when the first answers come.
    let waker: Arc<Mutex<Option<qingqi::window::Waker>>> = Arc::default();
    let w = waker.clone();
    let wake = move || if let Ok(w) = w.lock() && let Some(w) = &*w { w.wake(); };
    let (t, k) = (to.clone(), wake.clone());
    let pics = drawing("--pictures", move |g| { t.send(app::Msg::Picture(g)).ok(); k(); });
    let (t, k) = (to.clone(), wake.clone());
    let own = drawing("--icon", move |g| { t.send(app::Msg::Picture(g)).ok(); k(); });
    // They take longer to start than anything else that's needed.
    own.prepare();
    pics.prepare();
    let file = match &link { Some(r) => { app::follow(r.clone(), &to, wake); None } None => app::begin(&path, &to, wake) };
    // The very first window has to be right too.
    if !qingqi::theme::is_known() { qingqi::theme::refresh_interface(); }
    let theme = qingqi::theme::load();
    qingqi::design::set_motion(qingqi::theme::motion());
    // These pages were agreed on with corners that are circles.
    qingqi::design::set(qingqi::design::Design { smoothing: 0.0, ..Default::default() });
    let family = theme.font.clone();
    let running = app::Running::default();
    let (path, job) = (path.clone(), running.clone());
    let r = qingqi::window::run("simi", tr("Install package", "安装软件包"), None, START, START, &family, |w| {
        *waker.lock().unwrap() = Some(w.waker());
        w.wake_after(app::LATEST.saturating_sub(began.elapsed()));
        app::App::new(theme, (pics, own), w.waker(), path, (from, to), (file, link), job, began).with(token)
    });
    // The window is gone, but pacman mustn't be left half way. What can still be stopped is.
    let job = running.lock().ok().and_then(|mut j| j.take());
    if let Some((stop, h, title)) = job { stop.stop(); if let Ok(install::News::Failed(why)) = h.join() { tell(&view::failed(&title), &view::why(&why)); } }
    if let Err(e) = r { eprintln!("simi: {e}"); std::process::exit(1); }
}

/// Says something on the desktop when there's no window any more to say it.
fn tell(title: &str, text: &str) {
    std::process::Command::new("busctl").args(["--user", "--quiet", "call", "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications", "Notify", "susssasa{sv}i", "--", "simi", "0", "simi", title, text, "0", "0", "-1"]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().ok();
}
