//! Whose something is, by its address: the domain it's at, or the project on a site many share.

/// Sites where the first parts of the path say whose it is, and how many parts that takes.
pub fn shared(host: &str) -> Option<usize> {
    match host {
        "github.com" | "raw.githubusercontent.com" | "gitlab.com" | "gitee.com" | "codeberg.org" | "bitbucket.org" | "sourceforge.net" | "sr.ht" | "git.sr.ht" | "gitlab.freedesktop.org" | "gitlab.gnome.org" | "invent.kde.org" | "salsa.debian.org" | "gitlab.archlinux.org" => Some(2),
        "launchpad.net" | "savannah.gnu.org" | "savannah.nongnu.org" | "storage.googleapis.com" | "pypi.org" | "npmjs.com" | "crates.io" => Some(1),
        _ => None,
    }
}
/// Every part below these is somebody else's.
const ENDS: [&str; 62] = [
    "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "ac.cn", "com.hk", "org.hk", "com.tw", "org.tw", "co.jp", "ne.jp", "or.jp", "co.kr", "or.kr", "co.uk", "org.uk", "ac.uk", "com.au", "net.au", "org.au", "com.br", "com.sg", "com.my", "co.in", "co.nz", "co.za", "com.tr", "com.mx", "com.ar", "com.ua", "com.ru",
    "github.io", "gitlab.io", "gitee.io", "codeberg.page", "sourceforge.io", "pages.dev", "workers.dev", "netlify.app", "vercel.app", "web.app", "firebaseapp.com", "herokuapp.com", "fly.dev", "onrender.com", "readthedocs.io", "wordpress.com", "blogspot.com", "tumblr.com", "wixsite.com", "weebly.com", "notion.site", "sourceforge.net", "launchpad.net", "launchpadlibrarian.net", "itch.io", "gitbook.io", "surge.sh", "neocities.org", "ddns.net", "duckdns.org",
];
/// Space anyone can rent, and mail anyone can have. Says nothing about who it is.
const ANYONE: [&str; 40] = [
    "amazonaws.com", "cloudfront.net", "aliyuncs.com", "alicdn.com", "myqcloud.com", "qiniucdn.com", "qiniu.com", "googleapis.com", "googleusercontent.com", "windows.net", "azureedge.net", "digitaloceanspaces.com", "backblazeb2.com", "r2.dev", "b-cdn.net", "fastly.net", "akamaized.net", "archive.org", "jsdelivr.net", "unpkg.com", "bit.ly", "dropbox.com", "mediafire.com", "mega.nz", "lanzou.com",
    "archlinux.org", "debian.org", "ubuntu.com", "fedoraproject.org", "opensuse.org", "example.com", "example.org", "localhost.localdomain", "discord.gg", "t.me", "twitter.com", "x.com", "facebook.com", "medium.com", "reddit.com",
];
const MAIL: [&str; 24] = ["gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "live.com", "msn.com", "yahoo.com", "icloud.com", "me.com", "qq.com", "foxmail.com", "163.com", "126.com", "yeah.net", "sina.com", "sina.cn", "sohu.com", "139.com", "aliyun.com", "proton.me", "protonmail.com", "pm.me", "gmx.de", "mail.ru"];

/// An http address in its parts: whether it's encrypted, its host and its path. None if anything about it is unusual.
pub fn address(url: &str) -> Option<(bool, String, &str)> {
    let (safe, rest) = if let Some(r) = url.strip_prefix("https://") { (true, r) } else { (false, url.strip_prefix("http://")?) };
    if url.len() > 2048 || url.bytes().any(|b| !b.is_ascii_graphic() || b"\\\"'`<>{}^".contains(&b)) { return None; }
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let host = host.to_ascii_lowercase();
    if host.is_empty() || !host.contains('.') || host.starts_with(['.', '-']) || host.contains("..") || host.bytes().any(|b| !(b.is_ascii_alphanumeric() || b"-.".contains(&b))) { return None; }
    let low = path.split(['?', '#']).next()?.to_ascii_lowercase().replace("%2e", ".");
    if low.split('/').any(|p| p == "..") || low.contains("%2f") { return None; }
    Some((safe, host, path))
}

fn domain(host: &str) -> Option<String> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let v: Vec<&str> = host.split('.').collect();
    if v.len() < 2 || v.last()?.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let two = v[v.len() - 2..].join(".");
    if !ENDS.contains(&two.as_str()) { return (!ANYONE.contains(&two.as_str())).then_some(two); }
    (v.len() > 2).then(|| v[v.len() - 3..].join("."))
}

