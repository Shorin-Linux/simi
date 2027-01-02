//! Reads squashfs 4, which most AppImages have inside, without unpacking or mounting it. In the helper only.
//!
//! Only single small files are wanted, so nothing is kept that isn't on the way to them. Everything in it may be made up:
//! every number is checked where it's used, and what doesn't fit ends the search.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::time::Duration;

use qingqi::pictures::{Lib, P, call};

/// How a block is packed.
pub struct Packing { how: u16, lib: Lib }
impl Packing {
    /// By squashfs's own numbers. None if the library for it isn't there.
    pub fn new(how: u16) -> Option<Self> {
        let name = match how { 1 => c"libz.so.1", 4 => c"liblzma.so.5", 3 => c"liblzo2.so.2", 5 => c"liblz4.so.1", 6 => c"libzstd.so.1", _ => return None };
        Some(Packing { how, lib: Lib::open(name)? })
    }
    /// At most `most` bytes.
    pub fn open(&self, b: &[u8], most: usize) -> Option<Vec<u8>> {
        let (l, mut out) = (&self.lib, vec![0u8; most]);
        // SAFETY: the types are those in the libraries' headers, and all of them are told how much room there is.
        let n = unsafe {
            match self.how {
                1 => { let mut n = most as libc::c_ulong; (call!(l, c"uncompress", (*mut u8, *mut libc::c_ulong, *const u8, libc::c_ulong) -> i32, out.as_mut_ptr(), &mut n, b.as_ptr(), b.len() as libc::c_ulong) == 0).then_some(n as usize)? }
                4 => { let (mut room, mut at, mut n) = (256u64 << 20, 0, 0); (call!(l, c"lzma_stream_buffer_decode", (*mut u64, u32, P, *const u8, *mut usize, usize, *mut u8, *mut usize, usize) -> i32, &mut room, 0, std::ptr::null_mut(), b.as_ptr(), &mut at, b.len(), out.as_mut_ptr(), &mut n, most) == 0).then_some(n)? }
                3 => { let mut n = most; (call!(l, c"lzo1x_decompress_safe", (*const u8, usize, *mut u8, *mut usize, P) -> i32, b.as_ptr(), b.len(), out.as_mut_ptr(), &mut n, std::ptr::null_mut()) == 0).then_some(n)? }
                5 => usize::try_from(call!(l, c"LZ4_decompress_safe", (*const u8, *mut u8, i32, i32) -> i32, b.as_ptr(), out.as_mut_ptr(), b.len() as i32, most as i32)).ok()?,
                _ => { let n = call!(l, c"ZSTD_decompress", (*mut u8, usize, *const u8, usize) -> usize, out.as_mut_ptr(), most, b.as_ptr(), b.len()); (n <= most).then_some(n)? }
            }
        };
        out.truncate(n.min(most));
        Some(out)
    }
}

fn u16_at(b: &[u8], i: usize) -> Option<usize> { Some(u16::from_le_bytes(*b.get(i..)?.first_chunk()?) as usize) }
fn u32_at(b: &[u8], i: usize) -> Option<u32> { Some(u32::from_le_bytes(*b.get(i..)?.first_chunk()?)) }
fn u64_at(b: &[u8], i: usize) -> Option<u64> { Some(u64::from_le_bytes(*b.get(i..)?.first_chunk()?)) }

/// Where a file is: the block with what's known about it, and the place in there.
type Place = (u64, usize);
enum Node { Folder { block: u64, at: usize, size: usize }, File { start: u64, size: u64, part: Option<(u32, usize)>, blocks: Vec<u32> }, Link(String) }

/// Links can lead through each other in more ways than anybody could follow, so after this much work nothing more is found. A slow disk doesn't count.
pub struct Limit(Duration);
impl Limit {
    pub fn new() -> Self { Limit(Self::spent() + Duration::from_millis(1500)) }
    /// The work this thread has done so far, however busy the computer is.
    pub fn spent() -> Duration {
        let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: it's filled in, or stays 0.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t); }
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }
    pub fn is_over(&self) -> bool { Self::spent() >= self.0 }
}

pub struct Squash<'a> { file: &'a File, limit: Limit, at: u64, packing: Packing, block: usize, root: Place, nodes: u64, folders: u64, parts: u64, count: u32 }

/// The most names in a folder that are looked at, and the most blocks of a file.
const NAMES: usize = 4096;
/// The first 96 bytes. Its size, if this is one.
pub fn head(b: &[u8]) -> Option<u64> { (b.starts_with(b"hsqs") && u16_at(b, 28)? == 4 && (12..=20).contains(&u16_at(b, 22)?) && u32_at(b, 12)? == 1 << u16_at(b, 22)?).then(|| u64_at(b, 40))? }

