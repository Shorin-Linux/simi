//! Reading archives through libarchive, in the helper only.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::ptr::null_mut;

use qingqi::pictures::{Lib, P, call};

/// Part of the file, handed on piece by piece.
struct Range<'a> { file: &'a File, from: u64, at: u64, end: u64, buf: Vec<u8> }

unsafe extern "C" fn next(_: P, data: *mut c_void, out: *mut *const c_void) -> isize {
    // SAFETY: `data` is what `Archive::open` handed over, which lives as long as the archive.
    let r = unsafe { &mut *data.cast::<Range>() };
    let n = r.buf.len().min(r.end.saturating_sub(r.at) as usize);
    let n = match r.file.read_at(&mut r.buf[..n], r.at) { Ok(n) => n, Err(_) => return -1 };
    r.at += n as u64;
    unsafe { *out = r.buf.as_ptr().cast(); }
    n as isize
}

/// Steps over what nobody wants to see.
unsafe extern "C" fn skip(_: P, data: *mut c_void, n: i64) -> i64 {
    // SAFETY: as above.
    let r = unsafe { &mut *data.cast::<Range>() };
    let n = (n.max(0) as u64).min(r.end.saturating_sub(r.at));
    r.at += n;
    n as i64
}

/// A zip says at its end what's in it.
unsafe extern "C" fn seek(_: P, data: *mut c_void, by: i64, from: c_int) -> i64 {
    // SAFETY: as above.
    let r = unsafe { &mut *data.cast::<Range>() };
    let to = match from { libc::SEEK_SET => 0, libc::SEEK_CUR => r.at - r.from, _ => r.end - r.from }.checked_add_signed(by).filter(|t| *t <= r.end - r.from);
    let Some(to) = to else { return -30 };
    r.at = r.from + to;
    to as i64
}

/// One thing in an archive, with all that decides what it could do.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Part { pub path: String, pub kind: Sort, pub mode: u32, /** It belongs to root. */ pub root: bool, /** It has more rights than its mode says. */ pub more: bool, /** Where it leads. */ pub to: String, /** What's in it, by its SHA-256. */ pub sum: String, /** The start of it. */ pub text: Vec<u8>, /** There's more of it than that. */ pub cut: bool }
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Sort { #[default] File, Folder, Link, Odd }
/// Takes sums with what libarchive has for itself.
struct Sum<'a> { lib: &'a Lib, c: P }
impl<'a> Sum<'a> {
    fn new(lib: &'a Lib) -> Option<Self> {
        // SAFETY: the types are those in evp.h.
        unsafe { let c = call!(lib, c"EVP_MD_CTX_new", () -> P,); if c.is_null() { return None; } let s = Sum { lib, c }; let md = call!(lib, c"EVP_sha256", () -> P,); (call!(lib, c"EVP_DigestInit_ex", (P, P, P) -> c_int, c, md, null_mut()) == 1).then_some(s) }
    }
    fn add(&mut self, b: &[u8]) -> Option<()> { /* SAFETY: as above, with the slice's own length. */ unsafe { (call!(self.lib, c"EVP_DigestUpdate", (P, *const u8, usize) -> c_int, self.c, b.as_ptr(), b.len()) == 1).then_some(()) } }
    fn end(self) -> Option<String> {
        let mut o = [0u8; 64];
        // SAFETY: as above. It writes 32 bytes, and never more than 64.
        unsafe { (call!(self.lib, c"EVP_DigestFinal_ex", (P, *mut u8, *mut u32) -> c_int, self.c, o.as_mut_ptr(), null_mut()) == 1).then(|| o[..32].iter().map(|b| format!("{b:02x}")).collect()) }
    }
}
impl Drop for Sum<'_> { fn drop(&mut self) { /* SAFETY: made in `new`, and nothing uses it again. */ unsafe { if let Some(f) = self.lib.get::<unsafe extern "C" fn(P)>(c"EVP_MD_CTX_free") { f(self.c); } } } }
pub fn sum_of(lib: &Lib, b: &[u8]) -> Option<String> { let mut s = Sum::new(lib)?; s.add(b)?; s.end() }
/// All of a file.
pub fn sum(lib: &Lib, f: &File) -> Option<String> {
    let (mut s, mut b, mut at) = (Sum::new(lib)?, vec![0u8; 1 << 20], 0);
    loop { match f.read_at(&mut b, at).ok()? { 0 => return s.end(), n => { s.add(&b[..n])?; at += n as u64; } } }
}

