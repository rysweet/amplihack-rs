#!/bin/bash
# statusline.sh tolerates individual command failures (display-only)
# so pipefail is intentionally not set — partial output is better than no output

# Amplihack Status Line
# Shows: directory, git branch, model, tokens, cost, duration, background agents
#
# Configure in ~/.claude/settings.json:
#   "statusLine": {
#     "type": "command",
#     "command": "$CLAUDE_PROJECT_DIR/.claude/tools/statusline.sh"
#   }

# Read JSON from Claude Code and normalize (remove newlines for reliable parsing)
input=$(cat | tr -d '\n\r')

# Extract values without jq (portable)
extract_json() {
    local key="$1"
    local default="$2"
    local value=$(echo "$input" | grep -o "\"$key\"[[:space:]]*:[[:space:]]*\"[^\"]*\"" | sed "s/.*: *\"\([^\"]*\)\".*/\1/" | head -1)
    if [ -z "$value" ]; then
        value=$(echo "$input" | grep -o "\"$key\"[[:space:]]*:[[:space:]]*[^,}]*" | sed "s/.*: *\([^,}]*\).*/\1/" | tr -d ' ' | head -1)
    fi
    echo "${value:-$default}"
}

# Extract session data
current_dir=$(extract_json "current_dir" "")
[ -z "$current_dir" ] && current_dir=$(extract_json "cwd" "$(pwd)")
model_name=$(extract_json "display_name" "Claude")
model_id=$(extract_json "id" "")
total_cost=$(extract_json "total_cost_usd" "0")
total_duration=$(extract_json "total_duration_ms" "0")
transcript_path=$(extract_json "transcript_path" "")

# Extract session ID from transcript path
extract_session_id() {
    local transcript_path="$1"

    # Return empty if no transcript path
    [ -z "$transcript_path" ] && return

    # Extract session_id from path pattern: .../{session_id}/transcript.jsonl
    # The session ID is a UUID like: d9970265-92fd-4544-ab3c-78309a5ee3a5
    local session_id=$(echo "$transcript_path" | grep -oE '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}' | head -1)

    # Fallback: Try older /sessions/ path pattern
    if [ -z "$session_id" ]; then
        session_id=$(echo "$transcript_path" | sed -n 's|.*/sessions/\([^/]*\)/.*|\1|p')
    fi

    # Fallback: Check CLAUDE_SESSION_ID env var
    if [ -z "$session_id" ] && [ -n "$CLAUDE_SESSION_ID" ]; then
        session_id="$CLAUDE_SESSION_ID"
    fi

    echo "$session_id"
}

# Get session ID
session_id=$(extract_session_id "$transcript_path")

# Change to directory for git
cd "$current_dir" 2>/dev/null || cd "$(pwd)"

# Format directory (~ for home)
display_dir=$(echo "$current_dir" | sed "s|^$HOME|~|")

# Model color (red=Opus, green=Sonnet, blue=Haiku)
case "$model_id" in
    *opus*) model_color="31" ;;
    *sonnet*) model_color="32" ;;
    *haiku*) model_color="34" ;;
    *)
        case "$model_name" in
            *Opus*|*opus*) model_color="31" ;;
            *Sonnet*|*sonnet*) model_color="32" ;;
            *Haiku*|*haiku*) model_color="34" ;;
            *) model_color="37" ;;
        esac
        ;;
esac

# Git info
git_info=""
if git rev-parse --is-inside-work-tree &>/dev/null; then
    branch=$(git symbolic-ref --quiet --short HEAD 2>/dev/null || git rev-parse --short HEAD 2>/dev/null)
    if [ -n "$branch" ]; then
        # Check for uncommitted changes
        if ! git diff-index --quiet HEAD 2>/dev/null; then
            git_color="33"  # Yellow (dirty)
            dirty_marker="*"
        else
            git_color="36"  # Cyan (clean)
            dirty_marker=""
        fi

        # Get remote name
        remote=$(git remote 2>/dev/null | head -1)
        if [ -n "$remote" ]; then
            git_info=" \033[${git_color}m($branch$dirty_marker → $remote)\033[0m"
        else
            git_info=" \033[${git_color}m($branch$dirty_marker)\033[0m"
        fi
    fi
fi

