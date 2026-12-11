# netfix tests

Black-box tests of `dot_local/bin/executable_netfix` + `dot_local/lib/netfix/*.sh`
against faked system tools. Stdlib only, `/usr/bin/python3`. Not installed by
chezmoi (`tests` is in `.chezmoiignore`). Nothing here touches the real network:
no sudo, no Wi-Fi/DNS/AdGuard/VPN changes.

    # everything (≈8 min; NFT_JOBS=2 netfix runs at a time)
    /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/netfix -v
    # static rules + common.sh helpers only (seconds)
    /usr/bin/python3 -m unittest discover -s ~/.local/share/chezmoi/tests/netfix -p 'test_static.py'
    # some verdicts only (a code, or a scenario id such as PROXY_PF_BLOCK_conf)
    NFT_ONLY=DHCP_REPLIES_DROPPED,HTTP_TLS /usr/bin/python3 -m unittest test_scenarios   # from this dir
    # another build (e.g. the installed one)
    NETFIX_TEST_BIN=~/.local/bin/netfix NETFIX_TEST_LIB=~/.local/lib/netfix /usr/bin/python3 -m unittest discover -s .

How it works

* `shim.py` is one fake for every tool. `nft.shim_dir()` symlinks it under the
  name of EVERY executable in /usr/sbin /sbin /usr/bin /bin /usr/libexec (minus
  an allow-list of text/file tools, `nft.SAFE`) plus vpn, tailscale,
  socketfilterfw…, and the run passes that dir as `NETFIX_PATH_PREPEND`, which
  the driver puts first on PATH. So an unforeseen tool gets "no rule" (logged as
  UNMATCHED), never the real thing. `sudo` never runs anything.
* Each call is logged (`calls.jsonl` in the run's temp dir); tests assert on it:
  check mode and dry runs make no state-changing call (`nft.MUTATING`), no sudo
  (read-only `sudo -n` probes aside, which only run when sudo is cached).
* `scenarios.py`: `HEALTHY` is real output captured from a real Mac on
  2026-12-08 (`fixtures/healthy/`, scrubbed, see below); each fault in `FAULTS`
  overrides a few rules. Rule = regex over argv → output / file / exit code /
  delay; `replay` makes a live `tcpdump -i …` read a saved capture with the
  module's own flags and filter, then stay alive like a live capture until it is
  killed (or `-c N` is met); `per_arg` answers one line per argument.
* `fixtures/wtf_12-8-26.pcapng` holds the DHCP packets of the 8 Dec 2026
  capture (router offers, Mac ignores). `make_fixtures.py` derives
  `fixtures/dhcp/*.pcap` from it. `fixtures/incident3/` holds that night's
  configd log. `fixtures/incident4/ring_dhcp.pcapng` is the background
  recorder's DHCP (this Mac + its router only) from the 10 Dec 2026 outage,
  14:55:11–15:15:26 PT; `scenarios._ring_now()` writes it into the fake HOME's ring
  at run time, shifted so it ends 90 s before "now".
* Rule flags give a scenario state across calls: `touch=[names]` sets flags
  when the rule fires; a rule with `if_flag=name` applies only while that
  flag is set (`consume=True` clears it). Files in a scenario may be
  callables, made when the run starts.

Privacy (this repo is public)

Every fixture is scrubbed: MACs → `02:00:5e:…` fakes, the LAN → 10.20.2.0/23,
IPv6 link-local/ULA ids, UUIDs, ISP hops, personal /etc/hosts lines → fakes;
the pcap keeps only DHCP frames, rewritten (MACs, IPs, client id, other
devices' host names) with checksums recomputed. Before adding a new capture:

    /usr/bin/python3 scrub.py FILE...            # text fixtures, in place
    /usr/bin/python3 scrub.py --pcap RAW OUT     # a capture
    /usr/bin/python3 scrub.py --check            # nothing mapped is left

The real → fake table is `.scrub-map.json`, local only (gitignored).

Adding a verdict: add a `fault(CODE, HEALTHY.override(...), why=[…], yes_only=[…])`
in `scenarios.py` (`id=` for a second scenario of the same code, `ladder_has=`
for fixes that must be on its ladder); the per-verdict tests (check / report /
ladder / confirm=no / fixture gaps) are generated from it.
