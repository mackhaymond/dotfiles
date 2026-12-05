---
name: new-lecture
description: Start the notes file for a lecture in Mack's Typst class-notes repo (~/Desktop/notes) and open it in his Neovim. Use when he asks for a "new lecture", "start notes for today's lecture", "new section for 33B", "set up today's notes", "new 170E lecture called ...", or otherwise wants today's (or a given date's) lecture file created or opened for a course.
---

# new-lecture

One command does everything. Never create lecture files or edit `main.typ` includes by hand.

```sh
cd ~/Desktop/notes && bin/new-lecture --json --open [--course <ref>] [--title="<text>"] [--date YYYY-MM-DD]
```

Always run it from the repo root as above, and write the title as one `--title="<text>"`
argument (a title may start with `-`).

- `--course`: pass it whenever the user named a course: slug (`math-33b`), catalog code
  (`MATH 33B`, `"com sci 35l"`), or bare number (`33b`, `170e`). Without it, a working
  directory inside `courses/<term>/<course>/` silently picks that course (hence the `cd` to the
  root: a stale shell cwd must not choose for him); from the root it picks the one course whose
  term is current for the date, and when several are (e.g. all four Fall 2026 courses) it
  returns `ambiguous_course`.
- `--title`: only if the user gave a title. Pass it verbatim; the script escapes it for Typst
  and derives the file slug. Never invent one.
- `--date`: only if the user named another day ("yesterday's lecture", "Tuesday"); convert it
  to `YYYY-MM-DD`. Default is today in America/Los_Angeles.
- Run it through the pty `run` tool. Stdout is exactly one JSON object.

## Reading the result

Success (exit 0):
`{"path", "line", "col", "code": "8R", "date": "2026-11-19", "course": "math-170e", "course_code": "MATH 170E", "created": true|false, "opened": true|false}`

Report in one or two lines: course code, lecture code and weekday date, and the path, e.g.
"MATH 170E · Lecture 8R · Thu Nov 19: courses/2026-fall/math-170e/lectures/2026-11-19_8R_conditional-expectation.typ".
- `created: false` means that date's lecture already existed; it was returned, not duplicated.
  Say so ("today's lecture already existed").
- `opened: true`: it is open in his Neovim at the body line. `opened: false`: no Neovim is
  registered; give him `path:line` to open himself. Never start an editor yourself.
- A stderr `warning:` about a weekend date: mention it.

Errors (non-zero exit, JSON `{"error", "message", "choices"?}`):
- `ambiguous_course` (exit 2): list the `choices` (code and name) and ask which course.
  Never guess, never pick one yourself.
- `unknown_course` (exit 2): no match; show the choices and ask.
- `before_term` / `after_term`: the date is outside that course's term (week 0 through
  week1_monday + 12 weeks); check the date and course with him.
- `usage` (exit 64): your command line was wrong; fix it and rerun.
- anything else (`bad_markers`, `bad_date`, `os_error`, `python_too_old`, ...): report the
  message; do not hand-fix files.

## What it touches

In `~/Desktop/notes/courses/<term>/<course>/`:
- creates `lectures/<YYYY-MM-DD>_<CODE>_<slug>.typ` from `templates/lecture.typ` (body on
  line 5), unless a file for that date already exists;
- inserts `#include "lectures/<file>"` in date order between `// start lectures` and
  `// end lectures` in `main.typ` (idempotent);
- holds `.new-lecture.lock` (git-ignored) while it works, so concurrent runs are safe.

Nothing else. `--dry-run` shows what would happen without writing. Spec: `~/Desktop/notes/CONTRACT.md`.
Does not commit; leave git to him unless asked.
