#!/usr/bin/env bash
# 默认使用 VAUR：安装 VAUR 没有的软件包，升级，连不上时改用官方 AUR
source "$(dirname "$0")/lib.sh"
start_server
use_stubs
unset SHORIN_PAC_AUR_URL
PAC="$REPO_DIR/bin/pac"
CONFIG="$XDG_CONFIG_HOME/shorin-pac/config.json"
CACHE="$XDG_CACHE_HOME/shorin-pac"
AI_LOG="$WORK/server/ai.log"; touch "$AI_LOG"
run() { python3 "$TESTS_DIR/pty_run.py" -t 40 "$@" 2>&1 | plain; return "${PIPESTATUS[0]}"; }
asked() { wc -l < "$AI_LOG"; }
reset() { : > "$STUB_LOG"; before=$(asked); }

mkdir "$WORK/bin"
cat > "$WORK/bin/pacman" <<'SH'
#!/usr/bin/env bash
case "$*" in
    -Qm) printf '%s 0.5-1\n' ${FAKE_FOREIGN:-sptest-clean sptest-new sptest-evil sptest-gone} ;;
    *) exec /usr/bin/pacman "$@" ;;
esac
SH
chmod +x "$WORK/bin/pacman"
export PATH="$WORK/bin:$PATH"

# --- VAUR 没有的 ---
reset; out=$(run -a '是否仍要安装' '' -- "$PAC" -S sptest-evil)
has "不安全：显示等级" "$out" "✘ 危险等级 9 sptest-evil"
has "不安全：显示原因" "$out" "- 第二个原因"
is "不安全：默认不安装，也不审查" "$(asked):$(built)" "$before:"
reset; out=$(run -a '是否仍要安装' y -- "$PAC" -S sptest-evil)
is "不安全：同意之后直接安装，不再审查" "$(asked):$(built)" "$before:sptest-evil"
hasnt "不安全：同意之后不再询问审查" "$out" "是否审查？"
has "从官方 AUR 下载" "$out" "   https://aur.archlinux.org/sptest-evil.git"
reset; out=$(run -a '是否仍要安装' y -a '是否审查？' y -a '是否仍要安装' n -- "$PAC" -S --ai mock sptest-evil)
is "不安全：使用 --ai 时仍然审查" "$(( $(asked) > before )):$(built)" "1:"
reset; out=$(run -a '是否仍要安装 sptest-riskylib' y -a '是否审查？' y -a '是否安装' y -a '是否构建并安装' y -- "$PAC" -S sptest-riskyapp)
is "依赖不安全：同意之后只审查其余未审查的" "$(( $(asked) - before )):$(built)" "1:sptest-lib2 sptest-riskylib"
reset; "$PAC" -S --noconfirm sptest-evil > /dev/null 2>&1 < /dev/null; is "不安全：--noconfirm 不安装" "$(built)" ""
reset; yes 2> /dev/null | "$PAC" -S sptest-evil > /dev/null 2>&1; is "不安全：yes | pac 不算同意" "$(built)" ""
reset; out=$(run -a '是否仍要安装 sptest-riskylib' n -- "$PAC" -S sptest-riskyapp)
is "依赖不安全：不安装依赖它的软件包" "$(asked):$(built)" "$before:"
reset; out=$(run -a '是否审查？' y -a '是否仍要安装' y -- "$PAC" -S sptest-new)
is "未审查：使用 AI 审查后安装" "$(( $(asked) > before )):$(built)" "1:sptest-new"
hasnt "未审查：不说已经过审查" "$out" "已经过 AI 审查"
reset; out=$(run -a '是否审查？' y -a '是否安装' y -a '是否构建并安装' y -- "$PAC" -S sptest-lib2 sptest-clean)
is "混在一起：只审查 VAUR 没有的" "$(( $(asked) - before )):$(built)" "1:sptest-clean sptest-lib2"
has "混在一起：说明哪些来自 VAUR" "$out" "以下软件包来自 VAUR，已经过 AI 审查：sptest-clean"
has "两边都没有" "$("$PAC" -S --aur sptest-no-such 2>&1 < /dev/null)" "未找到 AUR 软件包 sptest-no-such"

# --- 升级 ---
reset; out=$("$PAC" -Sua --noconfirm 2>&1 < /dev/null | plain)
has "升级：不安全的只警告" "$out" "警告：sptest-evil：VAUR 判定为不安全（危险等级 9），不会升级"
has "升级：两边都没有的" "$out" "警告：不在 AUR 中的软件包：sptest-gone"
has "升级：标出未审查" "$(grep -E '^   sptest-new .*->' <<< "$out")" "[未审查]"
is "升级：不安全的不构建，--noconfirm 时中风险的也不构建" "$(built)" sptest-clean
is "-Qua 不列出不安全的" "$("$PAC" -Qua 2> /dev/null | cut -d' ' -f1 | sort | xargs)" "sptest-clean sptest-new"
hasnt "--ignore 的不警告" "$("$PAC" -Sua --noconfirm --ignore sptest-evil 2>&1 < /dev/null)" "不会升级"

# --- VAUR 的版本不够新 ---
reset; out=$(run -a '是否审查？' y -a '是否安装' y -a '是否构建并安装' y -- "$PAC" -S sptest-needsnew)
has "VAUR 的依赖版本不够新时用官方 AUR 的" "$out" "   https://aur.archlinux.org/sptest-oldlib.git"
is "只审查官方 AUR 的依赖，并先构建它" "$(( $(asked) - before )):$(built)" "1:sptest-oldlib"
has "其余的仍然来自 VAUR" "$out" "以下软件包来自 VAUR，已经过 AI 审查：sptest-needsnew"

