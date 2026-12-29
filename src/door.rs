//! The only way out of the jail for a recipe that has a network: a proxy in this program, which leads to the internet and nowhere else.
//!
//! In there it's a network of its own with nothing in it but this one address, so neither what listens on this computer nor what's beside it in the local network can be reached. What programs ask for by the usual variables comes to us as a connection, by the name of where it's to go. That's looked up here, and refused if it's anything near.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

/// Where it is in there. Nobody else is, so any will do.
const PORT: u16 = 3128;
/// How long somebody may take to say where to, and to be reached there.
const SOON: Duration = Duration::from_secs(30);
/// As long may what's asked for be, with all its headers.
const HEAD: usize = 64 << 10;
/// So many connections at once, each with two ends, and how long until it's looked again whether there's room for another.
const MANY: usize = 200;
const FULL: Duration = Duration::from_millis(50);

/// For as long as this is there.
pub struct Door { ours: UnixStream, /** Something couldn't be reached, so what went wrong may well be the network's fault. */ lost: Arc<AtomicBool> }
impl Door {
    /// Gives `c` a network with nothing in it but this. `told` is for its surroundings.
    pub fn new(c: &mut Command) -> io::Result<Door> {
        let (ours, theirs) = UnixStream::pair()?;
        // SAFETY: only ask who we are.
        let (user, group) = unsafe { (libc::geteuid(), libc::getegid()) };
        let maps = [("/proc/self/setgroups\0", "deny".to_owned()), ("/proc/self/uid_map\0", format!("{user} {user} 1")), ("/proc/self/gid_map\0", format!("{group} {group} 1"))];
        // SAFETY: nothing but system calls between fork and exec, on what was made before.
        unsafe { c.pre_exec(move || begin(&maps, theirs.as_raw_fd())); }
        let (from, lost) = (ours.try_clone()?, Arc::new(AtomicBool::new(false)));
        let l = lost.clone();
        std::thread::spawn(move || if let Some(d) = given(&from) { serve(&d, &from, &l) });
        Ok(Door { ours, lost })
    }
    pub fn is_lost(&self) -> bool { self.lost.load(Relaxed) }
}
impl Drop for Door { fn drop(&mut self) { self.ours.shutdown(Shutdown::Both).ok(); } }
/// What programs go by. Java only knows its own, and Electron's and Node's have to be told that they may.
pub fn told() -> Vec<(&'static str, String)> {
    let at = format!("http://127.0.0.1:{PORT}");
    let mut v: Vec<_> = ["http_proxy", "https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"].map(|k| (k, at.clone())).into();
    v.extend(["no_proxy", "NO_PROXY"].map(|k| (k, "localhost,127.0.0.1".to_owned())));
    v.extend(["ELECTRON_GET_USE_PROXY", "NODE_USE_ENV_PROXY"].map(|k| (k, "1".to_owned())));
    v.push(("JAVA_TOOL_OPTIONS", ["http", "https"].map(|k| format!("-D{k}.proxyHost=127.0.0.1 -D{k}.proxyPort={PORT}")).join(" ")));
    v
}

