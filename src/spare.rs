//! What flatpak's programs run on, once nobody needs it any more. Who needs what is only flatpak's to say, so it's asked what it would take for unused without a program, and nothing here goes by names. Its command can't be asked that, but its library can. That's loaded by a helper, which this program is once more, so the window never has it.

use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{BufRead, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::mpsc;
use std::time::Duration;

use crate::flat;

/// How long it may take to find that out.
const LONG: Duration = Duration::from_secs(20);

/// What goes along with programs if the user agrees: in full names, for all users and for this one. What it's called, and how many bytes that frees, once that's known.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Spare { pub refs: [Vec<String>; 2], pub title: String, pub size: Option<u64> }

/// What nobody needs any more without all of these, each with whether it's only this user's. Those of `gone` are to go before them, so they need nothing any more either. It's told twice: how much it frees takes longer, and may never be known. None if there's nothing, or if flatpak doesn't say.
pub fn without(v: &[(String, bool)], gone: &[(String, bool)], tell: &dyn Fn(Option<Spare>)) {
    fn of(v: &[(String, bool)], user: bool) -> impl Iterator<Item = &str> { v.iter().filter(move |p| p.1 == user && flat::is_id(&p.0)).map(|p| p.0.as_str()) }
    let (to, from) = mpsc::channel();
    let sides: Vec<bool> = [false, true].into_iter().filter(|u| of(v, *u).next().is_some()).collect();
    for &user in &sides {
        let mut c = flat::us();
        c.args(["--spare", flat::side(user)]).args(of(v, user)).arg("--").args(of(gone, user));
        let to = to.clone();
        std::thread::spawn(move || {
            let (mut refs, all) = (vec![], to.clone());
            flat::listen(c, LONG, move |l| if l == ALL { all.send((user, Said::Refs(std::mem::take(&mut refs)))).ok(); } else if let Some(n) = l.strip_prefix("size ") { all.send((user, Said::Size(n.parse().ok()))).ok(); } else if flat::is_full(l) { refs.push(l.to_owned()); });
            to.send((user, Said::End)).ok();
        });
    }
    std::mem::drop(to);
    let (mut refs, mut sizes, mut told) = ([None, None], [None, None], false);
    for (user, s) in from {
        let u = usize::from(user);
        match s { Said::Refs(v) => refs[u] = Some(v), Said::Size(n) => sizes[u] = n, Said::End => { refs[u].get_or_insert_default(); } }
        if !told && sides.iter().all(|u| refs[usize::from(*u)].is_some()) { told = true; tell(spare(&refs, None)); }
    }
    let size = [0, 1].iter().map(|u| if refs[*u].as_ref().is_none_or(Vec::is_empty) { Some(0) } else { sizes[*u] }).sum();
    tell(spare(&refs, size));
}
/// What the helper says: which ones, how much that frees, and nothing more.
enum Said { Refs(Vec<String>), Size(Option<u64>), End }
/// It has named all of them.
const ALL: &str = "all";
fn spare(refs: &[Option<Vec<String>>; 2], size: Option<u64>) -> Option<Spare> {
    let (mut base, mut more) = (vec![], vec![]);
    let refs = [0, 1].map(|u| refs[u].clone().unwrap_or_default());
    for (u, v) in refs.iter().enumerate() { for l in v {
        let has = extends(&flat::says(l, u == 1)).is_some();
        let (to, name) = if has { (&mut more, extra(l)) } else { (&mut base, called(l)) };
        if !to.contains(&name) { to.push(name); }
    } }
    if refs.iter().all(Vec::is_empty) { return None; }
    // What belongs to a runtime goes without saying.
    let title = if base.is_empty() { format!("扩展 {}", some(&more)) } else { some(&base) };
    Some(Spare { refs, title, size })
}
/// The groups of what one says about itself, each with its lines.
fn groups(s: &str) -> impl Iterator<Item = (&str, impl Iterator<Item = (&str, &str)>)> { s.split("\n[").filter_map(|g| { let (n, all) = g.trim_start_matches('[').split_once(']')?; Some((n, all.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())))) }) }
/// What an extension says it's for, which may be nothing. None if it's not one.
fn extends(s: &str) -> Option<String> { groups(s).find(|g| g.0 == "ExtensionOf").map(|mut g| g.1.find(|l| l.0 == "ref").map_or(String::new(), |l| l.1.to_owned())) }
/// Whether that has a place for this extension, by what it says about itself. Not whether it's used there: that's enough to leave it alone.
fn takes(full: &str, says: &str, what: &str) -> bool {
    let (mut a, mut b) = (full.split('/').skip(1), what.split('/').skip(1));
    let (Some(id), Some(branch), Some(own)) = (b.next(), b.nth(1), a.nth(2)) else { return false };
    groups(says).any(|(n, lines)| {
        let Some(n) = n.strip_prefix("Extension ").map(|n| n.split('@').next().unwrap_or(n)) else { return false };
        let v: Vec<&str> = lines.filter(|l| l.0 == "version" || l.0 == "versions").flat_map(|l| l.1.split(';')).filter(|v| !v.is_empty()).collect();
        id.strip_prefix(n).is_some_and(|r| r.is_empty() || r.starts_with('.')) && if v.is_empty() { branch == own } else { v.contains(&branch) }
    })
}
/// Leaves out extensions that something else may still take. Flatpak only looks at one place at a time, but a runtime of all users can have an extension this user has installed. So one only goes with what it belongs to in the same place, or if there's nothing it could belong to. `going` isn't there any more by then.
fn apart(user: bool, v: &mut Vec<String>, going: &HashSet<String>) {
    let says: HashMap<String, Option<String>> = v.iter().map(|r| (r.clone(), extends(&flat::says(r, user)))).collect();
    if says.values().all(Option::is_none) { return; }
    let there: Vec<(bool, String, String)> = [false, true].into_iter().flat_map(|u| flat::all(u).into_iter().map(move |r| { let s = flat::says(&r, u); (u, r, s) })).filter(|t| t.0 != user || !going.contains(&t.1)).collect();
    loop {
        let now = v.clone();
        v.retain(|r| {
            let Some(of) = &says[r] else { return true };
            let (mut with, mut left, mut other, mut twice) = (false, false, false, false);
            for (u, t, s) in &there {
                if t == r { twice |= *u != user; continue; }
                if t != of && !takes(t, s, r) { continue; }
                *(if *u != user { &mut other } else if now.contains(t) { &mut with } else { &mut left }) = true;
            }
            (with || !left) && (!other || twice)
        });
        if v.len() == now.len() { return; }
    }
}
fn some(v: &[String]) -> String { if v.len() <= 3 { v.join("、") } else { format!("{} 等 {} 个", v[..2].join("、"), v.len()) } }
/// `GNOME 51`, of `runtime/org.gnome.Platform/x86_64/51`.
fn called(full: &str) -> String {
    let v: Vec<&str> = full.split('/').collect();
    let (id, dev) = match v[1].strip_suffix(".Sdk") { Some(i) => (i, " SDK"), None => (v[1].strip_suffix(".Platform").unwrap_or(v[1]), "") };
    let n = id.rsplit('.').next().unwrap_or(id);
    let n = match n { "gnome" => "GNOME".into(), "kde" => "KDE".into(), n => { let mut c = n.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect()) } };
    format!("{n}{dev} {}", v[3])
}
/// `codecs-extra 26.08`, of `runtime/org.freedesktop.Platform.codecs-extra/x86_64/26.08`.
fn extra(full: &str) -> String {
    let v: Vec<&str> = full.split('/').collect();
    let n = [".Platform.", ".Sdk."].iter().find_map(|p| v[1].split_once(p)).map_or_else(|| v[1].rsplit('.').next().unwrap_or(v[1]), |n| n.1);
    format!("{n} {}", v[3])
}

