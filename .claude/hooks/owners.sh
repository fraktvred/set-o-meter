#!/usr/bin/env bash
# Before committing (CLAUDE.md › Commits): every uncommitted file, and which Claude sessions edited it.
#   .claude/hooks/owners.sh [--mine <session id>] [--hours N]      (from anywhere in the repo)
# Prints one line per changed or new file:
#   mine     only this session edited it: yours to commit
#   SHARED   this session and another one edited it: commit only your hunks, after asking the other session
#   OTHER    only another session edited it: not yours, leave it
#   unknown  no session's list has it: edited by hand or by a shell command (sed, a script); decide from the diff
# Sessions' lists are kept by .claude/hooks/record-edit.sh; edits older than --hours (default 24) are ignored, and
# lists untouched for a week are deleted. A session's edits of a file stop counting once that session commits the file
# ("!<path>" lines); only its own: another session's edits there may still be uncommitted (a commit of own hunks only).
mine=""
hours=24
while [ $# -gt 0 ]; do
    case "$1" in
        --mine) mine=$2; shift 2 ;;
        --hours) hours=$2; shift 2 ;;
        *) echo "usage: $0 [--mine <session id>] [--hours N]" >&2; exit 2 ;;
    esac
done

cd "$(git rev-parse --show-toplevel)" || exit 1
dir="$(git rev-parse --git-common-dir)/claude-sessions"
since=$(( $(date +%s) - hours * 3600 ))
[ -d "$dir" ] && find "$dir" -type f -mtime +7 -delete 2>/dev/null

# "<session> <path>" for every recent edit that session has not committed since.
edits=$( [ -d "$dir" ] && for list in "$dir"/*; do
    [ -f "$list" ] || continue
    session=$(basename "$list")
    awk -v s="$session" -v since="$since" '$1 >= since {
        t = $1; $1 = ""; sub(/^ /, ""); committed = sub(/^!/, ""); k = tolower($0)
        if (committed) done[k] = t; else { last[k] = t; name[k] = $0 }
    } END { for (k in last) if (last[k] > done[k]) print s " " name[k] }' "$list"
done | sort -u )

lower() { printf '%s' "$1" | tr '[:upper:]' '[:lower:]'; }
git status --porcelain --untracked-files=all | while IFS= read -r line; do
    path=${line:3}
    case "$path" in *" -> "*) path=${path##* -> } ;; esac
    path=${path#\"}; path=${path%\"}
    who=$(printf '%s\n' "$edits" | while read -r session file; do
        [ "$(lower "$file")" = "$(lower "$path")" ] && echo "$session"
    done | sort -u)
    others=$(printf '%s\n' "$who" | grep -v -x -e "${mine:-^$}" | grep . | cut -c1-8 | tr '\n' ' ')
    if [ -z "$who" ]; then
        state=unknown
    elif [ -n "$mine" ] && printf '%s\n' "$who" | grep -q -x -e "$mine"; then
        if [ -n "$others" ]; then state=SHARED; else state=mine; fi
    else
        state=OTHER
    fi
    printf '%-8s %s%s\n' "$state" "$path" "${others:+   (other sessions: $others)}"
done