# --- 官方 AUR 连不上，或者问不到 VAUR 的判定 ---
export FAKE_OFFICIAL_DOWN=1
out=$("$PAC" -Sua --noconfirm 2>&1 < /dev/null | plain)
has "官方 AUR 连不上时列出没有检查的" "$out" "警告：无法连接官方 AUR，未检查更新：sptest-new sptest-evil sptest-gone"
has "-Qua 也列出没有检查的" "$("$PAC" -Qua 2>&1)" "未检查更新：sptest-new"
has "-Si 说明官方 AUR 连不上" "$("$PAC" -Si sptest-new 2>&1)" "无法连接官方 AUR"
has "预览说明官方 AUR 连不上" "$("$PAC" --aur-info sptest-new "$WORK" 2>&1)" "无法连接官方 AUR"
left="sptest-new sptest-evil sptest-gone"
only() { FAKE_FOREIGN="sptest-new sptest-gone" "$PAC" "$@" 2>&1 < /dev/null | plain; }
is "VAUR 一个都没有时，说明连不上的是官方 AUR" "$(only -Qua)" "错误：无法连接 AUR（https://aur.archlinux.org）。"
has "-Sua 也是" "$(only -Sua --noconfirm)" "错误：无法连接 AUR（https://aur.archlinux.org）。"
has "安装时也是" "$("$PAC" -S sptest-new 2>&1 < /dev/null)" "无法连接 AUR（https://aur.archlinux.org）"
is "只有一部分没有问到时，不说连不上" "$(FAKE_OFFICIAL_SAYS="" "$PAC" -Qua 2>&1 > /dev/null | plain)" "警告：未能检查更新的软件包：$left"
is "官方 AUR 返回错误时也不说连不上" "$(FAKE_OFFICIAL_SAYS=server "$PAC" -Qua 2>&1 > /dev/null | plain)" "警告：未能检查更新的软件包：$left"
is "官方 AUR 嫌请求过多" "$(FAKE_OFFICIAL_SAYS=busy "$PAC" -Qua 2>&1 > /dev/null | plain)" "警告：官方 AUR 拒绝了请求，因为请求过多。未检查更新：$left"
is "都没有问到时也这样说" "$(FAKE_OFFICIAL_SAYS=busy only -Qua)" "错误：AUR（https://aur.archlinux.org）拒绝了请求，因为请求过多。请稍后重试。"
is "返回错误时也这样说" "$(FAKE_OFFICIAL_SAYS=server only -Qua)" "错误：AUR（https://aur.archlinux.org）未返回有效内容，请稍后重试。"
is "安装时嫌请求过多" "$(FAKE_OFFICIAL_SAYS=busy "$PAC" -S sptest-new 2>&1 < /dev/null | plain | grep -c "错误：AUR（https://aur.archlinux.org）拒绝了请求")" 1
unset FAKE_OFFICIAL_DOWN
rm -f "$CACHE/aur_unsafe.txt"
has "问不到判定时预览里说明" "$(FAKE_STATUS_DOWN=1 "$PAC" --aur-info sptest-evil "$WORK")" "无法查询 VAUR 对此软件包的判定"
has "下次再问，不用不完整的结果" "$("$PAC" --aur-info sptest-evil "$WORK")" "危险等级 9"
echo "sptest-other 5" > "$CACHE/aur_unsafe.txt"; touch -d '30 days ago' "$CACHE/aur_unsafe.txt"
has "-Ss 会更新过期的名单" "$("$PAC" -Ss --aur sptest-evil)" "[危险等级 9]"

# --- VAUR 连不上 ---
export FAKE_VAUR_DOWN=1
reset; out=$("$PAC" -Sua --noconfirm 2>&1 < /dev/null | plain)
has "连不上时，判过不安全的仍然不升级" "$out" "警告：sptest-evil：VAUR 判定为不安全（危险等级 9），不会升级"
hasnt "连不上时，判过不安全的不构建" "$(built)" "sptest-evil"
reset; out=$(run -a '是否仍要安装' '' -- "$PAC" -S sptest-evil)
is "连不上时，判过不安全的默认不安装" "$(asked):$(built)" "$before:"
reset; out=$(run -a '是否仍要安装' y -- "$PAC" -S sptest-evil)
is "连不上时，同意之后也不再审查" "$(asked):$(built)" "$before:sptest-evil"
has "连不上时，预览仍然写明不安全" "$("$PAC" --aur-info sptest-evil /nonexistent)" "危险等级 9"
has "连不上时，-Ss 仍然标出不安全" "$("$PAC" -Ss --aur sptest-evil 2>/dev/null)" "[危险等级 9]"
reset; out=$(run -a '是否审查？' y -a '是否安装' y -- "$PAC" -S sptest-clean)
has "连不上时说明" "$out" "警告：无法连接 VAUR，本次使用官方 AUR。"
is "连不上时恢复 AI 审查" "$(( $(asked) > before )):$(built)" "1:sptest-clean"
has "连不上时从官方 AUR 下载" "$out" "   https://aur.archlinux.org/sptest-clean.git"
is "设置没有改变" "$(jq -r '.aur_url // "默认"' "$CONFIG")" "默认"
