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
const ENDS: [&str; 60] = [
    "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "ac.cn", "com.hk", "org.hk", "com.tw", "org.tw", "co.jp", "ne.jp", "or.jp", "co.kr", "or.kr", "co.uk", "org.uk", "ac.uk", "com.au", "net.au", "org.au", "com.br", "com.sg", "com.my", "co.in", "co.nz", "co.za", "com.tr", "com.mx", "com.ar", "com.ua", "com.ru",
    "github.io", "gitlab.io", "gitee.io", "codeberg.page", "sourceforge.io", "pages.dev", "workers.dev", "netlify.app", "vercel.app", "web.app", "firebaseapp.com", "herokuapp.com", "fly.dev", "onrender.com", "readthedocs.io", "wordpress.com", "blogspot.com", "tumblr.com", "wixsite.com", "weebly.com", "notion.site", "sourceforge.net", "itch.io", "gitbook.io", "surge.sh", "neocities.org", "ddns.net", "duckdns.org",
];
/// Space anyone can rent, and mail anyone can have. Says nothing about who it is.
const ANYONE: [&str; 43] = [
    "sf.net", "amazonaws.com", "cloudfront.net", "aliyuncs.com", "alicdn.com", "myqcloud.com", "qiniucdn.com", "qiniu.com", "googleapis.com", "googleusercontent.com", "windows.net", "azureedge.net", "digitaloceanspaces.com", "backblazeb2.com", "r2.dev", "b-cdn.net", "fastly.net", "akamaized.net", "archive.org", "jsdelivr.net", "unpkg.com", "bit.ly", "dropbox.com", "mediafire.com", "mega.nz", "lanzou.com", "launchpadlibrarian.net", "launchpadcontent.net",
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
    // Beside the projects of everybody there's more of theirs, such as the mail of all who have one.
    if shared(&two).is_some() && !ENDS.contains(&two.as_str()) || two == "githubusercontent.com" { return None; }
    if !ENDS.contains(&two.as_str()) { return (!ANYONE.contains(&two.as_str())).then_some(two); }
    // Of these everybody has a part.
    if two == "sourceforge.net" && v.iter().rev().nth(2).is_some_and(|w| ["users", "lists", "downloads", "prdownloads", "dl", "code", "git", "svn"].contains(w)) { return None; }
    // Whoever has the name there has the pages. GitLab also gives projects made-up ones, which anyone could take there.
    match (two.as_str(), &v[..]) {
        ("github.io", [own, _, _]) => Some(format!("github.com/{own}")),
        ("codeberg.page", [own, _, _]) => Some(format!("codeberg.org/{own}")),
        ("github.io", _) => None,
        _ => (v.len() > 2).then(|| v[v.len() - 3..].join(".")),
    }
}
/// Whether that's one of these, or one is somebody and the other a project of theirs.
pub fn is_among(who: &str, makers: &[String]) -> bool {
    let has = |a: &str, b: &str| b.strip_prefix(a).is_some_and(|r| r.is_empty() || r.starts_with('/'));
    makers.iter().any(|m| has(m, who) || has(who, m))
}

