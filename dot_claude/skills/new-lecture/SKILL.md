---
name: new-lecture
description: Start the notes file for a lecture in Mack's Typst class notes (notes folder ~/Desktop/notes, tools in ~/code/projects/typst-notes, CLI `notes`) and open it in his Neovim. Use when he asks for a "new lecture", "start notes for today's lecture", "new section for 33B", "set up today's notes", "new 170E lecture called ...", or otherwise wants today's (or a given date's) lecture file created or opened for a course. Also covers building PDFs (`notes build`) and titling lectures (`notes title`).
---

# new-lecture

One command does everything. Never create lecture files or edit `main.typ` includes by hand.

```sh
notes new [<course>] --json [--title="<text>"] [--date YYYY-MM-DD]
```

`notes` is on his PATH and knows the notes folder (`~/.config/notes/config.toml`), so it runs
from any directory. Write a title as one `--title="<text>"` argument (a title may start with `-`).

- `<course>`: pass it whenever the user named a course: slug (`math-33b`), catalog code
  (`"MATH 33B"`, `"com sci 35l"`), or bare number (`33b`, `170e`). Without it, a working
  directory inside a course folder silently picks that course (so always pass the course he
  named; a stale shell cwd must not choose for him); otherwise it picks the one course whose
  term is current for the date, and when several are it returns `ambiguous_course`.
- `--title`: ONLY if the user gave a title. Normally leave it out: the title is generated later
  from what he wrote (`notes title`, run automatically at the next `notes new` / `notes build`).
  Never invent one.
- `--date`: only if the user named another day ("yesterday's lecture", "Tuesday"); convert it
  to `YYYY-MM-DD`. Default is today in America/Los_Angeles.
- Run it through the pty `run` tool. Stdout is exactly one JSON object. (Opening in Neovim is
  the default; `--no-open` skips it.)

## Reading the result

Success (exit 0):
`{"path", "line", "col", "code": "8R", "date": "2026-11-19", "course": "math-170e", "course_code": "MATH 170E", "created": true|false, "opened": true|false, "titling": N}`

Report in one or two lines: course code, lecture code and weekday date, and the path, e.g.
"MATH 170E · Lecture 8R · Thu Nov 19: 2026-fall/math-170e/lectures/2026-11-19_8R_lecture.typ".
- `created: false` means that date's lecture already existed; it was returned, not duplicated.
  Say so ("today's lecture already existed").
- `opened: true`: it is open in his Neovim at the body line. `opened: false`: no Neovim is
  registered; give him `path:line` to open himself. Never start an editor yourself.
- `titling: N` > 0: N earlier untitled lectures of that course are being titled in the background.
- A stderr `warning:` about a weekend date: mention it.

Errors (non-zero exit, JSON `{"error", "message", "choices"?}`):
- `ambiguous_course` (exit 2): list the `choices` (code and name) and ask which course.
  Never guess, never pick one yourself.
- `unknown_course` (exit 2): no match; show the choices and ask.
- `before_term` / `after_term`: the date is outside that course's term; check the date and
  course with him.
- `no_root`: the notes folder is not configured; tell him to run `notes init <folder>`.
- `usage` (exit 64): your command line was wrong; fix it and rerun.
- anything else (`bad_markers`, `bad_date`, `os_error`, ...): report the message; do not
  hand-fix files. `notes doctor` explains setup problems.

## Related commands

- `notes build [<course>|<file>|--all]`: PDFs next to the sources (`<lecture>.pdf`, course book
  `<course>/<course>.pdf`). Neovim already does this on save.
- `notes title [<file>|<course>|--all] [--dry-run]`: write titles for untitled lectures from
  their content and rename `…_lecture.typ` to match. It skips today's lecture and files open
  with unsaved changes; never rename lecture files by hand.
- `notes path [<course>]`, `notes courses`, `notes status`, `notes doctor`.

## What `notes new` touches

In `~/Desktop/notes/<term>/<course>/`:
- creates `lectures/<YYYY-MM-DD>_<CODE>_<slug>.typ` from the lecture template (slug `lecture`
  when untitled), unless a file for that date already exists;
- inserts `#include "lectures/<file>"` in date order between `// start lectures` and
  `// end lectures` in `main.typ` (idempotent);
- holds `.new-lecture.lock` (git-ignored) while it works, so concurrent runs are safe.

Nothing else. `--dry-run` shows what would happen without writing. Spec:
`~/code/projects/typst-notes/CONTRACT.md`. Does not commit; leave git to him unless asked.
