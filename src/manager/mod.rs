//! 软件管理: finding, installing, removing and updating software.

pub mod choose;
pub mod fetch;
mod file;
pub mod front;
pub mod gather;
mod helper;
mod input;
mod menu;
pub mod own;
mod pics;
mod prefs;
pub mod seek;
pub mod shelf;
mod signs;
mod state;
pub mod stock;
mod tone;
mod view;
mod work;

use std::sync::{Arc, Mutex};

/// The window, until it's closed.
pub fn run() {
    // Nobody else of this user's may look over our shoulder.
    // SAFETY: only tells the kernel.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0); }
    let began = std::time::Instant::now();
    // There's no window to wake yet when the list comes.
    let waker: Arc<Mutex<Option<bowu_ui::window::Waker>>> = Arc::default();
    let w = waker.clone();
    let wake = move || if let Ok(w) = w.lock() && let Some(w) = &*w { w.wake(); };
    let s = state::start(wake.clone());
    let t = s.to.clone();
    let done = move |g| { t.send(state::Msg::Picture(g)).ok(); wake(); };
    // Icons are from anybody, so they're drawn where nothing else can be done. What only a program of its own can read is drawn less strictly, and only what's installed.
    let pics = (crate::drawing("--icon", done.clone()), crate::drawing("--pictures", done));
    pics.0.prepare();
    // The very first window has to be right too.
    if !bowu_core::theme::is_known() { bowu_core::theme::refresh_interface(); }
    let theme = bowu_core::theme::load();
    bowu_ui::design::set_motion(bowu_core::theme::motion());
    bowu_ui::design::set(bowu_ui::design::Design { close: 0.12, close_to: 0.95, close_all: true, ..Default::default() });
    let family = theme.font.clone();
    let whole = |v: (f32, f32)| (v.0 as i32, v.1 as i32);
    let r = bowu_ui::window::run("simi-manager", "软件管理", None, whole(view::SIZE), whole(view::LEAST), &family, |w| {
        *waker.lock().unwrap() = Some(w.waker());
        // What was sent before there was one.
        w.waker().wake();
        state::Manager::new(theme, s.prefs, pics, w.waker(), (s.to, s.from), Some(s.work), s.cache, began)
    });
    if let Err(e) = r { eprintln!("simi: {e}"); std::process::exit(1); }
}