/// Between fork and exec: a network of its own, and somebody who listens there, for the other side.
unsafe fn begin(maps: &[(&str, String); 3], to: i32) -> io::Result<()> {
    unsafe {
        let well = |r: i32| if r < 0 { Err(io::Error::last_os_error()) } else { Ok(r) };
        // We let nobody look into us, and then these files are root's.
        libc::prctl(libc::PR_SET_DUMPABLE, 1);
        well(libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET))?;
        for (p, s) in maps { let f = well(libc::open(p.as_ptr().cast(), libc::O_WRONLY | libc::O_CLOEXEC))?; let r = libc::write(f, s.as_ptr().cast(), s.len()); libc::close(f); if r < 0 { return Err(io::Error::last_os_error()); } }
        libc::prctl(libc::PR_SET_DUMPABLE, 0);
        let s = well(libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0))?;
        let mut lo: libc::ifreq = std::mem::zeroed();
        (lo.ifr_name[0], lo.ifr_name[1]) = (b'l' as _, b'o' as _);
        lo.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as _;
        well(libc::ioctl(s, libc::SIOCSIFFLAGS, &lo))?;
        let a = libc::sockaddr_in { sin_family: libc::AF_INET as _, sin_port: PORT.to_be(), sin_addr: libc::in_addr { s_addr: u32::from(Ipv4Addr::LOCALHOST).to_be() }, sin_zero: [0; 8] };
        well(libc::bind(s, (&raw const a).cast(), size_of_val(&a) as _))?;
        well(libc::listen(s, 128))?;
        let mut b = [0u8; 1];
        let mut v = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: 1 };
        // Room for one of the kernel's headers and a descriptor.
        let mut room = [0u64; 4];
        let mut m: libc::msghdr = std::mem::zeroed();
        (m.msg_iov, m.msg_iovlen, m.msg_control, m.msg_controllen) = (&mut v, 1, room.as_mut_ptr().cast(), libc::CMSG_SPACE(4) as _);
        let h = libc::CMSG_FIRSTHDR(&m);
        ((*h).cmsg_level, (*h).cmsg_type, (*h).cmsg_len) = (libc::SOL_SOCKET, libc::SCM_RIGHTS, libc::CMSG_LEN(4) as _);
        libc::CMSG_DATA(h).cast::<i32>().write_unaligned(s);
        if libc::sendmsg(to, &m, 0) != 1 { return Err(io::Error::last_os_error()); }
        libc::close(s);
        Ok(())
    }
}
/// The one who listens in there, once there is one.
fn given(from: &UnixStream) -> Option<TcpListener> {
    // SAFETY: the kernel fills in what's given here, and the descriptor that comes is nobody else's.
    unsafe {
        let mut b = [0u8; 1];
        let mut v = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: 1 };
        let mut room = [0u64; 4];
        let mut m: libc::msghdr = std::mem::zeroed();
        (m.msg_iov, m.msg_iovlen, m.msg_control, m.msg_controllen) = (&mut v, 1, room.as_mut_ptr().cast(), size_of_val(&room) as _);
        if libc::recvmsg(from.as_raw_fd(), &mut m, libc::MSG_CMSG_CLOEXEC) != 1 { return None; }
        let h = libc::CMSG_FIRSTHDR(&m);
        if h.is_null() || (*h).cmsg_type != libc::SCM_RIGHTS { return None; }
        Some(OwnedFd::from_raw_fd(libc::CMSG_DATA(h).cast::<i32>().read_unaligned()).into())
    }
}
/// Until ours is shut.
fn serve(d: &TcpListener, ours: &UnixStream, lost: &Arc<AtomicBool>) {
    let (now, up) = (Arc::new(AtomicUsize::new(0)), Arc::new(Up::new(|k| std::env::var(k).ok())));
    loop {
        let mut f = [d.as_raw_fd(), ours.as_raw_fd()].map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
        // SAFETY: two descriptors that are open as long as this is.
        if unsafe { libc::poll(f.as_mut_ptr(), 2, -1) } < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted || f[1].revents != 0 { return; }
        // The others wait until there's room for them.
        let Some((s, _)) = (now.load(Relaxed) < MANY).then(|| d.accept().ok()).flatten() else { std::thread::sleep(FULL); continue };
        now.fetch_add(1, Relaxed);
        let (now, up, lost) = (now.clone(), up.clone(), lost.clone());
        std::thread::spawn(move || { one(s, &up, &lost).ok(); now.fetch_sub(1, Relaxed); });
    }
}

