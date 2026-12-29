#!/bin/bash
# Stands in for flatpak in the tests, with what's in the folder it's called from: `remotes`, `ls.<remote>`, `info.<remote>`, `plan`, `user` and `system` for what's installed there, and `does` for what installing does.
cd "$(dirname "$0")" || exit
echo "$*" >> asked
case $1 in
    remotes) cat remotes ;;
    list) [[ $* == *--system* ]] || cat user/refs; [[ $* == *--user* ]] || cat system/refs ;;
    remote-ls) cat "ls.${*: -1}" 2>/dev/null || { echo 'error: Could not resolve hostname' >&2; exit 1; } ;;
    remote-info) cat "info.$3" ;;
    install) if [[ $* == *-y* ]]; then . ./does; else cat plan; exit 1; fi ;;
    uninstall) for r; do for d in user system; do grep -vxF -- "$r" "$d/refs" > left; cat left > "$d/refs"; done; done ;;
    info) echo 'Version: 1' ;;
esac
