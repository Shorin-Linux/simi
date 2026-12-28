//! Which of two versions is newer, and what satisfies what, as pacman sees it.

use std::cmp::Ordering;

/// As rpmvercmp in libalpm.
fn part(a: &str, b: &str) -> Ordering {
    if a == b { return Ordering::Equal; }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    let word = |s: &[u8], from: usize, f: fn(&u8) -> bool| from + s[from..].iter().take_while(|c| f(c)).count();
    let sign: fn(&u8) -> bool = |c| !c.is_ascii_alphanumeric();
    while i < a.len() && j < b.len() {
        let (p, q) = (word(a, i, sign), word(b, j, sign));
        let (m, n) = (p - i, q - j);
        (i, j) = (p, q);
        if i == a.len() || j == b.len() { break; }
        if m != n { return m.cmp(&n); }
        let digits = a[i].is_ascii_digit();
        let kind: fn(&u8) -> bool = if digits { u8::is_ascii_digit } else { u8::is_ascii_alphabetic };
        let (p, q) = (word(a, i, kind), word(b, j, kind));
        // A number is newer than letters.
        if q == j { return if digits { Ordering::Greater } else { Ordering::Less }; }
        let cut = |s: &[u8]| if digits { s.iter().position(|c| *c != b'0').map_or(vec![], |n| s[n..].to_vec()) } else { s.to_vec() };
        let (x, y) = (cut(&a[i..p]), cut(&b[j..q]));
        let o = if digits { x.len().cmp(&y.len()).then(x.cmp(&y)) } else { x.cmp(&y) };
        if o != Ordering::Equal { return o; }
        (i, j) = (p, q);
    }
    match (i < a.len(), j < b.len()) {
        (false, false) => Ordering::Equal,
        // What's left is letters, as in 1.0rc after 1.0: that one is older. Anything else makes it newer.
        (true, _) => if a[i].is_ascii_alphabetic() { Ordering::Less } else { Ordering::Greater },
        (_, true) => if b[j].is_ascii_alphabetic() { Ordering::Greater } else { Ordering::Less },
    }
}

/// Epoch, version and release. Without a release there's none to compare.
fn split(v: &str) -> (&str, &str, Option<&str>) {
    let (e, r) = v.split_once(':').filter(|(e, _)| e.bytes().all(|b| b.is_ascii_digit())).unwrap_or(("0", v));
    let (v, rel) = r.rsplit_once('-').map_or((r, None), |(v, r)| (v, Some(r)));
    (if e.is_empty() { "0" } else { e }, v, rel)
}
pub fn compare(a: &str, b: &str) -> Ordering {
    if a == b { return Ordering::Equal; }
    let (a, b) = (split(a), split(b));
    part(a.0, b.0).then_with(|| part(a.1, b.1)).then_with(|| if let (Some(x), Some(y)) = (a.2, b.2) { part(x, y) } else { Ordering::Equal })
}

/// "gtk3>=3.24" in its parts.
pub fn wish(s: &str) -> (&str, &str, &str) {
    let s = s.split_once(": ").map_or(s, |x| x.0);
    let Some(i) = s.find(['<', '>', '=']) else { return (s, "", "") };
    let n = if s[i + 1..].starts_with('=') { 2 } else { 1 };
    (&s[..i], &s[i..i + n], &s[i + n..])
}
fn holds(have: &str, op: &str, want: &str) -> bool {
    let o = compare(have, want);
    match op { "" => true, "=" => o == Ordering::Equal, ">=" => o != Ordering::Less, "<=" => o != Ordering::Greater, ">" => o == Ordering::Greater, "<" => o == Ordering::Less, _ => false }
}
/// Whether a package satisfies a dependency or runs into a conflict, by its name or what it provides.
pub fn fits(name: &str, version: &str, provides: &[String], dep: &str) -> bool {
    let (n, op, v) = wish(dep);
    if n == name && holds(version, op, v) { return true; }
    provides.iter().any(|p| { let (pn, _, pv) = wish(p); pn == n && (op.is_empty() || !pv.is_empty() && holds(pv, op, v)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn as_pacman_compares() {
        let v = ["1.0-1", "1.0-2", "1.0", "1.0.0-1", "1.0.1-1", "1.0rc1-1", "1.0beta-1", "1:0.1-1", "0:1.0-1", "2:0-1", "1.10-1", "1.9-1", "1.09-1", "1.0.a-1", "1.0+r3-1", "1.0_2-1", "1.0..1-1", "20240101-1", "r46.abc-1", "1.0-1.1", "a-1", "1.a-1", "1..-1", "", "1.0.-1", "4.1.0_beta2-1"];
        for a in v { for b in v {
            if a.is_empty() || b.is_empty() { continue; }
            let o = compare(a, b);
            assert_eq!(o, compare(b, a).reverse(), "{a} {b}");
            let Ok(r) = std::process::Command::new("vercmp").args([a, b]).output() else { continue };
            assert_eq!(String::from_utf8_lossy(&r.stdout).trim(), (o as i8).to_string(), "{a} {b}");
        } }
    }
    #[test]
    fn what_satisfies() {
        let p = ["libfoo.so=2-64".to_string(), "bar".into(), "baz=1.5".into()];
        for (d, r) in [("foo", true), ("foo>=1", true), ("foo<1", false), ("bar", true), ("bar>1", false), ("baz>=1.4", true), ("baz=1.6", false), ("libfoo.so=2-64", true), ("other", false), ("foo: for this and that", true)] { assert_eq!(fits("foo", "1.2-3", &p, d), r, "{d}"); }
    }
}