type P = *mut c_void;
type S = *const c_char;
macro_rules! library {
    ($($n:ident($($a:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Library { all: P, $($n: unsafe extern "C" fn($($a),*) $(-> $r)?),* }
        impl Library {
            /// None if there's no such library, or if it's too old for that.
            fn open() -> Option<Self> {
                // SAFETY: each is as its header has it, and it's never closed again.
                unsafe {
                    let all = libc::dlopen(c"libflatpak.so.0".as_ptr(), libc::RTLD_NOW);
                    if all.is_null() { return None; }
                    Some(Library { all, $($n: { let f = libc::dlsym(all, concat!(stringify!($n), "\0").as_ptr().cast()); if f.is_null() { return None; } std::mem::transmute::<P, unsafe extern "C" fn($($a),*) $(-> $r)?>(f) }),* })
                }
            }
        }
    };
}
library! {
    flatpak_installation_new_system(P, *mut P) -> P;
    flatpak_installation_new_user(P, *mut P) -> P;
    flatpak_installation_list_unused_refs_with_options(P, S, P, P, P, *mut P) -> P;
    flatpak_installation_get_installed_ref(P, c_int, S, S, S, P, *mut P) -> P;
    flatpak_installation_list_installed_related_refs_sync(P, S, S, P, *mut P) -> P;
    flatpak_installed_ref_get_origin(P) -> S;
    flatpak_ref_format_ref(P) -> S;
    flatpak_related_ref_should_delete(P) -> c_int;
    flatpak_transaction_new_for_installation(P, P, *mut P) -> P;
    flatpak_transaction_set_no_interaction(P, c_int);
    flatpak_transaction_set_no_pull(P, c_int);
    flatpak_transaction_set_disable_related(P, c_int);
    flatpak_transaction_set_disable_dependencies(P, c_int);
    flatpak_transaction_add_uninstall(P, S, *mut P) -> c_int;
    flatpak_transaction_run(P, P, *mut P) -> c_int;
    g_variant_new_strv(*const S, isize) -> P;
    g_variant_dict_new(P) -> P;
    g_variant_dict_insert_value(P, S, P);
    g_variant_dict_end(P) -> P;
    g_hash_table_new(P, P) -> P;
    g_hash_table_insert(P, S, P) -> c_int;
    g_key_file_new() -> P;
    g_key_file_load_from_data(P, S, usize, u32, *mut P) -> c_int;
}
#[repr(C)]
struct Fault { domain: u32, code: c_int, says: S }
#[repr(C)]
struct Many { all: *const P, n: u32 }
fn c(s: &str) -> CString { CString::new(s).unwrap_or_default() }
/// The helper is over soon, so nothing it's given is given back.
// SAFETY, for all of these: what's passed is what the library has given out or lives until the call is over, and nothing is used after it said there's a fault.
impl Library {
    fn fault(e: P) -> String { if e.is_null() { "?".into() } else { unsafe { CStr::from_ptr((*e.cast::<Fault>()).says).to_string_lossy().into_owned() } } }
    /// As it's now, each time.
    fn place(&self, user: bool) -> Result<P, String> { let mut e = null_mut(); let p = unsafe { if user { (self.flatpak_installation_new_user)(null_mut(), &mut e) } else { (self.flatpak_installation_new_system)(null_mut(), &mut e) } }; if p.is_null() { Err(Self::fault(e)) } else { Ok(p) } }
    fn list(v: P) -> Vec<P> { unsafe { let m = &*v.cast::<Many>(); (0..m.n as usize).map(|i| *m.all.add(i)).collect() } }
    fn name(&self, r: P) -> String { unsafe { CStr::from_ptr((self.flatpak_ref_format_ref)(r)).to_string_lossy().into_owned() } }
    /// What nobody needs, as if the first weren't installed, and as if the others were, each by what it says about itself.
    fn unused(&self, user: bool, but: &[String], with: &[(String, String)]) -> Result<Vec<String>, String> {
        let (mut e, but, with) = (null_mut(), but.iter().map(|r| c(r)).collect::<Vec<_>>(), with.iter().map(|w| (c(&w.0), &w.1)).collect::<Vec<_>>());
        let place = self.place(user)?;
        unsafe {
            let names: Vec<S> = but.iter().map(|r| r.as_ptr()).collect();
            let how = (self.g_variant_dict_new)(null_mut());
            (self.g_variant_dict_insert_value)(how, c"exclude-refs".as_ptr(), (self.g_variant_new_strv)(names.as_ptr(), names.len() as isize));
            let of = |n: &CStr| libc::dlsym(self.all, n.as_ptr());
            let told = if with.is_empty() { null_mut() } else { (self.g_hash_table_new)(of(c"g_str_hash"), of(c"g_str_equal")) };
            for (r, says) in &with {
                let k = (self.g_key_file_new)();
                if (self.g_key_file_load_from_data)(k, says.as_ptr().cast(), says.len(), 0, &mut e) == 0 { return Err(Self::fault(e)); }
                (self.g_hash_table_insert)(told, r.as_ptr(), k);
            }
            let v = (self.flatpak_installation_list_unused_refs_with_options)(place, std::ptr::null(), told, (self.g_variant_dict_end)(how), null_mut(), &mut e);
            if v.is_null() { return Err(Self::fault(e)); }
            Ok(Self::list(v).into_iter().map(|r| self.name(r)).collect())
        }
    }
    /// What flatpak takes away with a program anyway, such as its languages.
    fn along(&self, user: bool, full: &str) -> Vec<String> {
        let (Ok(place), v) = (self.place(user), full.split('/').map(c).collect::<Vec<_>>()) else { return vec![] };
        let (mut e, [_, id, arch, branch]) = (null_mut(), &v[..]) else { return vec![] };
        unsafe {
            let r = (self.flatpak_installation_get_installed_ref)(place, 0, id.as_ptr(), arch.as_ptr(), branch.as_ptr(), null_mut(), &mut e);
            if r.is_null() { return vec![]; }
            let v = (self.flatpak_installation_list_installed_related_refs_sync)(place, (self.flatpak_installed_ref_get_origin)(r), c(full).as_ptr(), null_mut(), &mut e);
            if v.is_null() { return vec![]; }
            Self::list(v).into_iter().filter(|r| (self.flatpak_related_ref_should_delete)(*r) != 0).map(|r| self.name(r)).collect()
        }
    }
    /// Removes just these. Without `own` nothing else goes along, whatever belongs to them.
    fn remove(&self, user: bool, all: &[String], own: bool) -> Result<(), String> {
        let (place, mut e) = (self.place(user)?, null_mut());
        unsafe {
            let t = (self.flatpak_transaction_new_for_installation)(place, null_mut(), &mut e);
            if t.is_null() { return Err(Self::fault(e)); }
            (self.flatpak_transaction_set_no_interaction)(t, 1);
            (self.flatpak_transaction_set_no_pull)(t, 1);
            (self.flatpak_transaction_set_disable_related)(t, c_int::from(!own));
            // It would take away what nobody looks after any more, whatever the user has said to that.
            (self.flatpak_transaction_set_disable_dependencies)(t, 1);
            for r in all { if (self.flatpak_transaction_add_uninstall)(t, c(r).as_ptr(), &mut e) == 0 { return Err(Self::fault(e)); } }
            if (self.flatpak_transaction_run)(t, null_mut(), &mut e) == 0 { return Err(Self::fault(e)); }
        }
        Ok(())
    }
}

/// How many bytes are gone from the disk without these. The same file is only there once, however many have it: each has another name for it, and so has the place where flatpak keeps all of them. So it goes once nobody else has one. `along` goes as well, but isn't counted.
fn freed(those: &[PathBuf], along: &[PathBuf]) -> u64 {
    // How many names of it go, how many there are, and how large it is. None if it's not one that's counted.
    let mut files: HashMap<(u64, u64), (u64, u64, Option<u64>)> = HashMap::new();
    for (d, counts) in those.iter().map(|d| (d, true)).chain(along.iter().map(|d| (d, false))) {
        let mut dirs = vec![d.canonicalize().unwrap_or_default()];
        while let Some(d) = dirs.pop() { for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() { dirs.push(e.path()); continue; }
            let f = files.entry((m.dev(), m.ino())).or_insert((0, m.nlink(), None));
            f.0 += 1;
            if counts { f.2 = Some(m.len()); }
        } }
    }
    files.values().filter(|f| f.0 + 1 >= f.1).filter_map(|f| f.2).sum()
}

/// What nobody needs without these, but somebody does with them, and then all else that's gone by then. Those of `gone` go first.
fn find(l: &Library, user: bool, ids: &[String], gone: &[String]) -> Result<(Vec<String>, HashSet<String>), String> {
    let of = |v: &[String]| v.iter().flat_map(|i| flat::own(i, user)).collect::<Vec<_>>();
    let (own, gone) = (of(ids), of(gone));
    if own.is_empty() { return Ok(Default::default()); }
    let all = [&own[..], &gone].concat();
    // Most of the time that's all there's to know.
    let mut v = l.unused(user, &all, &[])?;
    if v.is_empty() { return Ok(Default::default()); }
    let not: HashSet<String> = l.unused(user, &gone, &[])?.into_iter().collect();
    let going: HashSet<String> = all.iter().flat_map(|r| l.along(user, r)).chain(all.iter().cloned()).collect();
    v.retain(|r| !not.contains(r) && !going.contains(r));
    apart(user, &mut v, &going);
    Ok((v, going))
}
/// The helper that finds that out.
pub fn serve(mut a: impl Iterator<Item = String>) -> i32 {
    let (user, ids, gone) = (a.next().as_deref() == Some(flat::side(true)), a.by_ref().take_while(|a| a != "--").collect::<Vec<_>>(), a.collect::<Vec<_>>());
    match Library::open().ok_or("libflatpak".into()).and_then(|l| find(&l, user, &ids, &gone)) {
        Ok((v, going)) => {
            // Each file has to be looked at for the size. With a slow disk that takes long, and it's worth less than the rest.
            println!("{}{ALL}", v.iter().map(|r| format!("{r}\n")).collect::<String>());
            std::io::stdout().flush().ok();
            let at = |r: &String| flat::place_of(r, user);
            println!("size {}", freed(&v.iter().map(at).collect::<Vec<_>>(), &going.iter().map(at).collect::<Vec<_>>()));
            0
        }
        Err(e) => { eprintln!("{e}"); 1 }
    }
}

/// What the other one says once the programs are gone.
pub const GONE: &str = "gone";
/// The helper that removes programs, and then those of what they ran on that it's told and nobody needs by then. It's the same one for both, so the password is only asked for once. It begins with the first line it gets.
pub fn drop(mut a: impl Iterator<Item = String>) -> i32 {
    let (user, own) = (a.next().as_deref() == Some(flat::side(true)), a.collect::<Vec<_>>());
    let go = || -> Result<(), String> {
        let l = Library::open().ok_or("libflatpak")?;
        let mut from = std::io::stdin().lock();
        let mut s = String::new();
        if from.read_line(&mut s).unwrap_or(0) == 0 { return Err("?".into()); }
        let tell = |v: &[String]| for r in v { println!("Uninstalling {r}"); };
        tell(&own);
        l.remove(user, &own, true)?;
        println!("{GONE}");
        let mut b = vec![];
        from.read_to_end(&mut b).ok();
        let (those, with) = read(&b);
        if those.is_empty() { return Ok(()); }
        let v = still(&l, user, &those, &with)?;
        if v.is_empty() { return Ok(()); }
        tell(&v);
        l.remove(user, &v, false)
    };
    match go() { Ok(()) => 0, Err(e) => { eprintln!("error: {e}"); 1 } }
}
/// Those that nobody needs right now, nor once the others are there.
fn still(l: &Library, user: bool, those: &[String], with: &[(String, String)]) -> Result<Vec<String>, String> {
    let mut v = l.unused(user, &[], &[])?;
    v.retain(|r| those.contains(r));
    if !v.is_empty() && !with.is_empty() { let then = l.unused(user, &[], with)?; v.retain(|r| then.contains(r)); }
    apart(user, &mut v, &HashSet::new());
    Ok(v)
}
/// What it's told then: which may go, and what those that are still to come say about themselves.
pub fn told(those: &[String], with: &[(String, String)]) -> Vec<u8> { those.iter().map(|r| format!("take {r}\n")).chain(with.iter().map(|(r, s)| format!("with {} {r}\n{s}", s.len()))).collect::<String>().into() }
fn read(mut b: &[u8]) -> (Vec<String>, Vec<(String, String)>) {
    let (mut those, mut with) = (vec![], vec![]);
    while let Some(n) = b.iter().position(|b| *b == b'\n') {
        let l = String::from_utf8_lossy(&b[..n]).into_owned();
        b = &b[n + 1..];
        if let Some(r) = l.strip_prefix("take ") { those.push(r.into()); }
        else if let Some((n, r)) = l.strip_prefix("with ").and_then(|l| l.split_once(' ')) { let n = n.parse().unwrap_or(0).min(b.len()); with.push((r.into(), String::from_utf8_lossy(&b[..n]).into_owned())); b = &b[n..]; }
    }
    (those, with)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_they_are_called() {
        let of = |s: &str| format!("runtime/{}", s.replacen(' ', "/x86_64/", 1));
        for (r, n) in [("org.gnome.Platform 51", "GNOME 51"), ("org.kde.Platform 6.10", "KDE 6.10"), ("org.freedesktop.Platform 26.08", "Freedesktop 26.08"), ("org.gnome.Sdk 51", "GNOME SDK 51"), ("io.elementary.Platform 8", "Elementary 8"), ("org.x.Base 1", "Base 1")] { assert_eq!(called(&of(r)), n); }
        for (r, n) in [("org.freedesktop.Platform.codecs-extra 26.08", "codecs-extra 26.08"), ("org.freedesktop.Platform.GL.default 1.4", "GL.default 1.4"), ("org.freedesktop.Sdk.Extension.rust 26.08", "Extension.rust 26.08"), ("org.gtk.Gtk3theme.Dark 3.22", "Dark 3.22")] { assert_eq!(extra(&of(r)), n); }
        assert_eq!((some(&["a", "b", "c"].map(String::from)), some(&["a", "b", "c", "d"].map(String::from))), ("a、b、c".into(), "a、b 等 4 个".into()));
    }
    #[test]
    fn what_is_told_comes_through() {
        let (those, with) = (vec!["runtime/a/b/c".to_owned(), "x".into()], vec![("app/a".to_owned(), "[A]\ntake no\n\nü".to_owned()), ("app/b".into(), String::new()), ("app/c".into(), "z".into())]);
        assert_eq!(read(&told(&those, &with)), (those, with));
        assert_eq!((read(b""), read(b"take a"), read(b"with 99 a\nb"), read(b"nonsense\nwith x\n")), ((vec![], vec![]), (vec![], vec![]), (vec![], vec![("a".into(), "b".into())]), (vec![], vec![])));
    }
    #[test]
    fn what_an_extension_belongs_to() {
        let says = "[Runtime]\nname=x\n\n[Extension org.x.GL]\nversions = 26.08;1.4\nversion=1.4\n[Extension org.x.Lang@b]\ndirectory=[a]\n[Extension org.x.Old]\nversion = 2\n";
        let of = |r: &str| takes("runtime/org.x.Base/x86_64/5", says, &format!("runtime/{}", r.replacen(' ', "/x86_64/", 1)));
        assert_eq!(["org.x.GL.nvidia 1.4", "org.x.GL 26.08", "org.x.GL.nvidia 5", "org.x.GLX 1.4", "org.x.Lang 5", "org.x.Lang 4", "org.x.Old 2", "org.x.Old 5"].map(of), [true, true, false, false, true, false, true, false]);
        assert_eq!((extends("[Runtime]\nref=a\n[ExtensionOf]\nref = b\n"), extends("[ExtensionOf]"), extends("[Runtime]\nref=a"), extends("")), (Some("b".into()), Some(String::new()), None, None));
    }
    /// A disk may take so long for the size that it's never known. That's no reason to leave out the rest.
    #[test]
    fn it_is_told_before_its_size() {
        let r = ["runtime/org.gnome.Platform/x86_64/51", "runtime/org.kde.Platform/x86_64/6.10"];
        let of = |helps: &str, v: &[(&str, bool)]| {
            let d = flat::tests::stand_in(&[("helps", helps)]);
            let told = std::cell::RefCell::new(vec![]);
            without(&v.iter().map(|p| (p.0.to_owned(), p.1)).collect::<Vec<_>>(), &[("org.x.Gone".into(), true)], &|s| told.borrow_mut().push(s.map(|s| (s.title, s.refs.map(|r| r.len()), s.size))));
            (told.into_inner(), std::fs::read_to_string(d.path().join("asked")).unwrap())
        };
        let (a, one) = ("org.x.A", [("org.x.A", true)]);
        let (gnome, says) = (|n| Some(("GNOME 51".to_owned(), [0, 1], n)), format!("echo {}; echo all; ", r[0]));
        assert_eq!(of(&format!("{says}echo size 7"), &one), (vec![gnome(None), gnome(Some(7))], "--spare --user org.x.A -- org.x.Gone\n".into()));
        assert_eq!(of(&format!("{says}exit 1"), &one).0, vec![gnome(None), gnome(None)]);
        // Half of it isn't all of it.
        for h in [format!("echo {}; exit 1", r[0]), "exit 1".into(), "echo all; echo size 0".into()] { assert_eq!(of(&h, &one).0, vec![None, None], "{h}"); }
        // Those of all users and of this one are asked for apart, and one of them may fail.
        let both = [(a, true), (a, false)];
        let two = |n: &str| format!("[ $2 = --user ] && {{ {says}echo size 7; }} || {{ echo {}; echo all; {n}; }}", r[1]);
        assert_eq!(of(&two("echo size 5"), &both).0, [None, Some(12)].map(|n| Some(("KDE 6.10、GNOME 51".to_owned(), [1, 1], n))));
        assert_eq!(of(&two("exit 1"), &both).0[1].as_ref().unwrap().2, None);
        assert_eq!(of(&format!("[ $2 = --system ] && exit 1; {says}echo size 7"), &both).0, vec![gnome(None), gnome(Some(7))]);
        // What's been said until it takes too long counts.
        let v = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let (w, mut c) = (v.clone(), std::process::Command::new("/bin/sh"));
        c.args(["-c", "echo a; echo b; printf c; exec sleep 9"]);
        flat::listen(c, Duration::from_millis(400), move |l| w.lock().unwrap().push(l.to_owned()));
        assert_eq!(*v.lock().unwrap(), ["a", "b"]);
    }
    /// Files that somebody else still has stay on the disk.
    #[test]
    fn how_much_is_freed() {
        let d = tempfile::tempdir().unwrap();
        let at = |p: &str| { let p = d.path().join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); p };
        // One name is for the place where all of them are kept.
        let file = |n: usize, names: &[&str]| { let all = at(&format!("all/{}", names[0].replace('/', "-"))); std::fs::write(&all, vec![0; n]).unwrap(); for p in names { std::fs::hard_link(&all, at(p)).unwrap(); } };
        file(1, &["a/own"]);
        file(10, &["a/d/twice", "a/d/again"]);
        file(100, &["a/both", "b/both"]);
        file(1000, &["a/other", "stays/other"]);
        file(10000, &["a/app", "app/x"]);
        file(100_000, &["app/own"]);
        std::fs::write(at("a/no-other-name"), [0; 7]).unwrap();
        std::os::unix::fs::symlink("/usr", at("a/link")).unwrap();
        let of = |v: &[&str], w: &[&str]| freed(&v.iter().map(|p| at(p)).collect::<Vec<_>>(), &w.iter().map(|p| at(p)).collect::<Vec<_>>());
        let link = 4;
        assert_eq!((of(&["a"], &[]), of(&["b"], &[]), of(&["a", "b"], &[]), of(&["a", "b"], &["app"]), of(&["gone"], &[])), (18 + link, 0, 118 + link, 10118 + link, 0));
    }
    /// The test itself once more, with places of its own that have small runtimes and programs of a repository that's made for it. All of it is flatpak's own word.
    #[test]
    fn what_flatpak_says_nobody_needs() {
        const ME: &str = "spare::tests::what_flatpak_says_nobody_needs";
        if std::env::var_os("SIMI_PLACES").is_none() {
            if !flat::is_there() { return; }
            let d = tempfile::tempdir().unwrap();
            let at = |p: &str| { let p = d.path().join(p); std::fs::create_dir_all(&p).unwrap(); p };
            let mut c = std::process::Command::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/runtimes.sh"));
            c.args([std::env::current_exe().unwrap().to_str().unwrap(), ME]).current_dir(d.path());
            for (k, p) in [("HOME", "home"), ("XDG_DATA_HOME", "home/data"), ("XDG_CACHE_HOME", "home/cache"), ("XDG_CONFIG_HOME", "home/config"), ("XDG_RUNTIME_DIR", "run"), ("FLATPAK_SYSTEM_DIR", "system"), ("FLATPAK_USER_DIR", "user"), ("SIMI_PLACES", "places")] { c.env(k, at(p)); }
            c.env_remove("DBUS_SESSION_BUS_ADDRESS");
            let o = c.output().unwrap();
            let (said, bad) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            assert!(o.status.success() && said.contains("1 passed"), "{said}\n{bad}");
            return;
        }
        let l = Library::open().unwrap();
        let short = |v: Vec<String>| { let mut v: Vec<String> = v.iter().map(|r| r.replace("runtime/org.t.", "").replace("/x86_64/", " ").replace("/aarch64/", " ")).collect(); v.sort(); v.join(", ") };
        let names = |ids: &[&str]| ids.iter().map(|i| format!("org.a.{i}")).collect::<Vec<_>>();
        let after = |ids: &[&str], gone: &[&str]| short(find(&l, true, &names(ids), &names(gone)).unwrap().0);
        let of = |ids: &[&str]| after(ids, &[]);
        let run = |a: &[&str]| assert!(std::process::Command::new("flatpak").args(a).output().unwrap().status.success(), "{a:?}");
        let full = |s: &str| format!("runtime/org.t.{}", s.replace(' ', &format!("/{}/", std::env::consts::ARCH)));
        // Two run on the first, one on the second. Both have the same extension, and one has its own.
        assert_eq!((of(&["One"]), of(&["One", "Two"]), of(&["Three"]), of(&["None"])), (String::new(), "Codecs 9, Platform 1, Platform.Locale 1".into(), "Platform 2".into(), String::new()));
        assert_eq!(of(&["One", "Two", "Three"]), "Codecs 9, GL.default 9, Platform 1, Platform 2, Platform.Locale 1");
        // What nobody looks after goes like the rest, and what nobody has needed before isn't counted. The languages of a program are its own.
        assert_eq!(of(&["Aged"]), "Old 1");
        for (pin, left) in [("Platform 2", ""), ("GL.default 9", "Platform 2")] { run(&["pin", "--user", &full(pin)]); assert_eq!(of(&["Three"]), left, "{pin}"); run(&["pin", "--user", "--remove", &full(pin)]); }
        // One that's to go already needs nothing any more, and what only that one had isn't what this one frees.
        assert_eq!((after(&["One"], &["Two"]), after(&["One"], &["Three"]), after(&["None"], &["One", "Two"])), ("Codecs 9, Platform 1, Platform.Locale 1".into(), String::new(), String::new()));
        // A runtime of all users may take an extension this user has, unless there's one for it there.
        let sys = |r: &str, says: &str| { let p = flat::place_of(&full(r), false); std::fs::create_dir_all(&p).unwrap(); std::fs::write(p.join("metadata"), says).unwrap(); };
        sys("Platform 7", "[Runtime]\nname=org.t.Platform\n[Extension org.t.GL@new]\nversions = 8;9\nsubdirectories=true\n");
        assert_eq!(of(&["One", "Two", "Three"]), "Codecs 9, Platform 1, Platform 2, Platform.Locale 1");
        assert_eq!(short(still(&l, true, &["Unneeded 1", "GL.default 9"].map(&full), &[]).unwrap()), "Unneeded 1");
        sys("GL.default 9", "[ExtensionOf]\n");
        assert_eq!(of(&["One", "Two", "Three"]), "Codecs 9, GL.default 9, Platform 1, Platform 2, Platform.Locale 1");
        // The program goes first, and what's agreed to only if nobody needs it then, nor what's still to come.
        let own = |n: &str| flat::own(&format!("org.a.{n}"), true);
        let those = ["Platform 2", "Platform 1", "Unneeded 1"].map(&full);
        assert_eq!(still(&l, true, &those[..2], &[]).unwrap(), Vec::<String>::new());
        let says = std::fs::read_to_string(flat::place_of(&own("Three")[0], true).join("metadata")).unwrap();
        l.remove(true, &own("Three"), true).unwrap();
        assert_eq!((short(still(&l, true, &those[..2], &[]).unwrap()), still(&l, true, &those[..2], &[("app/org.a.New/x86_64/stable".into(), says)]).unwrap()), ("Platform 2".into(), vec![]));
        // Something that's needed isn't removed, whoever asks for it.
        assert!(l.remove(true, &those[1..2], false).is_err() && l.remove(true, &[full("Nothing 1")], false).is_err());
        l.remove(true, &those[..1], false).unwrap();
        l.remove(true, &own("Aged"), true).unwrap();
        // Whatever isn't agreed to stays.
        assert_eq!(short(l.unused(true, &[], &[]).unwrap()), "Old 1, Unneeded 1");
        assert!(l.unused(true, &[], &[("app/x.y.z/x86_64/stable".into(), "nonsense".into())]).is_err());
    }
}
