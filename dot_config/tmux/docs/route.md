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
and a 404 counts as "can't tell who is calling"). `--draft` and
`--onto-draft` also need `/route/typed`'s `mode` (draft, append): against a
server without it they type nothing (`old_server`, exit 1, kept). `--then`
needs a server that echoes `then: true` (the tmux-mcp commit after ed1f563
that adds the echo); against one without it the same `old_server`.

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
route --new --draft --json -f -          a new desk tab with the ask in its prompt box, UNSENT (the notch's appshots)
        --show                           with --new --draft: the terminal turns to the new tab as soon as it exists
        --then TEXT                      with --draft: a second unsent paste (a space, then TEXT) 80 ms after the first,
                                         the appshot's "(window text: FILE)"
route --to PANE --draft -f -             the ask into an existing tab's box at the cursor, never sent (PANE may be `active`)
route --to PANE --onto-draft -f -        on an appshot tab route opened: newline + the ask after its box, then Enter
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
   - **Maybe typed**: tmux-mcp answers `unsubmitted` with reason
     `maybe_pasted` when something failed after a paste had gone out (a
     paste tmux ran but timed out on, the Enter failing): the text may be in
     the box, or even submitted. Never "not typed": `outcome: unsubmitted`,
     `reason: maybe_sent`, `server_reason: maybe_pasted`, exit 3, kept as
     `maybe_sent` (`--retry` needs `--force`), a "Maybe sent to d" receipt
     (even under `--no-keep`). The same for an `--onto-draft` append (its
     record is left).
   - unsubmitted with reason `not_submitted` (Enter withheld: the text sits
     in the box): exit 3, nothing kept.

### Drafts: `--draft` and `--onto-draft`

Built for the notch's appshots (a screenshot plus text that lands in a tab's
prompt box for Mack to finish). Mack only: when `/route/caller` (or
tmux-mcp's own dry run) says the caller is not Mack, every draft form is
refused (`not_mack_draft`, exit 4, kept as `not-mack`): never a peer
message, never a marked new tab. Unreachable: as everywhere, nothing done,
exit 1, kept as `unknown`. All three need tmux-mcp's `/route/typed` `mode`
(`draft`, `append`; tmux-mcp README "The router's typed send"); a server that
does not echo `mode` in its dry run (an older one, which would ignore it and
submit) is never typed into: `old_server`, exit 1, kept.

| form | what happens | JSON |
|---|---|---|
| `--new --draft` | the desk tab starts with NO launch prompt (`desk-new.sh` / `agent-launch.sh start` without `--prompt-file`). When the agent is claude and the text (with its `--then`) is one line of at most 600 bytes, it goes in with `--draft-file`: typed into the tab the moment it exists, so it is claude's first input and Mack's typing lands after it (a bare picture path as `(picture: PATH)`; no `[Image]` chip, claude reads the file). Route then only checks that it shows, and pastes as below if it does not. Any other draft: route waits for its box: a `/route/typed` `mode: draft` dry run every `ROUTE_DRAFT_POLL_S` (0.15 s) until it answers `would_draft` (its agent is known, no dialog, its prompt box on screen), for at most `ROUTE_DRAFT_WAIT_S` (45 s); not-ready answers (`not_agent`, `unknown_state`, `busy`, `dialog`, …, or tmux-mcp not answering) mean "keep waiting", `caller_not_user` / `caller_unknown` / `self` / `bad_request` end it. Then the real paste, pinned (pane id, pane pid, the agent pid the dry run saw), no Enter. | `{"outcome": "drafted", "mode": "draft", "pane": "%N", "pane_pid", "window", "letter", "decision": "desk", "exit": 0, …}` |
| `--show` (with `--new --draft`) | the terminal (`--client`, else the most recently active tmux client that is not a control-mode client) switches to the new tab as soon as it exists, before its box is ready, so a new-tab appshot does not feel slow. The client and the window it shows (`#{session_id}:#{window_id}`) are read BEFORE the launch; once the tab exists it is switched only if that client still shows that window (its activity may have changed by typing; the window is the test). Moved meanwhile, or gone: left where it is. | adds `"shown": true \| false` |
| `--then TEXT` (with `--draft`) | one line, at most 2000 UTF-16 units (tmux-mcp's count), no control characters, else usage (exit 2; JSON under `--json`); pasted unsent after a space, 80 ms after the first paste, in the same `/route/typed` call (`then`). Not pasted when the first paste was refused. Kept with a kept draft (`then` in `drafts/<id>.json`) and pasted again by its `--retry`. tmux-mcp echoes `then: true`; a dry run without it (an older server, which would drop the second paste) is `old_server`: nothing typed, exit 1, kept. | unchanged |
| … box not ready in time | the tab stays open; the ask is kept as a TAB draft pinned to that new pane (`reason: box_not_ready`, `mode: draft`), so `--retry` drafts it into that same tab (no second tab). | `outcome: kept`, `reason: box_not_ready`, `pane`, exit 3 |
| … interrupted while waiting | the ask is kept pinned to the new pane BEFORE the wait starts (`reason: box_waiting`) and dropped once the draft is in; ^C or SIGTERM (a caller's timeout) during the wait turns it into `reason: interrupted`, logs a line, tab stays. | `outcome: kept`, `reason: interrupted`, `pane`, exit 3 |
| … interrupted during the real paste | once the real draft call has gone out, the paste may be in the box: never reported as not drafted (a caller must not open a second tab). Kept (unless `--no-keep`) as `maybe_drafted`; check the tab's box. | `outcome: maybe_drafted`, `reason: maybe_drafted`, `pane`, `pane_pid`, exit 3 |
| … tmux-mcp fails after the paste went out | its answer `unsubmitted` / `maybe_pasted` (a `then` paste failing after the first landed, a paste tmux ran but timed out on): the same as above, never "not typed". The tab's record is written (the draft may be in its box). | `outcome: maybe_drafted`, `reason: maybe_drafted`, `server_reason: maybe_pasted`, `pane`, exit 3 |
| `--to PANE --draft` | an appshot goes to the tab's box, end of story: `/route/typed` `mode: draft`, dry run then real, pasted at the cursor, NEVER Enter. Any box: empty, or with text in it (then one space goes in first, so the text does not glue onto the last word). Idle or working: in a working tab the draft just waits in the box. Nothing typed and kept, exit 3: a dialog, permission prompt or menu showing, copy mode, held messages. Nothing typed, refused, exit 4 (kept all the same): not an agent tab, a multi-line text into a pane with bracketed paste off, a text starting with `/ ! #` into an EMPTY box (after the space in a box with text it is harmless: typed). tmux-mcp failing after the paste went out (`maybe_pasted`): `maybe_drafted`, exit 3, kept as `maybe_drafted`, a "Maybe drafted into k" receipt. | `outcome: drafted`, `decision: draft`, exit 0 (maybe: `outcome: maybe_drafted`, `reason: maybe_drafted`, `server_reason: maybe_pasted`, exit 3) |
| `--to PANE --onto-draft` | on an appshot tab route opened itself with `--new --draft` whose record holds (below), Claude or Codex: `mode: append`, dry run then real. tmux-mcp re-checks the pane, agent and box immediately before pasting, then pastes `"\n" + ask` (one bracketed paste) at the cursor and presses Enter: whatever the box holds (the appshot, more appshots drafted after it, anything Mack typed there) goes with the words as one prompt. Its box empty (`no_draft`), neither Claude nor Codex (`append_unsupported`), another agent in the tab, or no record that holds: exactly a plain `--to PANE` send (an empty idle box: paste + Enter; a box with text: refused `draft`, kept, exit 3). The record is used up only once the append is confirmed `sent`. | `outcome: sent`, `decision: appended` (or `typed` for the plain send), `mode: onto_draft` |

- **The record**: only `--new --draft` writes one, `drafted/p<N>.json`
  (0600: pane, pane pid, agent pid, route id, time, `new: true`; never the
  text). It holds when the pane id and pane pid are the same now, the dry
  run sees the same agent pid, it is under 30 minutes old, and the tab has
  not started a turn since (the window's `@agent_turn_start` /
  `@agent_turn_end`, whole seconds, later than the record: Mack sent or
  cleared it). A record that does not hold is dropped; a fallback to a plain
  send or a lost answer leaves it. A later `--to %N --draft` into the same
  tab (a second appshot) leaves it as it is.
- **Known limit, plainly**: the words go in at the cursor. The paste leaves
  the cursor at the end of the box; if Mack moved it inside the text, the
  words land there.
- **Bracketed paste**: a multi-line draft, and every append (it starts with a
  newline), needs the pane's bracketed paste on (`#{bracket_paste_flag}`),
  else `no_bracketed_paste`: without it every newline would submit.
- **The box wait**: each poll's HTTP timeout is what is left of the wait (1-5
  s), so a hung tmux-mcp cannot stretch it; only the first poll is logged to
  tmux-mcp's messages log (`quiet` dry runs), then the final outcome.
- **`--no-keep`** (the notch holds the ask itself): any non-delivery keeps no
  draft, removes the `req/` text and posts no warn/error receipt; the outcome,
  reason, exit code and JSON are unchanged plus `"kept": false` (a `--new`
  tab that never got the draft stays open and `pane` is still in the JSON).
  A delivery is as usual (receipt, record). One receipt is still posted: the
  "Maybe sent" warning when a real send's answer is lost (`maybe_sent`), and
  its message names no `--retry`.
- **`--expect-pane-pid N`** (with `--to %PANE`): refused unless the pane's pane
  pid is N now (`outcome: refused`, `reason: stale`, `kept: false`, exit 4,
  nothing typed or kept, no log line): a pane id reused after a tmux server
  restart can't get the words. Pass the `pane` and `pane_pid` of the drafted
  JSON.
- **Card keys**: every tab result carries `pane`, `pane_pid`, `window`,
  `space` (session name), `letter` (`@agent_key`, null for none), `title`
  (`@agent_summary`, else the window name) and `handle` (tmux-mcp's); `target`
  is the token as typed (`active` for `--to active`).
- **Leading `/ ! #`**: refused for `--to PANE --draft` into an EMPTY box
  (tmux-mcp's dry run says `box: "empty"` or `"text"`), and for `--new
  --draft` (checked before the tab opens: in an empty box `!` and `#` are
  Claude's modes). Into a box with text it goes in after a space: typed. An
  `--onto-draft` append is not the start of the prompt, so it may start with
  one. Never counted as one: an absolute path to a picture alone (the whole
  text, trimmed, is `/…` ending `.png`, `.jpg`, `.jpeg`, `.gif`, `.webp` or
  `.heic`, any case): an appshot, which Claude attaches as an image (route's
  `lead_of` and tmux-mcp's `starts_with` both say null for it).
- Also checked before a new tab opens: over 64 KiB, control characters
  (refused, exit 4, kept).
- **`--to active`** (any mode): the pane of the active window of the most
  recently active tmux client (`list-clients`, highest `client_activity`;
  control-mode clients, `#{client_control_mode}`, never count) when that
  window is an agent tab (`@agent_state`) in a visible space with a live
  agent pane (`"resolved": "active"`). When it is a shell, a home
  (`@space_home`), in a hidden session (`@space_hidden` /
  `@space_hidden_sessions`), or a window whose panes are all dead
  (`pane_dead`) or shells while its `@agent_state` lingers: the agent tab
  that client was most recently on (`"resolved": "recent"`), read from
  nav.sh's back/forward history (docs/nav.md: `@nav_<client key>`, newest
  first: current, previous, back from its end, forward from its end), the
  first entry that is still an agent tab in a visible space. None at all (or
  no client attached): exit 4, `reason: no_agent`, nothing kept, nothing
  logged. A split window: its one live non-shell pane, else the first of
  them (by pane index).
- A kept draft ask (`drafts/<id>.json` carries `mode: draft|onto`, and
  `then` when it had a `--then`) is retried as a draft (with its `then`) or an
  append, never as a send.
- `--undo` of a `--new --draft` tab under 10 minutes closes it like any new
  tab (⌘Z-able); a draft typed into an existing tab can't be unsent (it was
  never submitted: clear it in its box).
- `--dry-run` prints the decision: "would paste into k's prompt box as a
  draft, not submitted", "would type into k after route's own draft …",
  "would start a desk tab … with no prompt, then … paste the ask there as a
  draft"; it calls only `/route/caller` and tmux-mcp's dry run, and never
  waits for a new tab.

### Exit codes and output

| code | meaning | ask kept |
|---|---|---|
| 0 | delivered: sent, messaged, started, asked, drafted | no |
| 3 | kept, try later: busy, dialog, draft, held, copy mode, unknown state, a restore running, a new draft tab's box not ready in time; or typed but not submitted (it is in the box); or maybe typed (`maybe_drafted`, or `unsubmitted` / `maybe_sent` after tmux-mcp's `maybe_pasted`) | yes (not for an unsubmitted `not_submitted`) |
| 4 | refused: no such tab, not an agent, stale, the caller's own tab, a leading / ! #, too large, control characters, a consequential verb (not Mack), caller unknown, a new-space request (not Mack), a draft for a caller that is not Mack; a retry whose kept text changed on disk or whose draft id does not match its file, an undo of a route that is not the agent's own; `--to active` on no agent tab | yes (a refused retry or undo leaves the draft as it was; `--to active` keeps nothing) |
| 1 | error: tmux-mcp unreachable or no `/route/caller`, a lost answer (`maybe_sent`), a dry run answering neither would_send nor refused, a real send answering failed, a server too old for drafts, `space.sh revive` / `ask-claude` / the launch failing | yes, with its target or place, and the message says `route --retry ID` |
| 2 | usage | — |

One line on stdout (0, 3) or stderr (`route: …`); `--json` prints the whole
result. A failed write of route.jsonl after acting is a warning on stderr,
never the exit code.

### Receipts (notify.sh)

| outcome | title | text | click |
|---|---|---|---|
| sent | `Sent to k` | `space · summary · can't be unsent` (an append: `after its draft, as one prompt · …`) | — |
| drafted (existing tab) | `Drafted into k` | `in its box, not sent · ⌥W k to finish it` | — |
| drafted (new tab) | `Started y on the desk` | `draft in its box, not sent: "…"` | `route --undo ID` |
| box not ready | `Started y on the desk · no draft` | `its prompt box was not ready in 45 s · click to put the draft there` | `route --retry ID` |
| messaged | `Messaged k` | `as a peer message, not as Mack · can't be unsent` | — |
| started | `Started y in school-sync` (`(reopened)`, `(new space)`, `on the desk`) | the ask's first 40 characters | `route --undo ID` |
| asked | `Asked Claude to find NAME` | — | — |
| kept | `k is busy · kept` | `⌥W k to go there · click to retry` | `route --retry ID` (Mack's asks only) |
| maybe sent | `Maybe sent to k` | `check k before sending it again` | — |
| maybe drafted (`maybe_pasted`) | `Maybe drafted into k` | `check its box before putting it there again` | — |
| refused / failed | `Not sent to k` / `Not started` | why | retry (Mack's, failed only) |

### State

`~/.local/state/route/` (`$ROUTE_STATE_DIR`), 0700:

- `route.jsonl`, 0600, one line per route (and per undo):
  `{v, ts, t, id, caller ($TMUX_PANE or null: --undo with no ID finds
  this caller's last route by it), origin (mack|not-mack|unknown),
  caller_reason, caller_handle, how (explicit|default|retry), mode
  (draft|onto_draft; absent for a plain route), target (the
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
  `req` (informational only), `mode` draft|onto for a draft ask, `then` for
  a draft with a `--then`). Both pruned after 14 days.
- `drafted/p<N>.json`, 0600: route's record of the appshot tab it opened in
  pane %N with `--new --draft` (`--onto-draft`'s check, above). Only `--new
  --draft` writes one (also when its paste may have landed, `maybe_pasted`);
  a later `--to %N --draft` leaves it as it is. Used up by a confirmed
  append, dropped once it no longer holds (a turn since, another pane pid,
  over 30 minutes); pruned after 14 days.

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
`ROUTE_REGISTRY`, `ROUTE_LOCK_STALE_S`, `ROUTE_DRAFT_WAIT_S` (45),
`ROUTE_DRAFT_POLL_S` (0.15), `DESK_DIR`. The token is read from its
file inside route, never from argv or the environment.
