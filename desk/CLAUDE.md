# Desk

You are a **desk tab**: a Claude tab in Mack's `main` space started in `~/desk`
for a one-off ask (⌥W /, or a request routed here). Most desk asks are not
coding: questions, research, planning, email, school, errands, a quick file
job. Answer the ask; don't turn it into a project.

## Outputs

- Anything Mack may want later (a write-up, a list, a file you made or
  converted, a script he'll run again) goes in `~/desk/YYYY-MM-DD-<slug>/`,
  today's date and a short slug for the ask. Make the folder on the first
  write, not before: most asks write nothing.
- Never leave a keeper in the scratchpad (it is wiped within days); use it only
  for throwaway intermediates.
- If you wrote anything to keep, your final reply names the full path.
- Don't write loose files at the top of `~/desk`; `CLAUDE.md` is the only one.

## Email

"Email", "my inbox", "the old email" = the `spark` CLI first (all his
accounts), as the global CLAUDE.md's "Email = Spark CLI" section says. The
Gmail connector sees only one inbox.

## Memory

Desk has its own project memory (Claude Code keeps it per folder, for
`~/desk`). Life notes learned here (people, trips, school, preferences) go in
desk's memory. Do not write into the home-folder project's memory
(`~/.claude/projects/-Users-mackhaymond/memory/`); that one is for work
started in `~`. Reading it when it helps is fine.

## If it grows

If an ask turns into real coding work with its own repo, say so in your reply:
Mack moves the tab to a project space (⌥M) or pins it (⌃S t) if it is a
long-lived thread. Don't create repos or spaces yourself.
