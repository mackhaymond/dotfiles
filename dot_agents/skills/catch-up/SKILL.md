---
name: catch-up
description: Get Mack back into an old or resumed tab in 15 seconds, and finish it off when its work is done or no longer needed. Load when he says "catch up", "catch me up", "where were we", "where's this at", "what was this tab", "remind me what this was", or opens a tab from the prefix O review, a wake from sleep, an unpark or a snooze coming back and asks what it is. Also for "catch me up on agent D" (another tab, read-only). Adapted from t3dotgg/tstack's catch-up for solo work: no PRs or teammates; done means committed, pushed, installed and seen working, and the tab ends on a settle, park or snooze recommendation.
---

# Catch up

Mack works alone, across many tabs, and comes back to a tab hours or days
later, often from the prefix O review (close / park / snooze / keep), after
waking an asleep tab, unparking one, or when a snooze brings it back. "Catch
up" means: tell him in 15 seconds what this tab was and where it stands, and
if the work is finished or no longer needed, finish it off so he can settle
the tab.

It also arrives on its own: a tab a snooze brings back resumes with the first
message `catch me up (sent automatically: this tab just came back from a
snooze)`. (A tab woken from sleep comes back quiet, unless `@wake_catchup` is
on: `… just woke from sleep`.) Treat it exactly as his request. For a snooze, the date it was
snoozed until was the WAIT you or he chose: check whether what it waited for
happened.

There are no PRs, issues or teammates to check. The questions are: did this
tab's work land, is it still needed, and what does he do with the tab now.

## What "catch up" authorizes

For THIS tab's own work, without asking:

- every read-only check below, anywhere;
- rebasing this tab's own unmerged worktree branch onto the current base, and
  rerunning its checks;
- finishing the last step of work this tab already finished and committed:
  pushing its commits, the install step (`chezmoi apply` of its own files, a
  rebuild, a relaunch, `claude plugin update` after a version bump, a
  redeploy), so the thing Mack uses runs it;
- on DROP, cleaning up what this tab started, by recorded handle only (step 3).

