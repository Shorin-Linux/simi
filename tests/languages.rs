//! Whatever is said in Chinese is said in English too.
use std::path::Path;

/// Chinese that isn't said: the file, how it begins, and why.
const NOT_SAID: [(&str, &str); 3] = [
    // An entry has both languages in it, for whoever reads it.
    ("entry.rs", "\"\\n[Desktop Action"),
    // What other people's entries are called in either language is looked for.
    ("pick.rs", ""),
    // How the table is written.
    ("table.rs", "\" 含 \""),
];

fn walk(d: &Path, bad: &mut Vec<String>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let (p, name) = (e.path(), e.file_name().into_string().unwrap());
        if p.is_dir() { walk(&p, bad); continue; }
        if !name.ends_with(".rs") { continue; }
        for (n, t) in qingqi::lang::unpaired(&std::fs::read_to_string(&p).unwrap()) {
            if !NOT_SAID.iter().any(|(f, x)| p.ends_with(Path::new("src").join(f)) && t.starts_with(x)) { bad.push(format!("{}:{n}: {t}", p.display())); }
        }
    }
}
#[test]
fn nothing_is_only_in_chinese() {
    let mut bad = vec![];
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut bad);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
