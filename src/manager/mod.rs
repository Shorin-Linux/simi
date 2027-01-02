//! 软件: finding, installing, removing and updating software.

mod ai;
pub mod choose;
pub mod fetch;
mod file;
mod fresh;
pub mod front;
pub mod gather;
mod helper;
mod inert;
mod input;
mod jobs;
mod left;
mod menu;
pub mod own;
mod pics;
mod picture;
mod pages;
mod pick;
mod recipe;
mod review;
mod prefs;
pub mod seek;
pub mod shelf;
mod setup;
mod signs;
mod state;
pub mod stock;
mod tasks;
mod tone;
mod view;
mod viewer;
mod work;

use qingqi::{lang::{self, tr}, trf};
use std::sync::{Arc, Mutex};

/// More would only be faster if many threads asked for memory all the time.
const HEAPS: i32 = 2;
/// The window, until it's closed. It may come to the front with the token. `gone`: an AppImage that's asked about right away.
pub fn run(token: Option<String>, gone: Option<String>) {
    // Nobody else of this user's may look over our shoulder.
    // SAFETY: only tells the kernel.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0); }
    // Each thread that's busy at the same time would get a heap of its own, and each keeps what's left over in it for as long as the window is open.
    // SAFETY: only a setting, and there are no threads yet.
    unsafe { libc::mallopt(libc::M_ARENA_MAX, HEAPS); }
    let began = std::time::Instant::now();
    // There's no window to wake yet when the list comes.
    let waker: Arc<Mutex<Option<qingqi::window::Waker>>> = Arc::default();
    let w = waker.clone();
    let wake = move || if let Ok(w) = w.lock() && let Some(w) = &*w { w.wake(); };
    let s = state::start(wake.clone());
    let t = s.to.clone();
    let done = move |g| { t.send(state::Msg::Picture(g)).ok(); wake(); };
    // Icons are from anybody, so they're drawn where nothing else can be done. What only a program of its own can read is drawn less strictly, and only what's installed.
    let pics = (crate::drawing("--icon", done.clone()), crate::drawing("--pictures", done));
    pics.0.prepare();
    // The very first window has to be right too.
    if !qingqi::theme::is_known() { qingqi::theme::refresh_interface(); }
    let theme = qingqi::theme::load();
    qingqi::design::set_motion(qingqi::theme::motion());
    let family = theme.font.clone();
    let whole = |v: (f32, f32)| (v.0 as i32, v.1 as i32);
    let lanes = s.lanes.clone();
    let r = qingqi::window::run("simi-manager", tr("Software", "软件"), None, whole(view::SIZE), whole(view::LEAST), &family, |w| {
        *waker.lock().unwrap() = Some(w.waker());
        if token.is_some() { w.activate(token.as_deref()); }
        // What was sent before there was one.
        w.waker().wake();
        let mut m = state::Manager::new(theme, s.prefs, pics, w.waker(), (s.to, s.from), (Some(s.work), Some(s.lanes)), s.cache, began);
        m.first = gone;
        m
    });
    // The window is gone, but what was asked for is still done.
    let (mut fine, mut say): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for (title, what, r) in lanes.finish() {
        match r {
            Ok(None) => fine.push(what.done_with(&title)),
            Ok(Some(s)) => say.push(trf!("{title}: {s}", "{title} {s}")),
            Err(e) => if let crate::install::End::Why(w) = e { say.push(lang::about(what.failed_with(&title), crate::view::why(&w))); },
        }
    }
    // Once, for all of it, and what went wrong first.
    say.extend(fine);
    if !say.is_empty() { crate::tell(tr("Software", "软件"), &say.join("\n")); }
    if let Err(e) = r { eprintln!("simi: {e}"); std::process::exit(1); }
}