impl<'a> Squash<'a> {
    pub fn open(file: &'a File, at: u64) -> Option<Self> {
        let mut b = [0u8; 96];
        file.read_exact_at(&mut b, at).ok()?;
        head(&b)?;
        let root = u64_at(&b, 32)?;
        Some(Squash { file, limit: Limit::new(), at, packing: Packing::new(u16_at(&b, 20)? as u16)?, block: u32_at(&b, 12)? as usize, root: (root >> 16, (root & 0xffff) as usize), nodes: u64_at(&b, 64)?, folders: u64_at(&b, 72)?, parts: u64_at(&b, 80)?, count: u32_at(&b, 16)? })
    }
    fn raw(&self, at: u64, n: usize) -> Option<Vec<u8>> { if self.limit.is_over() { return None; } let mut b = vec![0; n]; self.file.read_exact_at(&mut b, self.at.checked_add(at)?).ok()?; Some(b) }
    /// `n` bytes from what's known about the files, which may go on in the next block.
    fn meta(&self, table: u64, block: u64, skip: usize, n: usize) -> Option<Vec<u8>> {
        let (mut at, mut skip, mut out) = (table.checked_add(block)?, skip, vec![]);
        while out.len() < n {
            let h = u16_at(&self.raw(at, 2)?, 0)?;
            let size = h & 0x7fff;
            if size == 0 || size > 8192 { return None; }
            let b = self.raw(at + 2, size)?;
            let b = if h & 0x8000 != 0 { b } else { self.packing.open(&b, 8192)? };
            let b = b.get(skip..)?;
            if b.is_empty() { return None; }
            out.extend_from_slice(&b[..b.len().min(n - out.len())]);
            (at, skip) = (at + 2 + size as u64, 0);
        }
        Some(out)
    }
    fn node(&self, (block, at): Place) -> Option<Node> {
        // Those with the most in front of what varies have 56 bytes. There may be fewer left.
        let m = |n| self.meta(self.nodes, block, at, n);
        let kind = u16_at(&m(2)?, 0)?;
        Some(match kind {
            1 => { let b = m(32)?; Node::Folder { block: u32_at(&b, 16)? as u64, size: u16_at(&b, 24)?, at: u16_at(&b, 26)? } }
            8 => { let b = m(40)?; Node::Folder { block: u32_at(&b, 24)? as u64, size: u32_at(&b, 20)? as usize, at: u16_at(&b, 34)? } }
            2 | 9 => {
                let (n, b) = if kind == 2 { (32, m(32)?) } else { (56, m(56)?) };
                let (start, size, part, from) = if kind == 2 { (u32_at(&b, 16)? as u64, u32_at(&b, 28)? as u64, u32_at(&b, 20)?, u32_at(&b, 24)?) } else { (u64_at(&b, 16)?, u64_at(&b, 24)?, u32_at(&b, 44)?, u32_at(&b, 48)?) };
                let part = (part != u32::MAX).then_some((part, from as usize));
                let blocks = if part.is_some() { size / self.block as u64 } else { size.div_ceil(self.block as u64) }.min(NAMES as u64) as usize;
                let b = m(n + blocks * 4)?;
                Node::File { start, size, part, blocks: b[n..].as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect() }
            }
            3 | 10 => { let n = u32_at(&m(24)?, 20)? as usize; if n > 4096 { return None; } Node::Link(String::from_utf8(m(24 + n)?[24..].to_vec()).ok()?) }
            _ => return None,
        })
    }
    /// The names in a folder, and where each is.
    fn list(&self, n: &Node) -> Option<Vec<(String, Place)>> {
        let Node::Folder { block, at, size } = n else { return None };
        // An empty one still says 3.
        let n = size.checked_sub(3)?.min(1 << 20);
        let (b, mut i, mut out) = (if n == 0 { vec![] } else { self.meta(self.folders, *block, *at, n)? }, 0, vec![]);
        while i + 12 <= b.len() && out.len() < NAMES {
            let (count, start) = (u32_at(&b, i)?, u32_at(&b, i + 4)? as u64);
            i += 12;
            for _ in 0..=count.min(255) {
                let len = u16_at(&b, i + 6)? + 1;
                out.push((String::from_utf8_lossy(b.get(i + 8..i + 8 + len)?).into_owned(), (start, u16_at(&b, i)?)));
                i += 8 + len;
            }
        }
        Some(out)
    }
    fn data(&self, size: u32, at: u64) -> Option<Vec<u8>> {
        let n = (size & 0xff_ffff) as usize;
        if n > self.block { return None; }
        if n == 0 { return Some(vec![0; self.block]); }
        let b = self.raw(at, n)?;
        if size & 1 << 24 != 0 { Some(b) } else { self.packing.open(&b, self.block) }
    }
    /// `n` bytes from the middle of a file, without what's before them.
    fn piece(&self, f: &Node, from: u64, n: usize) -> Option<Vec<u8>> {
        let Node::File { start, size, part, blocks } = f else { return None };
        if from.checked_add(n as u64)? > *size { return None; }
        let (first, skip) = ((from / self.block as u64) as usize, (from % self.block as u64) as usize);
        let at = blocks.get(..first)?.iter().try_fold(*start, |a, b| a.checked_add((b & 0xff_ffff) as u64))?;
        let rest = Node::File { start: at, size: size - first as u64 * self.block as u64, part: *part, blocks: blocks[first..].to_vec() };
        Some(self.read(&rest, skip + n)?.get(skip..)?.to_vec())
    }
    fn read(&self, n: &Node, most: usize) -> Option<Vec<u8>> {
        let Node::File { start, size, part, blocks } = n else { return None };
        let want = (*size).min(most as u64) as usize;
        let (mut out, mut at) = (vec![], *start);
        for b in blocks {
            if out.len() >= want { break; }
            out.extend(self.data(*b, at)?);
            at = at.checked_add((b & 0xff_ffff) as u64)?;
        }
        if out.len() < want && let Some((i, from)) = part {
            if *i >= self.count { return None; }
            let table = u64_at(&self.raw(self.parts.checked_add(*i as u64 / 512 * 8)?, 8)?, 0)?;
            let e = self.meta(table, 0, *i as usize % 512 * 16, 16)?;
            out.extend_from_slice(self.data(u32_at(&e, 8)?, u64_at(&e, 0)?)?.get(*from..)?);
        }
        if out.len() < want { return None; }
        out.truncate(want);
        Some(out)
    }
}

