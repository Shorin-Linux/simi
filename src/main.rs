//! simi, 安装软件包: installs a package file somebody has downloaded, or what fits this system in its place.

mod app;
mod aur;
mod check;
mod find;
mod formats;
mod install;
mod makers;
mod pacman;
mod read;
mod table;
mod unpack;
mod versions;
mod view;
mod warn;
mod web;
// bowu's own, so what they guard against is guarded against in one place.
#[path = "../../app/src/pictures.rs"]
#[allow(dead_code)]
mod pictures;
#[path = "../../app/src/shut.rs"]
#[allow(dead_code)]
mod shut;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

fn main() {
    let Some(a) = std::env::args_os().nth(1) else { eprintln!("用法：simi 文件"); std::process::exit(2) };
    match a.to_str() {
        Some("--read") => return read::serve(),
        Some("--pictures") => return pictures::serve(),
        Some("--version") => return println!("simi {}", option_env!("BOWU_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))),
        _ => {}
    }
    let path = a.to_str().and_then(bowu_core::from_uri).unwrap_or_else(|| PathBuf::from(&a));
    let path = std::path::absolute(&path).unwrap_or(path);
    // Nobody else of this user's may look over our shoulder, or into the pipe that leads to root.
    // SAFETY: only tells the kernel.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0); }
    let theme = bowu_core::theme::load();
    let (to, from) = mpsc::channel();
    // There's no window to wake yet when the first answers come.
    let waker: Arc<Mutex<Option<bowu_ui::window::Waker>>> = Arc::default();
    let w = waker.clone();
    let file = app::begin(&path, &to, move || if let Ok(w) = w.lock() && let Some(w) = &*w { w.wake(); });
    let family = theme.font.clone();
    let running = app::Running::default();
    let (path, job) = (path.clone(), running.clone());
    let r = bowu_ui::window::run("simi", "安装软件包", None, (440, 286), (440, 286), &family, |w| {
        *waker.lock().unwrap() = Some(w.waker());
        let mut a = app::App::new(theme, w.waker(), path, from, to, file, job);
        a.first(w);
        a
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
