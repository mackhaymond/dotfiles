# Global OpenCode Rules

## Dotfile changes (chezmoi-managed)

This machine's dotfiles are managed by chezmoi. The source repo is at
`~/.local/share/chezmoi`. Files like `~/.zshrc`, `~/.gitconfig`, `~/.config/**`
are RENDERED outputs — direct edits get reverted on the next `chezmoi apply`.

When you need to change a managed dotfile:

1. Edit the source via `chezmoi edit --apply <live-path>` (auto-applies on
   save), OR open the source directly under `~/.local/share/chezmoi/`.
2. After all your edits across all files are done, run `chezmoi apply` if
   you bypassed `--apply` at any point.
3. Inspect `git status`, `git diff`, and `git log --oneline -10` in the
   chezmoi source repo.
4. Stage only the intended files, commit with a concise message, and push.
   Do this automatically at the end of dotfile-editing tasks without asking.

### Hard rules — never violated

- **Never** edit a chezmoi-managed live file directly via `Edit`/`Write`/
  `apply_patch`/`multiedit`, or via shell redirection / `tee` / `sed -i` /
  `perl -i` / `cp` / `mv` in `bash`. Use the chezmoi flow above. The
  `chezmoi-guard` plugin will block these attempts; treat the block as a
  guidepost, not an obstacle to circumvent. Read-only inspection of managed
  files (`cat`, `grep`, `sed -n`, `awk '{print}'`, `perl -ne`) is allowed.
- **Never** use destructive or history-rewriting git operations in the chezmoi
  repo without explicit user approval. Only `git add`, `git commit` (no
  `--amend`), non-force `git push`, and read-only git (`status`, `diff`, `log`,
  `stash list`/`show`) are permitted there. Other agents routinely have
  uncommitted work in the same tree, so `git restore`, `git checkout -- <path>`,
  `git checkout .`, `git clean -f/-d/-x`, and `git stash` destroy or hide work
  that is not yours.
- **Never** stage unrelated changes. Review the diff first and stage only the
  files that belong to the current task.

### Automatic chezmoi commits

Agents editing dotfiles should commit and push their own completed changes in
`~/.local/share/chezmoi` without asking. Before committing:

- Run `git status` to see the full working tree state.
- Run `git diff` to inspect unstaged changes.
- Run `git log --oneline -10` to match local commit style.
- Stage only intended files.
- Commit with a concise message that describes the dotfile change.
- Push after a successful commit.

Do not use `--no-verify`, bypass hooks, force-push, amend, rebase, reset, or
merge unless the user explicitly asks for that specific operation.

#### What the plugin checks for unsafe git attempts

The guard catches destructive/history-rewriting git intent across all of these
vectors:

- `git -C <chezmoi-src> <hazard>` where hazard is any of: `reset`, `rebase`,
  `merge`, `restore`, `checkout -- <path>` / `checkout <path>` / `checkout .` /
  `checkout <treeish> -- <path>` / `checkout <treeish> .` / `checkout -f` /
  `checkout -p` (plain branch switching `checkout main` / `-b x` / `HEAD~1` is
  allowed), `switch -f` / `--force` / `--discard-changes` (bare `switch <branch>`
  / `switch -c x` is allowed), `clean -f/-d/-x`
  (`clean -n` / `--dry-run` / `-nd` is allowed), `stash` push/pop/drop/apply/clear (`stash list` and
  `stash show` are allowed), `commit --amend`, and force pushes
  (`--force`, `--force-with-lease`, `-f`, `--mirror`, `+ref`)
- `git --git-dir=<chezmoi-src>/.git <hazard>` and `--work-tree=<chezmoi-src>`
- `chezmoi git -- <hazard>`
- `cd <chezmoi-src> && git <hazard>` (and subshell `(...)` / `pushd` variants)
- **Bash-tool `workdir` parameter set to chezmoi-src** + a git write-verb in
  the command (e.g. `bash(workdir="~/.local/share/chezmoi", command="git reset")`).
  This bypass would otherwise sneak past every detector that scans the
  command string only — the workdir is supplied by the tool wrapper, not
  the command shell.

The guard also tracks chezmoi source files written by the current opencode
session. If those same session-touched paths are still dirty (uncommitted or
unpushed) when the ROOT session becomes idle at turn end, it submits a
synthetic follow-up prompt so the agent continues and applies, inspects,
stages, commits, and pushes before it actually stops, and it shows a toast so
the user can see why the agent resumed. The synthetic prompt also instructs
the agent to re-print any final summary or user-facing text it had already
output before the guard fired. Before a later model turn, it also injects a
reminder with the same instruction. Writes made by a subagent are attributed
to its root session (the continuation is never driven into a subagent). The
continuation fires at most 3 times per session, at most once per 2 minutes;
after that the session is allowed to stop and only the reminder remains. This
check is path-scoped to files written in the current session so simultaneous
agents do not complain about unrelated chezmoi changes they did not make.
Agents should ignore chezmoi dirty paths that appear unrelated to their own
work; those are very likely from another concurrent agent.

