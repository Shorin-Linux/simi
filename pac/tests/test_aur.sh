#!/usr/bin/env bash
# lib/aur.sh：RPC、读取安装计划、makepkg 的设置、构建出的软件包放在哪里
source "$(dirname "$0")/lib.sh"
start_server
use_stubs
declare -A MSG
while IFS= read -r line; do eval "$line"; done < <(sed -n '/IS_CHINESE_LOCALE" == true/,/^else$/p' "$REPO_DIR/bin/pac" | grep -E '^ +MSG\[(AUR|UPG)_')
CACHE_DIR="$XDG_CACHE_HOME/shorin-pac" ORIGINAL_LANG=zh_CN.UTF-8 TMP_DIR="$TMPDIR/pac"
plan() { rm -rf -- "$TMP_DIR"; mkdir -p "$TMP_DIR"; aur_resolve "$@"; }
source "$REPO_DIR/lib/aur.sh"

mapfile -t many < <(seq -f 'sptest-bulk%g' 1 450)
is "一次查 450 个包（结果远超 128 KB）" "$(aur_rpc_info "${many[@]}" | jq length 2>&1)" 450
is "查不到的包返回空列表" "$(aur_rpc_info sptest-does-not-exist)" "[]"

plan sptest-app > "$WORK/out" 2>&1
is "你选的包在前，需要它们的写在依赖上" "${AUR_BASE_LIST[*]}:${AUR_BASE_REQBY[sptest-lib]}:${AUR_BASE_REQBY[sptest-app]}" "sptest-app sptest-lib:sptest-app:"
is "AUR 依赖排在前面构建" "${AUR_BASE_ORDER[*]}" "sptest-lib sptest-app"

plan sptest-clean sptest-nodep sptest-app > "$WORK/out" 2>&1
is "一个包解析失败，其他包继续" "$?:${AUR_BASE_ORDER[*]}" "0:sptest-clean sptest-lib sptest-app"
is "记下跳过了哪个" "${AUR_UNRESOLVED[*]}" sptest-nodep
has "说明跳过的原因" "$(plain < "$WORK/out")" "已跳过 sptest-nodep"

plan sptest-clean sptest-no-such-package > "$WORK/out" 2>&1
is "AUR 里没有的包也只跳过它" "$?:${AUR_BASE_ORDER[*]}:${AUR_UNRESOLVED[*]}" "0:sptest-clean:sptest-no-such-package"

plan sptest-cycle1 sptest-clean > "$WORK/out" 2>&1
is "循环依赖只跳过循环里的包" "$?:${AUR_BASE_ORDER[*]}:${AUR_UNRESOLVED[*]}" "0:sptest-clean:sptest-cycle1"

plan sptest-nodep > "$WORK/out" 2>&1
is "一个都装不了时返回失败" "$?" 1

plan sptest-riskyapp > "$WORK/out" 2>&1
AUR_DECISION=([sptest-riskyapp]=reviewed [sptest-riskylib]=skip [sptest-lib2]=reviewed)
aur_propagate_skips > /dev/null
aur_drop_unneeded
is "依赖没装上的包和它带来的其他依赖都不构建" "${AUR_DECISION[sptest-riskyapp]} ${AUR_DECISION[sptest-lib2]}" "skip skip"

plan --x 'a b' '../c' > "$WORK/out" 2>&1
is "不是包名的一律查不到" "$?:${AUR_UNRESOLVED[*]}" "1:--x a b ../c"

# --- makepkg 的设置 ---
unused() { aur_unused_settings | xargs; }
is "什么都没有设置" "$(unused)" ""
printf '%s\n' 'MAKEFLAGS=-j3' 'SRCDEST=/srv/src' 'BUILDENV=(!distcc color ccache check !sign)' 'COMPRESSZST=(zstd -19)' 'export GOFLAGS=-v' '# PKGDEST=/srv/x' > "$HOME/.makepkg.conf"
is "列出不起作用的，起作用的和注释掉的不列" "$(unused)" "SRCDEST ccache COMPRESSZST GOFLAGS"
is "环境变量里的也算" "$(PKGDEST=/x BUILDDIR=/y unused)" "PKGDEST SRCDEST BUILDDIR ccache COMPRESSZST GOFLAGS"
conf() { aur_write_conf && bash -c 'source "$1"; echo "$MAKEFLAGS|$PACKAGER"' - "$TMP_DIR/makepkg.conf"; }
is "配置文件里的 MAKEFLAGS 优先于环境变量" "$(MAKEFLAGS=-j9 PACKAGER='A "b" <c@d>' conf)" '-j3|A "b" <c@d>'
cp /etc/makepkg.conf "$HOME/.makepkg.conf"
is "和系统的配置相同时什么都不列" "$(unused)" ""
is "没有写 MAKEFLAGS 时用环境变量的" "$(MAKEFLAGS='-j9 -s' conf)" "-j9 -s|"
echo 'if' > "$HOME/.makepkg.conf"; aur_write_conf 2> "$WORK/out"; is "配置文件有语法错误时不构建" "$?" 1; has "并说明在哪里" "$(cat "$WORK/out")" ".makepkg.conf"
mkdir -p "$XDG_CONFIG_HOME/pacman"; echo 'PACKAGER=xdg' > "$XDG_CONFIG_HOME/pacman/makepkg.conf"
is "先看 ~/.config/pacman/makepkg.conf" "$(conf)" "|xdg"
rm -r "$XDG_CONFIG_HOME/pacman" "$HOME/.makepkg.conf"

# --- 构建出的软件包放在哪里 ---
shelf() { aur_open_shelf "$@"; echo "${AUR_SHELF#"$AUR_BUILD_ROOT/"}"; }
is "只有一个目标时用它的名字" "$(shelf sptest-app)" sptest-app
is "几个目标时和先后无关" "$(shelf b a c)" "$(shelf c b a)"
fill() { local d; for d; do mkdir -p "$AUR_BUILD_ROOT/$d/ro"; touch "$AUR_BUILD_ROOT/$d/"{.simaur,ro/f}; chmod 555 "$AUR_BUILD_ROOT/$d/ro"; done; }
left() { find "$AUR_BUILD_ROOT" -mindepth 1 -maxdepth 1 -printf "%f\n" | sort | xargs; }
fill now old yay; rm "$AUR_BUILD_ROOT/yay/.simaur"; touch -d '2 days ago' "$AUR_BUILD_ROOT/old"
shelf now > /dev/null; is "没有做完的留着，超过一天的删掉" "$(left)" "now yay"
shelf yay > /dev/null; is "以前的构建目录不用" "$(left)" now
fill busy; touch -d '2 days ago' "$AUR_BUILD_ROOT/busy"; flock "$AUR_BUILD_ROOT/busy" bash -c 'touch "$1"; sleep 1' - "$WORK/held" &
holder=$!
until [[ -e "$WORK/held" ]]; do sleep 0.05; done; shelf now > /dev/null; is "另一个 pac 正在用的不删" "$(left)" "busy now"; wait "$holder"
touch -d '1 hour ago' "$AUR_BUILD_ROOT/now"; (( $(stat -c %Y /var/lib/pacman/local) < $(date +%s) - 3600 )) || { shelf now > /dev/null; is "之后系统里装过别的软件包，就重新构建" "$(left)" ""; }
