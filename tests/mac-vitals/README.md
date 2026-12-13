# mac-vitals tests

Black-box tests of `dot_local/bin/executable_mac-vitals` against its v1 contract
(CLI + `api`). Stdlib only, `/usr/bin/python3` (3.9). Not installed by chezmoi
(`tests` is in `.chezmoiignore`).

    # run everything (about 30 s; generates its own fixtures in a temp dir)
    /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/mac-vitals -v
    # test another build, e.g. the installed one
    MAC_VITALS_BIN=~/.local/bin/mac-vitals /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/mac-vitals

    # a synthetic 60-day DB to point the CLI or the TUI at
    /usr/bin/python3 make_fixture.py /tmp/vitals.db [--days N] [--seed S] [--end UNIX]
    MAC_VITALS_DB=/tmp/vitals.db mac-vitals api summary --pretty

`make_fixture.py` is deterministic for (days, seed, end); `--end` defaults to now
and is the last sample's ts. Its docstring lists the scenarios in the data. It
also writes `OUT.db.truth.json`: totals computed by its own reading of the
contract (`compute_truth`), which the tests compare the API against.
The tests never touch the live DB: every call sets `MAC_VITALS_DB` and a fake `HOME`.
`test_sample_*` runs the real collectors (ioreg, ps, ...) into a scratch DB.

`test_writers.py` covers the per-process disk-writes record and the sampler's
time budget. It writes synthetic "disk writes" reports and points `sample` at
them with `MAC_VITALS_DIAG_DIR` (every test sets it, so no test reads
`/Library/Logs/DiagnosticReports`). The fixture DBs have no `write_windows` /
`disk_writers` tables on purpose: they stand for a DB from before that change.
Its `BudgetTest` is the one white-box class: it loads the script as a module to
make `ps` time out.
