#!/usr/bin/env bash
# PostToolUse hook (Edit / Write / NotebookEdit, and Bash for commits): notes which file this Claude session changed, so an agent about to
# commit can see whether another session works in the same files (`.claude/hooks/owners.sh`, CLAUDE.md › Commits).
# One list per session in the git folder (shared by every session in this checkout, never committed):
#   <git-dir>/claude-sessions/<session id>   lines "<unix time> <repo-relative path>", or "<unix time> !<path>" when
#   this session committed that file (its edits before that are done; owners.sh stops counting them)
# Plain bash 3.2 and sed (macOS) and Git Bash (Windows); no jq. It must never fail a tool call, so it always exits 0.
input=$(cat)
# A JSON string field; Windows backslashes (escaped in JSON as two) become one slash.
field() { printf '%s' "$input" | grep -o "\"$1\":\"[^\"]*\"" | head -n 1 | sed -e "s/^\"$1\":\"//" -e 's/"$//' | tr '\\' '/' | tr -s '/'; }
session=$(field session_id)
[ -z "$session" ] && exit 0
cd "${CLAUDE_PROJECT_DIR:-.}" 2>/dev/null || exit 0
root=$(git rev-parse --show-toplevel 2>/dev/null) || exit 0
dir="$(git rev-parse --git-common-dir)/claude-sessions"

if [ "$(field tool_name)" = Bash ]; then
    field command | grep -q 'git .*commit' || exit 0
    now=$(date +%s)
    head=$(git log -1 --format=%ct 2>/dev/null) || exit 0
    # A HEAD this fresh was made by this call; a refused commit leaves an older one.
    [ $(( now - head )) -le 60 ] && [ -f "$dir/$session" ] || exit 0
    git diff-tree --no-commit-id --name-only -r HEAD | sed "s/^/$now !/" >> "$dir/$session"
    exit 0
fi

path=$(field file_path)
[ -z "$path" ] && path=$(field notebook_path)
[ -z "$path" ] && exit 0
mkdir -p "$dir" 2>/dev/null || exit 0

# Repo-relative, compared without case (Windows drive letters and paths come in either case).
lower() { printf '%s' "$1" | tr '[:upper:]' '[:lower:]'; }
case "$(lower "$path")" in
    "$(lower "$root")"/*) path=${path:${#root}+1} ;;
    /*|?:/*) exit 0 ;; # outside the repo (scratchpad, memory): nobody commits it
esac

list="$dir/$session"
if [ ! -f "$list" ]; then
    # The first edit tells the agent its own list, which `owners.sh --mine` needs.
    printf '{"hookSpecificOutput":{"hookEventName":"PostToolUse","additionalContext":"This session records its edits in %s (session %s); run .claude/hooks/owners.sh --mine %s before committing."}}\n' \
        "$list" "$session" "$session"
fi
printf '%s %s\n' "$(date +%s)" "$path" >> "$list"
exit 0
