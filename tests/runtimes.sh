#!/bin/bash
# Makes a repository with small runtimes and programs in the current folder, installs some of them for the user, and runs a test there. The places are what the environment says.
[ "$FLATPAK_USER_DIR" = "$PWD/user" ] && [ "$FLATPAK_SYSTEM_DIR" = "$PWD/system" ] || exit 1
A=$(uname -m) L=$'\nautodelete=true'
new() { # metadata, branch, more for flatpak
    d=$(mktemp -d "$PWD/x.XXXX"); mkdir "$d/files" "$d/usr" "$d/export"; echo "$1" > "$d/metadata"; head -c 9000 /dev/urandom | tee "$d/files/own" > "$d/usr/own"
    flatpak build-export "${@:3}" repo "$d" "$2" > /dev/null
}
base() { new "[Runtime]
name=org.t.$1
runtime=org.t.$1/$A/$2
$3" "$2" --runtime "${@:4}"; }
more() { base "$1" "$2" "[ExtensionOf]
ref=runtime/org.t.$3"; }
app() { new "[Application]
name=org.a.$1
runtime=org.t.$2
[Extension org.a.$1.Locale]
directory=l$L" stable; }
set -e
GL="[Extension org.t.GL]
directory=gl
version=9
subdirectories=true"
base Platform 1 "[Extension org.t.Platform.Locale]
directory=l$L
[Extension org.t.Codecs]
directory=c
version=9
$GL"
base Platform 2 "$GL"
base Old 1 "" --end-of-life=old
base Unneeded 1
more Platform.Locale 1 "Platform/$A/1"; more Codecs 9 "Platform/$A/1"; more GL.default 9 "Platform/$A/1"
app One "Platform/$A/1"; app Two "Platform/$A/1"; app Three "Platform/$A/2"; app Aged "Old/$A/1"
new "[Runtime]
name=org.a.Three.Locale
[ExtensionOf]
ref=app/org.a.Three/$A/stable" stable --runtime
flatpak build-update-repo repo > /dev/null
flatpak remote-add --user --no-gpg-verify t "file://$PWD/repo"
flatpak install --user -y --noninteractive --no-auto-pin t org.a.{One,Two,Three,Aged} org.t.Unneeded org.t.GL.default > /dev/null
exec "$1" "$2" --exact --nocapture
