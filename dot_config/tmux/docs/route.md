## route: put an ask into the right tab

`route` is a command, not a tab. Mack gives it an ask; it either types the ask
into an existing agent tab while he stays where he is ("send and stay"), or
opens a new tab for it in the right space (a closed space comes back, a folder
never opened becomes a new space), or a desk tab in `~/desk` when no project
fits. When the tab it fits is busy, the ask is kept, never sent. It keeps no
context, never answers, never relays a reply, and calls no model.

Design: router.md and plan.md step 5 (session
`9f871039-6d63-45b9-bc3e-803f670cf748/merged/`), with Mack's 12-04 1:36 PM
decisions: send and stay by paste + submit only when the caller is Mack; a
route may create a new space from a folder never opened; a folder it can't
find goes to `space.sh ask-claude`, not the desk.

| piece | source (chezmoi) |
|---|---|
| the program | `dot_local/bin/executable_route` (Python 3, stdlib only) |
| who is calling | tmux-mcp `POST /route/caller` |
| typed send | tmux-mcp `POST /route/typed` (`~/code/tmux-mcp/README.md`, "The router's typed send") |
| peer message (not Mack) | tmux-mcp `message_agent` over `/mcp` |
| new tabs | `scripts/executable_agent-launch.sh start --prompt-file` (detached), `scripts/executable_desk-new.sh --prompt-file`, `scripts/executable_space.sh revive` / `ask-claude --no-popup` |
| receipts | `scripts/executable_notify.sh` (`-T` title, `-a` click action) |
| undo of a new tab | `scripts/executable_closed-tabs.sh close --no-describe` |
| tests | `tests/test_route.py` |

**Install precondition**: the running tmux-mcp must serve `POST
/route/caller` (tmux-mcp commit c90d533 or later). Against an older server
every route, retry and undo does nothing and exits 1 (route asks it first,
and a 404 counts as "can't tell who is calling").

### What he types

```text
route "@d the blink fix works"           an existing tab: letter, @handle (or %pane, if it is an agent's)
route "school-sync: pull the dates"      a new tab in that space: a live one, else a closed one (revived);
                                         exact, case-sensitive space names only
route "~/code/projects/x: scaffold it"   a new tab at that folder (its space, a space holding it, or a
                                         new space); a ~/ path that is not there → ask Claude; a file → text
route "new: what's a good 2-bed"         a new desk tab (also desk:)
route "what's a good 2-bed"              no target: a new desk tab, always
route --to d -f - <<'EOF' … EOF          the same with flags; -f reads the ask byte for byte
route --in lost-and-found "add a filter" --in: a space, a folder, a folder NAME under ~/code/projects or ~/code
                                         (any case: "Docs" finds docs) or zoxide's single match;
                                         not found → space.sh ask-claude
route --undo · --retry ID [--force] · --drafts
route --dry-run …                        the decision, nothing done (with --undo and --retry too)
```

Options go before the text. In the text, a `NAME:` that is not the exact name
of a live or closed space is no target: the whole text, `NAME:` included, is
the ask. So "Test: does the notch still crash?", "git: how do I squash",
"Note: …" and "~/.zshrc: why is startup slow" all go to the desk as typed,
even when folders of those names exist (macOS folders are case-insensitive;
folder names are for `--in` only). `%N` counts only when followed by a space
and pane N is an agent's ("%12 of users see it" is text). Hidden sessions
(stash, agents, pending, …) are never spaces.