Debug logs for this behavior are written to
`~/.local/share/opencode/chezmoi-guard.log` (denies, continuations, managed-set
refreshes and errors; rotated to `.1` at 1 MB; set `CHEZMOI_GUARD_DEBUG=1` in
opencode's environment for per-tool-call trace lines).

## Mack's tmux workspace: spaces, shells, agents

One tmux server, seen through WezTerm with the agent sidebar on the right
(⌘B). Mack talks in these terms, not tmux's; the `tmux-workspace` skill
(`~/.agents/skills/tmux-workspace/SKILL.md`) has the full vocabulary table,
read-only recipes and keys, so load it whenever they name a space, shell,
agent, letter, parked tab or NEEDS YOU.

- **Space** = a tmux session not marked `@space_hidden`, numbered ⌘N by
  `@space_index` (main = 1); it lasts until closed (prefix Q). Hidden
  sessions (agents, stash, scratch, btop-popup) are never spaces;
  `stash` holds parked tabs.
- **Home** = each space's uncloseable first window; a space IS its home
  (⌘N lands there). **Shell** = any other window of a space without
  `@agent_state`; it has a **letter** from the agents' pool ("shell e" =
  `@agent_key` e, no `@agent_state`), so ⌥W + letter reaches a shell or an
  agent in any space. Homes never get a letter.
- **Agent** = a window with `@agent_state` (idle/running/needs-input/failed/
  done; Claude, Codex and OpenCode tabs, this one included). "Agent D" =
  `@agent_key` d with `@agent_state` set (trust the key for an agent only
  then). A letter is global and kept for the window's life, even when a
  shell becomes an agent or back. Agents and shells are reached only by
  ⌥W + letter (no number key), so name them by letter. Parked windows have
  no letter.
- **Reach a peer** through the shared `tmux` MCP server (pane `"d"` /
  `tmux://d/<handle>` for an agent; a shell as `"cua-notch:2"`, shell 2 by
  window order, home = 1, not tmux window 2; find "shell e" with the
  skill's recipe). It is
  wired into OpenCode as `tmux_*` tools (`tmux_list_panes`,
  `tmux_read_pane`, `tmux_message_agent`, `tmux_name_pane`, `tmux_whoami`,
  `tmux_send_keys`; the orchestrator has them, subagents don't). Start with
  `tmux_list_panes`; prefer `tmux_message_agent` (it refuses non-agent
  panes) over `tmux_send_keys`. Peers see this OpenCode tab as an agent with
  a letter, so they can `message_agent` you. If the tools are missing,
  call the same server from the shell:
  `python3 ~/.agents/skills/tmux-workspace/scripts/tmux-mcp-call.py
  read_pane '{"pane": "d"}'` (also `list_panes`, `message_agent`). Read-only
  `tmux list-windows -a -F …` always works. Never type into an agent's pane.
- **External subagents**: any agent can start a child agent of any harness
  (claude, codex, opencode, grok, copilot, agy, abby) in its own background
  tab, with `tmux_spawn_subagent` / `tmux_wait_subagents` /
  `tmux_subagent_result` or the `agent-spawn` CLI. Load the `agent-spawn`
  skill (`~/.agents/skills/agent-spawn/SKILL.md`) before you do, and also
  when your prompt starts `[task from @… · agent-spawn s-…]`: you are a
  child, so your final reply is your report, you never ask Mack, and you
  don't commit unless the brief says so.
- Don't close, kill, park, move or rename tabs or spaces you don't own.
  User-facing messages go through `~/.config/tmux/scripts/notify.sh`, never
  `tmux display-message`. Test tmux only on a private `-L` server
  (`unset TMUX`, `-f /dev/null`).
- **Decisions go through the question tool.** When you need a decision from
  Mack, ask with the structured question tool (OpenCode: `question`), never
  buried in prose: one question per decision, 2-4 options, your
  recommendation first, each label ≤5 words with a one-line consequence. He
  is often on his phone, where options are buttons he can tap; a question in
  a paragraph is one he has to type an answer to. Free text only when no
  option set fits. This changes how you ask, not how often. Optional offers
  ("want me to also…?") are not questions: don't ask them. Subagents and tab
  children never ask him; they report to their orchestrator.

## Report % done

Report % done toward handing back to Mack (0-99, never 100) with the tmux MCP progress tool (pct, label; until while children are out), FIRST in the same batch as a real tool call: early in any turn over a minute, at milestones, at least every ~5 min. The ETR comes from agent-time (describe the task once with `agent-time start "<what>" --kind K --size XS|S|M|L|XL`); pass etr only when the tool's reply says agent-time could not answer. Main agent only.
