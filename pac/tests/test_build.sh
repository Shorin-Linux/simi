#!/usr/bin/env bash
# 构建和安装：先后、哪些交给 sudo pacman、安装原因、没有做完时怎么办，以及不起作用的设置
source "$(dirname "$0")/lib.sh"
start_server
use_stubs
PAC="$REPO_DIR/bin/pac"
CONFIG="$XDG_CONFIG_HOME/shorin-pac/config.json"
SHELVES="$XDG_CACHE_HOME/shorin-pac/build"
run() { python3 "$TESTS_DIR/pty_run.py" -t 40 "$@" 2>&1 | plain; return "${PIPESTATUS[0]}"; }
# 依次做了什么：构建、sudo pacman，软件包只留文件名
did() { sed -nE "s/^simaur (build in .*)/\1/p; s/^sudo pacman //p" "$STUB_LOG" | sed -E "s|$SHELVES/[^ ]*/||g; s|\.pkg\.tar\.zst||g" | paste -sd'|'; }
yes_to() { : > "$STUB_LOG"; run -a '[Y/n/v]' y -- "$PAC" --no-ai -S "$@"; }

# --- 顺利的时候 ---
export FAKE_BUILD=ok
out=$(yes_to sptest-app); is "全部装上，退出码是 0" "$?" 0
is "先构建依赖，最后一次装上，新装的依赖标记为依赖" "$(did)" "build in sptest-lib|build in sptest-app|-U -- sptest-lib sptest-app|-D --asdeps -- sptest-lib"
has "列出装上的" "$out" ">> 已安装：sptest-lib sptest-app"
is "装好以后不留下构建出的软件包" "$(ls "$SHELVES")" ""
out=$(yes_to sptest-repodep)
is "软件库里的依赖最先装" "$(did)" "-S --needed --asdeps -- zz-not-installed>=2|build in sptest-lib|build in sptest-repodep|-U -- sptest-lib sptest-repodep|-D --asdeps -- sptest-lib"
yes_to --asdeps sptest-clean > /dev/null; is "--asdeps" "$(did)" "build in sptest-clean|-U -- sptest-clean|-D --asdeps -- sptest-clean"
: > "$STUB_LOG"; "$PAC" -S --noconfirm --no-ai sptest-app > /dev/null 2>&1 < /dev/null
is "--noconfirm 交给 pacman" "$(did)" "build in sptest-lib|build in sptest-app|-U --noconfirm -- sptest-lib sptest-app|-D --noconfirm --asdeps -- sptest-lib"
args=$(grep '^simaur build --json' "$STUB_LOG" | tail -n 1)
has "只构建审查过的那一份" "$args" " --id $(printf '["sptest-lib", "sptest-app"]' | sha256sum | cut -d' ' -f1) "

# --- 几个 AUR 包都能提供同一个依赖 ---
: > "$STUB_LOG"; out=$(run -a '请输入编号' '' -a '[Y/n/v]' y -- "$PAC" --no-ai -S sptest-either-user)
has "询问用哪一个" "$out" "多个 AUR 软件包可提供 sptest-either（sptest-either-user 需要）："
is "回车用默认的" "$(did)" "build in sptest-lib|build in sptest-either-user|-U -- sptest-lib sptest-either-user|-D --asdeps -- sptest-lib"
: > "$STUB_LOG"; out=$(run -a '请输入编号' 2 -a '[Y/n/v]' y -- "$PAC" --no-ai -S sptest-either-user)
is "选另一个" "$(grep -c '请输入编号' <<< "$out"):$(did)" "1:build in sptest-lib2|build in sptest-either-user|-U -- sptest-lib2 sptest-either-user|-D --asdeps -- sptest-lib2"

# --- 只装一部分、失败、中断 ---
: > "$STUB_LOG"; out=$(run -a '是否构建并安装 sptest-clean' n -a '[Y/n/v]' y -- "$PAC" --no-ai -S sptest-clean sptest-app)
is "选了不装的不构建" "$(did)" "build in sptest-lib|build in sptest-app|-U -- sptest-lib sptest-app|-D --asdeps -- sptest-lib"
export FAKE_BUILD="not sptest-app"
out=$(yes_to sptest-app sptest-clean); is "有一个构建失败，退出码是 1" "$?" 1
is "其余的照样装上" "$(did)" "build in sptest-lib|build in sptest-app|build in sptest-clean|-U -- sptest-lib sptest-clean|-D --asdeps -- sptest-lib"
has "列出没有装上的" "$out" ">> 未安装：sptest-app"
is "没有做完的留着" "$(ls "$SHELVES" | wc -l)" 1
export FAKE_BUILD="not sptest-lib"
out=$(yes_to sptest-app)
is "依赖构建失败，需要它的不构建" "$(did)" "build in sptest-lib"
has "说明为什么" "$out" "已跳过 sptest-app：依赖 sptest-lib 未安装"
export FAKE_BUILD=ok
out=$(FAKE_SUDO_RC=1 yes_to sptest-clean); is "pacman 没有装成" "$?:$(did)" "1:build in sptest-clean|-U -- sptest-clean"
has "说明没有装上" "$out" "错误：无法安装 sptest-clean。"
out=$(FAKE_SUDO_RC=1 yes_to sptest-repodep); is "软件库里的依赖没有装上就不构建" "$?:$(did)" "1:-S --needed --asdeps -- zz-not-installed>=2"
run -a '[Y/n/v]' ^C -- "$PAC" --no-ai -S sptest-repodep > /dev/null; is "提问时按 Ctrl+C" "$?" 130
: > "$STUB_LOG"; run -a '[Y/n/v]' n -- "$PAC" --no-ai -S sptest-repodep > /dev/null; is "选 n" "$?:$(did)" "0:"
is "不留临时目录" "$(ls "$TMPDIR")" ""

