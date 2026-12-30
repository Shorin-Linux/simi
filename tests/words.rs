//! What's typed after its name in a terminal. None of this may open a window, or take an option for a file.
use std::process::{Command, Output};

/// Without a desktop to open a window on.
fn simi(args: &[&str]) -> Output { Command::new(env!("CARGO_BIN_EXE_simi")).args(args).env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY").env("XDG_RUNTIME_DIR", "/nonexistent").output().unwrap() }

#[test]
fn options_are_answered_in_the_terminal() {
    for a in ["-h", "--help"] { let o = simi(&[a]); assert!(o.status.success() && o.stderr.is_empty() && String::from_utf8(o.stdout).unwrap().contains("用法：\n  simi")); }
    for a in ["-V", "--version"] { let o = simi(&[a]); assert!(o.status.success() && String::from_utf8(o.stdout).unwrap().starts_with("simi ")); }
}
#[test]
fn no_file_is_looked_for_behind_a_wrong_option() {
    for a in ["--nope", "-x", "-"] { let o = simi(&[a]); assert_eq!(o.status.code(), Some(2)); assert_eq!(String::from_utf8(o.stderr).unwrap(), format!("simi: 没有这个选项：{a}\n用 simi --help 查看用法。\n")); }
}
