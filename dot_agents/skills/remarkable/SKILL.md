---
name: remarkable
description: Mack's reMarkable tablet through the `rmk` CLI. It puts PDFs on the tablet, checks how fresh a document is, renders his handwriting to PNGs you can read, grabs his live screen share, and lists, moves and removes cloud documents. Load whenever the task touches the reMarkable or "the tablet", such as "put it on my remarkable", "send this to my tablet", grading or checking his handwritten work or a practice exam he did on the tablet, "look at what I wrote", "grab my screen", screenshare or screen share, or a doc he names that lives on the tablet. Use rmk rather than rmapi, rmprint, rmshare or rmc directly.
---

# remarkable (rmk)

`rmk` is the one door to the tablet. Run it through the pty (`rmk --help`).
Every command takes `--json`. Don't call rmapi, rmprint, rmshare or rmc
yourself. rmapi's paths are case-insensitive globs that can hit every
same-named doc at once; rmk resolves names safely.

## Put a PDF on the tablet

```
rmk put exam.pdf --folder "/26F/CS 35L" --title "CS35L Practice Final 2"
```

- **Class folders** (they already exist):
  - `/26F/CS 35L`
  - `/26F/MATH 33B`
  - `/26F/MATH 170E`
  - `/26F/MATH 33A`
  - `/26F/PHYS 1C`
- Short forms work only when exactly one folder matches. `--folder 35L`,
  `--folder "math 33b"` and `--folder 170E` do. A short form matches whole
  words of the name, so `3B` matches nothing. If several folders match, rmk
  lists them and exits 2: pick the full path from that list.
- A folder that doesn't exist is an error, never created; use `rmk mkdir`.
- **`--folder` needs the new rmprint (`rmprint put`).** On the old build, rmk
  refuses `--folder` (exit 1). In that case:
  1. Put without `--folder`.
  2. Run `rmk mv "<title>" --into "/26F/CS 35L"`.
- rmk waits until the cloud has the PDF and prints `delivered: <title> → <folder>`.
  The folder shown is real only with the new rmprint; the old one always
  delivers to the top level (`→ / (top level)`). Tell Mack only after that line.
  - Exit 7: it is still queued and rmprint keeps retrying. Follow it with
    `rmk wait ID`.
- PDFs only: compile Typst first. The title defaults to the file name without
  `.pdf`.

## Grade or check his handwritten work (a doc on the tablet)

1. Freshness first: `rmk stat "<doc>"`. It shows the last-modified time and
   "N min ago", the pages, and which pages are annotated.
   - If the last change is older than when he finished, the tablet hasn't
     synced. Ask him to open the doc with Wi-Fi on, then stat again.
   - Never grade a stale copy silently.
2. `rmk render "<doc>"` renders the annotated pages, or `--pages 3,5-7`, or
   `--all`.
   - It prints the freshness line again (stderr), then one PNG path per line
     (`pNN.png`: base page, his ink, and a red page label).
3. Read the PNGs with the Read tool, page by page. Grade or check from what
   the ink actually shows.

DOC is an exact path (`/26F/CS 35L/CS35L Practice Final`) or a unique name,
case-insensitive. If the name is ambiguous, rmk lists the paths and exits 2.
Pick the path; don't guess.

## Live checking while he studies

`rmk grab` prints the PNG path of his current screen-share frame, which you
then Read.
- If he isn't sharing, rmk toasts him once ("tap Share → Present with Screen
  Share") and waits up to 90 s (`--wait S`).
- Use `--no-notify` to look without a toast.

## Other commands

| command | use |
|---|---|
| `rmk ls [FOLDER]` | folder listing (`rmk ls 35L`, `rmk ls /trash`) |
| `rmk get DOC [OUTDIR]` | the raw `.rmdoc` (default: a fresh dir under `$TMPDIR/rmk/`) |
| `rmk mkdir PATH` | new folder; the parent must exist |
| `rmk mv SRC NEWNAME` | rename in place. A plain name never means a folder |
| `rmk mv SRC --into FOLDER` | move into an existing folder (`--into 35L`) |
| `rmk mv SRC /abs/path` | an existing folder: move into it; `/folder/newname`: move and rename |
| `rmk rm DOC` | **permanent** (no trash). Exact name or path only, documents or empty folders. Only when Mack asked for that deletion. rmk refuses an entry that has a same-named sibling and checks the result afterwards |
| `rmk status` / `rmk wait ID` | rmprint's upload queue |
| `rmk doctor` | something is off: rmprint daemon + pairing, CUPS queue, rmapi auth, rmshare, typst, renderer |

## Exit codes

| code | meaning | do |
|---|---|---|
| 0 | ok | |
| 1 | failed / not found | read the one-line `rmk:` error; for auth or daemon trouble run `rmk doctor`. "Check the tablet NOW" means a write didn't land as intended: tell Mack exactly what it says |
| 2 | usage, or DOC/folder ambiguous | pick a path from the listed candidates |
| 7 | put/wait timed out, still queued | `rmk wait ID` later; rmprint retries on its own |
| 3 | grab: he isn't sharing (he was asked) | wait for him, or say what you need |
| 4 | grab: rmshare login needed | Mack runs `rmshare login` (his sign-in, never yours) |
| 5 | grab: share page error | retry once, then tell him |
| 6 | grab: he IS sharing but no frame arrives | receiver problem; fall back to `rmk render` of the doc |

Pairing (`rmprint pair`, rmapi's one-time code, `rmshare login`) is always
Mack's. Report it; don't attempt it.