/// What's asked for, from its head: where to, and what to say there if it isn't only to be passed on.
#[derive(PartialEq, Debug)]
struct Ask { host: String, port: u16, say: Option<String> }
fn ask(head: &str) -> Option<Ask> {
    let (first, rest) = head.split_once("\r\n")?;
    let [how, what, v] = first.split(' ').collect::<Vec<_>>()[..] else { return None };
    let part = |s: &str, port: u16| -> Option<(String, u16)> {
        let (h, p) = match s.strip_prefix('[') { Some(r) => { let (h, r) = r.split_once(']')?; (h, r.strip_prefix(':')) } None => s.rsplit_once(':').map_or((s, None), |(h, p)| (h, Some(p))) };
        let h = h.trim_end_matches('.');
        (!h.is_empty() && h.len() < 256 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_:".contains(&b))).then_some(())?;
        Some((h.to_ascii_lowercase(), match p { Some(p) => p.parse().ok()?, None => port }))
    };
    if how == "CONNECT" { let (host, port) = part(what, 443)?; return Some(Ask { host, port, say: None }); }
    let r = what.strip_prefix("http://").or_else(|| what.strip_prefix("HTTP://"))?;
    let (at, path) = r.split_at(r.find(['/', '?']).unwrap_or(r.len()));
    let (host, port) = part(at.rsplit_once('@').map_or(at, |a| a.1), 80)?;
    // One question for each connection: the next one may be for somebody else.
    let more: String = rest.split_inclusive("\r\n").filter(|l| { let k = l.split(':').next().unwrap_or("").trim().to_ascii_lowercase(); !matches!(k.as_str(), "connection" | "proxy-connection" | "keep-alive" | "proxy-authorization") }).collect();
    Some(Ask { host, port, say: Some(format!("{how} {}{path} {v}\r\nConnection: close\r\n{more}", if path.starts_with('/') { "" } else { "/" })) })
}
fn one(mut s: TcpStream, up: &Up, lost: &AtomicBool) -> io::Result<()> {
    s.set_read_timeout(Some(SOON))?;
    let (mut v, mut b) = (vec![], [0; 4096]);
    let end = loop {
        if let Some(i) = v.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4; }
        if v.len() > HEAD { return Ok(()); }
        match s.read(&mut b)? { 0 => return Ok(()), n => v.extend_from_slice(&b[..n]) }
    };
    s.set_read_timeout(None)?;
    let mut no = |what: &str| write!(s, "HTTP/1.1 {what}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let Some(a) = std::str::from_utf8(&v[..end]).ok().and_then(ask) else { return no("400 Bad Request") };
    let mut far = match up.open(&a.host, a.port) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return no("403 Forbidden"),
        Err(_) => { lost.store(true, Relaxed); return no("502 Bad Gateway"); }
    };
    match &a.say { Some(say) => far.write_all(say.as_bytes())?, None => s.write_all(b"HTTP/1.1 200 OK\r\n\r\n")? }
    // What came along with it already.
    far.write_all(&v[end..])?;
    let (s, far) = (&s, &far);
    std::thread::scope(|t| { t.spawn(move || pass(s, far)); pass(far, s); });
    Ok(())
}
/// Everything from one to the other, until there's no more.
fn pass(mut from: &TcpStream, mut to: &TcpStream) {
    let mut b = vec![0; 64 << 10];
    let r = loop { match from.read(&mut b) { Ok(0) => break true, Ok(n) => if to.write_all(&b[..n]).is_err() { break false; }, Err(e) if e.kind() == io::ErrorKind::Interrupted => {} Err(_) => break false } };
    // The other way may still have something to say, unless something went wrong.
    if r { to.shutdown(Shutdown::Write).ok(); } else { for s in [from, to] { s.shutdown(Shutdown::Both).ok(); } }
}