/// Where SourceForge has what its projects give out.
fn is_forge(host: &str) -> bool { host == "downloads.sourceforge.net" || host.ends_with(".dl.sourceforge.net") }
/// Whose this address is: "qq.com", or "github.com/owner/project". None if anybody could be there.
pub fn maker(url: &str) -> Option<String> {
    let (_, host, path) = address(url.trim())?;
    let host = host.strip_prefix("www.").unwrap_or(&host);
    if is_forge(host) { return path.strip_prefix("/project/")?.split(['/', '?', '#']).next().filter(|p| !p.is_empty()).map(|p| format!("sourceforge.net/{}", p.to_ascii_lowercase())); }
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

/// Whether nobody but the project's owner could have put it there. On most of these sites, what somebody else offers a project can be had under the project's own address: by its commit, as a request, or attached to a comment. So it's only what was given out, or all of it at a tag or a branch, and only in the way it's always written.
pub fn is_owners(url: &str) -> bool {
    let Some((_, host, path)) = address(url) else { return false };
    let host = host.strip_prefix("www.").unwrap_or(&host).trim_end_matches('.');
    if shared(host).is_none() && !is_forge(host) { return true; }
    let v: Vec<&str> = path.split('/').skip(1).collect();
    let (whose, v) = v.split_at(v.len().min(if host == "sourceforge.net" { 0 } else { shared(host).unwrap_or(0) }));
    // A `@` can only be in a tag that's looked for among those of what was given out.
    let is_plain = |s: &&str, more: &str| !s.is_empty() && !s.starts_with(['.', '-']) && !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c) || more.contains(c));
    let plain = |v: &[&str]| !v.is_empty() && v.iter().all(|s| is_plain(s, ""));
    // It could be a commit: in full, in short, or by the last tag before it.
    let is_hex = |s: &str| s.len() >= 4 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let is_state = |s: &str| s.rsplit_once("-g").is_some_and(|x| is_hex(x.1));
    // Beside tags and branches there are names for what the site itself has last seen, so it has to look like a version: `1.2`, `v1.2-beta3`, `app-1.2`.
    let named = |s: &str| {
        let n = s.find(|c: char| c.is_ascii_digit()).unwrap_or(s.len());
        is_plain(&s, "") && !is_hex(s) && !is_state(s) && n < s.len() && n <= 24 && !s.to_ascii_lowercase().contains("head")
    };
    let packed = |s: &str| [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".zip"].iter().find_map(|e| s.strip_suffix(e)).is_some_and(|s| named(s));
    let given = |v: &[&str]| matches!(v, ["releases", "download", tag, f] if is_plain(tag, "@") && plain(&[f]));
    if !whose.iter().all(|s| is_plain(s, if host == "git.sr.ht" { "~" } else { "" })) { return false; }
    match host {
        "github.com" => given(v) || match v { ["releases", "latest", "download", f] => plain(&[f]), ["archive", f] => packed(f), ["archive", "refs", "tags" | "heads", r @ .., f] => (r.is_empty() || plain(r)) && [".tar.gz", ".zip"].iter().find_map(|e| f.strip_suffix(e)).is_some_and(|f| plain(&[f]) && !is_state(f)), _ => false },
        "codeberg.org" => given(v) || matches!(v, ["archive", f] if packed(f)),
        "gitee.com" => given(v) || matches!(v, ["repository", "archive", f] if packed(f)),
        "bitbucket.org" => match v { ["downloads", f] => plain(&[f]), ["get", f] => packed(f), _ => false },
        "git.sr.ht" => match v { ["refs", "download", r @ ..] => r.len() == 2 && plain(r), ["archive", f] => packed(f), _ => false },
        "gitlab.com" | "gitlab.freedesktop.org" | "gitlab.gnome.org" | "invent.kde.org" | "salsa.debian.org" | "gitlab.archlinux.org" => match v { ["-", "releases", tag, "downloads", r @ ..] => plain(&[tag]) && plain(r), ["-", "archive", tag, f] => named(tag) && plain(&[f]), _ => false },
        "sourceforge.net" => matches!(v, ["projects", p, "files", r @ ..] if plain(&[p]) && plain(r)),
        "launchpad.net" => matches!(v, [series, version, "+download", f] if plain(&[series, version, f])),
        "storage.googleapis.com" => plain(v),
        _ if is_forge(host) => matches!(v, ["project", r @ ..] if r.len() > 1 && plain(r)),
        _ => false,
    }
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
            ("https://foo.github.io/bar", "github.com/foo"), ("https://Foo.github.io", "github.com/foo"), ("https://foo.codeberg.page/", "codeberg.org/foo"), ("https://foo.gitlab.io/bar", "foo.gitlab.io"), ("https://sourceforge.net/projects/foo/files", "sourceforge.net/foo"), ("https://foo.sourceforge.net/", "foo.sourceforge.net"), ("https://downloads.sourceforge.net/project/foo/x.zip", "sourceforge.net/foo"), ("https://x.dl.sourceforge.net/project/foo/x.zip", "sourceforge.net/foo"), ("https://launchpad.net/foo", "launchpad.net/foo"), ("https://raw.githubusercontent.com/a/b/main/LICENSE", "github.com/a/b"),
        ] { assert_eq!(maker(u).as_deref(), Some(m), "{u}"); }
        // There's something of everybody at these.
        for u in ["https://codeload.github.com/evil/x/zip/main", "https://docs.github.com/", "https://objects.githubusercontent.com/x", "https://gist.githubusercontent.com/evil/x", "https://github.com./evil", "https://github.io/foo", "https://x.pages.github.io/", "https://a.foo.github.io/", "https://downloads.sourceforge.net/x", "https://prdownloads.sourceforge.net/foo/x.zip", "https://sf.net/projects/foo", "https://svn.code.sf.net/p/foo/x", "https://git.code.sourceforge.net/p/foo", "https://code.sourceforge.net/p/foo", "https://bugs.launchpad.net/foo", "https://code.launchpad.net/~evil/foo", "https://ppa.launchpad.net/evil/x", "https://ppa.launchpadcontent.net/evil/x", "https://a.launchpadlibrarian.net/1/x.deb"] { assert_eq!(maker(u), None, "{u}"); }
        // Somebody's pages are theirs, and so are their projects. Nobody else's are.
        let is = |a: &str, b: &str| is_among(&maker(a).unwrap(), &[maker(b).unwrap()]);
        for (a, b) in [("https://ast-grep.github.io/", "https://github.com/ast-grep/ast-grep"), ("https://foo.github.io/bar", "https://foo.github.io/"), ("https://github.com/foo/bar", "https://github.com/foo/bar/releases")] { assert!(is(a, b) && is(b, a), "{a} {b}"); }
        for (a, b) in [("https://evil.github.io/ast-grep", "https://github.com/ast-grep/ast-grep"), ("https://ast.github.io/", "https://github.com/ast-grep/ast-grep"), ("https://foo.github.io/", "https://gitlab.com/foo/bar"), ("https://github.com/foo/bar", "https://github.com/foo/baz"), ("https://foo.gitlab.io/", "https://gitlab.com/foo/bar")] { assert!(!is(a, b) && !is(b, a), "{a} {b}"); }
        assert_eq!((maker_by("A <1+a@users.noreply.github.com>"), maker_by("A <a@gitlab.com>")), (None, None));
        assert_eq!((maker_by("A <a-devel@lists.sourceforge.net>"), maker_by("A <a@users.sourceforge.net>"), maker_by("A <a@bugs.launchpad.net>")), (None, None, None));
        for u in ["", "https://github.com/foo", "https://github.com", "https://github.io", "https://s3.amazonaws.com/x", "https://x.oss-cn-hangzhou.aliyuncs.com/a", "ftp://a.org", "https://a@b.org/", "https://1.2.3.4/x", "https://localhost/x", "https://sites.google.com/x", "https://a.org:99/", "https://a.org/ b"] { assert_eq!(maker(u), None, "{u}"); }
        assert_eq!(maker_by("Tencent <QQ-Team@tencent.com>").as_deref(), Some("tencent.com"));
        assert_eq!(maker_by("me <someone@qq.com>"), None);
        assert_eq!(maker_by("Google LLC"), None);
        assert_eq!(maker_by("X (https://x.org/a)").as_deref(), Some("x.org"));
    }
    #[test]
    fn put_there_by_its_owner() {
        const SHA: &str = "145f6b3a1f9239e82e587ad60a17290227ae1b55";
        for ok in [
            "https://a.com/x", "https://a.com/%37/x~1", "https://github.com/a/b/releases/download/deadbeef/x.deb", "https://github.com/a/b/releases/download/core@13.4.0/A.Core-13.deb", "https://github.com/a/b/releases/latest/download/x", "https://www.github.com/a/b/archive/v1.2.tar.gz", "https://github.com/a/b/archive/1.4.7.tar.gz", "https://github.com/a/b/archive/app-v2.0-beta3.zip", "https://github.com/a/b/archive/refs/heads/dev.zip", "https://github.com/a/b/archive/refs/tags/v1.tar.gz", "https://github.com/a/b/archive/refs/tags/20240101.tar.gz", "https://github.com/a/b/archive/refs/tags/app/v1.zip", "https://github.com/a/b/archive/refs/heads/main.zip",
            "https://gitlab.com/a/b/-/archive/v1/b-v1.tar.gz", "https://gitlab.com/a/b/-/releases/v1/downloads/x", "https://codeberg.org/a/b/releases/download/v1/x", "https://codeberg.org/a/b/archive/v1.tar.gz", "https://gitee.com/a/b/releases/download/v1/x", "https://gitee.com/a/b/repository/archive/v1.zip", "https://bitbucket.org/a/b/downloads/a_3.jar", "https://bitbucket.org/a/b/get/v1.zip", "https://git.sr.ht/~a/b/archive/v1.tar.gz",
            "https://sourceforge.net/projects/a/files/x/1/download", "https://downloads.sourceforge.net/project/a/x.zip", "https://x.dl.sourceforge.net/project/a/1/x.zip", "https://launchpad.net/a/trunk/1.0/+download/a-1.0.tar.gz", "https://storage.googleapis.com/a-app/a-1.deb",
        ] { assert!(is_owners(ok), "{ok}"); }
        for no in [
            "archive/SHA.tar.gz", "archive/SHA.zip", "archive/145f6b3.zip", "archive/145F.zip", "archive/20240101.tar.gz", "archive/2024.zip", "archive/pull/1/head.tar.gz", "archive/refs/pull/1/head.tar.gz", "archive/refs/tags/../pull/1/head.zip", "archive/refs/tags/v1-1-g145f6b3.zip", "archive/v1-1-g145f6b3.zip", "archive/FETCH_HEAD.zip", "archive/HEAD.zip", "archive/ORIG_HEAD.tar.gz", "archive/fetch_head1.zip", "archive/1HEAD.zip", "archive/main.zip", "archive/latest.zip", "archive/a-name-that-says-nothing-at-all-1.zip", "archive/%37%30.zip", "archive/%3745f6b3.zip", "archive/SHA~0.zip", "archive/SHA^0.zip", "archive/v1@{1}.zip", "archive/v1..SHA.zip", "archive/v1", "archive//v1.zip", "archive/v1/x.zip", "archive/v1.zip?ref=SHA", "archive/v1.zip#x",
            "raw/main/x", "raw/pull/1/head/x", "raw/refs/pull/1/head/x", "raw/SHA/x", "files/1/x.zip", "suites/1/artifacts/1", "releases/download/x", "releases/download//x", "releases/download/v1/%2e%2e/x", "releases/download/a/b/x", "releases", "", "actions/runs/1/artifacts/1", "zipball/v1", "tarball/SHA",
        ] { let u = format!("https://github.com/a/b/{}", no.replace("SHA", SHA)); assert!(!is_owners(&u), "{u}"); }
        for no in [
            "https://raw.githubusercontent.com/a/b/pull/1/head/x", "https://raw.githubusercontent.com/a/b/%3745f6b3a1f9239e82e587ad60a17290227ae1b55/x", "https://raw.githubusercontent.com/a/b/v1/x", "https://github.com/%61/b/releases/download/1/x", "https://github.com//a/b/releases/download/1/x", "https://github.com/a", "https://github.com./a/b/raw/main/x",
            "https://gitlab.com/a/b/uploads/0123/x", "https://gitlab.com/a/b/-/archive/145f6b3a/x.zip", "https://gitlab.com/a/b/-/archive/refs/merge-requests/1/head/x.zip", "https://gitlab.com/a/b/-/archive/v1/x.zip?sha=145f6b3a", "https://gitlab.com/a/b/-/jobs/1/artifacts/raw/x", "https://gitlab.com/a/b/-/raw/v1/x", "https://gitlab.com/a/b/archive/v1/x.zip", "https://codeberg.org/a/b/raw/commit/145f6b3a/x", "https://codeberg.org/a/b/archive/pull/1/head.zip", "https://codeberg.org/a/b/archive/FETCH_HEAD.zip", "https://gitlab.com/a/b/-/archive/FETCH_HEAD/x.zip", "https://gitee.com/a/b/repository/archive/FETCH_HEAD.zip", "https://bitbucket.org/a/b/get/HEAD.zip", "https://git.sr.ht/~a/b/archive/HEAD.tar.gz", "https://raw.githubusercontent.com/a/b/FETCH_HEAD/x", "https://github.com/a/b/raw/FETCH_HEAD/x", "https://codeberg.org/attachments/a", "https://codeberg.org/a/b/issues/1/x", "https://gitee.com/a/b/attach_files/1/download", "https://bitbucket.org/a/b/get/145f6b3a.zip", "https://bitbucket.org/a/b/pull-requests/1/x",
            "https://sourceforge.net/p/a/bugs/1/attachment/x.zip", "https://sourceforge.net/projects/a/files/", "https://sourceforge.net/projects/a/x", "https://downloads.sourceforge.net/a/x", "https://launchpad.net/a/+bug/1/+attachment/2/+files/x", "https://launchpad.net/~a/+archive/ubuntu/b/+files/x.deb", "https://launchpad.net/a/+download", "https://savannah.gnu.org/a/x", "https://pypi.org/a/x", "ftp://a.org/x",
        ] { assert!(!is_owners(no), "{no}"); }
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