# Calculate tokens from transcript.
#
# A transcript only grows, so the count is kept per transcript in a small state
# file and each refresh reads only the bytes added since the last one. The state
# file is one line of four numbers: device, inode, byte offset reached and the
# running total. It lives under ${XDG_CACHE_HOME:-$HOME/.cache}/amplihack/
# statusline-tokens/, named by the cksum of the transcript path, in a 0700
# directory with 0600 files, and holds no transcript content.
#
# Only complete lines are counted: the bytes after the last newline are a line
# still being written, and are read again on the next refresh. A transcript with
# a different device or inode, or shorter than the stored offset, is counted
# again from the start, as is one whose state file is missing or malformed. The
# total equals a full count of the four fields over the file's complete lines.
# Two panes refreshing the same transcript may both read the new bytes; each
# writes a whole state file and renames it into place, so neither leaves a wrong
# total.
#
# State files are pruned whenever a new one is started (a transcript seen for
# the first time, or counted again from the start). A state file not written for
# more than 30 days is removed, and so is a temporary file more than 60 minutes
# old, which a save killed between mktemp and mv leaves behind. Removing a state
# file costs only a full recount if that transcript is shown again.

# Succeeds when $1 is a non-empty string of at most 18 digits (fits in 64 bits).
statusline_is_count() {
    case "$1" in
        ''|*[!0-9]*) return 1 ;;
    esac
    [ ${#1} -le 18 ]
}

# Succeeds when $1 holds exactly three counts, and prints them.
statusline_identity_fields() {
    set -- $1
    [ $# -eq 3 ] && statusline_is_count "$1" && statusline_is_count "$2" && statusline_is_count "$3" &&
        echo "$1 $2 $3"
}

# Prints "device inode size" for file $1, or nothing. GNU stat is tried first
# because GNU `stat -f` succeeds but describes the file system, not the file.
# BSD stat runs only when the GNU form gives no usable answer, so a refresh on
# Linux starts one stat process, not two.
statusline_file_identity() {
    statusline_identity_fields "$(stat -c '%d %i %s' "$1" 2>/dev/null)" ||
        statusline_identity_fields "$(stat -f '%d %i %z' "$1" 2>/dev/null)"
}

# Reads at most $3 bytes of file $1 from byte offset $2 and prints "bytes
# total": the bytes up to and including the last newline, and $4 plus the sum of
# the four token fields on those complete lines. Each field is matched as
# `grep -o '"<field>"[[:space:]]*:[[:space:]]*[0-9]*'` matches it, left to right
# and several per line; a field with no digits counts as 0.
#
# The byte figure is never taken from awk. POSIX defines awk's length() in
# characters, and some awk versions (the second edition of the original BSD awk,
# for one) count UTF-8 characters whatever LC_ALL says, so a byte offset summed
# from length() would fall short on any non-ASCII line and the next refresh
# would count lines again. The bytes are measured with tail, head, od, sed and
# wc, which work in bytes, and awk only sums the fields.
#
# When the last byte read is a newline, which is the usual case, every byte read
# is a complete line and the window is read once. Otherwise the last line is
# still being written: sed drops it and wc measures what is left, which reads
# the window a second time.
statusline_count_from() {
    local file="$1" offset="$2" limit="$3" base="$4" last complete sum
    if [ "$limit" -le 0 ]; then
        echo "0 $base"
        return 0
    fi
    last=$(tail -c +$((offset + limit)) "$file" 2>/dev/null | head -c 1 2>/dev/null |
        od -An -c 2>/dev/null | tr -d ' \n')
    if [ "$last" = '\n' ]; then
        complete="$limit"
    else
        # sed '$d' removes the last line, which here has no newline. A read
        # that fails measures 0 bytes, so nothing is counted and the offset
        # stays where it was.
        complete=$(tail -c +$((offset + 1)) "$file" 2>/dev/null | head -c "$limit" 2>/dev/null |
            LC_ALL=C sed '$d' 2>/dev/null | wc -c | tr -d ' ')
        statusline_is_count "$complete" && [ "$complete" -le "$limit" ] || return 1
    fi
    if [ "$complete" -eq 0 ]; then
        echo "0 $base"
        return 0
    fi
    sum=$(tail -c +$((offset + 1)) "$file" 2>/dev/null | head -c "$complete" 2>/dev/null |
        LC_ALL=C awk -v base="$base" '
            BEGIN { sum = 0 }
            {
                line = $0
                while (match(line, /"(input_tokens|output_tokens|cache_read_input_tokens|cache_creation_input_tokens)"[[:space:]]*:[[:space:]]*[0-9]*/)) {
                    field = substr(line, RSTART, RLENGTH)
                    sub(/^[^:]*:[[:space:]]*/, "", field)
                    sum += field
                    line = substr(line, RSTART + RLENGTH)
                }
            }
            END { printf "%.0f\n", base + sum }
        ')
    statusline_is_count "$sum" || return 1
    echo "$complete $sum"
}

calculate_tokens() {
    local transcript="$1"

    # Return 0 if transcript doesn't exist or is not a regular file
    if [ -z "$transcript" ] || [ ! -f "$transcript" ]; then
        echo "0"
        return
    fi

    local identity dev="" ino="" size
    if identity=$(statusline_file_identity "$transcript"); then
        set -- $identity
        dev="$1" ino="$2" size="$3"
    else
        # No usable stat: count the whole file and keep no state. Without a
        # device and inode a stored offset cannot be trusted, so every refresh
        # on such a host reads the whole transcript, as the status line did
        # before #1921 (in one pass instead of four). Nothing is printed to say
        # so; set AMPLIHACK_STATUSLINE_DEBUG=1 to have it written to stderr.
        [ -n "${AMPLIHACK_STATUSLINE_DEBUG:-}" ] &&
            echo "statusline: stat gave no device, inode and size for $transcript; reading the whole transcript" >&2
        size=$(wc -c 2>/dev/null < "$transcript" | tr -d ' ')
        statusline_is_count "$size" || size=0
    fi

    local state_dir="" state_file="" key
    if [ -n "$dev" ]; then
        state_dir="${XDG_CACHE_HOME:-$HOME/.cache}/amplihack/statusline-tokens"
        key=$(printf '%s' "$transcript" | cksum 2>/dev/null)
        set -- $key
        if statusline_is_count "$1" && statusline_is_count "$2"; then
            state_file="$state_dir/$1-$2"
        fi
    fi

    # A missing, unreadable or malformed state file, a different device or
    # inode, or a file shorter than the offset all mean: count from the start.
    # 2>/dev/null comes before < "$state_file": redirections apply left to
    # right, so in the other order an unreadable file's open error would reach
    # the original stderr.
    local offset=0 total=0 have_state=0 s_dev s_ino s_off s_total s_rest
    if [ -n "$state_file" ] && [ -f "$state_file" ] &&
        read -r s_dev s_ino s_off s_total s_rest 2>/dev/null < "$state_file" &&
        [ -z "$s_rest" ] &&
        statusline_is_count "$s_dev" && statusline_is_count "$s_ino" &&
        statusline_is_count "$s_off" && statusline_is_count "$s_total" &&
        [ "$s_dev" = "$dev" ] && [ "$s_ino" = "$ino" ] && [ "$s_off" -le "$size" ]; then
        offset="$s_off"
        total="$s_total"
        have_state=1
    fi

    local counted bytes new_total
    counted=$(statusline_count_from "$transcript" "$offset" $((size - offset)) "$total")
    set -- $counted
    if [ $# -eq 2 ] && statusline_is_count "$1" && statusline_is_count "$2"; then
        bytes="$1"
        new_total="$2"
    else
        echo "$total"
        return
    fi

    # Write only when something changed, so an idle refresh writes nothing.
    if [ -n "$state_file" ] && { [ "$bytes" -gt 0 ] || [ "$have_state" -eq 0 ]; }; then
        statusline_save_state "$state_dir" "$state_file" "$dev $ino $((offset + bytes)) $new_total"
        [ "$have_state" -eq 0 ] && statusline_prune_state "$state_dir"
    fi

    echo "$new_total"
}

# Writes line $3 to state file $2 in directory $1: a private temporary file in
# the same directory, renamed into place. Any failure leaves the old state.
statusline_save_state() {
    local dir="$1" file="$2" line="$3" tmp
    if [ ! -d "$dir" ]; then
        (umask 077 && mkdir -p "$dir") 2>/dev/null || return 0
        chmod 700 "$dir" 2>/dev/null
    fi
    tmp=$(mktemp "$dir/.tmp.XXXXXX" 2>/dev/null) || return 0
    if printf '%s\n' "$line" > "$tmp" 2>/dev/null && mv -f "$tmp" "$file" 2>/dev/null; then
        return 0
    fi
    rm -f "$tmp" 2>/dev/null
    return 0
}

# Removes from state directory $1 the state files not written for more than 30
# days and the temporary files more than 60 minutes old. The age limit on
# temporary files leaves alone those another pane is still writing.
statusline_prune_state() {
    [ -d "$1" ] || return 0
    find "$1" -maxdepth 1 -type f \
        \( -name '.tmp.*' -mmin +60 -o ! -name '.*' -mtime +30 \) \
        -exec rm -f {} + 2>/dev/null
    return 0
}

# Format tokens for display
format_tokens() {
    local tokens="$1"

    # Handle zero/empty
    if [ -z "$tokens" ] || [ "$tokens" -eq 0 ] 2>/dev/null; then
        echo ""
        return
    fi

    # Format based on magnitude
    if [ "$tokens" -ge 1000000 ]; then
        # Millions: 1.2M
        echo "$(awk "BEGIN {printf \"%.1f\", $tokens/1000000}" 2>/dev/null || echo "0")M"
    elif [ "$tokens" -ge 1000 ]; then
        # Thousands: 234K
        echo "$(($tokens / 1000))K"
    else
        # Under 1K: show exact number
        echo "$tokens"
    fi
}

# Get and format token count
total_tokens=$(calculate_tokens "$transcript_path")
tokens_formatted=$(format_tokens "$total_tokens")
if [ -n "$tokens_formatted" ]; then
    tokens_str=" \033[36m🎫 $tokens_formatted\033[0m"
else
    tokens_str=""
fi

# Format cost (handle awk variations)
cost_formatted=$(echo "$total_cost" | awk '{printf "%.2f", $1}' 2>/dev/null || echo "0.00")

# Format duration
if [ "$total_duration" -eq 0 ] 2>/dev/null; then
    duration_str=""
else
    duration_seconds=$((total_duration / 1000))
    if [ $duration_seconds -lt 60 ]; then
        duration_str=" ⏱${duration_seconds}s"
    elif [ $duration_seconds -lt 3600 ]; then
        duration_minutes=$((duration_seconds / 60))
        duration_str=" ⏱${duration_minutes}m"
    else
        duration_hours=$((duration_seconds / 3600))
        duration_str=" ⏱${duration_hours}h"
    fi
fi

# Power-steering session counter (invocations for current session)
# Uses session_id in path like lock counter
power_steering_str=""
# Use CLAUDE_PROJECT_DIR to find counter (works in worktrees)
project_dir="${CLAUDE_PROJECT_DIR:-$current_dir}"
if [ -n "$session_id" ]; then
    ps_count_file="$project_dir/.claude/runtime/power-steering/$session_id/session_count"
    if [ -f "$ps_count_file" ]; then
        ps_count=$(cat "$ps_count_file" 2>/dev/null || echo "0")
        if [ "$ps_count" -gt 0 ] 2>/dev/null; then
            power_steering_str=" \033[35m🚦×$ps_count\033[0m"
        fi
    fi
fi

# Lock mode indicator (if active)
# Note: session_id is NOT required for basic lock indicator - only for counter
lock_str=""
# Use CLAUDE_PROJECT_DIR to find lock file (works in worktrees)
lock_flag="$project_dir/.claude/runtime/locks/.lock_active"
if [ -f "$lock_flag" ]; then
    # Lock is active - show basic indicator first
    lock_str=" \033[33m🔒\033[0m"

    # Optionally enhance with counter if session_id available
    if [ -n "$session_id" ]; then
        lock_counter_file="$project_dir/.claude/runtime/locks/$session_id/lock_invocations.txt"
        if [ -f "$lock_counter_file" ]; then
            lock_count=$(cat "$lock_counter_file" 2>/dev/null || echo "0")
            if [ "$lock_count" -gt 0 ] 2>/dev/null; then
                lock_str=" \033[33m🔒×$lock_count\033[0m"
            fi
        fi
    fi
fi

# Background agents indicator
# Detects subagents spawned in current session and shows running/stopped count
# Format: 🤖 green_running / red_stopped (e.g., "🤖 2 / 3" = 2 running, 3 stopped)
# When no running: 🤖 red_stopped only (e.g., "🤖 3" = all 3 stopped)
# Active detection uses file modification time heuristic (modified in last 10 seconds)
# Note: Background bash tasks cannot be reliably detected, only subagents
agents_str=""
if [ -n "$session_id" ]; then
    # Build project path from current_dir (Claude uses hyphenated path)
    project_path=$(echo "$current_dir" | sed 's|^/||; s|/|-|g')
    subagents_dir="$HOME/.claude/projects/-$project_path/$session_id/subagents"

    if [ -d "$subagents_dir" ]; then
        # Count total subagent files
        total_agents=$(ls -1 "$subagents_dir"/agent-*.jsonl 2>/dev/null | wc -l)

        if [ "$total_agents" -gt 0 ] 2>/dev/null; then
            # Count recently active agents (modified in last 10 seconds)
            now=$(date +%s)
            active_agents=0
            for agent_file in "$subagents_dir"/agent-*.jsonl; do
                if [ -f "$agent_file" ]; then
                    file_mtime=$(stat -c %Y "$agent_file" 2>/dev/null || stat -f %m "$agent_file" 2>/dev/null)
                    if [ -n "$file_mtime" ]; then
                        age=$((now - file_mtime))
                        if [ "$age" -lt 10 ]; then
                            active_agents=$((active_agents + 1))
                        fi
                    fi
                fi
            done

            finished_agents=$((total_agents - active_agents))

            # Format: 🤖 🟢running / 🔴stopped
            if [ "$active_agents" -gt 0 ]; then
                agents_str=" 🤖 \033[32m${active_agents}\033[0m / \033[31m${finished_agents}\033[0m"
            else
                # No running agents - just show stopped count in red
                agents_str=" 🤖 \033[31m${finished_agents}\033[0m"
            fi
        fi
    fi
fi

# Output status line
echo -e "\033[32m$display_dir\033[0m$git_info \033[${model_color}m$model_name\033[0m$tokens_str 💰\$$cost_formatted$duration_str$agents_str$power_steering_str$lock_str"
