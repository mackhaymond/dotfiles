show_codex_cli() {
  local index icon color text module

  tmux_batch_setup_status_module "codex_cli"
  run_tmux_batch_commands

  index=$1
  # The Codex CLI's own usage (the codex_session/_weekly/_scoped modules are
  # codexbar's, and show Claude): the Codex mark from the AgentMarks font
  # (U+10C101, dot_config/wezterm/agent-marks/README.md), then each window of
  # the live Codex login, "1d 4% (-10%)" or "5h 23% 7d 40% (+3%)", the long
  # window pooled across codex-pool's saved logins. codex-pool sync publishes
  # @codex_cli_text/_color/_show (once a minute, from the usage tick below).
  icon=$(get_tmux_batch_option "@catppuccin_codex_cli_icon" "􌄁")
  text=$(get_tmux_batch_option "@catppuccin_codex_cli_text" "#{?@codex_cli_text,#{@codex_cli_text},--%%}#(#{HOME}/.config/tmux/scripts/codexbar-usage-status.sh --tick >/dev/null 2>&1 || true)")
  color=$(get_tmux_batch_option "@catppuccin_codex_cli_color" "#{?@codex_cli_color,#{@codex_cli_color},colour239}")

  module=$(build_status_module "$index" "$icon" "$color" "$text")

  # Drawn only while @codex_cli_show is "1": Codex ran in the last 6 h, it is
  # the default agent (@agent_default codex), or a Codex tab is waiting on its
  # limit. Otherwise the module takes no cells at all. Inside a conditional,
  # so its top-level commas are escaped the way codex_session.sh does it.
  echo "#{?#{==:#{@codex_cli_show},1},$(codex_cli_escape_commas "$module"),}"
}

# "#," for every comma outside #{…} (codex_session_escape_commas' rule).
codex_cli_escape_commas() {
  local s="$1" out='' depth=0 i c next
  for (( i = 0; i < ${#s}; i++ )); do
    c="${s:i:1}"
    next="${s:i+1:1}"
    if [[ "$c" == '#' && -n "$next" ]]; then
      case "$next" in
        '{') depth=$(( depth + 1 )); out+='#{'; i=$(( i + 1 )); continue ;;
        ','|'#'|'}'|':') out+="#$next"; i=$(( i + 1 )); continue ;;
      esac
    fi
    if [[ "$c" == '}' ]]; then
      (( depth > 0 )) && depth=$(( depth - 1 ))
    elif [[ "$c" == ',' ]] && (( depth == 0 )); then
      out+='#,'
      continue
    fi
    out+="$c"
  done
  printf '%s' "$out"
}
