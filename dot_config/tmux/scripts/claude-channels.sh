# claude-channels.sh: THE definition of the flag that gives a Claude Code
# session tmux-mcp's channel (plugin tmux-channel from the local "tmux-mcp"
# marketplace, allowlisted in managed settings). With it, message_agent
# deliveries arrive as <channel source="...inbox"> events instead of being
# pasted into the prompt box (agent-tab-indicator.sh unwraps them). Sourced,
# from bash or zsh, by every place that starts an interactive `claude`:
#
#   ~/.zshrc               claude() / abby(): typed commands, the cl/clc/clr
#                          aliases, and every tab born with ZSH_AUTOSTART=claude
#                          or abby (prefix k, ⌘R, ⌘E's agent-launch.sh rows,
#                          space.sh, claude-dir-picker.sh) or typed into a
#                          shell (stash.sh's unpark `claude --resume`)
#   closed-tabs.sh         build_cmd: ⌘Z reopen and agent-refresh.sh restarts
#   assistant-restore.sh   tmux restore
#   agent-spawn            (Python) reads CLAUDE_CHANNELS_ARG from this file
#
# The last three write `command claude`, which skips the zsh wrapper, so they
# add the flag themselves (unless the saved command line already has one).
# Headless `-p` runs never get it.
#
# `=` form on purpose: --channels is variadic, so `--channels X "a prompt"`
# would take the prompt for a second channel (agent-spawn's --add-dir= note).

CLAUDE_CHANNELS_ARG='--channels=plugin:tmux-channel@tmux-mcp'

# claude_channels_wanted ARG...: 0 when `claude ARG...` starts the interactive
# TUI and names no --channels of its own. 1 (pass straight through) for -p /
# --print (headless), -v / --version, -h / --help, an explicit --channels, and
# any subcommand: a bare word before `--` that is one of `claude --help`'s
# Commands, plus commander's implicit `help`. A prompt is one word (quoted), so
# only a prompt that IS a command name counts, and claude itself would run
# that as the subcommand anyway. Nothing after `--` is looked at.
#
# A flag's VALUE is no subcommand and no option (`--debug mcp`, `--add-dir
# plugins`, `--append-system-prompt -p`), so it is skipped the way claude's
# own parser takes it:
#   one    a required value: the next word, whatever it looks like. The
#          one-value part of cvflag in assistant-restore.sh's JQ_PROG (=
#          closed-tabs.sh build_cmd's list; keep the three in step), plus the
#          other value flags of `claude --help`.
#   many   variadic: every following word up to the next option (the
#          binary's variadic set: --add-dir, --tools, --mcp-config, ...).
#   opt    an optional value: the next word unless it is an option (the
#          binary's optional-value set: --debug, --resume, --worktree, ...).
# KEEP CURRENT: the flag lists and the subcommand list are from Claude Code
# 2.1.335 (`claude --help`, plus its argv pre-scan); a new subcommand or value
# flag in a later release needs a line here.
claude_channels_wanted() {
    local a skip=""
    for a in "$@"; do
        case "$skip" in
            one) skip=""; continue ;;
            opt|many)
                case "$a" in
                    -*) skip="" ;;
                    *) [ "$skip" = opt ] && skip=""; continue ;;
                esac ;;
        esac
        case "$a" in
            --) break ;;
            -p|--print|--print=*|-v|--version|-h|--help|--channels|--channels=*) return 1 ;;
            --add-dir|--allowedTools|--allowed-tools|--disallowedTools|--disallowed-tools|--tools|--mcp-config|--betas|--file|--dangerously-load-development-channels)
                skip=many ;;
            --model|--permission-mode|--append-system-prompt|--system-prompt|--append-system-prompt-file|--system-prompt-file|--settings|--setting-sources|--agents|--agent|--fallback-model|--session-id|--output-format|--input-format|--max-turns|--plugin-dir|--effort|-n|--name|--debug-file|--json-schema|--max-budget-usd|--autocompact|--plugin-url|--permission-prompts|--environment|--remote-control-session-name-prefix)
                skip=one ;;
            -d|--debug|-r|--resume|--from-pr|-w|--worktree|--teleport|--cloud|--remote-control|--rc|--prompt-suggestions)
                skip=opt ;;
            -*) ;;
            agents|attach|auth|auto-mode|doctor|gateway|import|install|logs|mcp|plugin|plugins|purge|respawn|rm|setup-token|stop|kill|ultrareview|update|upgrade|help) return 1 ;;
        esac
    done
    return 0
}

# claude_launching: run just before an interactive claude starts here
# (claude_channels_wanted said yes): no "Trust this folder?" question, in any
# folder (claude-trust, whose header says why). Prints only when a
# stranger's clone is not trusted yet (claude-vet), and why. Fails, so that the
# launch stops, only when such a one still carries an old mark.
claude_launching() {
    command claude-trust >/dev/null
    [ $? -ne 3 ]
}
