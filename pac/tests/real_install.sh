#!/usr/bin/env bash
# 真的构建、安装、升级、卸载一遍（AUR 和 AI 仍然是假服务器）。
# 会改动系统，所以只能用 root 在一次性的 Arch 容器里运行，需要 bubblewrap，容器要能创建命名空间。
# 用真的 simaur，先在 simi 的目录里构建：cargo build --locked -p simaur --bin simaur。例如：
#   docker run --rm --privileged -v "$PWD:/src:ro" archlinux:base-devel bash -c \
#     'pacman -Syu --noconfirm --needed git jq fzf python procps-ng bubblewrap &&
#      SHORIN_PAC_SIMAUR=/src/target/debug/simaur /src/pac/tests/real_install.sh'
set -uo pipefail

if [[ "${1:-}" != --as-user ]]; then
    if (( EUID != 0 )) || [[ ! -e /.dockerenv && ! -e /run/.containerenv && "${CI:-}" != true ]]; then
        echo "这个测试会真的安装和卸载软件包，只能用 root 在一次性的容器里运行。" >&2
        exit 1
    fi
    id tester > /dev/null 2>&1 || useradd -m tester
    # 只有 pacman 不用密码：别的都不该用 root 运行
    echo 'tester ALL=(ALL) NOPASSWD: /usr/bin/pacman' > /etc/sudoers.d/tester
    # simaur 只连 https，所以让系统信任这个假镜像
    tls=$(mktemp -d)
    echo '127.0.0.1 mirror.example.org' >> /etc/hosts
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 2 -keyout "$tls/key.pem" -out "$tls/cert.pem" -subj /CN=test \
        -addext subjectAltName=DNS:mirror.example.org -addext basicConstraints=critical,CA:TRUE 2> /dev/null && trust anchor --store "$tls/cert.pem" || exit 1
    install -m 644 /dev/null "$tls/port"; chown tester "$tls/port"; chmod 755 "$tls"
    python3 "$(dirname "$0")/https_front.py" "$tls" & front=$!
    until (: < /dev/tcp/127.0.0.1/443) 2> /dev/null; do kill -0 "$front" || exit 1; sleep 0.1; done
    runuser -u tester -- env FRONT_PORT="$tls/port" "$0" --as-user; result=$?
    kill "$front"
    exit "$result"
fi

source "$(dirname "$0")/lib.sh"
start_server
cp "$WORK/server/port" "$FRONT_PORT"
# 只有 fzf 是假的；sudo、pacman、simaur、makepkg 都是真的
mkdir "$WORK/bin"
cp "$TESTS_DIR/stubs/fzf" "$WORK/bin/"
export PATH="$WORK/bin:$PATH"
installed() { pacman -Qq "$@" 2> /dev/null | xargs; }
run() {
    # 问到要不要审查、低风险的、pacman 的确认都答 y；中、高风险的直接回车（不装）
    python3 "$TESTS_DIR/pty_run.py" -t 120 -a '[Y/n/m]' y -a '[Y/n/s]' y -a '[y/N]' '' -a '[Y/n]' y -- "$@" 2>&1 | plain
    return "${PIPESTATUS[0]}"
}

select_aur sptest-app
out=$(run "$REPO_DIR/bin/pac"); is "安装带 AUR 依赖的包" "$?" 0
is "包和依赖都装上了" "$(installed sptest-app sptest-lib)" "sptest-app sptest-lib"
[[ "$(installed sptest-app)" ]] || bad "安装过程" "$out"
is "你选的包标记为单独安装" "$(pacman -Qqe sptest-app 2> /dev/null)" sptest-app
is "AUR 依赖标记为作为依赖安装" "$(pacman -Qqd sptest-lib 2> /dev/null)" sptest-lib
is "一起安装，只确认一次" "$(grep -c '^\$ sudo pacman -U ' <<< "$out")" 1
is "在沙盒里构建" "$(grep -c '沙盒' <<< "$out")" 0
is "装好以后不留下构建出的软件包" "$(ls "$XDG_CACHE_HOME/shorin-pac/build" 2>&1)" ""

select_aur sptest-clean sptest-nodep sptest-evil
out=$(run "$REPO_DIR/bin/pac"); is "一批里有装不了的包，退出码是 1" "$?" 1
is "能装的装上，高风险和解析失败的没有装" "$(installed sptest-clean sptest-nodep sptest-evil)" sptest-clean
has "最后列出没有装上的包" "$out" ">> 未安装：sptest-nodep"

# 先装一个旧版本，再用 pac -u 升级
mkdir "$WORK/old"
python3 - "$WORK/server/git/sptest-binary/PKGBUILD" "$WORK/old/PKGBUILD" <<'PY'
import sys
open(sys.argv[2], "w").write(open(sys.argv[1]).read().replace("pkgver=1.0", "pkgver=0.5"))
PY
(cd "$WORK/old" && makepkg -f && sudo pacman -U --noconfirm ./*.pkg.tar*) > "$WORK/old.log" 2>&1 || bad "装旧版本" "$(cat "$WORK/old.log")"
is "旧版本已装" "$(pacman -Q sptest-binary 2> /dev/null)" "sptest-binary 0.5-1"
out=$(run "$REPO_DIR/bin/pac" -u); is "pac -u" "$?" 0
is "pac -u 之后是新版本" "$(pacman -Q sptest-binary 2> /dev/null)" "sptest-binary 1.0-1"

# pacman 式的用法；没有人回答问题时（--noconfirm）也不会装上高风险的包
"$REPO_DIR/bin/pac" -Rns --noconfirm sptest-clean > "$WORK/cli.log" 2>&1; is "pac -Rns" "$?:$(installed sptest-clean)" "0:"
"$REPO_DIR/bin/pac" -Sy --noconfirm --needed tree sptest-clean sptest-evil >> "$WORK/cli.log" 2>&1 < /dev/null
is "pac -S 同时装官方源和 AUR 的包" "$(installed tree sptest-clean sptest-evil)" "tree sptest-clean"
[[ "$(installed sptest-clean)" ]] || bad "pac -S 的过程" "$(cat "$WORK/cli.log")"
out=$("$REPO_DIR/bin/pac" -Syu --noconfirm 2>&1 < /dev/null); is "pac -Syu" "$?" 0
has "pac -Syu 也检查 AUR" "$out" "没有可升级的 AUR 软件包"

FAKE_FZF='PKG: aur sptest-app 1.0-1' run "$REPO_DIR/bin/pacr" --no-clean > "$WORK/pacr.log"
is "pacr 卸载时连同不再需要的依赖" "$(installed sptest-app sptest-lib)" ""
is "没有留下临时目录" "$(ls "$TMPDIR")" ""
