//! An AppImage's icon as a picture, for file managers. They have one made of every such file they show, so nobody asked for this and nothing may come of it but the picture.

use std::ffi::{OsString, c_int, c_void};
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::mpsc;

use qingqi::pictures::{Got, Lib, Want};
use crate::read::{Said, read};

/// So long it may take in all, in seconds. What's still running then ends with it.
const LIMIT: u32 = 15;

/// `simi --thumbnail file picture size`, as in simi.thumbnailer. Says whether it has written one.
pub fn make(mut a: impl Iterator<Item = OsString>) -> Option<()> {
    let (file, to) = (PathBuf::from(a.next()?), PathBuf::from(a.next()?));
    let size = a.next().map_or(Some(256), |s| s.to_str()?.parse::<u32>().ok())?.clamp(16, 1024);
    // SAFETY: only tells the kernel.
    unsafe { libc::alarm(LIMIT); }
    let (tx, rx) = mpsc::channel();
    let icon = icon(&file)?;
    // In a folder of its own, where it finds nothing else.
    let dir = Room::make()?;
    let pics = crate::drawing("--icon", move |g| { tx.send(g).ok(); });
    pics.ask(Want { id: 0, file: crate::app::keep(&icon, &dir.0)?, px: size, high: size, mask: false, stop: None });
    let g = rx.recv().ok()?;
    drop(dir);
    let b = png(&g)?;
    // SAFETY: as above. It's not to stop half way through writing.
    unsafe { libc::alarm(0); }
    let mut f = File::create(&to).ok()?;
    if f.write_all(&b).is_ok() { return Some(()); }
    if f.metadata().is_ok_and(|m| m.is_file()) { std::fs::remove_file(&to).ok(); }
    None
}

/// A folder that goes away again. It's locked for as long as we're there, which we needn't be for long: one that isn't was left behind. Process numbers wouldn't tell, as some run us where those are others.
pub struct Room(pub PathBuf, #[allow(dead_code)] File);
impl Room {
    const NAME: &str = ".simi-thumbnail-";
    /// Where it's quickest, and otherwise wherever there's room.
    pub fn make() -> Option<Self> { std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()).into_iter().chain([std::env::temp_dir()]).find_map(|d| Self::new(&d)) }
    fn new(d: &Path) -> Option<Self> {
        // It's kept locked until it's gone, or whoever has just made it would think it's theirs.
        for p in std::fs::read_dir(d).ok()?.flatten().filter(|e| e.file_name().as_encoded_bytes().starts_with(Self::NAME.as_bytes())).map(|e| e.path()) { if let Some(_ours) = Self::lock(&p) { std::fs::remove_dir_all(p).ok(); } }
        (0..100).find_map(|i| {
            let p = d.join(format!("{}{}-{i}", Self::NAME, std::process::id()));
            std::fs::DirBuilder::new().mode(0o700).create(&p).ok()?;
            // Another one may have taken it for left behind just then.
            let f = Self::lock(&p)?;
            Some(Room(p, f))
        })
    }
    /// If it's one of this user's that nobody has, and still there.
    fn lock(p: &Path) -> Option<File> {
        let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(p).ok()?;
        let of = |m: std::fs::Metadata| (m.dev(), m.ino());
        // SAFETY: only asks.
        (f.metadata().ok()?.uid() == unsafe { libc::geteuid() } && f.try_lock().is_ok() && of(f.metadata().ok()?) == of(p.symlink_metadata().ok()?)).then_some(f)
    }
}
impl Drop for Room { fn drop(&mut self) { std::fs::remove_dir_all(&self.0).ok(); } }

fn icon(file: &Path) -> Option<Vec<u8>> {
    // Something else than a file may never answer.
    let f: File = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(file).ok()?;
    let mut b = [0u8; 4];
    if !f.metadata().ok()?.is_file() || f.read_exact_at(&mut b, 0).is_err() || !crate::image::is_program(&b) { return None; }
    let mut icon = None;
    read(&f, &file.file_name()?.to_string_lossy(), |s| if let Said::Icon(b) = s { icon = Some(b); });
    icon
}

