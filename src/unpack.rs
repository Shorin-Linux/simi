//! Reading archives through libarchive, in the helper only.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::ptr::null_mut;

use crate::pictures::{Lib, P, call};

/// Part of the file, handed on piece by piece.
struct Range<'a> { file: &'a File, at: u64, end: u64, buf: Vec<u8> }

unsafe extern "C" fn next(_: P, data: *mut c_void, out: *mut *const c_void) -> isize {
    // SAFETY: `data` is what `Archive::open` handed over, which lives as long as the archive.
    let r = unsafe { &mut *data.cast::<Range>() };
    let n = r.buf.len().min(r.end.saturating_sub(r.at) as usize);
    let n = match r.file.read_at(&mut r.buf[..n], r.at) { Ok(n) => n, Err(_) => return -1 };
    r.at += n as u64;
    unsafe { *out = r.buf.as_ptr().cast(); }
    n as isize
}

pub struct Archive<'a> { lib: &'a Lib, a: P, range: *mut Range<'a> }
/// What went wrong while reading.
pub struct Broken;
type R<T> = Result<T, Broken>;

pub fn lib() -> Option<Lib> { Lib::open(c"libarchive.so.13") }

impl<'a> Archive<'a> {
    /// The archive between two places of the file. Which compression it has shows in its first bytes.
    pub fn open(lib: &'a Lib, file: &'a File, at: u64, end: u64) -> Option<Self> {
        // SAFETY: the types are those in archive.h. `range` is freed after the archive.
        unsafe {
            let a = call!(lib, c"archive_read_new", () -> P,);
            if a.is_null() { return None; }
            let s = Archive { lib, a, range: Box::into_raw(Box::new(Range { file, at, end, buf: vec![0; 1 << 16] })) };
            // Not all there are: some run other programs.
            for f in [c"archive_read_support_filter_gzip", c"archive_read_support_filter_bzip2", c"archive_read_support_filter_xz", c"archive_read_support_filter_lzma", c"archive_read_support_filter_zstd", c"archive_read_support_filter_lz4", c"archive_read_support_filter_lzip", c"archive_read_support_filter_compress", c"archive_read_support_format_tar", c"archive_read_support_format_cpio"] {
                if let Some(f) = lib.get::<unsafe extern "C" fn(P) -> c_int>(f) { f(a); }
            }
            let ok = call!(lib, c"archive_read_open", (P, P, P, unsafe extern "C" fn(P, *mut c_void, *mut *const c_void) -> isize, P) -> c_int, a, s.range.cast(), null_mut(), next, null_mut());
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
            let (Some(path), Some(size)) = (self.lib.get::<unsafe extern "C" fn(P) -> *const c_char>(c"archive_entry_pathname"), self.lib.get::<unsafe extern "C" fn(P) -> i64>(c"archive_entry_size")) else { return Err(Broken) };
            let p = path(e);
            let p = if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
            Ok(Some((p.trim_start_matches("./").trim_start_matches('/').to_owned(), size(e).max(0) as u64)))
        }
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