Never, even here: discard or overwrite uncommitted changes (his or anyone's),
delete an unmerged branch, merge unreviewed work into main, touch another
tab's ptys, worktrees or children, or close, park, snooze or settle any tab
(this one included). You recommend with the settle line; Mack presses the key.
Anything past this list is a question for him.

## 1. Rebuild what this tab was doing

- `whoami` (tmux MCP): the tab's title, letter, and whether it is **pinned**
  or **kept** (both change the ending, step 4).
- `list_ptys`: a resumed tab gets its ptys back a few seconds after start; if
  you expect some and see none, wait briefly and look once more. A pty still
  running something is "out".
- `agent-spawn list` / `list_subagents`: this tab's children and their state.
- The conversation itself. If it was summarized, the summary's file paths,
  commit hashes and promises are the leads; this session's commits carry its
  `Claude-Session:` trailer, so `git log --all --grep '<session id>'` in the
  repos it touched finds them.

Write down for yourself: the goal, the repos/files/services it touched, what
it promised Mack, and anything it left running.

## 2. Is the work done, still needed, or obsolete?

Check against the live state, not the conversation's memory of it:

- **Landed?** In each repo it touched: `git status --short` for its own files
  (shared repos such as chezmoi and cua-notch always hold other agents'
  uncommitted files; only this tab's count), `git log` for its commits on
  the base branch, `git status -sb` for unpushed ones, `git worktree list` for
  a worktree it left.
- **Installed?** The thing Mack uses runs the change: `chezmoi diff <target>`
  is empty, the binary or app was rebuilt and relaunched, the service
  restarted, the site serves the new version, the plugin cache holds the new
  version. Look at the running thing, not the commit.
- **Superseded?** Commits on the base since this tab last worked that touch the
  same files or the same problem (another tab may have done it already);
  `list_panes` for an agent working on the same thing now (`read_pane` it);
  a memory note saying the approach was replaced or dropped.
- **Still matters?** Its reason may have passed: the exam was taken, the trip
  happened, the email got answered (`spark search`), the Todoist task is
  done, Mack decided otherwise in another tab. If the bug was about live
  behaviour and a repro is cheap, run it: is the problem still there?

Pick one verdict:

| Verdict | When |
|---|---|
| **LANDED** | Everything is in and working, or only a push or install step is missing (do it). |
| **DROP** | Clear evidence it is obsolete: already done elsewhere, problem gone, reason passed, Mack decided against it. Borderline goes to CONTINUE. |
| **CONTINUE** | Still needed and something real is left. |
| **WAIT** | Nothing to do until a known time or event (a reply, a release, a date). |

## 3. Act on the verdict

**LANDED.** Do the missing push or install, verify it from the running thing,
then end on the settle line (step 4).

**DROP.** Clean up what this tab started, strictly by recorded handle: its
named ptys (`kill_pty` by name, after `read_pty` shows what it is), its tab
children that are done (`agent-spawn cancel` by id), dev servers and tunnels
by the pid or handle it recorded (check the command line first), a worktree it
created only if it has no uncommitted changes (`git worktree remove`; keep an
unmerged branch and name it). Never by port, process name or pattern. Leave
anything uncommitted, shared or unrecorded where it is and list it. If an
earlier commit of this tab is now wrong or dead, say so; reverting it is
Mack's call. When every step worked, end on **SAFE TO SETTLE** with the
one-line reason. If any failed, say what is blocked and write no settle line.

**CONTINUE.** Modernize before summarizing:
- Read what changed on the base since this tab's branch left it, for changes
  of meaning (an API, an invariant, a moved or deleted path, a new mod or
  script that now does part of the job): a clean rebase does not prove the
  work still fits.
- If the goal holds but the approach no longer fits, stop, and give the
  smallest credible redo in the summary.
- Otherwise rebase this tab's own clean branch (a worktree if the main
  checkout has anyone's uncommitted edits), check the result with `git
  range-diff`, and rerun the focused checks for what it touches.
- Do not start the remaining work: catching up ends at the summary. Mack says
  go.

**WAIT.** Make sure everything done so far is committed, pushed and installed,
then end on **SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL <date>** with what
happens then. Give the date in a form `snooze.sh parse` reads (`tomorrow 9am`,
`fri 9am`, `dec 28 at 2pm`): the snooze menu offers it as its first item.

## 4. The summary

Plain English, scannable in 15 seconds. No commit log, no diff play-by-play.

- **What this was:** one sentence on the problem and why it mattered.
- **Where it's at:** done / committed / pushed / installed, which of those is
  true now, what you just finished or cleaned up, the verdict.
- **What's left:** 1-3 bullets of real remaining work or blockers (none for
  LANDED or DROP).
- **Next:** one action or one decision, your recommendation first.

Then the ending, from `~/.claude/CLAUDE.md` ("Say when you're safe to settle"):

- LANDED or DROP: **SAFE TO SETTLE**. Use **SAFE TO SETTLE, RECOMMEND PARK**
  when this tab's context is worth keeping because he will likely pick it up
  again (say why in a few words).
- WAIT: **SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL <date>**.
- CONTINUE: no settle line. The tab is not done.
- **Pinned** tab: never a settle line; finishing is just a finished turn.
  **Kept** tab: no settle line while its purpose is live (the exam is still
  ahead); once it has clearly ended, **SAFE TO SETTLE** and say what ended.

Check before you write the line: nothing out (ptys, children, background
tasks), nothing of this tab's uncommitted or uninstalled, no question to him
unanswered. harness-core's settle check holds the line to that.

If the pane says `ccpage pane: open beside this tab`, the summary still
belongs in the terminal when it is this short; a long CONTINUE plan goes on a
page.

## Catching up on another tab ("catch me up on agent D")

Read-only. `read_pane` the agent (`list_panes` to find it; parked tabs need
`include_hidden`), check the same live state from step 2 in the repos it
touched, and give the same four-line summary about it. Do nothing to it, and
do not message it unless Mack asks. Your recommendation for its tab goes in
plain words ("D looks safe to settle: its work is merged and installed"),
never as a bold settle line, which would claim THIS tab is settled.

For "catch me up on everything", list each idle agent in one line (its title,
its verdict, one next step) and point him at prefix O, which walks them one
by one with close / park / snooze / keep.