/// The proxy the user has, if there is one. It's ours to ask, not the recipe's.
#[derive(Default, PartialEq, Debug)]
struct Up { /** With who asks, if it wants to know. */ at: Option<(Kind, String, Option<(String, String)>)>, /** Which are reached without it. */ but: Vec<String> }
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Http, Socks }
impl Up {
    fn new(env: impl Fn(&str) -> Option<String>) -> Up {
        let of = |v: &[&str]| v.iter().find_map(|k| env(k).filter(|v| !v.is_empty()));
        let at = of(&["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY", "http_proxy"]).and_then(|s| {
            let (kind, r) = match s.split_once("://") { Some((k, r)) => (match k { "http" => Kind::Http, k if k.starts_with("socks5") => Kind::Socks, _ => return None }, r), None => (Kind::Http, &*s) };
            let r = r.split('/').next()?;
            let (who, at) = r.rsplit_once('@').map_or((None, r), |(w, a)| (Some(w), a));
            let who = who.map(|w| { let (n, p) = w.split_once(':').unwrap_or((w, "")); let of = |s: &str| String::from_utf8_lossy(&percent(s)).into_owned(); (of(n), of(p)) });
            let named = at.rsplit_once(':').is_some_and(|p| p.1.parse::<u16>().is_ok());
            Some((kind, if named { at.to_owned() } else { format!("{at}:1080") }, who))
        });
        Up { at, but: of(&["no_proxy", "NO_PROXY"]).unwrap_or_default().split(',').map(|s| s.trim().trim_start_matches(['*', '.']).to_ascii_lowercase()).collect() }
    }
    fn open(&self, host: &str, port: u16) -> io::Result<TcpStream> {
        // A number can be written in many ways, and none of them takes anybody to look it up.
        let number = host.contains(':') || host.rsplit('.').next().is_some_and(|l| l.starts_with(|c: char| c.is_ascii_digit()));
        let near = || io::Error::from(io::ErrorKind::PermissionDenied);
        if host == "localhost" || host.ends_with(".localhost") { return Err(near()); }
        let by = self.at.as_ref().filter(|_| !self.but.iter().any(|b| !b.is_empty() && host.strip_suffix(b.as_str()).is_some_and(|r| r.is_empty() || r.ends_with('.'))));
        let own = own();
        let looked = || -> io::Result<Vec<SocketAddr>> {
            let all: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
            let far: Vec<SocketAddr> = all.iter().filter(|a| !is_near(a.ip(), &own)).copied().collect();
            if far.is_empty() && !all.is_empty() { Err(near()) } else { Ok(far) }
        };
        let Some((kind, at, who)) = by else { return first(&looked()?) };
        // Which address a name has there is the proxy's to say. What's looked up here is often wrong where one is needed.
        if number { looked()?; }
        let mut s = first(&at.to_socket_addrs()?.collect::<Vec<_>>())?;
        s.set_read_timeout(Some(SOON))?;
        match kind { Kind::Http => through_http(&mut s, host, port, who.as_ref()), Kind::Socks => through_socks(&mut s, host, port, who.as_ref()) }?;
        s.set_read_timeout(None)?;
        Ok(s)
    }
}
fn first(v: &[SocketAddr]) -> io::Result<TcpStream> {
    let mut e = io::Error::from(io::ErrorKind::NotFound);
    for a in v { match TcpStream::connect_timeout(a, SOON) { Ok(s) => return Ok(s), Err(n) => e = n } }
    Err(e)
}
fn percent(s: &str) -> Vec<u8> {
    let (b, mut v, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() { match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) { (b'%', Some(n)) => { v.push(n); i += 3; } (c, _) => { v.push(c); i += 1; } } }
    v
}
fn through_http(s: &mut TcpStream, host: &str, port: u16, who: Option<&(String, String)>) -> io::Result<()> {
    let to = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    let who = who.map_or(String::new(), |(n, p)| format!("Proxy-Authorization: Basic {}\r\n", base64(format!("{n}:{p}").as_bytes())));
    write!(s, "CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n{who}\r\n")?;
    // Not a byte more than its answer: the rest is for the one who asked.
    let (mut v, mut b) = (vec![], [0; 1]);
    while !v.ends_with(b"\r\n\r\n") { if v.len() > HEAD { return Err(io::ErrorKind::InvalidData.into()); } s.read_exact(&mut b)?; v.push(b[0]); }
    if v.split(|b| *b == b' ').nth(1).is_some_and(|c| c.starts_with(b"2")) { Ok(()) } else { Err(io::ErrorKind::ConnectionRefused.into()) }
}
fn through_socks(s: &mut TcpStream, host: &str, port: u16, who: Option<&(String, String)>) -> io::Result<()> {
    let no = || io::Error::from(io::ErrorKind::ConnectionRefused);
    let short = |t: &str| -> io::Result<Vec<u8>> { Ok([&[u8::try_from(t.len()).map_err(|_| no())?], t.as_bytes()].concat()) };
    s.write_all(if who.is_some() { &[5, 2, 0, 2] } else { &[5, 1, 0] })?;
    let mut b = [0; 2];
    s.read_exact(&mut b)?;
    match (b, who) {
        ([5, 0], _) => {}
        ([5, 2], Some((n, p))) => { s.write_all(&[&[1][..], &short(n)?, &short(p)?].concat())?; s.read_exact(&mut b)?; if b[1] != 0 { return Err(no()); } }
        _ => return Err(no()),
    }
    let at = match host.parse::<IpAddr>() { Ok(IpAddr::V4(a)) => [&[1][..], &a.octets()].concat(), Ok(IpAddr::V6(a)) => [&[4][..], &a.octets()].concat(), Err(_) => [&[3][..], &short(host)?].concat() };
    s.write_all(&[&[5, 1, 0][..], &at, &port.to_be_bytes()].concat())?;
    let mut h = [0; 4];
    s.read_exact(&mut h)?;
    if h[1] != 0 { return Err(no()); }
    // Which address of its own it uses, which is of no use here.
    let n = match h[3] { 1 => 4, 4 => 16, 3 => { s.read_exact(&mut b[..1])?; b[0] as usize } _ => return Err(no()) };
    s.read_exact(&mut vec![0; n + 2])
}
fn base64(b: &[u8]) -> String {
    const S: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    b.chunks(3).flat_map(|c| { let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len())); (0..4).map(move |i| if i > c.len() { '=' } else { S[(n >> (18 - 6 * i)) as usize & 63] as char }) }).collect()
}