pub struct Archive<'a> { lib: &'a Lib, a: P, e: P, range: *mut Range<'a> }
/// What went wrong while reading.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Broken;
type R<T> = Result<T, Broken>;

pub fn lib() -> Option<Lib> { Lib::open(c"libarchive.so.13") }

impl<'a> Archive<'a> {
    /// The archive between two places of the file. Which compression it has shows in its first bytes.
    pub fn open(lib: &'a Lib, file: &'a File, at: u64, end: u64) -> Option<Self> {
        // Not all there are: some run other programs.
        Self::with(lib, file, at, end, &[c"archive_read_support_filter_gzip", c"archive_read_support_filter_bzip2", c"archive_read_support_filter_xz", c"archive_read_support_filter_lzma", c"archive_read_support_filter_zstd", c"archive_read_support_filter_lz4", c"archive_read_support_filter_lzip", c"archive_read_support_filter_compress", c"archive_read_support_format_tar", c"archive_read_support_format_cpio"])
    }
    /// A single file that's only made smaller.
    pub fn alone(lib: &'a Lib, file: &'a File, end: u64) -> Option<Self> { Self::with(lib, file, 0, end, &[c"archive_read_support_filter_gzip", c"archive_read_support_filter_bzip2", c"archive_read_support_filter_xz", c"archive_read_support_filter_zstd", c"archive_read_support_format_raw"]) }
    pub fn zip(lib: &'a Lib, file: &'a File, end: u64) -> Option<Self> { Self::with(lib, file, 0, end, &[c"archive_read_support_format_zip_seekable"]) }
    /// A CD's contents.
    pub fn disc(lib: &'a Lib, file: &'a File, end: u64) -> Option<Self> { Self::with(lib, file, 0, end, &[c"archive_read_support_format_iso9660"]) }
    fn with(lib: &'a Lib, file: &'a File, at: u64, end: u64, kinds: &[&CStr]) -> Option<Self> {
        // SAFETY: the types are those in archive.h. `range` is freed after the archive.
        unsafe {
            let a = call!(lib, c"archive_read_new", () -> P,);
            if a.is_null() { return None; }
            let s = Archive { lib, a, e: null_mut(), range: Box::into_raw(Box::new(Range { file, from: at, at, end, buf: vec![0; 1 << 16] })) };
            for f in kinds { if let Some(f) = lib.get::<unsafe extern "C" fn(P) -> c_int>(f) { f(a); } }
            type Seek = unsafe extern "C" fn(P, *mut c_void, i64, c_int) -> i64;
            call!(lib, c"archive_read_set_seek_callback", (P, Seek) -> c_int, a, seek);
            type Next = unsafe extern "C" fn(P, *mut c_void, *mut *const c_void) -> isize;
            type Skip = unsafe extern "C" fn(P, *mut c_void, i64) -> i64;
            let ok = call!(lib, c"archive_read_open2", (P, P, P, Next, Skip, P) -> c_int, a, s.range.cast(), null_mut(), next, skip, null_mut());
            (ok >= -20).then_some(s)
        }
    }
    /// The next file's path, without what stands before it, and its size.
    pub fn next(&mut self) -> R<Option<(String, u64)>> {
        // SAFETY: as above. The path is only used before the next call.
        unsafe {
            let mut e: P = null_mut();
            let Some(f) = self.lib.get::<unsafe extern "C" fn(P, *mut P) -> c_int>(c"archive_read_next_header") else { return Err(Broken) };
            match f(self.a, &mut e) { 1 => return Ok(None), r if r < -20 => return Err(Broken), _ => {} }
            self.e = e;
            let (Some(path), Some(size)) = (self.lib.get::<unsafe extern "C" fn(P) -> *const c_char>(c"archive_entry_pathname"), self.lib.get::<unsafe extern "C" fn(P) -> i64>(c"archive_entry_size")) else { return Err(Broken) };
            let p = path(e);
            let p = if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
            Ok(Some((p.trim_start_matches("./").trim_start_matches('/').to_owned(), size(e).max(0) as u64)))
        }
    }
    /// Where the current one leads, if it's a link.
    pub fn link(&self) -> Option<String> {
        if self.e.is_null() { return None; }
        // SAFETY: as above, and it's still the current one.
        unsafe { let t = call!(self.lib, c"archive_entry_symlink", (P) -> *const c_char, self.e); (!t.is_null()).then(|| CStr::from_ptr(t).to_string_lossy().into_owned()) }
    }
    /// All there is to know of the current one, which was just found under this name. `short` bytes are kept of it.
    pub fn part(&mut self, path: String, short: usize) -> R<Part> {
        type N = unsafe extern "C" fn(P) -> c_int;
        type I = unsafe extern "C" fn(P) -> i64;
        let mut p = Part { path, to: self.link().unwrap_or_default(), ..Default::default() };
        // SAFETY: as above. The names it gives are only used before the next one.
        unsafe {
            let (Some(kind), Some(mode), Some(uid), Some(gid)) = (self.lib.get::<unsafe extern "C" fn(P) -> libc::mode_t>(c"archive_entry_filetype"), self.lib.get::<unsafe extern "C" fn(P) -> libc::mode_t>(c"archive_entry_perm"), self.lib.get::<I>(c"archive_entry_uid"), self.lib.get::<I>(c"archive_entry_gid")) else { return Err(Broken) };
            let hard = self.lib.get::<unsafe extern "C" fn(P) -> *const c_char>(c"archive_entry_hardlink").ok_or(Broken)?(self.e);
            p.kind = match kind(self.e) { libc::S_IFREG => Sort::File, libc::S_IFDIR => Sort::Folder, libc::S_IFLNK => Sort::Link, 0 if !hard.is_null() => Sort::File, _ => Sort::Odd };
            (p.mode, p.root) = (mode(self.e), uid(self.e) == 0 && gid(self.e) == 0);
            // `user.` ones are only notes.
            let (Some(first), Some(next)) = (self.lib.get::<N>(c"archive_entry_xattr_reset"), self.lib.get::<unsafe extern "C" fn(P, *mut *const c_char, *mut P, *mut usize) -> c_int>(c"archive_entry_xattr_next")) else { return Err(Broken) };
            first(self.e);
            let (mut n, mut v, mut l) = (std::ptr::null(), null_mut(), 0usize);
            while next(self.e, &mut n, &mut v, &mut l) == 0 && !n.is_null() { p.more |= !CStr::from_ptr(n).to_bytes().starts_with(b"user."); }
            p.more |= self.lib.get::<N>(c"archive_entry_acl_types").ok_or(Broken)?(self.e) != 0;
            // The same file as one before it, by its other name.
            if !hard.is_null() { p.to = CStr::from_ptr(hard).to_string_lossy().trim_start_matches("./").trim_start_matches('/').to_owned(); }
        }
        if p.kind != Sort::File { return Ok(p); }
        let (mut s, mut b, mut any) = (Sum::new(self.lib).ok_or(Broken)?, vec![0u8; 1 << 18], false);
        // SAFETY: as above, with the buffer's own length.
        let f = unsafe { self.lib.get::<unsafe extern "C" fn(P, *mut u8, usize) -> isize>(c"archive_read_data") }.ok_or(Broken)?;
        loop {
            match unsafe { f(self.a, b.as_mut_ptr(), b.len()) } { 0 => break, n if n > 0 => { let b = &b[..n as usize]; s.add(b).ok_or(Broken)?; any = true; p.cut |= b.len() > short.saturating_sub(p.text.len()); p.text.extend_from_slice(&b[..b.len().min(short.saturating_sub(p.text.len()))]); } _ => return Err(Broken) }
        }
        // Some have it with the first of its names, and an rpm with the last.
        if any || p.to.is_empty() { p.sum = s.end().ok_or(Broken)?; }
        Ok(p)
    }
    /// What's in the current file, but no more than `most` bytes.
    pub fn read(&mut self, most: usize) -> R<Vec<u8>> {
        let mut out = vec![];
        let mut b = vec![0u8; 1 << 16];
        // SAFETY: as above, with the buffer's own length.
        let f = unsafe { self.lib.get::<unsafe extern "C" fn(P, *mut u8, usize) -> isize>(c"archive_read_data") }.ok_or(Broken)?;
        while out.len() < most {
            match unsafe { f(self.a, b.as_mut_ptr(), b.len().min(most - out.len())) } { 0 => break, n if n > 0 => out.extend_from_slice(&b[..n as usize]), _ => return Err(Broken) }
        }
        Ok(out)
    }
}
impl Drop for Archive<'_> {
    fn drop(&mut self) {
        // SAFETY: both were made in `open`, and nothing uses them again.
        unsafe {
            if let Some(f) = self.lib.get::<unsafe extern "C" fn(P) -> c_int>(c"archive_read_free") { f(self.a); }
            drop(Box::from_raw(self.range));
        }
    }
}