/// Whose this address is: "qq.com", or "github.com/owner/project". None if anybody could be there.
pub fn maker(url: &str) -> Option<String> {
    let (_, host, path) = address(url.trim())?;
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let Some(n) = shared(host) else { return if matches!(host, "sites.google.com" | "code.google.com" | "play.google.com" | "apps.apple.com" | "addons.mozilla.org") { None } else { domain(host) } };
    let path = path.split(['?', '#']).next().unwrap_or("").trim_start_matches('/');
    // What's before the name on some.
    let path = ["projects/", "project/", "p/", "package/"].iter().filter(|_| !matches!(host, "github.com" | "gitlab.com")).find_map(|p| path.strip_prefix(p)).unwrap_or(path);
    let v: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).take(if host == "sourceforge.net" { 1 } else { n }).collect();
    if v.is_empty() || host != "sourceforge.net" && v.len() < n { return None; }
    let last = v.join("/");
    let host = if host == "raw.githubusercontent.com" { "github.com" } else { host };
    Some(format!("{host}/{}", last.strip_suffix(".git").unwrap_or(&last)).to_ascii_lowercase())
}
/// The same for "Name <mail@example.com>" or an address in such a line.
pub fn maker_by(s: &str) -> Option<String> {
    if let Some(i) = s.find("https://").or(s.find("http://")) { return maker(s[i..].split([' ', '>', ')', ',']).next()?); }
    let d = domain(s.rsplit_once('@')?.1.split(['>', ' ', ')', ',']).next()?)?;
    (!MAIL.contains(&d.as_str())).then_some(d)
}

/// Whether nobody but the project's owner could have put it there. On most of these sites, what somebody else offers a project can be had under the project's own address: by its commit, as a request, or attached to a comment.
pub fn is_owners(url: &str) -> bool {
    let Some((_, host, path)) = address(url) else { return false };
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if shared(host) != Some(2) || matches!(host, "sourceforge.net" | "sr.ht" | "git.sr.ht") { return true; }
    let path = path.split(['?', '#']).next().unwrap_or("");
    let v: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != "-").skip(2).collect();
    // By a tag or a branch, which only the owner can make.
    let named = |v: &[&str]| match v { ["refs", "tags" | "heads", _, ..] | ["tag" | "branch", _, ..] => true, ["refs" | "commit", ..] | [] => false, [n, ..] => { let n = [".tar.gz", ".tar.bz2", ".tar.xz", ".tar", ".tgz", ".zip"].iter().find_map(|e| n.strip_suffix(e)).unwrap_or(n); n.len() < 4 || !n.bytes().all(|b| b.is_ascii_hexdigit()) } };
    if host == "raw.githubusercontent.com" { return named(&v); }
    match v[..] { ["releases" | "downloads" | "package_files", ..] => true, ["raw" | "archive" | "get", ..] => named(&v[1..]), _ => false }
}