**From the overview** (⌥W ⇥, then `/`): the overview's bottom line takes
the same text (a paste keeps its newlines and tabs, shown `↵` and `⇥`) and,
on ⏎, runs `route --client <its tty> -f -` with the text on stdin, byte for
byte, never through a shell. Route's one line (stdout on 0 and 3, its
`route: …` stderr otherwise) shows on that line: ✓ delivered, ◷ kept, ✕
refused or failed. One route at a time; route is never killed (it runs in
a session of its own; past 4 min the line says "still running" and the
receipt has the rest). The overview's binary is `$AGENT_UI_ROUTE`, else
`~/.local/bin/route`, else `route` on `$PATH` outside the system
directories (macOS's `/sbin/route` is something else).

### Who is calling

Every route, `--retry` and `--undo` first asks tmux-mcp `POST /route/caller`
whether the caller is Mack (a key binding, the notch, a shell, a Claude tab
whose turn his own prompt started). Unreachable, or an older server without
it (404): nothing is done, exit 1. A new ask is kept with origin `unknown`
(neither Mack's nor an agent's: no click on its receipt, and a later retry
decides with the retrier's identity at that time); a retried ask is put back
exactly as it was; an undo is refused.

route.jsonl keeps the answer's `reason` and `handle` (`caller_reason`,
`caller_handle`), never its `detail`.

#### What an agent caller can and cannot do

When the answer is not Mack (`caller_not_user`, `caller_unknown`):

| an agent can | an agent cannot |
|---|---|
| message an existing tab that is `idle` or `done`: an ordinary peer-labelled `message_agent` (no typed send, not even a dry run); a busy tab: kept (exit 3) | type into a tab as Mack, or reach a busy one |
| start a new tab in a live, closed or never-opened folder's space; its first prompt opens with `[routed by @<handle>, not typed by Mack]` (`an unknown caller` with no handle) and a blank line (agent-launch.sh `start` can't mark a start as not Mack's, so the mark is in the words) | start a new-space request: a `--in` or `~/` folder route can't find never reaches `space.sh ask-claude` (whose prompt says Mack typed it): refused, exit 4, kept as `not-mack`, "only Mack can start a new-space request" |
| route words without consequential verbs | route an ask, or a `--to`/`--in`/prefix target, with a consequential verb in any form: refused, exit 4, kept. `\b(send(s\|ing)?\|sent\|post(s\|ed\|ing)?\|pay(s\|ing)?\|paid\|buy(s\|ing)?\|bought\|push(es\|ed\|ing)?\|delet(e\|es\|ed\|ing\|ion)\|deploy(s\|ed\|ing\|ment)?\|publish(es\|ed\|ing)?\|merg(e\|es\|ed\|ing)\|remov(e\|es\|ed\|ing\|al)\|drop(s\|ped\|ping)?\|transfer(s\|red\|ring)?)\b`, any case ("postgres", "payload", "dropdown", "sender", "buyer" pass; "post-mortem" does not) |
| retry its own kept asks (they stay `not-mack`, delivered the same way) and Mack's (only as a peer message or a marked new tab, the verb check again) | turn a kept ask into one of another origin: a retry kept again (busy, refused, …) by a caller of another origin puts the retried draft back untouched ("still busy; the ask is kept as it was") |
| undo its own routes: those logged `origin: not-mack` with its own `caller_handle` | undo Mack's routes, another agent's, an unknown caller's, or drop a draft a retry left as it was (exit 4) |

Everyone: `--in` is one line of at most 200 characters (else usage, exit 2).
A not-Mack ask's kept drafts are `not-mack`: no click on their receipt,
`--drafts` says so, and a `--retry` by anyone (Mack too) delivers them the
same way.

### The decision

1. **Target**, first rule that applies: `--to` / `--in` / `--new`; a prefix in
   the text; otherwise a **new desk tab**, always (route never reuses the
   tab of an earlier route on its own). A letter or sticky handle
   (`@pane_alias`) is resolved through tmux to a pane id and pane pid when
   the ask is parsed (router.md rule 1); a handle only tmux-mcp knows is
   resolved by its dry run and pinned then. v1 has no scorer: a Claude tab
   that calls route picks the target itself.
2. **Where a new tab goes**: a live space (named, or the space on that folder,
   or the space whose folder holds it, never main's `~`); else a closed space
   (`space.sh revive NAME DIR COLOR`, from spaces.tsv rows with no session or
   the newest closed-tabs history entry of that space; a folder matched in
   any case, so its number and colour come back); else a folder never
   opened: a new space (`space.sh revive` with a name no live session,
   hidden name or registry row has: `x`, `x-2`, …); else (named but not
   found) `space.sh ask-claude --no-popup`. A revive or new space waits while
   `@space_restore_pending` is set (the ask is kept). Then `agent-launch.sh
   start --prompt-file F [--agent ID] -- SID DIR`, in the background.
3. **Delivery into an existing tab** (Mack):
   - `/route/typed` dry run, then the real send pinned with `expect_pid` (the
     agent pid the dry run saw) after route re-checks the pane id and pane
     pid. Sent = a prompt Mack typed (origin user, in history.jsonl).
   - `caller_not_user` from the dry run all the same: the peer message above.
   - busy, dialog, draft, held, copy_mode, unknown_state: nothing sent, the
     ask is kept (exit 3), the receipt says `⌥W d to go there` and its click
     retries.
   - stale, self, no_target, not_agent, caller_unknown, bad_request: refused
     (exit 4), the ask kept all the same.
   - A leading `/`, `!` or `#` (tmux-mcp's `starts_with`): never typed into an
     existing tab. A new tab takes it as its launch prompt.
   - Over 64 KiB or control characters other than tab/LF/CR: refused before
     any call (a new tab takes up to 1 MiB).
   - **A lost answer**: once the real send (or the peer message's tool call)
     has gone out and no answer came back, the ask is kept as `maybe_sent`:
     "may have been sent: check d", no click retry, and `--retry` needs
     `--force`.

### Exit codes and output

| code | meaning | ask kept |
|---|---|---|
| 0 | delivered: sent, messaged, started, asked | no |
| 3 | kept, try later: busy, dialog, draft, held, copy mode, unknown state, a restore running; or typed but not submitted (it is in the box) | yes (not for unsubmitted) |
| 4 | refused: no such tab, not an agent, stale, the caller's own tab, a leading / ! #, too large, control characters, a consequential verb (not Mack), caller unknown, a new-space request (not Mack); a retry whose kept text changed on disk or whose draft id does not match its file, an undo of a route that is not the agent's own | yes (a refused retry or undo leaves the draft as it was) |
| 1 | error: tmux-mcp unreachable or no `/route/caller`, a lost answer (`maybe_sent`), a dry run answering neither would_send nor refused, a real send answering failed, `space.sh revive` / `ask-claude` / the launch failing | yes, with its target or place, and the message says `route --retry ID` |
| 2 | usage | — |

One line on stdout (0, 3) or stderr (`route: …`); `--json` prints the whole
result. A failed write of route.jsonl after acting is a warning on stderr,
never the exit code.

### Receipts (notify.sh)

| outcome | title | text | click |
|---|---|---|---|
| sent | `Sent to k` | `space · summary · can't be unsent` | — |
| messaged | `Messaged k` | `as a peer message, not as Mack · can't be unsent` | — |
| started | `Started y in school-sync` (`(reopened)`, `(new space)`, `on the desk`) | the ask's first 40 characters | `route --undo ID` |
| asked | `Asked Claude to find NAME` | — | — |
| kept | `k is busy · kept` | `⌥W k to go there · click to retry` | `route --retry ID` (Mack's asks only) |
| maybe sent | `Maybe sent to k` | `check k before sending it again` | — |
| refused / failed | `Not sent to k` / `Not started` | why | retry (Mack's, failed only) |

### State

`~/.local/state/route/` (`$ROUTE_STATE_DIR`), 0700:

- `route.jsonl`, 0600, one line per route (and per undo):
  `{v, ts, t, id, caller ($TMUX_PANE or null: --undo with no ID finds
  this caller's last route by it), origin (mack|not-mack|unknown),
  caller_reason, caller_handle, how (explicit|default|retry), target (the
  token he typed: "@d", "school-sync", a path; never ask text), decision (typed|message|space|
  revive|new_space|ask|desk), outcome, reason, pane, pane_pid, window,
  handle, letter, space, dir, agent, created, server_id (tmux-mcp's delivery
  id), starts_with, sha (first 12 hex of the text's sha1), bytes, lines,
  req, draft, retried}`. Never the text. It is the overview's "← routed"
  source and the future scorer's prompt source (routed prompts never reach
  history.jsonl). Appends take a mkdir lock (`.lock`); one older than 10 s
  is moved aside, its age checked again, and retaken.
- `req/<id>.txt`, 0600: the text (`<id>.launch.txt`: a not-Mack new tab's
  marked prompt). `drafts/<id>.json`: a kept ask (`reason`, `kind`
  tab|place|none, `target` (a pane id, a folder, `new`, a name), `pane_pid`,
  `origin` mack|not-mack|unknown, `author`, `sha1` and `bytes` of the text,
  `req` (informational only)). Both pruned after 14 days.

`--dry-run` writes nothing and calls nothing but `/route/caller` and
tmux-mcp's own dry run.

### Retry and undo

`route --retry ID` claims the draft first by renaming it
(`<id>.json.claimed.<pid>`), so two clicks send once; the claimed file goes
once the new route delivered it or kept it again (a new draft of the same
origin), and comes back otherwise (also when kept again by a caller of
another origin, or when tmux-mcp can't say who is retrying; if such a retry
lost its answer after sending, the draft comes back marked `maybe_sent`, so
the next retry needs `--force`). A claim whose
pid is dead (a retry killed mid-way) is renamed back to the draft by the next
`--drafts` or `--retry`; a live one is "being retried" (a second retry is
refused, exit 4). The text is always `req/<id>.txt` (a `req` path in the
draft is ignored) and must match the draft's `sha1` and `bytes`, else
"the kept text changed on disk" (exit 4, the draft left in place); a draft
whose `id` is not its file name is refused. A tab draft goes to its pane id, pinned to the pane pid it
had (never the letter, which may name another tab by now): a pane that is
gone or restarted is refused `stale`, kept. A place draft resolves its folder
again, so a space the first try revived or made is found live.

`route --undo [ID]` (default: this caller's last route; an agent only its own
not-mack routes, see above):
- a new tab under 10 minutes old, still the same pane: `closed-tabs.sh close
  --no-describe PANE` (⌘Z brings it back);
- a kept ask: dropped;
- a typed or messaged send: can't be unsent (the receipt said so);
- an ask handed to Claude: close its pending tab by hand.

### TODO (waiting on files route's unit could not edit)

- `space.sh ask-claude` takes the request on its command line: route passes
  only the folder's name and the req/ path ("… when it is ready, do the ask
  in ~/.local/state/route/req/ID.txt"), never the ask. A `--prompt-file`
  there would remove even that.
- `space.sh` has no "new space, no switch" verb: route uses `revive` with a
  free name (the same naming as `new_space_name` minus its nested-folder
  rule: `notes-app`, `notes-app-2`).
- `agent-launch.sh start` has no way to mark a start as not Mack's: a
  not-Mack new tab is marked only by its prompt's first line.

### Environment (tests)

`ROUTE_MCP_URL`, `ROUTE_TOKEN_FILE`, `ROUTE_STATE_DIR`, `ROUTE_TMUX`,
`ROUTE_LAUNCH`, `ROUTE_DESK`, `ROUTE_SPACE_SH`, `ROUTE_NOTIFY`,
`ROUTE_CLOSED_TABS` (command lines; else the tmux options `@launch_sh`,
`@desk_sh`, `@space_sh`, `@notify_sh`, else `~/.config/tmux/scripts/*`),
`ROUTE_FOLDER_ROOTS`, `ROUTE_ZOXIDE` (`""` = none), `ROUTE_HISTORY`,
`ROUTE_REGISTRY`, `ROUTE_LOCK_STALE_S`, `DESK_DIR`. The token is read from its
file inside route, never from argv or the environment.