/// This computer's own addresses, each with how much of it its whole network has in common.
fn own() -> Vec<(IpAddr, u32)> {
    let mut v = vec![];
    // SAFETY: the kernel's list, which stays until it's given back, and only the kinds of addresses that are read here.
    unsafe {
        let mut all: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut all) != 0 { return v; }
        let of = |a: *const libc::sockaddr| -> Option<IpAddr> { if a.is_null() { return None; } match i32::from((*a).sa_family) { libc::AF_INET => Some(Ipv4Addr::from(u32::from_be((*a.cast::<libc::sockaddr_in>()).sin_addr.s_addr)).into()), libc::AF_INET6 => Some(Ipv6Addr::from((*a.cast::<libc::sockaddr_in6>()).sin6_addr.s6_addr).into()), _ => None } };
        let mut i = all;
        while let Some(a) = i.as_ref() {
            if let Some(ip) = of(a.ifa_addr) { v.push((ip, of(a.ifa_netmask).map_or(128, |m| match m { IpAddr::V4(m) => u32::from(m).leading_ones(), IpAddr::V6(m) => u128::from(m).leading_ones() }))); }
            i = a.ifa_next;
        }
        libc::freeifaddrs(all);
    }
    v
}
/// Whether that's this computer or something beside it, and not the internet.
fn is_near(ip: IpAddr, own: &[(IpAddr, u32)]) -> bool {
    let ip = match ip { IpAddr::V6(a) => a.to_ipv4_mapped().map_or(ip, IpAddr::V4), _ => ip };
    if own.iter().any(|o| o.0 == ip) { return true; }
    // What programs that lead everything elsewhere give out for names, on a network of their own. It's never anybody's real one.
    if let IpAddr::V4(a) = ip && matches!(a.octets(), [198, 18 | 19, ..]) { return false; }
    let same = |o: &(IpAddr, u32)| match (o.0, ip) { (IpAddr::V4(a), IpAddr::V4(b)) => o.1 > 0 && (u32::from(a) ^ u32::from(b)).leading_zeros() >= o.1, (IpAddr::V6(a), IpAddr::V6(b)) => o.1 > 0 && (u128::from(a) ^ u128::from(b)).leading_zeros() >= o.1, _ => false };
    if own.iter().any(same) { return true; }
    match ip {
        IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || a.is_multicast() || matches!(a.octets(), [0, ..] | [100, 64..=127, ..] | [240..=255, ..]),
        IpAddr::V6(a) => {
            let s = a.segments();
            // Others in the clothes of these: a part of each is an address of the kind above.
            let inner = match s { [0x64, 0xff9b, 0, 0, 0, 0, h, l] | [0, 0, 0, 0, 0, 0, h, l] => Some((h, l)), [0x2002, h, l, ..] => Some((h, l)), _ => None };
            a.is_loopback() || a.is_unspecified() || a.is_multicast() || s[0] & 0xfe00 == 0xfc00 || s[0] & 0xffc0 == 0xfe80 || inner.is_some_and(|(h, l)| is_near(Ipv4Addr::from(u32::from(h) << 16 | u32::from(l)).into(), own))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn far(host: &str, port: u16, say: Option<&str>) -> Option<Ask> { Some(Ask { host: host.into(), port, say: say.map(Into::into) }) }

    #[test]
    fn what_is_asked_for() {
        assert_eq!(ask("CONNECT Example.org:443 HTTP/1.1\r\nHost: x\r\n\r\n"), far("example.org", 443, None));
        assert_eq!(ask("CONNECT [2001:db8::1]:8443 HTTP/1.1\r\n\r\n"), far("2001:db8::1", 8443, None));
        assert_eq!(ask("GET http://me:x@a.org./b?c HTTP/1.1\r\nHost: a.org\r\nProxy-Connection: keep-alive\r\nConnection: keep-alive\r\nAccept: */*\r\n\r\n"), far("a.org", 80, Some("GET /b?c HTTP/1.1\r\nConnection: close\r\nHost: a.org\r\nAccept: */*\r\n\r\n")));
        assert_eq!(ask("GET http://a.org:81?x HTTP/1.0\r\n\r\n"), far("a.org", 81, Some("GET /?x HTTP/1.0\r\nConnection: close\r\n\r\n")));
        for no in ["", "GET / HTTP/1.1\r\n\r\n", "GET ftp://a/ HTTP/1.1\r\n\r\n", "CONNECT :443 HTTP/1.1\r\n\r\n", "CONNECT a:99999 HTTP/1.1\r\n\r\n", "CONNECT a b:443 HTTP/1.1\r\n\r\n", "CONNECT a\tb:1 HTTP/1.1\r\n\r\n", "CONNECT a\n:1 HTTP/1.1\r\n\r\n"] { assert_eq!(ask(no), None, "{no:?}"); }
    }
    #[test]
    fn what_is_near() {
        let own = [("203.0.113.7", 24), ("2001:db8:1:2::7", 64), ("198.18.0.1", 16), ("10.1.1.1", 32), ("0.0.0.0", 0)].map(|(a, n)| (a.parse().unwrap(), n));
        let near = |s: &str| is_near(s.parse().unwrap(), &own);
        for a in ["127.0.0.1", "127.9.9.9", "0.0.0.0", "0.1.2.3", "10.2.3.4", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.100.100.100", "224.0.0.251", "255.255.255.255", "203.0.113.200", "198.18.0.1", "::1", "::", "fe80::1", "fd00::1", "ff02::1", "::ffff:127.0.0.1", "::127.0.0.1", "64:ff9b::7f00:1", "2002:c0a8:101::1", "2001:db8:1:2::99"] { assert!(near(a), "{a}"); }
        for a in ["1.1.1.1", "100.128.0.1", "172.32.0.1", "203.0.114.1", "198.18.3.4", "2606:4700::1111", "2001:db8:1:3::7", "64:ff9b::101:101"] { assert!(!near(a), "{a}"); }
        assert!(super::own().iter().any(|a| a.0 == IpAddr::V4(Ipv4Addr::LOCALHOST) && a.1 == 8));
    }
    #[test]
    fn whose_proxy() {
        let of = |v: &[(&str, &str)]| Up::new(|k| v.iter().find(|e| e.0 == k).map(|e| e.1.to_owned()));
        let who = |n: &str, p: &str| Some((n.to_owned(), p.to_owned()));
        assert_eq!(of(&[("http_proxy", "http://127.0.0.1:7890/"), ("no_proxy", "localhost, .cn,*.a.org")]), Up { at: Some((Kind::Http, "127.0.0.1:7890".into(), None)), but: vec!["localhost".into(), "cn".into(), "a.org".into()] });
        assert_eq!(of(&[("https_proxy", "me:p%40ss@x:1"), ("http_proxy", "y:2")]).at, Some((Kind::Http, "x:1".into(), who("me", "p@ss"))));
        assert_eq!(of(&[("https_proxy", ""), ("ALL_PROXY", "socks5h://[::1]")]).at, Some((Kind::Socks, "[::1]:1080".into(), None)));
        assert_eq!((of(&[]).at, of(&[("https_proxy", "gopher://x:1")]).at), (None, None));
        assert_eq!([base64(b""), base64(b"a"), base64(b"ab"), base64(b"abc"), base64(b"me:p@ss")], ["", "YQ==", "YWI=", "YWJj", "bWU6cEBzcw=="]);
    }
    /// Somebody who answers one connection.
    fn there(f: impl FnOnce(TcpStream) + Send + 'static) -> u16 { let l = TcpListener::bind("127.0.0.1:0").unwrap(); let p = l.local_addr().unwrap().port(); std::thread::spawn(move || f(l.accept().unwrap().0)); p }
    /// What comes back for this, by way of `up`.
    fn said(up: Up, what: &str) -> (String, bool) {
        let lost = Arc::new(AtomicBool::new(false));
        let l = lost.clone();
        let at = there(move |s| { one(s, &up, &l).ok(); });
        let mut s = TcpStream::connect(("127.0.0.1", at)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        s.write_all(what.as_bytes()).unwrap();
        let mut v = vec![];
        s.read_to_end(&mut v).ok();
        (String::from_utf8_lossy(&v).into_owned(), lost.load(Relaxed))
    }
    fn until(s: &mut TcpStream, end: &[u8]) -> String { let (mut v, mut b) = (vec![], [0; 1]); while !v.ends_with(end) { s.read_exact(&mut b).unwrap(); v.push(b[0]); } String::from_utf8(v).unwrap() }

    #[test]
    fn nothing_near_by_any_name() {
        // Neither by itself nor by way of the user's proxy, which might well go there.
        let p = there(|_| panic!("somebody got through"));
        for up in [None, Some((Kind::Http, format!("127.0.0.1:{p}"), None))] {
            for h in ["127.0.0.1", "localhost", "x.localhost", "127.1", "2130706433", "0x7f.1", "0177.0.0.1", "0", "[::1]", "[::ffff:127.0.0.1]", "192.168.0.1", "10.0.0.1"] { for port in [p, 80] {
                for ask in [format!("CONNECT {h}:{port} HTTP/1.1\r\n\r\n"), format!("GET http://{h}:{port}/ HTTP/1.1\r\n\r\n")] { let r = said(Up { at: up.clone(), but: vec![] }, &ask); assert!(r.0.starts_with("HTTP/1.1 403 ") && !r.1, "{ask} {r:?}"); }
            } }
        }
        assert!(said(Up::default(), "CONNECT no-such-name.invalid:443 HTTP/1.1\r\n\r\n").0.starts_with("HTTP/1.1 502 "));
    }
    #[test]
    fn by_the_users_own_proxy() {
        let hello = "GET / HTTP/1.1\r\n\r\n";
        let answers = |s: &mut TcpStream| { until(s, b"\r\n\r\n"); s.write_all(b"hello back").unwrap(); };
        let p = there(move |mut s| { let a = until(&mut s, b"\r\n\r\n"); assert!(a.starts_with("CONNECT a.example:443 HTTP/1.1\r\n") && a.contains("\r\nProxy-Authorization: Basic bWU6cEBzcw==\r\n"), "{a}"); s.write_all(b"HTTP/1.1 200 Yes\r\nX: y\r\n\r\n").unwrap(); answers(&mut s); });
        let who = Some(("me".to_owned(), "p@ss".to_owned()));
        assert_eq!(said(Up { at: Some((Kind::Http, format!("127.0.0.1:{p}"), who.clone())), but: vec![] }, &format!("CONNECT a.example:443 HTTP/1.1\r\n\r\n{hello}")).0, "HTTP/1.1 200 OK\r\n\r\nhello back");
        let p = there(move |mut s| {
            let mut b = [0; 4]; s.read_exact(&mut b).unwrap(); assert_eq!(b, [5, 2, 0, 2]); s.write_all(&[5, 2]).unwrap();
            let mut b = [0; 9]; s.read_exact(&mut b).unwrap(); assert_eq!(&b, b"\x01\x02me\x04p@ss"); s.write_all(&[1, 0]).unwrap();
            let mut b = [0; 15]; s.read_exact(&mut b).unwrap(); assert_eq!(&b, b"\x05\x01\x00\x03\x09a.example\x00"); let mut b = [0; 1]; s.read_exact(&mut b).unwrap(); assert_eq!(b, [80]);
            s.write_all(&[5, 0, 0, 1, 1, 2, 3, 4, 0, 9]).unwrap(); let a = until(&mut s, b"\r\n\r\n"); assert!(a.starts_with("GET /x HTTP/1.1\r\n"), "{a}"); s.write_all(b"HTTP/1.1 200 OK\r\n\r\nfine").unwrap();
        });
        assert_eq!(said(Up { at: Some((Kind::Socks, format!("127.0.0.1:{p}"), who)), but: vec![] }, "GET http://a.example/x HTTP/1.1\r\n\r\n").0, "HTTP/1.1 200 OK\r\n\r\nfine");
        // It says no, or isn't there.
        let p = there(|mut s| { until(&mut s, b"\r\n\r\n"); s.write_all(b"HTTP/1.1 503 No\r\n\r\n").unwrap(); });
        for _ in 0..2 { let r = said(Up { at: Some((Kind::Http, format!("127.0.0.1:{p}"), None)), but: vec![] }, "CONNECT a.example:443 HTTP/1.1\r\n\r\n"); assert!(r.0.starts_with("HTTP/1.1 502 ") && r.1, "{r:?}"); }
    }
    /// In there nobody sees anything of this computer but the door, and that's only there for as long as we are.
    #[test]
    fn a_network_with_only_a_door() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        l.set_nonblocking(true).unwrap();
        let mut c = Command::new("bash");
        for (k, v) in told() { c.env(k, v); }
        c.args(["-c", &format!("(exec 3<>/dev/tcp/127.0.0.1/{port}) 2>/dev/null && echo open; exec 3<>/dev/tcp/127.0.0.1/{PORT} && printf 'CONNECT 127.0.0.1:{port} HTTP/1.1\\r\\n\\r\\n' >&3 && head -n 1 <&3; ls /sys/class/net > /dev/null; grep -c : /proc/net/dev; id -u; echo $https_proxy")]);
        // As the program is.
        // SAFETY: only a system call.
        unsafe { c.pre_exec(|| { libc::prctl(libc::PR_SET_DUMPABLE, 0); Ok(()) }); }
        let Ok(d) = Door::new(&mut c) else { panic!() };
        let o = match c.output() { Ok(o) => o, Err(e) if e.raw_os_error() == Some(libc::EPERM) => return, Err(e) => panic!("{e}") };
        // SAFETY: only asks.
        assert_eq!(String::from_utf8_lossy(&o.stdout), format!("HTTP/1.1 403 Forbidden\r\n1\n{}\nhttp://127.0.0.1:{PORT}\n", unsafe { libc::geteuid() }), "{}", String::from_utf8_lossy(&o.stderr));
        assert!(!d.is_lost() && l.accept().is_err());
    }
}