# --- pacman 做完了，依赖还是没有装上：例如在 IgnorePkg 里，询问时选了不装 ---
out=$(FAKE_NOT_INSTALLED="zz-not-installed>=2" yes_to sptest-repodep sptest-clean)
is "只问一次，缺少依赖的不构建，其余的照常" "$?:$(did)" "1:-S --needed --asdeps -- zz-not-installed>=2|build in sptest-lib|build in sptest-clean|-U -- sptest-lib sptest-clean|-D --asdeps -- sptest-lib"
has "说明缺少哪个" "$out" "错误：以下依赖未能安装：zz-not-installed>=2"
has "列出没有装上的" "$out" ">> 未安装：sptest-repodep"
out=$(FAKE_WAITS=lacks FAKE_NOT_INSTALLED=zz-lost yes_to sptest-clean)
is "构建时才发现缺少的也只装一次" "$?:$(did)" "1:-S --needed --asdeps -- zz-lost"
has "说明缺少哪个" "$out" "错误：以下依赖未能安装：zz-lost"
out=$(FAKE_WAITS=lacks yes_to sptest-clean); is "pacman 认为装上了，simaur 仍然要求" "$?:$(did):$(grep -c "未能安装：zz-lost" <<< "$out")" "1:-S --needed --asdeps -- zz-lost:1"
out=$(FAKE_WAITS=package yes_to sptest-clean); is "构建好的软件包也是" "$(grep -c '^simaur build ' "$STUB_LOG"):$(grep -c "未能安装：sptest-clean" <<< "$out")" "2:1"
for w in nothing garbled; do
    out=$(FAKE_WAITS=$w yes_to sptest-clean); is "没有说要装什么：$w" "$?:$(did):$(grep -c '^simaur build ' "$STUB_LOG"):$(grep -c "错误：无法读取 simaur 的构建结果。" <<< "$out")" "1::1:1"
done
out=$(FAKE_SUM=bad yes_to sptest-clean); is "软件包文件和构建时不同就不安装" "$?:$(did)" "1:build in sptest-clean"
has "说明是哪个" "$out" "错误：sptest-clean 的软件包文件已损坏或被修改，未安装。请重试。"
is "下次重新构建" "$(find "$SHELVES/sptest-clean" -name '*.zst')" ""

# --- 没有沙盒 ---
export FAKE_BUILD=stages
out=$(yes_to sptest-app)
is "需要的 AUR 依赖先装上" "$(did)" "build in sptest-lib|-U -- sptest-lib|-D --asdeps -- sptest-lib|build in sptest-app|-U -- sptest-app"
has "说明没有用沙盒" "$out" "[消息] 沙盒不可用，本次在沙盒外构建。"
export FAKE_BUILD=ok

# --- 不起作用的设置只说明一次 ---
echo 'SRCDEST=/srv/src' > "$HOME/.makepkg.conf"
note="[消息] 构建 AUR 软件包时不使用以下 makepkg 设置：SRCDEST"
has "makepkg 的设置" "$(yes_to sptest-clean)" "$note"
hasnt "只说明一次" "$(yes_to sptest-clean)" "[消息]"
has "设置有变化时再说明" "$(PKGDEST=/srv/pkg yes_to sptest-clean)" "${note/SRCDEST/PKGDEST、SRCDEST}"
rm "$HOME/.makepkg.conf"
before=$(jq -S 'del(.unused_makepkg_settings)' "$CONFIG")
unset SHORIN_PAC_AUR_URL
jq '.aur_url = "http://aur.example.org"' "$CONFIG" > "$CONFIG.new"; mv "$CONFIG.new" "$CONFIG"
out=$(yes_to sptest-clean)
has "http 的 AUR 地址" "$out" "[消息] AUR 地址必须以 https:// 开头，因此未使用 http://aur.example.org，改用 https://vaur.butterfly.so。"
has "改用 VAUR" "$out" "   https://vaur.butterfly.so/sptest-clean.git"
hasnt "只说明一次" "$(yes_to sptest-clean)" "[消息]"
is "pac config aur 显示实际使用的" "$("$PAC" config aur < /dev/null)" https://vaur.butterfly.so
"$PAC" config aur http://aur.example.org > /dev/null 2>&1; is "不能再设成 http 的" "$?" 1
"$PAC" -Ss --aururl http://aur.example.org x > "$WORK/out" 2>&1; is "--aururl 也是" "$?:$(tail -n 1 "$WORK/out")" "1:错误：AUR 地址必须以 https:// 开头。"
is "其余的设置没有动" "$(jq -S 'del(.unused_makepkg_settings, .unused_aur_url, .aur_url)' "$CONFIG")" "$before"
out=$(SHORIN_PAC_SIMAUR=/nonexistent "$PAC" --no-ai -S sptest-clean 2>&1 < /dev/null); is "没有 simaur 时说明" "$?:$(tail -n 1 <<< "$out")" "1:错误：未找到 /nonexistent，请重新安装 simi。"
