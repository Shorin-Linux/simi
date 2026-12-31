# shellcheck shell=bash
# lib/aur.sh — pac 的 AUR 部分：搜索、列表、预览，以及安装和升级，不依赖 paru / yay。
#
# 由 bin/pac source，用到 pac 里的 MSG、CACHE_DIR、TMP_DIR、ORIGINAL_LANG。
# 解析依赖、下载构建文件、在沙盒中构建、检查更新都由 simaur 完成，问不问、装不装由 pac 决定：
#   simaur fetch   把安装计划和构建文件存进一个目录，审查的就是这个目录里的文件
#   simaur build   从这个目录构建，文件有改动就不构建；它不安装任何东西
#   sudo pacman    先装软件库里的依赖，最后一次装上构建出的软件包，只有这里需要 root
# 计划以 pkgbase 为单位，一个 pkgbase 审查、构建一次。

# AUR 地址：环境变量 SHORIN_PAC_AUR_URL > pac config aur 里存的 aur_url > VAUR。只接受 https。
# 包列表（packages.gz）、RPC（/rpc/v5）、git 仓库（/<pkgbase>.git）都从这一个地址派生，
# 所以只接受实现了 aurweb 这三样接口的镜像。
#
# VAUR 只收录审查过的包，所以用它时每个包各有来源（JSON 里的 Source、AUR_BASE_SOURCE）：
#   vaur  VAUR 审查过的，从 VAUR 下载，不再用 AI 审查；
#   aur   其余的，从官方 AUR 下载。VAUR 判为不安全的要用户明确同意，同意后不再审查；还没审查完的照常用 AI 审查。
# VAUR 连不上时用官方 AUR，上次取到的不安全名单仍然有效。
AUR_OFFICIAL_URL="https://aur.archlinux.org"
AUR_VAUR_URL="https://vaur.butterfly.so"
aur_configured_url() {
    jq -r '.aur_url // empty' "${XDG_CONFIG_HOME:-$HOME/.config}/shorin-pac/config.json" 2>/dev/null || true
}
AUR_URL="${SHORIN_PAC_AUR_URL:-$(aur_configured_url)}"
AUR_URL="${AUR_URL%/}"
AUR_BAD_URL=""   # 设置了、但不能用的地址，见 bin/pac 的 vaur_notice
if [[ -n "$AUR_URL" && "$AUR_URL" != https://* ]]; then AUR_BAD_URL="$AUR_URL" AUR_URL=""; fi
AUR_URL="${AUR_URL:-$AUR_VAUR_URL}"

aur_is_vaur() { [[ "$AUR_URL" == "$AUR_VAUR_URL" ]]; }   # 只认这一个地址，必须是 https

AUR_SOURCE_CHECKED=false
AUR_FALLBACK=false   # VAUR 连不上，这一次用官方 AUR
AUR_NO_ANSWER=""     # 检查更新时官方 AUR 没有正常回应的原因：offline、server、busy
aur_select_source() {
    # 访问 AUR 之前调用，每次运行只检查一次。只看服务本身是否可用，查不到某个包不算
    [[ "$AUR_SOURCE_CHECKED" == false ]] || return 0
    AUR_SOURCE_CHECKED=true
    aur_is_vaur || return 0
    if curl -gsf --connect-timeout 5 --max-time 10 "$AUR_URL/rpc/v5/info?arg[]=yay" 2>/dev/null \
        | jq -e '.resultcount | type == "number"' >/dev/null 2>&1; then return 0; fi
    AUR_URL="$AUR_OFFICIAL_URL"
    AUR_FALLBACK=true
    printf '\n%b\n' "${MSG[AUR_FALLBACK]}" >&2
}
# 只用和 pac 一起安装的 simaur，它的版本由打包时定下
AUR_SIMAUR="${SHORIN_PAC_SIMAUR:-/usr/lib/simi/simaur}"
AUR_BUILD_ROOT="${CACHE_DIR}/build"     # 构建出的软件包，装上以后就删掉
AUR_SRC_ROOT="${CACHE_DIR}/sources"     # 下载的源码，每个 pkgbase 一个目录

declare -A AUR_PKG_BASE=()       # 计划里的 AUR 包名 → pkgbase
declare -A AUR_IS_TARGET=()      # 用户点名要装的包名 → 1
declare -A AUR_BASE_NAMES=()     # pkgbase → 要用到的包名（空格分隔）
declare -A AUR_BASE_EDGES=()     # pkgbase → 它依赖的其他 pkgbase（空格分隔）
declare -A AUR_BASE_REQBY=()     # pkgbase → 最先需要它的包名；目标包为空
declare -A AUR_BASE_VERSION=()   # pkgbase → 版本
declare -A AUR_BASE_REPO_DEPS=() # pkgbase → 要从软件库装的依赖串（换行分隔）
declare -A AUR_DECISION=()       # pkgbase → reviewed | unreviewed | skip
AUR_BASE_LIST=()                 # pkgbase，你选的在前
AUR_BASE_ORDER=()                # 构建顺序：被依赖的在前
AUR_UNRESOLVED=()                # 装不了而跳过的目标包名
AUR_PLAN_DIR=""                  # 安装计划和构建文件所在的目录，每个 pkgbase 一个子目录
AUR_PLAN_FILE=""                 # simaur 输出的计划，比目录里的 plan.json 多了修改历史
AUR_REBUILD=true                 # 已经是最新版本的也重新构建
AUR_OUTDATED=()                  # 见 aur_outdated
# 下面几项只在使用 VAUR 时有内容
declare -A AUR_BASE_SOURCE=()    # pkgbase → vaur | aur
declare -A AUR_BASE_DANGER=()    # VAUR 判为不安全的 pkgbase → 危险等级（1–10）
declare -A AUR_BASE_FINDINGS=()  # 同上 → 原因

aur_gray() { printf '\033[90m%s\033[0m\n' "$*"; }
pac_note() { printf '\033[1;34m[%s]\033[0m %s\n' "${MSG[TAG_INFO]}" "$*"; }

aur_pacman() {
    # 需要 root 的 pacman 操作；本身就是 root 时不套 sudo
    [[ "${NOCONFIRM:-false}" != true ]] || set -- "$1" --noconfirm "${@:2}"
    if (( EUID == 0 )); then
        LC_ALL="$ORIGINAL_LANG" pacman "$@"
    else
        LC_ALL="$ORIGINAL_LANG" sudo pacman "$@"
    fi
}

pac_read() {
    # pac_read 变量名：读一个回答。--noconfirm 时不等输入，给空回答，由调用方按默认选项处理
    if [[ "${NOCONFIRM:-false}" == true ]]; then
        echo
        printf -v "$1" '%s' ""
        return 0
    fi
    read -r "${1?}"
}

pac_read_risky() {
    # 默认是「不」的问题（中高风险、没有审查过）：必须有人在终端里回答，yes | pac 不算同意
    if [[ "${NOCONFIRM:-false}" != true && ! -t 0 ]]; then
        echo
        printf -v "$1" '%s' ""
        return 0
    fi
    pac_read "$1"
}

aur_valid_name() {
    # AUR 包名只会是这些字符；拼进 URL 和目录名之前先挡一道
    [[ "$1" =~ ^[A-Za-z0-9@_+][A-Za-z0-9@._+-]*$ ]]
}

# --- AUR RPC ---

aur_curl() {
    curl --silent --show-error --fail --connect-timeout 10 --max-time 30 "$@"
}

aur_rpc_query() {
    # aur_rpc_query URL NAME... → stdout：所有结果合成的一个 JSON 数组。
    # 各批结果从标准输入交给 jq，不放进命令行参数：单个参数最长 128 KB，两百来个包就会超。
    local url="$1" out="" res name i
    local -a names=("${@:2}") args=()
    for ((i = 0; i < ${#names[@]}; i += 100)); do
        args=()
        for name in "${names[@]:i:100}"; do
            args+=(--data-urlencode "arg[]=$name")
        done
        res=$(aur_curl --get "${args[@]}" "$url/rpc/v5/info") || return 1
        out+=$(jq -ce 'if .type == "error" then error(.error) else (.results // []) end' <<< "$res")$'\n' || return 1
    done
    jq -sc 'add // []' <<< "$out"
}

aur_rpc_info() {
    # aur_rpc_info NAME... → stdout：JSON 数组。用 VAUR 时，它没有的再问官方 AUR，每项带上 Source；
    # 官方 AUR 连不上时多一项 {"Name": "", "Source": "error"}，让调用方知道「查不到」不等于「不存在」
    local res more='[]'
    local -a rest=()
    res=$(aur_rpc_query "$AUR_URL" "$@") || return 1
    if ! aur_is_vaur; then
        printf '%s\n' "$res"
        return 0
    fi
    mapfile -t rest < <(jq -r '($ARGS.positional - map(.Name))[]' --args -- "$@" <<< "$res")
    if (( ${#rest[@]} )); then
        more=$(aur_rpc_query "$AUR_OFFICIAL_URL" "${rest[@]}" 2>/dev/null) || more='[{"Name":"","Source":"error"}]'
    fi
    jq -sc '(.[0] | map(.Source = "vaur")) + (.[1] | map(.Source //= "aur"))' <<< "$res"$'\n'"$more"
}

aur_vaur_status() {
    # aur_vaur_status NAME... → stdout：VAUR 对这些包的判定 [{Name, Status, Score, Findings}]，顺序和参数一致。
    # Status 是 unsafe 才算不安全；没有记录的记成 unknown。问不到时返回 1，不能当成没有问题
    local name
    local -a urls=()
    for name in "$@"; do urls+=("$AUR_VAUR_URL/api/packages/$(jq -rn --arg n "$name" '$n | @uri')"); done
    (( ${#urls[@]} )) || { printf '[]\n'; return 0; }
    curl --globoff --silent --connect-timeout 10 --max-time 30 "${urls[@]}" | jq -sc '
        def clean: gsub("\\p{Cc}+"; " ");
        if length != ($ARGS.positional | length) then error("incomplete") else . end
        | to_entries | map(.value as $v | {Name: $ARGS.positional[.key]} +
            if $v.Status then {Status: $v.Status, Score: $v.Score, Findings: [$v.Findings[]? | clean]}
            elif $v.error == "Package not found" then {Status: "unknown", Score: null, Findings: []}
            else error("unavailable") end)
    ' --args -- "$@" 2>/dev/null
}

aur_known_danger() {
    # aur_known_danger NAME → stdout：上次取到的名单里的危险等级，没有就是空
    awk -v n="$1" '$1 == n { print $2; exit }' "$(aur_unsafe_file)" 2>/dev/null || true
}

# --- 软件包列表 ---

aur_list_file() {
    # 各个源的包不完全一样，列表按来源分开缓存，临时用 --aururl 换源时也不会混用
    local host="${1#*://}"
    if [[ "$1" == "$AUR_OFFICIAL_URL" ]]; then host=""; fi
    printf '%s' "$CACHE_DIR/aur_packages${host:+.${host//[^a-zA-Z0-9.-]/_}}.gz.txt"
}

aur_list_files() {
    # 当前的列表用到的几份数据，每行一个文件
    printf '%s\n' "$(aur_list_file "$AUR_URL")"
    if aur_is_vaur; then printf '%s\n' "$(aur_list_file "$AUR_OFFICIAL_URL")" "$(aur_unsafe_file)"; fi
}

aur_cache_fresh() {
    # aur_cache_fresh 文件 分钟：文件在这段时间内更新过。0 表示总要更新
    [[ "$2" != 0 && -s "$1" && -z "$(find "$1" -mmin +"$2" 2>/dev/null)" ]]
}
aur_lists_update() {
    # aur_lists_update 分钟：比这更旧的重新下载，几份同时进行
    aur_list_update "$AUR_URL" "$1" &
    if aur_is_vaur; then
        aur_list_update "$AUR_OFFICIAL_URL" "$1" &
        aur_unsafe_update "$1" &
    fi
    wait
}

aur_list_update() {
    # aur_list_update URL 分钟：先下载到临时文件，失败时保留旧的。加锁，同时打开几个 pac 也只下载一次
    local file
    file=$(aur_list_file "$1")
    ! aur_cache_fresh "$file" "$2" || return 0
    (
        flock 9
        ! aur_cache_fresh "$file" "$2" || exit 0
        if curl -sLf --connect-timeout 5 --max-time 120 "$1/packages.gz" | zcat 2>/dev/null | sed '/^#/d' > "$file.tmp" && [[ -s "$file.tmp" ]]; then
            mv -- "$file.tmp" "$file"
        else
            rm -f -- "$file.tmp"
        fi
    ) 9> "$file.lock"
}

aur_unsafe_file() { printf '%s' "$CACHE_DIR/aur_unsafe.txt"; }

aur_unsafe_update() {
    # aur_unsafe_update 分钟：VAUR 判为不安全的全部软件包，每行 "包名 危险等级"。接口一页 50 个；数目对不上就不用
    local file url="$AUR_VAUR_URL/api/packages?status=unsafe&page="
    file=$(aur_unsafe_file)
    ! aur_cache_fresh "$file" "$1" || return 0
    (
        flock 9
        ! aur_cache_fresh "$file" "$1" || exit 0
        dir="$file.d"
        rm -rf -- "$dir"
        mkdir -p "$dir" && curl -sf --connect-timeout 5 --max-time 30 "${url}1" -o "$dir/1" || exit 0
        read -r pages total < <(jq -r '"\(.pages) \(.total)"' "$dir/1" 2>/dev/null) || exit 0
        [[ "$pages" =~ ^[0-9]{1,3}$ && "$total" =~ ^[0-9]+$ ]] || exit 0
        if (( pages > 1 )); then
            curl -sf --connect-timeout 5 --max-time 30 --parallel --parallel-max 6 "${url}[2-$pages]" -o "$dir/#1" || true
        fi
        if jq -r '.rows[] | "\(.Name) \(.Score)"' "$dir"/* 2>/dev/null | sort -u > "$file.tmp" && (( $(wc -l < "$file.tmp") == total )); then
            mv -- "$file.tmp" "$file"
        fi
        rm -rf -- "$dir" "$file.tmp"
    ) 9> "$file.lock"
}

aur_list() {
    # aur_list → stdout：每行 "来源 包名 标记"，只读缓存。标记只在使用 VAUR 时有：危险等级，或者 ?（还没审查完）
    local own other unsafe
    own=$(aur_list_file "$AUR_URL")
    other=$(aur_list_file "$AUR_OFFICIAL_URL")
    unsafe=$(aur_unsafe_file)
    if aur_is_vaur && [[ -s "$own" ]]; then
        awk '!/^#/ && NF { print "vaur", $1 }' "$own"
        [[ -s "$other" ]] || return 0
        [[ -s "$unsafe" ]] || unsafe=/dev/null   # 没有名单就不标记，免得把不安全的说成没审查
        awk -v tag="$([[ "$unsafe" == /dev/null ]] || echo '?')" '
            FILENAME == ARGV[1] { danger[$1] = $2; next }
            FILENAME == ARGV[2] { have[$1] = 1; next }
            !/^#/ && NF && !($1 in have) { print "aur", $1, ($1 in danger) ? danger[$1] : tag }
        ' "$unsafe" "$own" "$other"
        return 0
    fi
    # 从来没有连上过 VAUR，或者用的是别的地址：只有一份列表
    if aur_is_vaur; then own="$other"; fi
    [[ ! -s "$own" ]] || awk '!/^#/ && NF { print "aur", $1 }' "$own"
}

# --- 解析依赖 ---

aur_simaur() {
    # aur_simaur 命令 参数...：缓存放在 pac 自己的目录里，其中的源码就是 AUR_SRC_ROOT
    if [[ ! -x "$AUR_SIMAUR" ]]; then
        printf "${MSG[ERR_SIMAUR]}\n" "$AUR_SIMAUR" >&2
        return 127
    fi
    mkdir -p -- "$AUR_SRC_ROOT" "$CACHE_DIR/simaur"
    [[ -e "$CACHE_DIR/simaur/sources" ]] || ln -sfn ../sources "$CACHE_DIR/simaur/sources"
    LC_ALL="$ORIGINAL_LANG" XDG_CACHE_HOME="$CACHE_DIR" "$AUR_SIMAUR" "$@"
}

aur_from() {
    # 告诉 simaur 用哪个 AUR，写进 AUR_FROM
    AUR_FROM=()
    if [[ "$AUR_URL" == "$AUR_OFFICIAL_URL" ]]; then AUR_FROM=(--no-vaur)
    elif ! aur_is_vaur; then AUR_FROM=(--aur "$AUR_URL" --no-vaur); fi
}

aur_no_answer() {
    # aur_no_answer 原因：AUR 没有正常回应。VAUR 有的不受影响，所以使用 VAUR 时出问题的是官方 AUR
    local url="$AUR_URL" text
    ! aur_is_vaur || url="$AUR_OFFICIAL_URL"
    case "$1" in server) text=AUR_ERR_SERVER ;; busy) text=AUR_ERR_BUSY ;; *) text=AUR_ERR_RPC ;; esac
    printf "${MSG[$text]}\n" "$url" >&2
}

aur_said() {
    # aur_said JSON文件 错误输出：simaur 没有做成时说明原因。用户按了 Ctrl+C 就直接结束
    local kind
    kind=$(jq -r '.error.kind // empty' "$1" 2>/dev/null) || kind=""
    case "$kind" in
        stopped) exit 130 ;;
        offline|server|busy) aur_no_answer "$kind" ;;
        *) cat -- "$2" >&2 ;;
    esac
}

aur_reset_plan() {
    AUR_PKG_BASE=() AUR_IS_TARGET=()
    AUR_BASE_NAMES=() AUR_BASE_EDGES=() AUR_BASE_REQBY=()
    AUR_BASE_VERSION=() AUR_BASE_REPO_DEPS=() AUR_DECISION=()
    AUR_BASE_LIST=() AUR_BASE_ORDER=() AUR_UNRESOLVED=()
    AUR_BASE_SOURCE=() AUR_BASE_DANGER=() AUR_BASE_FINDINGS=()
}

aur_pick_providers() {
    # 多个 AUR 包都能满足同一个依赖时让用户选，默认是计划选用的那个（票数最多）；选了别的就写进 prefer，返回 1，要重新解析
    local need by name ver votes answer i rc=0 cands
    while IFS=$'\t' read -r -u 8 need by cands; do
        [[ -z "${asked[$need|$by]:-}" ]] || continue
        asked[$need|$by]=1
        local -a ok=()
        IFS=$'\x1f' read -r -a ok <<< "$cands"
        echo
        printf "\033[35m${MSG[AUR_PROVIDER_ASK]}\033[0m\n" "$need" "$by"
        for i in "${!ok[@]}"; do
            read -r name ver votes <<< "${ok[i]}"
            printf "  %d) %s %s \033[90m(%s %s)\033[0m\n" "$((i + 1))" "$name" "$ver" "${MSG[AUR_VOTES]}" "$votes"
        done
        printf '%s' "${MSG[AUR_PROVIDER_PROMPT]}"
        pac_read answer || answer=1
        [[ "$answer" =~ ^[0-9]{1,3}$ ]] && (( 10#$answer >= 1 && 10#$answer <= ${#ok[@]} )) || answer=1
        (( 10#$answer > 1 )) || continue
        read -r name _ <<< "${ok[10#$answer - 1]}"
        prefer+=(--prefer "$name")
        rc=1
    done 8< <(jq -r '.choices[] | select(.from | length > 1 and .[0].repo == "aur")
        | [.need, .by, (.from | map("\(.name) \(.version) \(.votes)") | join("\u001f"))] | @tsv' "$AUR_PLAN_FILE")
    return "$rc"
}

aur_left() {
    # 说明哪些目标包装不了，记进 AUR_UNRESOLVED
    local name kind first rest down=""
    while IFS=$'\x1f' read -r name kind first rest; do
        AUR_UNRESOLVED+=("$name")
        case "$kind" in
            missing) aur_not_found "$name" '[]' ;;
            needs) printf "${MSG[AUR_ERR_DEP_NOT_FOUND]}\n" "$first" "$rest" >&2 ;;
            cycle) printf "${MSG[AUR_ERR_CYCLE]}\n" "$first $rest" >&2 ;;
            arch) printf "${MSG[AUR_ERR_ARCH]}\n" "$first" >&2 ;;
            conflict) printf "${MSG[AUR_ERR_CONFLICT]}\n" "$first" "$rest" >&2 ;;
            breaks) printf "${MSG[AUR_ERR_BREAKS]}\n" "$name" "$first${rest:+ $rest}" >&2 ;;
            outdated) printf "${MSG[AUR_ERR_OUTDATED]}\n" >&2 ;;
            recipe) printf "${MSG[AUR_ERR_RECIPE]}\n" "$first" >&2 ;;
            offline|server|busy) down="$kind" ;;
            *) printf "${MSG[AUR_ERR_PLAN]}\n" "$name" "${first:-$kind}" >&2 ;;
        esac
    done < <(jq -r '.left[] | [.name, .error.kind, .error.names[0] // "", (.error.names[1:] | join(" "))] | join("\u001f")' "$AUR_PLAN_FILE")
    [[ -z "$down" ]] || aur_no_answer "$down"
}

aur_take_plan() {
    # 把 simaur 的计划读进 AUR_BASE_*
    local base version verdict danger names needs lacks reason name dep i
    while IFS=$'\x1f' read -r base version verdict danger names needs lacks reason; do
        AUR_BASE_ORDER+=("$base")
        AUR_BASE_VERSION[$base]="$version"
        AUR_BASE_NAMES[$base]="$names"
        AUR_BASE_EDGES[$base]="$needs"
        AUR_BASE_REPO_DEPS[$base]="${lacks:+${lacks// /$'\n'}$'\n'}"
        AUR_BASE_REQBY[$base]=""
        for name in $names; do AUR_PKG_BASE[$name]="$base"; done
        aur_is_vaur || [[ "$AUR_FALLBACK" == true ]] || continue
        case "$verdict" in
            safe) AUR_BASE_SOURCE[$base]=vaur ;;
            unknown)
                # 这一次没有问到 VAUR，看上次取到的名单
                AUR_FALLBACK=true
                AUR_BASE_SOURCE[$base]=""
                for name in $names; do
                    danger=$(aur_known_danger "$name")
                    [[ -z "$danger" ]] || AUR_BASE_DANGER[$base]="$danger"
                done
                ;;
            *)
                AUR_BASE_SOURCE[$base]=aur
                [[ "$verdict" == unsafe ]] || continue
                [[ "$danger" != 0 ]] || danger="?"
                AUR_BASE_DANGER[$base]="$danger"
                # VAUR 逐条列出的原因，问不到就用计划里合成一句的。bin/pac 提问时列出
                # shellcheck disable=SC2034
                AUR_BASE_FINDINGS[$base]=$(aur_vaur_status "${names%% *}" | jq -er '.[0].Findings[]' 2>/dev/null) || AUR_BASE_FINDINGS[$base]="$reason"
                ;;
        esac
    done < <(jq -r 'def clean: gsub("\\p{Cc}+"; " ");
        .aur[] | [.base, .version, .verdict, .danger, (.packages | map(.name) | join(" ")), (.needs | join(" ")), (.lacks | join(" ")), (.reason | clean)] | map(tostring) | join("\u001f")' "$AUR_PLAN_FILE")

    # 你选的在前，再按被需要的先后
    for name in "$@"; do
        base="${AUR_PKG_BASE[$name]:-}"
        [[ -z "$base" || " ${AUR_BASE_LIST[*]} " == *" $base "* ]] || AUR_BASE_LIST+=("$base")
    done
    for (( i = 0; i < ${#AUR_BASE_LIST[@]}; i++ )); do
        for dep in ${AUR_BASE_EDGES[${AUR_BASE_LIST[i]}]}; do
            [[ " ${AUR_BASE_LIST[*]} " != *" $dep "* ]] || continue
            AUR_BASE_LIST+=("$dep")
            # shellcheck disable=SC2034  # bin/pac 的审查提示里用
            AUR_BASE_REQBY[$dep]=$(aur_base_label "${AUR_BASE_LIST[i]}")
        done
    done
}

aur_not_found() {
    # aur_not_found NAME INFO_JSON：查不到不等于不存在，能说明原因时补一句
    printf "${MSG[AUR_ERR_NOT_FOUND]}\n" "$1" >&2
    if jq -e 'any(.[]; .Source == "error")' <<< "$2" >/dev/null 2>&1; then
        printf "\033[33m${MSG[AUR_OFFICIAL_DOWN]}\033[0m\n" >&2
    elif ! aur_is_vaur && [[ "$AUR_URL" != "$AUR_OFFICIAL_URL" ]]; then
        printf "\033[33m${MSG[AUR_NOT_ON_MIRROR]}\033[0m\n" "$AUR_URL" >&2
    fi
}

aur_resolve() {
    # aur_resolve TARGET...：解析要装的所有 AUR 包（含 AUR 依赖）并下载构建文件，结果在 AUR_BASE_* 里。
    # 某个包装不了时只跳过它和需要它的包（记进 AUR_UNRESOLVED），一个都装不了才返回 1。
    local name url n=0 rc err="$TMP_DIR/simaur.err" fell="$AUR_FALLBACK"
    local -a how=(--json --keep-going) prefer=() skipped=()
    local -A asked=()
    aur_reset_plan
    for name in "$@"; do AUR_IS_TARGET[$name]=1; done
    echo
    echo -e "\033[35m${MSG[AUR_RESOLVING]}\033[0m$*"
    # 修改历史只给 AI 审查用
    [[ "${NO_AI:-false}" == true || "${AI_OFF:-false}" == true ]] || how+=(--history)
    [[ "$AUR_REBUILD" != true ]] || how+=(--rebuild)
    aur_from
    while :; do
        n=$((n + 1)) rc=0
        AUR_PLAN_DIR="$TMP_DIR/plan-$n" AUR_PLAN_FILE="$TMP_DIR/plan-$n.json"
        aur_simaur fetch "${how[@]}" "${AUR_FROM[@]}" "${prefer[@]}" "${@/#/aur/}" "$AUR_PLAN_DIR" > "$AUR_PLAN_FILE" 2> "$err" || rc=$?
        if ! jq -e '.aur' "$AUR_PLAN_FILE" >/dev/null 2>&1; then
            aur_said "$AUR_PLAN_FILE" "$err"
            return 1
        fi
        ! aur_pick_providers || break
    done
    AUR_PLAN_ID=$(jq -r .id "$AUR_PLAN_FILE")
    while IFS= read -r url; do aur_gray "   $url"; done < <(jq -r '.aur[].url' "$AUR_PLAN_FILE")
    aur_take_plan "$@"
    [[ "$AUR_FALLBACK" == "$fell" ]] || printf '\n%b\n' "${MSG[AUR_FALLBACK]}" >&2
    aur_left
    # 已经是最新版本的
    mapfile -t skipped < <(jq -r '.unchecked[]' "$AUR_PLAN_FILE")
    (( ${#skipped[@]} == 0 )) || echo -e "${MSG[UPG_UNCHECKED]}${skipped[*]}" >&2
    while IFS= read -r name; do printf "${MSG[AUR_UP_TO_DATE]}\n" "$name"; done < <(jq -r '(.current | map(.name)) - .unchecked | .[]' "$AUR_PLAN_FILE")
    if (( ${#AUR_BASE_LIST[@]} == 0 )); then return $(( ${#AUR_UNRESOLVED[@]} > 0 )); fi
    if (( ${#AUR_UNRESOLVED[@]} )); then
        printf "\033[33m${MSG[AUR_SKIP_UNRESOLVED]}\033[0m\n" "${AUR_UNRESOLVED[*]}"
    fi
    return 0
}

aur_base_is_target() {
    local n
    for n in ${AUR_BASE_NAMES[$1]}; do
        [[ -n "${AUR_IS_TARGET[$n]:-}" ]] && return 0
    done
    return 1
}

aur_base_label() {
    # 审查、报告里代表这个 pkgbase 的包名：优先用用户点名的那个
    local n
    for n in ${AUR_BASE_NAMES[$1]}; do
        [[ -n "${AUR_IS_TARGET[$n]:-}" ]] && { printf '%s' "$n"; return 0; }
    done
    n="${AUR_BASE_NAMES[$1]%% *}"
    printf '%s' "$n"
}

aur_source_tag() {
    # aur_source_tag 来源 危险等级：VAUR 没有的包后面的标记，前面带两个空格
    if [[ -n "$2" ]]; then
        # shellcheck disable=SC2059
        printf "  \033[31m${MSG[TAG_DANGER]}\033[0m" "$2"
    elif [[ "$1" == aur ]]; then
        printf '  \033[33m%s\033[0m' "${MSG[TAG_UNREVIEWED]}"
    fi
}

aur_print_plan() {
    # 构建计划画成依赖树：根是你选的包，下面是它要的 AUR 依赖；同一个包第二次出现时灰显。
    # 最后列出要从官方源装的依赖。
    local b row depth prefix base repeat label width=0 cols repo_deps=""
    local -a rows=() deps=()
    local -A shown=()
    # 行内用 \x1f 分隔：它不是空白字符，根节点的空前缀不会被 read 合并掉
    _aur_plan_walk() {
        # _aur_plan_walk PKGBASE DEPTH 本行前缀 子行前缀
        local v="$1" d="$2" pre="$3" kid_pre="$4" i n
        local -a kids=()
        if [[ -n "${shown[$v]:-}" ]]; then
            rows+=("$d"$'\x1f'"$pre"$'\x1f'"$v"$'\x1f'1)
            return 0
        fi
        shown[$v]=1
        rows+=("$d"$'\x1f'"$pre"$'\x1f'"$v"$'\x1f'0)
        read -r -a kids <<< "${AUR_BASE_EDGES[$v]}"
        n=${#kids[@]}
        for (( i = 0; i < n; i++ )); do
            if (( i == n - 1 )); then
                _aur_plan_walk "${kids[i]}" $((d + 1)) "${kid_pre}└─ " "${kid_pre}   "
            else
                _aur_plan_walk "${kids[i]}" $((d + 1)) "${kid_pre}├─ " "${kid_pre}│  "
            fi
        done
    }
    for b in "${AUR_BASE_LIST[@]}"; do
        aur_base_is_target "$b" && _aur_plan_walk "$b" 0 "" ""
    done

    _aur_plan_label() {
        # 要装的包名，和 pkgbase 不同名时（拆分包）后面带上 [pkgbase]
        local joined="${AUR_BASE_NAMES[$1]// /, }"
        if [[ "$joined" == "$1" ]]; then
            printf '%s' "$joined"
        else
            printf '%s [%s]' "$joined" "$1"
        fi
    }
    for row in "${rows[@]}"; do
        IFS=$'\x1f' read -r depth prefix base repeat <<< "$row"
        label=$(_aur_plan_label "$base")
        (( depth * 3 + ${#label} > width )) && width=$(( depth * 3 + ${#label} ))
    done

    echo

    printf "\033[35m%s (%d)\033[0m\n" "${MSG[AUR_PLAN_TITLE]}" "${#AUR_BASE_ORDER[@]}"
    for row in "${rows[@]}"; do
        IFS=$'\x1f' read -r depth prefix base repeat <<< "$row"
        label=$(_aur_plan_label "$base")
        if [[ "$repeat" == 1 ]]; then
            printf "   \033[90m%s%s\033[0m\n" "$prefix" "$label"
            continue
        fi
        # 包名加粗；拆分包的 [pkgbase] 灰显；版本号绿色并按列对齐
        local shown_names="${AUR_BASE_NAMES[$base]// /, }" tail=""
        [[ "$shown_names" == "$base" ]] || tail=" [$base]"
        printf "   \033[90m%s\033[0m\033[1m%s\033[0m\033[90m%s\033[0m%*s  \033[32m%s\033[0m%s\n" \
            "$prefix" "$shown_names" "$tail" $(( width - depth * 3 - ${#label} )) "" "${AUR_BASE_VERSION[$base]}" \
            "$(aur_source_tag "${AUR_BASE_SOURCE[$base]:-}" "${AUR_BASE_DANGER[$base]:-}")"
    done

    for b in "${AUR_BASE_ORDER[@]}"; do
        repo_deps+="${AUR_BASE_REPO_DEPS[$b]:-}"
    done
    mapfile -t deps < <(printf '%s' "$repo_deps" | awk 'NF && !seen[$0]++')
    if (( ${#deps[@]} )); then
        cols=$(tput cols 2>/dev/null || echo 80)
        (( cols > 20 )) || cols=80
        echo
        printf "\033[35m%s (%d)\033[0m\n" "${MSG[AUR_PLAN_REPO]}" "${#deps[@]}"
        printf '%s  ' "${deps[@]}" | fold -s -w $(( cols - 4 )) | sed 's/^/   /; s/ *$//'
        printf '\n'
    fi
    return 0
}

aur_base_still_needed() {
    # 按「被依赖的在后」的顺序逐个决定时用：目标包，或者某个已决定要装的包依赖它
    local base="$1" b
    aur_base_is_target "$base" && return 0
    for b in "${AUR_BASE_LIST[@]}"; do
        case "${AUR_DECISION[$b]:-}" in
            reviewed|unreviewed)
                [[ " ${AUR_BASE_EDGES[$b]} " == *" $base "* ]] && return 0 ;;
        esac
    done
    return 1
}

aur_propagate_skips() {
    # 依赖没装上的包也装不了：按构建顺序往后传
    local b e
    for b in "${AUR_BASE_ORDER[@]}"; do
        case "${AUR_DECISION[$b]:-}" in reviewed|unreviewed) ;; *) continue ;; esac
        for e in ${AUR_BASE_EDGES[$b]}; do
            case "${AUR_DECISION[$e]:-}" in
                reviewed|unreviewed) ;;
                *)
                    AUR_DECISION[$b]=skip
                    printf "\033[33m${MSG[AUR_SKIP_DEP]}\033[0m\n" "$(aur_base_label "$b")" "$(aur_base_label "$e")"
                    break
                    ;;
            esac
        done
    done
    return 0
}

aur_drop_unneeded() {
    # 已经没有要装的包需要它的依赖，就不构建了。按构建顺序倒着看：先定依赖它的包，再定它自己
    local i b
    for (( i = ${#AUR_BASE_ORDER[@]} - 1; i >= 0; i-- )); do
        b="${AUR_BASE_ORDER[i]}"
        case "${AUR_DECISION[$b]:-}" in
            reviewed|unreviewed) aur_base_still_needed "$b" || AUR_DECISION[$b]=skip ;;
        esac
    done
    return 0
}

# --- 构建与安装 ---

aur_preflight() {
    # 构建前的环境检查：不能是 root、要有 git，没装 base-devel 时问一句
    local answer=""
    if (( EUID == 0 )); then
        echo -e "\033[31m${MSG[AUR_ERR_ROOT]}\033[0m" >&2
        return 1
    fi
    if ! command -v git >/dev/null 2>&1; then
        echo -e "\033[31m${MSG[AUR_ERR_NO_GIT]}\033[0m" >&2
        return 1
    fi
    if ! pacman -T base-devel >/dev/null 2>&1; then
        printf "\033[33m%s\033[0m" "${MSG[AUR_ASK_BASE_DEVEL]}"
        pac_read answer || answer=n
        case "${answer:-Y}" in
            y|Y|yes|YES) aur_pacman -S --needed base-devel || return 1 ;;
            *) return 1 ;;
        esac
    fi
    return 0
}

aur_makepkg_conf() {
    # 你自己的 makepkg 配置文件，没有就不输出。和 makepkg 找的地方一样
    local f
    if [[ -n "${MAKEPKG_CONF:-}" ]]; then printf '%s' "$MAKEPKG_CONF"; return 0; fi
    for f in "${XDG_CONFIG_HOME:-$HOME/.config}/pacman/makepkg.conf" "$HOME/.makepkg.conf"; do
        if [[ -r "$f" ]]; then printf '%s' "$f"; return 0; fi
    done
}

aur_unused_settings() {
    # stdout：设置了、但构建 AUR 软件包时不起作用的 makepkg 设置，每行一个。
    # 编译和打包的选项（MAKEFLAGS、CFLAGS……）照常起作用；软件包和源码放在哪里、用不用 ccache 这些不起作用
    bash -c '
        value() { local r="$1[@]"; is="${!r@A}"; }
        source /etc/makepkg.conf
        for f in /etc/makepkg.conf.d/*.conf; do [[ ! -r "$f" ]] || source "$f"; done
        declare -A was=()
        for v in $(compgen -v | grep "^[A-Z]"); do value "$v"; was[$v]=$is; done
        [[ ! -r "$1" ]] || source "$1"
        for v in PKGDEST SRCDEST BUILDDIR; do [[ -z "${!v:-}" ]] || echo "$v"; done
        for v in "${BUILDENV[@]}"; do case "$v" in ccache|distcc|sign) echo "$v" ;; esac; done
        for v in $(compgen -v | grep "^[A-Z]"); do
            case "$v" in
                MAKEFLAGS|NINJAFLAGS|CFLAGS|CXXFLAGS|CPPFLAGS|LDFLAGS|LTOFLAGS|RUSTFLAGS|PACKAGER|OPTIONS) continue ;;
                PKGDEST|SRCDEST|BUILDDIR|BUILDENV|BASH*|EPOCH*|RANDOM|SRANDOM|SECONDS|LINENO|FUNCNAME|PIPESTATUS|OLDPWD) continue ;;
            esac
            value "$v"
            [[ "$is" == "${was[$v]:-}" ]] || echo "$v"
        done
    ' pac "$(aur_makepkg_conf)" 2>/dev/null </dev/null || true
}

aur_write_conf() {
    # 交给 simaur 的 makepkg 配置，先后和 makepkg 一样：配置文件里没有写 MAKEFLAGS 时用环境变量的，PACKAGER 以环境变量为准
    local conf v
    conf=$(aur_makepkg_conf)
    if [[ -n "$conf" ]] && ! bash -n -- "$conf"; then return 1; fi
    {
        for v in MAKEFLAGS NINJAFLAGS; do [[ -z "${!v:-}" ]] || printf '%s=${%s:-%q}\n' "$v" "$v" "${!v}"; done
        [[ -z "$conf" ]] || printf 'source %q\n' "$conf"
        [[ -z "${PACKAGER:-}" ]] || printf 'PACKAGER=%q\n' "$PACKAGER"
    } > "$TMP_DIR/makepkg.conf"
}

aur_open_shelf() {
    # aur_open_shelf TARGET...：定下构建出的软件包放在哪里（AUR_SHELF）。装上以后就删掉；上次没有做完的，这次接着用。
    # 如果在那之后系统里装过、升级过别的软件包，它们用的可能是旧的库，就重新构建
    local d name
    name=$(printf '%s\n' "$@" | sort -u)
    if [[ "$name" == *$'\n'* ]]; then name="${name%%$'\n'*}+$(cksum <<< "$name" | cut -d' ' -f1)"; fi
    AUR_SHELF="$AUR_BUILD_ROOT/$name"
    mkdir -p -- "$AUR_BUILD_ROOT"
    while IFS= read -r -d '' d; do aur_drop_shelf "$d"; done < <(find "$AUR_BUILD_ROOT" -mindepth 1 -maxdepth 1 -mmin +1440 -print0)
    if [[ ! -e "$AUR_SHELF/.simaur" || /var/lib/pacman/local -nt "$AUR_SHELF" ]]; then aur_drop_shelf "$AUR_SHELF"; fi
}

aur_drop_shelf() {
    # aur_drop_shelf 目录：正在被另一个 pac 使用的不删
    [[ -e "$1" ]] || return 0
    # Go 的模块缓存是只读目录，不先加上写权限删不掉
    flock -n -- "$1" sh -c 'chmod -R u+w -- "$1" && rm -rf -- "$1"' sh "$1" 2>/dev/null || true
}

aur_install_deps() {
    # aur_install_deps 依赖串...：从软件库安装，标记为依赖。没有装成返回 1；pacman 做完了还缺的记进调用方的 lacking，返回 2，
    # 例如 IgnorePkg 里的软件包，在 pacman 询问时选了不装
    echo
    echo -e "\033[32m${MSG[AUR_INSTALL_REPO_DEPS]}\033[0m$*"
    echo "----------------------------------------"
    aur_gray "\$ sudo pacman -S --needed --asdeps $*"
    if ! aur_pacman -S --needed --asdeps -- "$@"; then
        echo -e "\033[31m${MSG[AUR_REPO_DEPS_FAIL]}\033[0m" >&2
        return 1
    fi
    mapfile -t lacking < <(pacman -T -- "$@")
    (( ${#lacking[@]} )) || return 0
    printf "\033[31m${MSG[AUR_ERR_STILL]}\033[0m\n" "${lacking[*]}" >&2
    return 2
}

aur_install_built() {
    # 一次装上 AUR_BUILT 里现在要装的软件包，装好的包名记进调用方的 done_pkgs
    local n i
    local -a names=() files=() sums=() asdeps=()
    mapfile -t names < <(jq -r '.packages[].name' "$AUR_BUILT")
    mapfile -t files < <(jq -r '.packages[].file' "$AUR_BUILT")
    mapfile -t sums < <(jq -r '.packages[].sum' "$AUR_BUILT")
    (( ${#files[@]} )) || return 0
    for n in "${names[@]}"; do
        # 新装的依赖记成「作为依赖安装」；已经装着的包保持原来的安装原因
        if [[ -z "${AUR_IS_TARGET[$n]:-}" || "${AUR_ASDEPS:-false}" == true ]] && ! pacman -Qq -- "$n" >/dev/null 2>&1; then
            asdeps+=("$n")
        fi
    done
    echo
    echo -e "\033[32m${MSG[INSTALLING]}\033[0m${names[*]}"
    echo "----------------------------------------"
    aur_gray "\$ sudo pacman -U ${files[*]}"
    for i in "${!files[@]}"; do
        [[ "$(sha256sum < "${files[i]}")" != "${sums[i]}  -" ]] || continue
        # 删掉它，下次重新构建
        rm -f -- "${files[i]:?}"
        printf "\033[31m${MSG[AUR_ERR_CHANGED]}\033[0m\n" "${names[i]}" >&2
        return 1
    done
    if ! aur_pacman -U -- "${files[@]}"; then
        printf "\033[31m${MSG[AUR_INSTALL_FAIL]}\033[0m\n" "${names[*]}" >&2
        return 1
    fi
    if (( ${#asdeps[@]} )); then
        aur_pacman -D --asdeps -- "${asdeps[@]}" >/dev/null || true
    fi
    done_pkgs+=("${names[@]}")
}

aur_build_one() {
    # 构建一个 pkgbase，失败返回 1。软件包留在 AUR_SHELF，最后一起安装。
    # 不能使用沙盒时，它需要的 AUR 依赖要先装上，simaur 会列出是哪些。同样的要求只满足一次：再次出现说明没有装上，再装也一样
    local rc wants
    local -a deps=() lacking=()
    local -A asked=()
    echo
    printf "\033[32m${MSG[AUR_BUILDING]}\033[0m\n" "$1"
    echo "----------------------------------------"
    while :; do
        rc=0
        aur_simaur build "${build[@]}" --only "$1" "$AUR_SHELF" > "$AUR_BUILT.new" || rc=$?
        # 命令本身出错时没有软件包的列表，上一次的仍然有效
        wants=""
        if jq -e '.packages' "$AUR_BUILT.new" >/dev/null 2>&1; then
            mv -f -- "$AUR_BUILT.new" "$AUR_BUILT"
            wants=$(jq -r '(.lacks + [.packages[].name]) | join(" ")' "$AUR_BUILT")
        fi
        case "$rc" in
            0) return 0 ;;
            17) ;;
            130) exit 130 ;;
            *) return 1 ;;
        esac
        if [[ -z "$wants" ]]; then
            echo -e "\033[31m${MSG[AUR_ERR_RESULT]}\033[0m" >&2
            return 1
        elif [[ -n "${asked[$wants]:-}" ]]; then
            printf "\033[31m${MSG[AUR_ERR_STILL]}\033[0m\n" "$wants" >&2
            return 1
        fi
        asked[$wants]=1
        mapfile -t deps < <(jq -r '.lacks[]' "$AUR_BUILT")
        if (( ${#deps[@]} )); then aur_install_deps "${deps[@]}" || return 1; else aur_install_built || return 1; fi
    done
}

aur_build_all() {
    # 构建 AUR_DECISION 为 reviewed / unreviewed 的 pkgbase，然后一起安装。
    # 先一次装好所有软件库依赖，最后把只在构建时用到、现在没人需要的包列出来问要不要卸。
    local b e n before after repo_deps rc AUR_SHELF AUR_BUILT="$TMP_DIR/built.json"
    local -a todo=() deps=() done_pkgs=() failed=("${AUR_UNRESOLVED[@]}") orphans=() build=() lacking=()
    local -A failed_set=()
    build=(--json --from "$AUR_PLAN_DIR" --id "$AUR_PLAN_ID" --keep-sources --makepkg-conf "$TMP_DIR/makepkg.conf")
    for b in "${AUR_BASE_ORDER[@]}"; do
        case "${AUR_DECISION[$b]:-}" in
            reviewed|unreviewed)
                todo+=("$b")
                # 走到这里的都已经由用户同意
                for n in ${AUR_BASE_NAMES[$b]}; do [[ -z "${AUR_BASE_DANGER[$b]:-}" ]] || build+=(--unsafe "$n"); done
                ;;
            *) build+=(--skip "$b") ;;
        esac
    done
    (( ${#todo[@]} )) || return $(( ${#failed[@]} > 0 ))
    aur_write_conf || return 1
    aur_open_shelf "${!AUR_IS_TARGET[@]}"
    echo '{"packages": []}' > "$AUR_BUILT"
    if [[ "$(jq .sandbox "$AUR_PLAN_FILE")" != true ]]; then echo; pac_note "${MSG[AUR_NO_SANDBOX]}"; fi

    before=$(pacman -Qq | sort)

    repo_deps=""
    for b in "${todo[@]}"; do repo_deps+="${AUR_BASE_REPO_DEPS[$b]}"; done
    mapfile -t deps < <(printf '%s' "$repo_deps" | awk 'NF && !seen[$0]++')
    if (( ${#deps[@]} )); then aur_install_deps "${deps[@]}" || (( $? == 2 )) || return 1; fi
    # 缺少依赖的不构建，其余的照常
    for b in "${todo[@]}"; do
        for n in "${lacking[@]}"; do [[ $'\n'"${AUR_BASE_REPO_DEPS[$b]}" != *$'\n'"$n"$'\n'* ]] || failed_set[$b]=1; done
    done

    for b in "${todo[@]}"; do
        [[ -z "${failed_set[$b]:-}" ]] || continue
        for e in ${AUR_BASE_EDGES[$b]}; do
            if [[ -n "${failed_set[$e]:-}" ]]; then
                printf "\033[33m${MSG[AUR_SKIP_DEP]}\033[0m\n" "$(aur_base_label "$b")" "$(aur_base_label "$e")"
                failed_set[$b]=1
                continue 2
            fi
        done
        aur_build_one "$b" || failed_set[$b]=1
    done
    aur_install_built || true

    for b in "${todo[@]}"; do
        for n in ${AUR_BASE_NAMES[$b]}; do
            [[ " ${done_pkgs[*]} " != *" $n "* ]] || continue
            # 只用于构建的依赖本来就不安装，构建失败才算
            if [[ -n "${failed_set[$b]:-}" ]] || aur_is_wanted "$n"; then failed+=("$n"); fi
        done
    done

    echo
    (( ${#done_pkgs[@]} )) && echo -e "\033[32m${MSG[AUR_DONE]}\033[0m${done_pkgs[*]}"
    (( ${#failed[@]} )) && echo -e "\033[31m${MSG[AUR_FAILED]}\033[0m${failed[*]}"

    after=$(pacman -Qq | sort)
    mapfile -t orphans < <(comm -13 <(printf '%s\n' "$before") <(printf '%s\n' "$after") |
        grep -vxF -e '' | comm -12 - <(pacman -Qdtq 2>/dev/null | sort) || true)
    if (( ${#orphans[@]} )); then
        echo
        echo -e "\033[36m${MSG[AUR_CLEANUP]}\033[0m${orphans[*]}"
        aur_gray "\$ sudo pacman -Rns ${orphans[*]}"
        aur_pacman -Rns -- "${orphans[@]}" || true
    fi
    # 都装上了就不用再留；没有装完的，记下是在这之后留着的
    if (( ${#failed[@]} == 0 )); then aur_drop_shelf "$AUR_SHELF"; else touch -c -- "$AUR_SHELF"; fi
    (( ${#failed[@]} == 0 ))
}

aur_is_wanted() {
    # aur_is_wanted NAME：它最后要装在系统里，不是只用于构建
    jq -e --arg n "$1" 'any(.aur[].packages[]; .name == $n and .for != "build")' "$AUR_PLAN_FILE" >/dev/null
}

# --- 升级 ---

aur_outdated() {
    # AUR_OUTDATED：每项 "包名 本机版本 AUR版本 情况"，只列要告诉用户的外来包；IgnorePkg 里的跳过。情况：
    #   ok 有新版本；unreviewed 有新版本，但 VAUR 还没审查完；unsafe:N VAUR 判为不安全，不升级；
    #   unchecked 没能检查（官方 AUR 没有正常回应时原因在 AUR_NO_ANSWER）；missing AUR 上查不到（-debug 是构建时附带的，本来就没有，不列）
    local name old new verdict danger pat json="$TMP_DIR/updates.json" down=false
    local -a ignore=()
    AUR_OUTDATED=()
    aur_from
    if ! aur_simaur updates --json "${AUR_FROM[@]}" > "$json" 2> "$TMP_DIR/simaur.err"; then
        aur_said "$json" "$TMP_DIR/simaur.err"
        return 1
    fi
    mapfile -t ignore < <(pacman-conf IgnorePkg 2>/dev/null || true)
    ignore+=("${AUR_IGNORE[@]:-}")   # 命令行上的 --ignore
    while read -r name old new verdict danger; do
        for pat in "${ignore[@]}"; do
            # shellcheck disable=SC2053
            [[ -z "$pat" || "$name" != $pat ]] || continue 2
        done
        [[ "$verdict" != missing || "$name" != *-debug ]] || continue
        # 从上游的最新提交构建的，构建之后才知道版本
        [[ "$new" != . ]] || new="${MSG[UPG_LATEST]}"
        if aur_is_vaur; then
            case "$verdict" in
                safe) verdict=ok ;;
                new) verdict=unreviewed ;;
                unsafe) verdict="unsafe:$danger" ;;
                unknown) down=true ;;
            esac
        fi
        if [[ "$verdict" == unknown ]]; then
            danger=""
            if [[ "$down" == true || "$AUR_FALLBACK" == true ]]; then danger=$(aur_known_danger "$name"); fi
            verdict="${danger:+unsafe:$danger}"
        fi
        AUR_OUTDATED+=("$name $old $new ${verdict:-ok}")
    done < <(jq -r '(.updates[] | [.name, .old, if .moving then "." else .new end, .verdict, (if .danger == 0 then "?" else .danger end)]),
        (.missing[] | [., "-", "-", "missing"]), (.unchecked[] | [., "-", "-", "unchecked"]) | join(" ")' "$json")
    if [[ "$down" == true ]]; then
        # 问不到 VAUR，这次运行不再问它
        printf '\n%b\n' "${MSG[AUR_FALLBACK]}" >&2
        AUR_URL="$AUR_OFFICIAL_URL" AUR_FALLBACK=true AUR_SOURCE_CHECKED=true
    fi
    AUR_NO_ANSWER=""
    if aur_is_vaur || [[ "$AUR_URL" == "$AUR_OFFICIAL_URL" ]]; then AUR_NO_ANSWER=$(jq -r '.aur_error.kind // empty' "$json"); fi
}

aur_say_unchecked() {
    # aur_say_unchecked 包名...：aur_outdated 没能检查的
    local text=UPG_UNCHECKED
    case "$AUR_NO_ANSWER" in offline) text=UPG_NO_AUR ;; busy) text=UPG_BUSY ;; esac
    echo -e "${MSG[$text]}$*" >&2
}

# --- pac -S / -Ss / -Sc 用到的查询和清理 ---

aur_in_repos() {
    # 官方源能不能提供这个目标：包名、软件组、provides、repo/包名 都算
    pacman -Sddp --noconfirm --print-format '%n' -- "$1" >/dev/null 2>&1 </dev/null
}

aur_search() {
    # aur_search QUIET TERM...：搜 AUR 的包名和描述，多个词要同时满足，按票数从高到低。没有结果返回 1
    local quiet="$1" term longest="" path res more='{"results":[]}' unsafe err installed
    local c_repo="" c_name="" c_ver="" c_tag="" c_red="" c_yellow="" c_off=""
    shift
    # RPC 一次只能搜一个词：用最长的去搜，其余的在本地筛
    for term in "$@"; do (( ${#term} > ${#longest} )) && longest="$term"; done
    path="/rpc/v5/search/$(jq -rn --arg t "$longest" '$t | @uri')"
    if ! res=$(aur_curl --get --data-urlencode "by=name-desc" "$AUR_URL$path"); then
        printf "${MSG[AUR_ERR_RPC]}\n" "$AUR_URL" >&2
        return 1
    fi
    err=$(jq -r 'select(.type == "error") | .error' <<< "$res")
    if [[ -n "$err" ]]; then
        printf "${MSG[AUR_SEARCH_FAIL]}\n" "$err" >&2
        return 1
    fi
    unsafe=$(aur_unsafe_file)
    if aur_is_vaur; then
        # 官方 AUR 搜到的只用来补上 VAUR 没有的，连不上就算了
        more=$(aur_curl --get --data-urlencode "by=name-desc" "$AUR_OFFICIAL_URL$path" 2>/dev/null) || more='{"results":[]}'
        aur_unsafe_update 60
    fi
    if [[ ! -s "$unsafe" ]] || ! { aur_is_vaur || [[ "$AUR_FALLBACK" == true ]]; }; then unsafe=/dev/null; fi
    if [[ -t 1 ]]; then
        c_repo=$'\033[1;35m' c_name=$'\033[0;1m' c_ver=$'\033[1;32m' c_tag=$'\033[1;36m' c_off=$'\033[0m'
        c_red=$'\033[31m' c_yellow=$'\033[33m'
    fi
    installed=$(pacman -Q)
    jq -sr --arg quiet "$quiet" --argjson vaur "$(aur_is_vaur && echo true || echo false)" --rawfile unsafe "$unsafe" \
        --arg danger "${MSG[TAG_DANGER]}" --arg unreviewed "${MSG[TAG_UNREVIEWED]}" --arg c1 "$c_red" --arg c3 "$c_yellow" --rawfile inst <(printf '%s' "$installed") --arg label "${MSG[INSTALLED]}" --arg votes "${MSG[AUR_VOTES]}" \
        --arg cr "$c_repo" --arg cn "$c_name" --arg cv "$c_ver" --arg ct "$c_tag" --arg c0 "$c_off" '
        def clean: gsub("\\p{Cc}+"; " ");
        ($inst | split("\n") | map(split(" ") | {(.[0]): .[1]}) | add // {}) as $have
        | ($ARGS.positional | map(ascii_downcase)) as $terms
        | ($unsafe | split("\n") | map(split(" ") | select(length == 2) | {(.[0]): .[1]}) | add // {}) as $bad
        | (.[0].results | map(.Source = if $vaur then "vaur" else "aur" end)) as $own
        | ($own | map({(.Name): true}) | add // {}) as $seen
        | [ ($own + (.[1].results | map(select($seen[.Name] | not) | .Source = "aur")))[] | ((.Name + " " + (.Description // "")) | ascii_downcase) as $text
            | select(all($terms[]; . as $t | $text | contains($t))) ]
        | if length == 0 then halt_error(1) else sort_by(-.NumVotes)[] end
        | if $quiet == "true" then .Name else
            "\($cr)\(.Source)/\($cn)\(.Name | clean) \($cv)\(.Version | clean)\($c0) (\($votes) \(.NumVotes))"
            + (if $have[.Name] then " \($ct)\($label)\($c0)" else "" end)
            + (if .Source == "vaur" then ""
               elif $bad[.Name] then " \($c1)\($bad[.Name] as $n | $danger | sub("%s"; $n))\($c0)"
               elif $vaur and $unsafe != "" then " \($c3)\($unreviewed)\($c0)" else "" end)
            + "\n    \((.Description // "") | clean)" end
    ' --args -- "$@" <<< "$res"$'\n'"$more" 2>/dev/null
}

aur_clean_cache() {
    # aur_clean_cache ALL：问过以后清掉没有装完的软件包；ALL=true（-Scc）时连同下载的源码、simaur 的缓存和包列表
    local all="$1" answer="" size p
    local -a paths=("$AUR_BUILD_ROOT") found=()
    [[ "$all" != true ]] || paths+=("$AUR_SRC_ROOT" "$CACHE_DIR/simaur" "$CACHE_DIR"/aur_packages*.gz.txt* "$(aur_unsafe_file)"* "$CACHE_DIR"/list.*)
    for p in "${paths[@]}"; do [[ -e "$p" ]] && found+=("$p"); done
    if (( ${#found[@]} == 0 )); then
        echo "${MSG[AUR_CLEAN_EMPTY]}"
        return 0
    fi
    size=$(du -shc -- "${found[@]}" 2>/dev/null | tail -n 1 | cut -f1)
    echo
    printf '%s\n' "${MSG[AUR_CLEAN_LIST]}"
    printf '   %s\n' "${found[@]}"
    # shellcheck disable=SC2059
    printf "\n${MSG[AUR_CLEAN_ASK]}" "$size"
    pac_read answer || answer=n
    case "${answer:-Y}" in y|Y|yes|YES) ;; *) return 0 ;; esac
    chmod -R u+w -- "${found[@]}" 2>/dev/null || true
    rm -rf -- "${found[@]}"
}

# --- fzf 预览 ---

aur_preview() {
    # aur_preview PKG CACHE_DIR COLOR：fzf 预览和 -Si 里显示 AUR 包信息，同一次 pac 里查过的直接用缓存。
    # VAUR 没有的包，最上面先显示 VAUR 的判定。官方 AUR 连不上、说不准有没有这个包时返回 1
    local pkg="$1" cache="$2/aur-info-$1.json" info status known red="" yellow="" off=""
    aur_valid_name "$pkg" || return 0
    if [[ ! -s "$cache" ]]; then
        if ! info=$(aur_rpc_info "$pkg" 2>/dev/null); then
            # 和安装时一样，VAUR 连不上就看官方 AUR 的
            if aur_is_vaur; then AUR_URL="$AUR_OFFICIAL_URL" AUR_FALLBACK=true; fi
            info=$(aur_rpc_info "$pkg") || { printf "${MSG[AUR_ERR_RPC]}\n" "$AUR_URL"; return 0; }
        fi
        if jq -e 'any(.[]; .Source == "error")' <<< "$info" >/dev/null; then
            printf "\033[33m${MSG[AUR_OFFICIAL_DOWN]}\033[0m\n"
            return 1
        fi
        if [[ "$AUR_FALLBACK" == true ]] || jq -e 'any(.[]; .Source == "aur")' <<< "$info" >/dev/null; then
            if [[ "$AUR_FALLBACK" == true ]] || ! status=$(aur_vaur_status "$pkg"); then
                # 问不到时看上次取到的名单；结果不完整，不存，下次再问
                known=$(aur_known_danger "$pkg")
                status=$(jq -nc --arg n "$known" '[if $n == "" then {Status: "error"} else {Status: "unsafe", Score: $n} end]')
                cache=/dev/null
            fi
            info=$(jq -c --argjson st "$status" 'map(.Verdict = $st[0])' <<< "$info")
        fi
        { printf '%s' "$info" > "$cache"; } 2>/dev/null || true
    else
        info=$(< "$cache")
    fi
    [[ "${3:-false}" != true ]] || red=$'\033[31m' yellow=$'\033[33m' off=$'\033[0m'
    jq -r --arg pkg "$pkg" --arg c1 "$red" --arg c3 "$yellow" --arg c0 "$off" \
        --arg unsafe "${MSG[VAUR_UNSAFE]}" --arg pending "${MSG[VAUR_PENDING]}" --arg nostatus "${MSG[VAUR_NO_STATUS]}" '
        first(.[] | select(.Name == $pkg) | .Verdict // empty)
        | (.Score // "?" | tostring) as $n
        | if .Status == "unsafe" then "\($c1)\($unsafe | sub("%s"; $n))\($c0)", (.Findings[]? | "\($c1)- \(.)\($c0)"), ""
          elif .Status == "error" then "\($c3)\($nostatus)\($c0)", ""
          else "\($c3)\($pending)\($c0)", "" end
    ' <<< "$info"
    jq -r --arg pkg "$pkg" --arg vaur "$AUR_URL" --arg aur "$AUR_OFFICIAL_URL" --argjson L "${MSG[AUR_PREVIEW_LABELS]}" '
        def j: if . == null or . == [] then "-" elif type == "array" then join("  ") else tostring end;
        def d: if . == null then "-" else todate end;
        first(.[] | select(.Name == $pkg)) // empty
        | (if .Source == "aur" then $aur else $vaur end) as $site
        | [ [$L.repo, .Source // "aur"], [$L.name, .Name], [$L.base, .PackageBase], [$L.version, .Version],
            [$L.desc, .Description], [$L.url, .URL], [$L.aur_url, "\($site)/packages/\(.Name)"],
            [$L.license, (.License | j)], [$L.provides, (.Provides | j)], [$L.depends, (.Depends | j)],
            [$L.makedepends, (.MakeDepends | j)], [$L.optdepends, (.OptDepends | j)],
            [$L.conflicts, (.Conflicts | j)], [$L.maintainer, (.Maintainer // $L.orphan)],
            [$L.votes, (.NumVotes | tostring)], [$L.popularity, (.Popularity | tostring)],
            [$L.first, (.FirstSubmitted | d)], [$L.modified, (.LastModified | d)],
            [$L.outofdate, (.OutOfDate | d)] ]
        # 按显示宽度补齐标签（中日韩字符占两格），和 pacman -Si 的排版一致
        | (map(.[0] | explode | map(if . >= 11904 then 2 else 1 end) | add) | max) as $w
        | .[] | (.[0] | explode | map(if . >= 11904 then 2 else 1 end) | add) as $lw
        | "\(.[0])\(" " * ($w - $lw + 1)): \(.[1] // "-")"
    ' <<< "$info"
}