/// Whether an address is that of one of these projects, each `host/owner/project`, and nothing in it or beside it.
pub fn is_project(url: &str, places: &[String]) -> bool { address(url).is_some_and(|(safe, host, path)| safe && places.iter().any(|p| p.split_once('/').is_some_and(|(h, under)| host == h && shared(h) == Some(under.split('/').count()) && path.get(1..).is_some_and(|q| q.strip_suffix(".git").unwrap_or(q).eq_ignore_ascii_case(under))))) }
/// Whether an address is at one of these places: `host`, or `host/owner/project`.
pub fn is_at(url: &str, places: &[String]) -> bool {
    let Some((_, host, path)) = address(url) else { return false };
    let host = if host == "raw.githubusercontent.com" { "github.com" } else { &host };
    places.iter().any(|p| match p.split_once('/') {
        None => host == p && shared(host).is_none(),
        Some((h, under)) => host == h && path.get(1..).and_then(|q| q.split_at_checked(under.len())).is_some_and(|(q, rest)| q.eq_ignore_ascii_case(under) && rest.starts_with('/')),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whose_it_is() {
        for (u, m) in [
            ("https://im.qq.com/linuxqq", "qq.com"), ("https://www.wps.cn", "wps.cn"), ("http://a.b.com.cn/x", "b.com.cn"), ("https://GitHub.com/Foo/Bar.git", "github.com/foo/bar"), ("https://github.com/foo/bar/releases/tag/1", "github.com/foo/bar"),
            ("https://foo.github.io/bar", "foo.github.io"), ("https://sourceforge.net/projects/foo/files", "sourceforge.net/foo"), ("https://foo.sourceforge.net/", "foo.sourceforge.net"), ("https://launchpad.net/foo", "launchpad.net/foo"), ("https://raw.githubusercontent.com/a/b/main/LICENSE", "github.com/a/b"),
        ] { assert_eq!(maker(u).as_deref(), Some(m), "{u}"); }
        for u in ["", "https://github.com/foo", "https://github.com", "https://github.io", "https://s3.amazonaws.com/x", "https://x.oss-cn-hangzhou.aliyuncs.com/a", "ftp://a.org", "https://a@b.org/", "https://1.2.3.4/x", "https://localhost/x", "https://sites.google.com/x", "https://a.org:99/", "https://a.org/ b"] { assert_eq!(maker(u), None, "{u}"); }
        assert_eq!(maker_by("Tencent <QQ-Team@tencent.com>").as_deref(), Some("tencent.com"));
        assert_eq!(maker_by("me <someone@qq.com>"), None);
        assert_eq!(maker_by("Google LLC"), None);
        assert_eq!(maker_by("X (https://x.org/a)").as_deref(), Some("x.org"));
    }
    #[test]
    fn put_there_by_its_owner() {
        for ok in ["https://a.com/x", "https://github.com/a/b/releases/download/deadbeef/x.deb", "https://github.com/a/b/releases/latest/download/x", "https://github.com/a/b/archive/refs/tags/v1.tar.gz", "https://github.com/a/b/archive/v1.2.tar.gz", "https://github.com/a/b/raw/main/x", "https://raw.githubusercontent.com/a/b/v1/x", "https://raw.githubusercontent.com/a/b/refs/heads/main/x", "https://gitlab.com/a/b/-/archive/v1/b-v1.tar.gz", "https://gitlab.com/a/b/-/releases/v1/downloads/x", "https://codeberg.org/a/b/raw/branch/main/x", "https://sourceforge.net/projects/a/files/x"] { assert!(is_owners(ok), "{ok}"); }
        for no in ["https://github.com/a/b/archive/145f6b3a1f9239e82e587ad60a17290227ae1b55.tar.gz", "https://github.com/a/b/archive/145f6b3.zip", "https://github.com/a/b/archive/refs/pull/1/head.tar.gz", "https://github.com/a/b/raw/refs/pull/1/head/x", "https://raw.githubusercontent.com/a/b/145f6b3a1f9239e82e587ad60a17290227ae1b55/x", "https://raw.githubusercontent.com/a/b/refs/pull/1/merge/x", "https://github.com/a/b/files/1/x.zip", "https://github.com/a/b/suites/1/artifacts/1", "https://gitlab.com/a/b/uploads/0123/x", "https://gitlab.com/a/b/-/archive/145f6b3a/x.zip", "https://gitlab.com/a/b/-/jobs/1/artifacts/raw/x", "https://codeberg.org/a/b/raw/commit/145f6b3a/x", "https://codeberg.org/a/b/attachments/x", "https://github.com/a/b", "x"] { assert!(!is_owners(no), "{no}"); }
    }
    #[test]
    fn only_from_these_places() {
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let a = p(&["dl.google.com", "github.com/2dust/v2rayN"]);
        for ok in ["https://dl.google.com/linux/x.deb", "http://dl.google.com/x", "https://github.com/2dust/v2rayN/releases/download/8/x.zip", "https://github.com/2DUST/v2rayn/x", "https://raw.githubusercontent.com/2dust/v2rayN/v1/LICENSE"] { assert!(is_at(ok, &a), "{ok}"); }
        for no in ["https://dl.google.com.evil.org/x", "https://evil.org/dl.google.com/x", "https://dl.google.com@evil.org/x", "https://evil.org#dl.google.com/", "https://x.dl.google.com/x", "https://google.com/x", "https://github.com/2dust/v2rayNG/x", "https://github.com/2dust/v2rayN", "https://github.com/evil/x", "https://github.com/2dust/v2rayN/../../evil/x/a", "https://github.com/2dust/v2rayN/%2e%2e/%2E%2e/evil/x", "https://github.com/2dust/v2rayN/..%2f..%2fevil", "git+https://github.com/2dust/v2rayN/x", "ftp://dl.google.com/x", "https://dl.google.com:8/x", "https://dl.google.com\\@evil.org/", "file:///etc/passwd", "//dl.google.com/x"] { assert!(!is_at(no, &a), "{no}"); }
        assert!(!is_at("https://github.com/a/b/c", &p(&["github.com"])));
        let a = p(&["gitlab.gnome.org/GNOME/gtk", "a.com", "b.com/x/y", "github.com/z"]);
        for ok in ["https://gitlab.gnome.org/GNOME/gtk.git", "https://gitlab.gnome.org/GNOME/gtk"] { assert!(is_project(ok, &a), "{ok}"); }
        for no in ["http://gitlab.gnome.org/GNOME/gtk.git", "https://gitlab.gnome.org/GNOME/gtk/x", "https://gitlab.gnome.org/GNOME/gtkmm.git", "https://gitlab.gnome.org/GNOME/gtk.git/", "https://gitlab.gnome.org/GNOME/gtk?x", "https://gitlab.gnome.org/GNOME", "https://a.com", "https://a.com/a/b.git", "https://b.com/x/y.git", "https://github.com/z", "https://gitlab.gnome.org.a.com/GNOME/gtk.git", "ssh://gitlab.gnome.org/GNOME/gtk.git"] { assert!(!is_project(no, &a), "{no}"); }
    }
}