/// The picture as a file. None if there's nothing to be seen in it.
fn png(g: &Got) -> Option<Vec<u8>> {
    if g.data.chunks_exact(4).all(|p| p[3] == 0) { return None; }
    /// libpng's `png_image`.
    #[repr(C)]
    struct Image { opaque: *mut c_void, version: u32, w: u32, h: u32, format: u32, flags: u32, colours: u32, failed: u32, message: [u8; 64] }
    const BGRA: u32 = 0x13;
    let raw: Vec<u8> = g.data.chunks_exact(4).flat_map(|p| { let a = u32::from(p[3]); let c = |v: u8| ((u32::from(v) * 255 + a / 2) / a.max(1)).min(255) as u8; [c(p[0]), c(p[1]), c(p[2]), p[3]] }).collect();
    let mut i = Image { opaque: null_mut(), version: 1, w: g.w, h: g.h, format: BGRA, flags: 0, colours: 0, failed: 0, message: [0; 64] };
    // More than it can take, even if nothing of it can be made smaller.
    let mut out = vec![0u8; raw.len() + raw.len() / 100 + g.h as usize * 16 + 4096];
    let mut n = out.len();
    let l = Lib::open(c"libpng16.so.16")?;
    // SAFETY: the types are those in libpng's header, and both buffers are as long as it's told.
    unsafe {
        let write = l.get::<unsafe extern "C" fn(&mut Image, *mut u8, &mut usize, c_int, *const u8, i32, *const c_void) -> c_int>(c"png_image_write_to_memory")?;
        if write(&mut i, out.as_mut_ptr(), &mut n, 0, raw.as_ptr(), 0, null_mut()) == 0 { return None; }
    }
    out.truncate(n);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_drawn_is_what_is_written() {
        let of = |w: u32, h: u32, data: Vec<u8>| png(&Got { id: 0, w, h, mask: false, full: (0, 0), data });
        // Half seen, not at all, whole.
        let b = of(3, 1, vec![0, 0, 128, 128, 0, 0, 0, 0, 255, 0, 0, 255]).unwrap();
        assert_eq!((crate::image::png(&b), b[25]), (Some((3, 1)), 6));
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.png"), &b).unwrap();
        if let Ok(o) = std::process::Command::new("magick").arg(d.path().join("a.png")).args(["-depth", "8", "rgba:-"]).output() && o.status.success() { assert_eq!(o.stdout, [255, 0, 0, 128, 0, 0, 0, 0, 0, 0, 255, 255]); }
        // Noise can't be made smaller.
        let mut s = 1u32;
        let noise: Vec<u8> = (0..512 * 512).flat_map(|_| { s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); let c = s.to_be_bytes(); [c[0], c[1], c[2], 255] }).collect();
        assert_eq!(crate::image::png(&of(512, 512, noise).unwrap()), Some((512, 512)));
        assert!(of(9, 9, vec![0; 324]).is_none() && of(0, 0, vec![]).is_none());
    }

    #[test]
    fn whats_left_behind_goes() {
        let d = tempfile::tempdir().unwrap();
        let names = || { let mut v: Vec<String> = std::fs::read_dir(d.path()).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect(); v.sort(); v };
        let a = Room::new(d.path()).unwrap();
        std::fs::write(a.0.join("x"), "").unwrap();
        // One that's gone without a word, others' things, and names that only look like it.
        let left = d.path().join(".simi-thumbnail-1-0");
        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("x"), "").unwrap();
        for n in [".bowu-1-0", "simi-thumbnail-1"] { std::fs::create_dir(d.path().join(n)).unwrap(); }
        std::fs::write(d.path().join(".simi-thumbnail-file"), "").unwrap();
        std::os::unix::fs::symlink(d.path().join(".bowu-1-0"), d.path().join(".simi-thumbnail-link")).unwrap();
        let b = Room::new(d.path()).unwrap();
        assert!(!left.exists() && a.0.join("x").exists() && a.0 != b.0 && names().len() == 6, "{:?}", names());
        drop((a, b));
        assert_eq!(names(), [".bowu-1-0", ".simi-thumbnail-file", ".simi-thumbnail-link", "simi-thumbnail-1"]);
        // Many at once never take each other's.
        std::thread::scope(|s| for _ in 0..8 { s.spawn(|| for _ in 0..50 { let r = Room::new(d.path()).unwrap(); std::fs::write(r.0.join("x"), "").unwrap(); std::thread::yield_now(); assert!(r.0.join("x").exists()); }); });
        assert_eq!(names().len(), 4);
    }
    #[test]
    fn only_files_are_read() {
        let d = tempfile::tempdir().unwrap();
        let of = |n: &str, to: &str, s: &str| { let r = make([d.path().join(n).into_os_string(), d.path().join(to).into_os_string(), s.into()].into_iter()); assert!(r.is_none() && !d.path().join(to).exists(), "{n}"); };
        std::fs::write(d.path().join("text"), "words").unwrap();
        std::fs::write(d.path().join("none"), "").unwrap();
        std::process::Command::new("mkfifo").arg(d.path().join("pipe")).status().unwrap();
        for n in ["text", "none", "pipe", ".", "missing"] { of(n, "to.png", "256"); }
        of("text", "to.png", "large");
        assert!(make([OsString::from("a")].into_iter()).is_none());
        // The other tests go on after this.
        // SAFETY: only tells the kernel.
        unsafe { libc::alarm(0); }
    }
}
