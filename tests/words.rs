//! What's typed after its name in a terminal. None of this may open a window, or take an option for a file.
use std::process::{Command, Output};

/// Without a desktop to open a window on.
fn simi(lang: &str, args: &[&str]) -> Output { Command::new(env!("CARGO_BIN_EXE_simi")).args(args).env("LC_ALL", lang).env_remove("LANGUAGE").env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY").env("XDG_RUNTIME_DIR", "/nonexistent").output().unwrap() }

#[test]
fn options_are_answered_in_the_terminal() {
    for (l, says) in [("zh_CN.UTF-8", "用法：\n  simi"), ("en_US.UTF-8", "Usage:\n  simi"), ("de_DE.UTF-8", "Usage:"), ("C", "Usage:")] {
        for a in ["-h", "--help"] { let o = simi(l, &[a]); assert!(o.status.success() && o.stderr.is_empty() && String::from_utf8(o.stdout).unwrap().contains(says), "{l}"); }
    }
    for a in ["-V", "--version"] { let o = simi("C", &[a]); assert!(o.status.success() && String::from_utf8(o.stdout).unwrap().starts_with("simi ")); }
}
#[test]
fn no_file_is_looked_for_behind_a_wrong_option() {
    for (l, no, see) in [("zh_CN.UTF-8", "没有这个选项：", "用 simi --help 查看用法。"), ("en_US.UTF-8", "no such option: ", "See simi --help for the usage.")] {
        for a in ["--nope", "-x", "-"] { let o = simi(l, &[a]); assert_eq!((o.status.code(), String::from_utf8(o.stderr).unwrap()), (Some(2), format!("simi: {no}{a}\n{see}\n"))); }
    }
}