/// What's needed of an AppImage's inside, whichever way it's packed. Paths have no slash in front, and no `.` or `..`.
pub trait Tree {
    /// What's in a folder.
    fn names(&mut self, path: &str) -> Option<Vec<String>>;
    /// Where it leads, if it's a link.
    fn link(&mut self, path: &str) -> Option<String>;
    /// The first `most` bytes of a file.
    fn file(&mut self, path: &str, most: usize) -> Option<Vec<u8>>;
    /// So many from a place in there. None if that can't be had without reading all before it.
    fn piece(&mut self, _path: &str, _from: u64, _n: usize) -> Option<Vec<u8>> { None }
    /// Whether it gave up looking.
    fn is_over(&self) -> bool;
}
impl Squash<'_> {
    /// Every file, and where every link leads. What it can't read is left out.
    pub fn all(&mut self, mut each: impl FnMut(String, Result<Vec<u8>, String>)) {
        self.limit = Limit(Duration::MAX);
        let mut todo = vec![(String::new(), self.root, 0)];
        let mut n = 0;
        while let Some((path, at, deep)) = todo.pop() {
            n += 1;
            if n > 1 << 17 { break; }
            match self.node(at) {
                Some(d @ Node::Folder { .. }) if deep < 40 => todo.extend(self.list(&d).unwrap_or_default().into_iter().map(|(n, p)| (format!("{path}{}{n}", if path.is_empty() { "" } else { "/" }), p, deep + 1))),
                Some(f @ Node::File { size, .. }) => if let Some(b) = self.read(&f, 1 << 30).filter(|b| b.len() as u64 == size) { each(path, Ok(b)); },
                Some(Node::Link(to)) => each(path, Err(to)),
                _ => {}
            }
        }
    }
    fn walk(&self, path: &str) -> Option<Node> {
        let mut n = self.node(self.root)?;
        for p in path.split('/').filter(|p| !p.is_empty()) { let at = self.list(&n)?.into_iter().find(|e| e.0 == p)?.1; n = self.node(at)?; }
        Some(n)
    }
}
impl Tree for Squash<'_> {
    fn names(&mut self, path: &str) -> Option<Vec<String>> { Some(self.list(&self.walk(path)?)?.into_iter().map(|e| e.0).collect()) }
    fn link(&mut self, path: &str) -> Option<String> { if let Node::Link(t) = self.walk(path)? { Some(t) } else { None } }
    fn file(&mut self, path: &str, most: usize) -> Option<Vec<u8>> { self.read(&self.walk(path)?, most) }
    fn piece(&mut self, path: &str, from: u64, n: usize) -> Option<Vec<u8>> { Squash::piece(self, &self.walk(path)?, from, n) }
    fn is_over(&self) -> bool { self.limit.is_over() }
}
