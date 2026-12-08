# shellcheck shell=bash
# netfix/50-dns.sh — name resolution.
#
# Compares three ways of turning a name into an address:
#   raw     dig straight to 1.1.1.1 / 8.8.8.8 (bypasses everything on this Mac,
#           including AdGuard's DNS proxy)
#   network dig to the DNS servers macOS uses (scutil --dns resolver #1: the
#           network's, a VPN's, or hand-set ones) and to the router
#   system  getaddrinfo(), the path every app uses (mDNSResponder, then any
#           DNS proxy such as AdGuard's or Cisco's)
# A never-seen name that must resolve (a random label under the sslip.io /
# nip.io wildcards) is looked up too, so a cache can't hide a dead path.
# Also reads the config that steers the system path: manual DNS servers,
# /etc/hosts pins, /etc/resolver/* files, and mDNSResponder's own complaints.
# When no DNS works at all, a short tcpdump shows whether queries even leave
# this Mac (incident 2026-12-08: they didn't).
#
# Verdicts: DNS_LOCAL_PATH DNS_ALL_BLOCKED DNS_BAD_SERVERS DNS_HOSTS_OVERRIDE
#           DNS_RESOLVER_FILE DNS_SLOW
# Facts set: sys_dns(0|1) dns_service dns_servers dns_manual dns_resolver_if
#            dns_hosts_fail dns_resolver_bad
# Command:  netfix --restore-dns [SERVICE]   (undo DNS servers netfix changed)

# File locations, overridable so tests can point them at fakes.
: "${DNS_HOSTS_FILE:=/etc/hosts}"
: "${DNS_RESOLVER_DIR:=/etc/resolver}"
DNS_NAMES=(www.apple.com www.google.com www.cloudflare.com)
DNS_SYS_LIMIT=6          # seconds one system lookup may take before "no answer"
DNS_SLOW_WARN_MS=2000    # answered, but slower than this → warn
DNS_SLOW_FAIL_MS=4000    # two or more answers slower than this → DNS_SLOW
# Domains whose apex / www. pinned in /etc/hosts breaks everyday browsing.
DNS_COMMON_DOMAINS=(apple.com icloud.com apple-dns.net mzstatic.com google.com
  googleapis.com gstatic.com youtube.com googlevideo.com cloudflare.com github.com
  microsoft.com live.com office.com amazon.com amazonaws.com facebook.com
  instagram.com whatsapp.net anthropic.com claude.ai openai.com chatgpt.com
  ucla.edu zoom.us slack.com spotify.com netflix.com akamaiedge.net)
# Reserved / dev-only suffixes: a resolver file for these never breaks browsing.
DNS_RESERVED_TLDS=(test localhost invalid example local internal lan home.arpa)

# ─── helpers ─────────────────────────────────────────────────────────────────

# dns_now_ms — wall clock in ms (bash 5 EPOCHREALTIME).
dns_now_ms() { local t=${EPOCHREALTIME/[.,]/}; printf '%s' "${t:0:${#t}-3}"; }

# dns_dig SERVER NAME [PORT] [DIG-FLAG…] — one bounded query. Prints
# "STATUS MS IP" (STATUS = NOERROR NXDOMAIN SERVFAIL REFUSED … or timeout).
dns_dig() {
  local srv=$1 name=$2 port=${3:-53} out status ms ip
  shift 2; (( $# )) && shift
  out=$(bg_timeout 5 dig @"$srv" -p "$port" "$name" A +tries=1 +time=2 "$@" 2>&1)
  status=$(sed -n 's/.*status: \([A-Z]*\).*/\1/p' <<<"$out" | head -1)
  ms=$(sed -n 's/^;; Query time: \([0-9]*\) msec.*/\1/p' <<<"$out" | head -1)
  ip=$(awk '$4 == "A" { print $5; exit }' <<<"$out")
  printf '%s %s %s\n' "${status:-timeout}" "${ms:-0}" "${ip:--}"
}

# dns_dig_alive SERVER NAME [PORT] — 0 if SERVER gave a real answer (even "no such name").
dns_dig_alive() {
  local st _ms _ip
  read -r st _ms _ip < <(dns_dig "$1" "$2" "${3:-53}")
  [[ $st == NOERROR || $st == NXDOMAIN ]]
}

# dns_dig_ok SERVER NAME — 0 if SERVER returned an address for NAME.
dns_dig_ok() {
  local st _ms ip
  read -r st _ms ip < <(dns_dig "$1" "$2")
  [[ $st == NOERROR && $ip != - ]]
}

# dns_have_python — python3 usable without popping the Command Line Tools
# installer (a bare /usr/bin/python3 stub does that when CLT is missing).
dns_have_python() {
  local p; p=$(command -v python3 2>/dev/null) || return 1
  [[ $p != /usr/bin/python3 ]] && return 0
  xcode-select -p >/dev/null 2>&1
}

# The getaddrinfo probe: resolves argv names concurrently, each limited to
# argv[1] seconds. Prints "name<TAB>ok|nxdomain|errN|timeout<TAB>ms<TAB>addr".
# getaddrinfo reports NXDOMAIN and SERVFAIL alike as EAI_NONAME ("nxdomain").
# shellcheck disable=SC2016
DNS_PY='
import socket, sys, threading, time, os
lim = float(sys.argv[1]); names = sys.argv[2:]; res = {}
def go(n):
    t = time.time()
    try:
        a = socket.getaddrinfo(n, 443, 0, socket.SOCK_STREAM)
        r = ("ok", a[0][4][0])
    except socket.gaierror as e:
        r = ("nxdomain" if e.errno == socket.EAI_NONAME else "err%d" % e.errno, "-")
    except Exception:
        r = ("err", "-")
    res[n] = (r[0], int((time.time() - t) * 1000), r[1])
ths = [threading.Thread(target=go, args=(n,), daemon=True) for n in names]
st = time.time()
for th in ths: th.start()
for th in ths: th.join(max(0.0, lim - (time.time() - st)))
for n in names:
    r = res.get(n)
    print("%s\t%s\t%d\t%s" % ((n,) + r) if r else "%s\ttimeout\t%d\t-" % (n, lim * 1000))
sys.stdout.flush(); os._exit(0)
'

# dns_sys_lookup NAME… — system-resolver lookups (same output as DNS_PY).
# If the python probe can't run (e.g. Xcode's licence not accepted: exit 69)
# or prints garbage, falls back to dscacheutil and says so on a "#" line.
dns_sys_lookup() {
  local out rc why
  if dns_have_python; then
    out=$(bg_timeout $((DNS_SYS_LIMIT + 2)) python3 -I -c "$DNS_PY" "$DNS_SYS_LIMIT" "$@" 2>/dev/null); rc=$?
    if (( rc == 0 )) && [[ $(awk -F'\t' 'NF == 4 && $2 ~ /^(ok|nxdomain|timeout|err[0-9]*)$/' <<<"$out" | wc -l) -eq $# ]]; then
      printf '%s\n' "$out"; return 0
    fi
    why="the python3 lookup probe failed (exit $rc)"
  else
    why="no usable python3"
  fi
  printf '#%s; used dscacheutil instead\n' "$why"
  dns_sys_dscache "$@"
}

# dns_sys_dscache NAME… — dscacheutil also goes through the system resolver,
# but can't tell "no such name" from "no answer": a fast empty result counts as
# nxdomain. Names run in parallel.
dns_sys_dscache() {
  local n i=0 j dir pids=()
  dir=$(mktemp -d "$RUN_DIR/dns-dsc.XXXXXX") || return 1
  for n in "$@"; do
    ( dns_dscache_one "$n" > "$dir/$i" ) & pids+=($!); i=$((i + 1))
  done
  wait "${pids[@]}" 2>/dev/null
  for (( j = 0; j < i; j++ )); do cat "$dir/$j"; done
  rm -rf "$dir"
}
dns_dscache_one() {
  local n=$1 t0 out ms
  t0=$(dns_now_ms)
  out=$(bg_timeout "$DNS_SYS_LIMIT" dscacheutil -q host -a name "$n" 2>/dev/null)
  ms=$(( $(dns_now_ms) - t0 ))
  if [[ $out =~ (ip_address|ipv6_address):\ ([^[:space:]]+) ]]; then
    printf '%s\tok\t%s\t%s\n' "$n" "$ms" "${BASH_REMATCH[2]}"
  elif (( ms >= DNS_SYS_LIMIT * 1000 - 200 )); then
    printf '%s\ttimeout\t%s\t-\n' "$n" "$ms"
  else
    printf '%s\tnxdomain\t%s\t-\n' "$n" "$ms"
  fi
}

# dns_is_sinkhole ADDR — an address that means "blocked", not a real site.
dns_is_sinkhole() { [[ $1 == 0.0.0.0 || $1 == 127.* || $1 == :: || $1 == ::1 ]]; }

# dns_fresh_ok KIND ST IP — did the fresh-name lookup prove a live path?
# KIND pos: the name must resolve to a real address (SERVFAIL looks like
# "not found" through getaddrinfo, so "not found" proves nothing).
# KIND nx: the name must not exist; any quick answer counts.
dns_fresh_ok() {
  if [[ $1 == pos ]]; then [[ $2 == ok ]] && ! dns_is_sinkhole "$3"
  else [[ $2 == ok || $2 == nxdomain ]]; fi
}

# dns_covers DOMAIN NAME — NAME is DOMAIN or under it.
dns_covers() { [[ $2 == "$1" || $2 == *".$1" ]]; }

# dns_resolver1_servers / _if — nameservers and interface of resolver #1
# (the default resolver).
dns_resolver1_servers() {
  bg_timeout 5 scutil --dns 2>/dev/null | awk '
    /^DNS configuration \(for scoped/ { exit }
    /^resolver #/ { inr = ($2 == "#1") }
    inr && /nameserver\[[0-9]+\]/ { print $3 }' | head -3 | tr '\n' ' ' | sed 's/ $//'
}
dns_resolver1_if() {
  bg_timeout 5 scutil --dns 2>/dev/null | awk '
    /^DNS configuration \(for scoped/ { exit }
    /^resolver #/ { inr = ($2 == "#1") }
    inr && /if_index/ { gsub(/[()]/, "", $4); print $4; exit }'
}

dns_gateway() {
  local g; g=$(fact gateway)
  [[ -n $g ]] || g=$(bg_timeout 3 route -n get default 2>/dev/null | awk '/gateway:/ { print $2; exit }')
  printf '%s' "$g"
}

# dns_service — the network service (System Settings name) of the physical
# interface carrying traffic. Under a VPN (default route on utunN) that is the
# physical `iface`, not the tunnel.
dns_service() {
  local ifc svc=''
  ifc=$(fact default_iface)
  [[ -z $ifc || $ifc == utun* ]] && ifc=$(fact iface)
  [[ -z $ifc || $ifc == utun* ]] && ifc=$(fact wifi_dev)
  [[ -n $ifc ]] || ifc=$(bg_timeout 3 route -n get default 2>/dev/null | awk '/interface:/ { print $2; exit }')
  if [[ -n $ifc && $ifc != utun* ]]; then
    svc=$(bg_timeout 3 networksetup -listnetworkserviceorder 2>/dev/null | awk -v d="$ifc" '
      /^\([0-9*]+\) / { name = $0; sub(/^\([0-9*]+\) /, "", name) }
      index($0, "Device: " d ")") { print name; exit }')
  fi
  [[ -n $svc ]] || svc=$(fact wifi_svc)
  printf '%s' "${svc:-Wi-Fi}"
}

# dns_manual_servers SVC — servers typed in by hand on SVC ("" = automatic).
dns_manual_servers() {
  bg_timeout 3 networksetup -getdnsservers "$1" 2>/dev/null \
    | grep -E '^[0-9a-fA-F:.]+(%[a-z0-9]+)?$' | tr '\n' ' ' | sed 's/ $//'
}

# dns_hosts_scan [SYS-IPS] — one awk pass over /etc/hosts (fast on 100k-line
# ad-block files). Prints "CLASS<TAB>IP NAME…" for every non-default line:
#   F  pins a probe name, or the apex / www. of a common domain, or a
#      subdomain of one whose pinned (non-blocking) address a system lookup
#      actually returned (a CNAME target) → breaks browsing
#   W  pins/blocks a deeper subdomain of a common domain (ocsp.apple.com…)
#   O  anything else (dev names, LAN hosts)
dns_hosts_scan() {
  [[ -r $DNS_HOSTS_FILE ]] || return 0
  awk -v common="${DNS_COMMON_DOMAINS[*]}" -v probes="${DNS_NAMES[*]}" -v sysips="${1-}" '
    BEGIN {
      nc = split(common, C, " "); np = split(probes, P, " "); ns = split(sysips, S, " ")
      for (i = 1; i <= nc; i++) { cset[C[i]] = 1; hard[C[i]] = 1; hard["www." C[i]] = 1 }
      for (i = 1; i <= np; i++) hard[P[i]] = 1
      for (i = 1; i <= ns; i++) sip[S[i]] = 1
    }
    { sub(/#.*/, "") }
    NF >= 2 {
      keep = ""; cls = "O"
      for (i = 2; i <= NF; i++) {
        n = tolower($i)
        if (n == "localhost" || n == "broadcasthost") continue
        keep = keep " " $i
        if (n in hard) { cls = "F"; continue }
        if (cls == "F") continue
        s = n
        while ((p = index(s, ".")) > 0) {
          s = substr(s, p + 1)
          if (s in cset) { cls = "W"; break }
        }
      }
      if (keep == "") next
      if (cls == "W" && ($1 in sip) && $1 !~ /^(0\.0\.0\.0|127\.|::1?$)/) cls = "F"
      print cls "\t" $1 keep
    }' "$DNS_HOSTS_FILE"
}

# dns_join_capped MAX — stdin lines joined with "; ", at most MAX, "+N more".
dns_join_capped() {
  awk -v max="$1" '{ n++; if (n <= max) out = out (n > 1 ? "; " : "") $0 }
    END { printf "%s", out; if (n > max) printf " (+%d more)", n - max }'
}

# dns_resolver_files — "DOMAIN<TAB>FILE<TAB>PORT<TAB>server server…" per
# /etc/resolver file (PORT from its `port` line, default 53).
dns_resolver_files() {
  local f dom srv port
  [[ -d $DNS_RESOLVER_DIR ]] || return 0
  for f in "$DNS_RESOLVER_DIR"/*; do
    [[ -f $f ]] || continue
    dom=$(awk '$1 == "domain" { print $2; exit }' "$f"); [[ -n $dom ]] || dom=${f##*/}
    port=$(awk '$1 == "port" { print $2; exit }' "$f")
    srv=$(awk '$1 == "nameserver" { print $2 }' "$f" | tr '\n' ' ' | sed 's/ $//')
    printf '%s\t%s\t%s\t%s\n' "$dom" "$f" "${port:-53}" "$srv"
  done
}

# dns_resolver_dead DOMAIN PORT SERVERS… — 0 if the file names servers and none answers.
dns_resolver_dead() {
  local dom=$1 port=$2 s; shift 2
  (( $# )) || return 1
  for s in "$@"; do dns_dig_alive "$s" "$dom" "$port" && return 1; done
  return 0
}

# dns_resolver_broad DOMAIN — a real top-level domain (com, net, edu…) or one
# of the probe names' domains: a dead file for it can take down browsing.
# Reserved / dev suffixes (test, local, internal…) never count.
dns_resolver_broad() {
  local n t
  for t in "${DNS_RESERVED_TLDS[@]}"; do dns_covers "$t" "$1" && return 1; done
  [[ $1 != *.* ]] && return 0
  for n in "${DNS_NAMES[@]}"; do dns_covers "$1" "$n" && return 0; done
  return 1
}

dns_mdns_timeouts() {
  log_since 120 'process == "mDNSResponder" AND eventMessage CONTAINS[c] "timing out"' | grep -c 'timing out'
}

# dns_local_suspects — plain-English list of what on this Mac sits in the DNS path.
dns_local_suspects() {
  local s=()
  pgrep -f 'com.adguard.mac.adguard.network-extension' >/dev/null 2>&1 \
    && s+=("AdGuard's DNS proxy (every app lookup goes through it)")
  pgrep -f 'com.cisco.anyconnect.macos.acsockext' >/dev/null 2>&1 \
    && s+=("Cisco Secure Client's socket filter / DNS proxy")
  s+=("mDNSResponder, the macOS resolver itself")
  local IFS=';'; printf '%s' "${s[*]}" | sed 's/;/, /g'
}

# dns_wire_test — send one query to 1.1.1.1 while tcpdump (no sudo needed:
# access_bpf group) watches the outgoing interface. Prints "IFACE RESULT"
# with RESULT wire (it left the Mac) | nowire (never seen) | unknown.
dns_wire_test() {
  local ifc dir tp res=unknown
  ifc=$(bg_timeout 3 route -n get 1.1.1.1 2>/dev/null | awk '/interface:/ { print $2; exit }')
  [[ -n $ifc ]] || ifc=$(fact iface)
  [[ -n $ifc ]] || { printf '%s %s\n' "-" unknown; return 0; }
  dir=$(mktemp -d "$RUN_DIR/dns-wire.XXXXXX") || { printf '%s %s\n' "$ifc" unknown; return 0; }
  ( bg_timeout 5 tcpdump -i "$ifc" -n -l -c 1 'udp and dst port 53 and dst host 1.1.1.1' \
      > "$dir/out" 2> "$dir/err" ) &
  tp=$!
  sleep 0.7
  dns_dig 1.1.1.1 "netfix-wire-$RANDOM$RANDOM.example.com" >/dev/null
  wait "$tp" 2>/dev/null
  if grep -q '1\.1\.1\.1\.53' "$dir/out" 2>/dev/null; then res=wire
  elif grep -q 'listening on' "$dir/err" 2>/dev/null; then res=nowire
  fi
  rm -rf "$dir"
  printf '%s %s\n' "$ifc" "$res"
}

# ─── the check ───────────────────────────────────────────────────────────────

dns_check() {
  local d="$RUN_DIR/dns" tag gw svc servers manual r1if pids=() i s
  rm -rf "$d"; mkdir -p "$d"
  tag="nf$RANDOM$RANDOM"
  # Fresh names: two that must resolve (wildcard services answering with the
  # address written in the name), one that must not exist (last resort).
  local f_ss="$tag-1-1-1-1.sslip.io" f_nip="$tag-1-1-1-1.nip.io" f_nx="netfix-$tag.apple.com"
  gw=$(dns_gateway)
  servers=$(dns_resolver1_servers)
  r1if=$(dns_resolver1_if)
  svc=$(dns_service)
  fact_set dns_service "$svc"; fact_set dns_servers "$servers"; fact_set dns_resolver_if "$r1if"

  # Everything in parallel: the slowest probe sets the time, not the sum.
  ( dns_sys_lookup "${DNS_NAMES[@]}" "$f_ss" "$f_nip" "$f_nx" > "$d/sys" ) & pids+=($!)
  ( dns_dig 1.1.1.1 www.google.com > "$d/raw.1.1.1.1" ) & pids+=($!)
  ( dns_dig 8.8.8.8 www.google.com > "$d/raw.8.8.8.8" ) & pids+=($!)
  [[ -n $(fact ipv6_global) ]] && { ( dns_dig 2606:4700:4700::1111 www.google.com > "$d/raw.v6" ) & pids+=($!); }
  ( dns_dig_ok 1.1.1.1 "$f_ss" && touch "$d/fresh.ss" ) & pids+=($!)
  ( dns_dig_ok 1.1.1.1 "$f_nip" && touch "$d/fresh.nip" ) & pids+=($!)
  i=0
  for s in $servers; do
    ( dns_dig "$s" www.apple.com > "$d/net.$i" ) & pids+=($!); i=$((i + 1))
  done
  if [[ -n $gw && " $servers " != *" $gw "* ]]; then
    ( dns_dig "$gw" www.apple.com > "$d/gw" ) & pids+=($!)
  fi
  ( dns_manual_servers "$svc" > "$d/manual" ) & pids+=($!)
  ( dns_mdns_timeouts > "$d/mdns" ) & pids+=($!)
  wait "${pids[@]}" 2>/dev/null
  manual=$(cat "$d/manual" 2>/dev/null); fact_set dns_manual "$manual"

  # ── system path ──
  local n st ms ip sys_ok=() sys_bad=() sys_sink=() sys_ips='' slow=0 vslow=0 maxms=0
  local -A SYS_ST=() SYS_MS=() SYS_IP=()
  while IFS=$'\t' read -r n st ms ip; do
    [[ -n $n ]] || continue
    if [[ $n == '#'* ]]; then note "${n#\#}"; continue; fi
    SYS_ST[$n]=$st SYS_MS[$n]=$ms SYS_IP[$n]=$ip
  done < "$d/sys"
  for n in "${DNS_NAMES[@]}"; do
    st=${SYS_ST[$n]:-timeout} ms=${SYS_MS[$n]:-0} ip=${SYS_IP[$n]:--}
    [[ $ip != - ]] && sys_ips+=" $ip"
    if [[ $st == ok ]] && dns_is_sinkhole "$ip"; then
      sys_sink+=("$n"); sys_bad+=("$n")
    elif [[ $st == ok ]]; then
      sys_ok+=("$n $ms ms")
      (( ms > maxms )) && maxms=$ms
      (( ms > DNS_SLOW_WARN_MS )) && slow=$((slow + 1))
      (( ms > DNS_SLOW_FAIL_MS )) && vslow=$((vslow + 1))
    else
      sys_bad+=("$n")
    fi
  done

  # Fresh-name probe. Prefer a name that must resolve: getaddrinfo reports a
  # SERVFAIL exactly like "no such name", so only a real address proves the
  # path reached a live upstream. Fall back to the must-not-exist name only
  # when neither wildcard service answers direct DNS.
  local fresh fkind rand_st rand_ms rand_ok=0
  if [[ -e $d/fresh.ss ]]; then fresh=$f_ss fkind=pos
  elif [[ -e $d/fresh.nip ]]; then fresh=$f_nip fkind=pos
  else fresh=$f_nx fkind=nx; fi
  rand_st=${SYS_ST[$fresh]:-timeout} rand_ms=${SYS_MS[$fresh]:-0}
  dns_fresh_ok "$fkind" "$rand_st" "${SYS_IP[$fresh]:--}" && rand_ok=1
  if (( ! rand_ok && ${#sys_ok[@]} )); then
    # Cached names work but the fresh one didn't: one more fresh name before
    # calling the path dead (only costs time when failing).
    tag="nf$RANDOM$RANDOM"
    case $fresh in
      *.sslip.io) fresh="$tag-1-1-1-1.sslip.io" ;;
      *.nip.io)   fresh="$tag-1-1-1-1.nip.io" ;;
      *)          fresh="netfix-$tag.apple.com" ;;
    esac
    IFS=$'\t' read -r n rand_st rand_ms ip < <(dns_sys_lookup "$fresh" | grep -v '^#')
    dns_fresh_ok "$fkind" "${rand_st:-timeout}" "${ip:--}" && rand_ok=1
  fi

  # ── raw path (reuse 40-internet's finding, plus our own query) ──
  local raw_ok=0 raw_ms='' raw_desc='' f
  if [[ $(fact inet_raw_dns) == 1 && -n $(fact raw_dns_ip) ]]; then raw_ok=1; raw_desc="40-internet's lookup"; fi
  for f in "$d"/raw.*; do
    [[ -f $f ]] || continue
    read -r st ms ip < "$f"
    if [[ $st == NOERROR && $ip != - ]]; then
      raw_ok=1; s=${f##*/raw.}; [[ $s == v6 ]] && s=2606:4700:4700::1111
      [[ -z $raw_ms || $ms -lt $raw_ms ]] && { raw_ms=$ms; raw_desc=$s; }
    fi
  done
  if (( raw_ok )); then
    ok "direct DNS to the internet works (${raw_desc}${raw_ms:+, $raw_ms ms}) — bypasses everything on this Mac"
  else
    bad "direct DNS to 1.1.1.1 and 8.8.8.8 gets no answer"
  fi

  # ── the DNS servers macOS uses (resolver #1) + router ──
  local net_ok=0 net_dead=() net_n=0 label
  i=0
  for s in $servers; do
    read -r st ms ip < "$d/net.$i"; i=$((i + 1)); net_n=$((net_n + 1))
    if [[ $r1if == utun* ]]; then label="the VPN's DNS server $s ($r1if)"
    elif [[ " $manual " == *" $s "* ]]; then label="your hand-set DNS server $s"
    else label="this network's DNS server $s"; fi
    if [[ $st == NOERROR || $st == NXDOMAIN ]]; then
      net_ok=1; ok "$label answers ($ms ms)"
    else
      net_dead+=("$s"); bad "$label doesn't answer ($st)"
    fi
  done
  (( net_n )) || warn "macOS has no DNS server for this connection at all (scutil --dns lists none)"
  if [[ -f $d/gw ]]; then
    read -r st ms ip < "$d/gw"
    if [[ $st == NOERROR ]]; then ok "the router $gw answers DNS too ($ms ms)"
    else note "the router $gw doesn't answer DNS itself ($st) — common, and fine when other servers do"; fi
  fi
  if [[ -n $manual ]]; then
    warn "DNS servers on \"$svc\" are set by hand: $manual (not the network's own)"
  else
    note "DNS servers on \"$svc\": automatic (from the network)"
  fi

  # ── system path report ──
  fact_set sys_dns 0
  if (( ${#sys_ok[@]} )); then
    local okl; okl=$(IFS=,; printf '%s' "${sys_ok[*]}" | sed 's/,/, /g')
    if (( slow )); then warn "apps' lookups (macOS resolver) answer, but slowly: $okl"
    else ok "apps' lookups (macOS resolver) work: $okl"; fi
  fi
  for n in "${sys_bad[@]+"${sys_bad[@]}"}"; do
    case ${SYS_ST[$n]:-timeout} in
      timeout) bad "apps can't look up $n — no answer within ${DNS_SYS_LIMIT}s" ;;
      nxdomain) bad "apps get \"not found\" for $n (no such name, or the resolver failed)" ;;
      ok) bad "apps get a blocked address for $n (${SYS_IP[$n]})" ;;
      *) bad "apps' lookup of $n fails (${SYS_ST[$n]})" ;;
    esac
  done
  local fdesc="a never-seen name"
  [[ $fkind == nx ]] && fdesc="a never-seen (nonexistent) name"
  if (( rand_ok )); then
    ok "$fdesc got a fresh answer in $rand_ms ms (so it isn't just the cache)"
  else
    local why="no answer"
    [[ $rand_st == nxdomain ]] && why="\"not found\" (no such name, or the resolver failed)"
    [[ $rand_st == ok ]] && why="a blocked address"
    if (( ${#sys_ok[@]} )); then bad "$fdesc got $why — only names already in the cache resolve"
    else bad "$fdesc got $why too"; fi
  fi

  # ── mDNSResponder health ──
  local mto; mto=$(tr -dc '0-9' < "$d/mdns" 2>/dev/null); mto=${mto:-0}
  if (( mto >= 10 )); then warn "mDNSResponder: $mto lookups timed out in the last 2 min"
  elif (( mto > 0 )); then ok "mDNSResponder: $mto lookups timed out in the last 2 min (background noise)"
  else ok "mDNSResponder: no lookups timed out in the last 2 min"; fi
  local mto_txt=''
  (( mto >= 10 )) && mto_txt=" mDNSResponder logged $mto lookups timing out in the last 2 minutes."

  local failing=${#sys_bad[@]} sys_down=0
  (( failing == ${#DNS_NAMES[@]} || !rand_ok )) && sys_down=1

  # ── /etc/hosts ──
  local hscan hfail hwarn hother
  hscan=$(dns_hosts_scan "$sys_ips")
  hfail=$(awk -F'\t' '$1 == "F" { print $2 }' <<<"$hscan")
  hwarn=$(awk -F'\t' '$1 == "W" { print $2 }' <<<"$hscan")
  hother=$(awk -F'\t' '$1 == "O" { print $2 }' <<<"$hscan")
  fact_set dns_hosts_fail "$hfail"
  [[ -n $hfail ]] && bad "/etc/hosts pins common sites: $(dns_join_capped 5 <<<"$hfail")"
  [[ -n $hwarn ]] && warn "/etc/hosts blocks/pins $(wc -l <<<"$hwarn" | tr -d ' ') subdomain(s) of common sites (fine unless one of them is what's broken): $(dns_join_capped 3 <<<"$hwarn")"
  if [[ -n $hother ]]; then
    ok "/etc/hosts: $(wc -l <<<"$hother" | tr -d ' ') other custom line(s)"
    note "/etc/hosts custom: $(dns_join_capped 10 <<<"$hother")"
  elif [[ -z $hfail && -z $hwarn ]]; then
    ok "/etc/hosts has no custom entries"
  fi

  # ── /etc/resolver ──
  local dom file port srv rbad=() rnote=() matters covers rb_lines=''
  while IFS=$'\t' read -r dom file port srv; do
    [[ -n $dom ]] || continue
    # Probe a file's servers only when it could matter: a broad domain, or a
    # name we couldn't resolve falls under it.
    covers=0
    for n in "${sys_bad[@]+"${sys_bad[@]}"}"; do dns_covers "$dom" "$n" && covers=1; done
    matters=$covers
    dns_resolver_broad "$dom" && matters=1
    # shellcheck disable=SC2086
    if (( matters )) && dns_resolver_dead "$dom" "$port" $srv; then
      local where="$srv"; [[ $port != 53 ]] && where="$srv port $port"
      if (( covers || sys_down )); then
        rbad+=("$dom|$file|$where"); rb_lines+="$dom"$'\t'"$file"$'\t'"$where"$'\n'
        bad "$file sends every *.$dom lookup to $where, which doesn't answer"
      else
        warn "$file sends *.$dom lookups to $where, which doesn't answer (apps' lookups still work)"
      fi
    else
      rnote+=("$dom")
    fi
  done < <(dns_resolver_files)
  fact_set dns_resolver_bad "$rb_lines"
  (( ${#rnote[@]} )) && note "/etc/resolver routes these domains elsewhere: ${rnote[*]}"

  # ── verdict ──
  (( ${#sys_ok[@]} )) && (( rand_ok )) && fact_set sys_dns 1

  if (( ${#rbad[@]} )); then
    IFS='|' read -r dom file srv <<<"${rbad[0]}"
    verdict DNS_RESOLVER_FILE "$file tells macOS to send every *.$dom lookup to $srv, and that server doesn't answer (left behind by a VPN or dev tool?). The network itself is fine."
    return 1
  fi

  local suspects; suspects=$(dns_local_suspects)
  if (( sys_down )); then
    if (( raw_ok )) && (( net_n )) && (( ${#net_dead[@]} == net_n )); then
      local who="handed out by the network"
      [[ -n $manual && " $manual " == *" ${net_dead[0]} "* ]] && who="set by hand on \"$svc\""
      [[ $r1if == utun* ]] && who="from a VPN on $r1if"
      verdict DNS_BAD_SERVERS "macOS is using DNS server(s) ${net_dead[*]} ($who) and none of them answers, while public DNS (1.1.1.1) works fine. The internet is up; only the DNS server setting is bad."
      return 1
    fi
    if (( raw_ok && net_n == 0 )); then
      verdict DNS_BAD_SERVERS "macOS has no DNS server for this connection at all (the network didn't hand one out), while public DNS (1.1.1.1) works fine. The internet is up; only the DNS setting is missing."
      return 1
    fi
    if (( raw_ok || net_ok )); then
      local how="direct DNS to 1.1.1.1 works" what="apps can't look up names"
      (( raw_ok )) || how="the DNS server macOS uses answers dig (outside DNS seems blocked here)"
      (( failing < ${#DNS_NAMES[@]} )) && what="apps only get answers already in the cache — a fresh lookup goes nowhere"
      verdict DNS_LOCAL_PATH "$what, but $how — so the internet and the DNS servers are fine and something on this Mac is breaking lookups: $suspects.$mto_txt"
      return 1
    fi
    # Nothing answers at all. Before blaming the network, check whether a
    # query even leaves this Mac.
    local icmp wifc wres tcp_ok=0
    icmp=$(fact inet_icmp)
    if [[ -z $icmp ]]; then
      bg_timeout 3 ping -c1 -t2 1.1.1.1 >/dev/null 2>&1 && icmp=1 || icmp=0
    fi
    read -r wifc wres < <(dns_wire_test)
    read -r st ms ip < <(dns_dig 1.1.1.1 www.google.com 53 +tcp)
    [[ $st == NOERROR && $ip != - ]] && tcp_ok=1
    case $wres in
      nowire) bad "a DNS query to 1.1.1.1 never appeared on $wifc (watched with tcpdump) — it was dropped inside this Mac" ;;
      wire)   ok "a DNS query to 1.1.1.1 did leave on $wifc, but no answer came back" ;;
      *)      note "couldn't watch $wifc with tcpdump to see whether DNS queries leave this Mac" ;;
    esac
    (( tcp_ok )) && ok "DNS over TCP to 1.1.1.1 works (only UDP DNS is failing)"
    if [[ $wres == nowire ]]; then
      verdict DNS_LOCAL_PATH "no DNS works, and the queries never even leave this Mac: a query to 1.1.1.1 never showed up on $wifc. Something inside this Mac drops them — $suspects — not the network or the router."
      return 1
    fi
    local hedge=" it's not this Mac."
    [[ $wres == wire ]] || hedge=" probably not this Mac (couldn't watch the wire to be sure)."
    if (( tcp_ok )); then
      verdict DNS_ALL_BLOCKED "DNS queries leave this Mac but get no answer over UDP, while DNS over TCP to 1.1.1.1 works — this network blocks or breaks normal (UDP) DNS;$hedge"
    elif [[ $icmp == 1 ]]; then
      verdict DNS_ALL_BLOCKED "the internet answers pings, but no DNS works at all — not apps, not the DNS server macOS uses, not 1.1.1.1 or 8.8.8.8. This network blocks or breaks DNS (a login page you haven't completed, or a network that only allows its own DNS);$hedge"
    else
      verdict DNS_ALL_BLOCKED "no DNS works at all (apps, the DNS server macOS uses, 1.1.1.1 and 8.8.8.8 all silent), and pings to the internet fail too — the connection itself is down or blocked."
    fi
    return 1
  fi

  if [[ -n $hfail ]]; then
    verdict DNS_HOSTS_OVERRIDE "/etc/hosts (the Mac's own address book) pins common sites to fixed addresses, so apps never ask real DNS for them: $(dns_join_capped 3 <<<"$hfail"). Not a network problem."
    return 1
  fi

  if (( failing )); then
    # Some names fail, others work. Check the failures against direct DNS.
    local real_fail=()
    for n in "${sys_bad[@]}"; do
      read -r st ms ip < <(dns_dig 1.1.1.1 "$n")
      if [[ $st == NOERROR && $ip != - ]]; then real_fail+=("$n")
      else warn "$n doesn't resolve via 1.1.1.1 either — that site's DNS is down, not this Mac"; fi
    done
    if (( ${#real_fail[@]} )); then
      local blk=''
      (( ${#sys_sink[@]} )) && blk=" (answered with a blocked address 0.0.0.0/127.x — a content filter such as AdGuard's blocklists)"
      verdict DNS_LOCAL_PATH "apps can't look up ${real_fail[*]}$blk though direct DNS resolves it; other names work. Something on this Mac is interfering with those lookups: $suspects."
      return 1
    fi
  fi

  if (( vslow >= 2 )); then
    if [[ -n $raw_ms ]] && (( raw_ms < 500 )); then
      verdict DNS_SLOW "apps' lookups take ${maxms} ms while direct DNS answers in ${raw_ms} ms — something on this Mac slows every lookup: $suspects.$mto_txt"
    elif [[ -n $raw_ms ]]; then
      verdict DNS_SLOW "apps' lookups take ${maxms} ms, and direct DNS is slow too (${raw_ms} ms) — this network's DNS is slow, not this Mac."
    else
      verdict DNS_SLOW "apps' lookups take ${maxms} ms (a healthy lookup takes well under a second)."
    fi
    return 1
  fi

  # Latent problems: worth a line, not a failure while apps work.
  if (( ${#net_dead[@]} )) && (( net_ok == 0 )); then
    warn "the DNS server(s) macOS uses (${net_dead[*]}) don't answer; apps still work because something on this Mac (AdGuard's DNS proxy?) sends lookups elsewhere, but they'd break without it"
  fi
  return 0
}

# ─── fixes ───────────────────────────────────────────────────────────────────

dns_fix_flush() {
  need_sudo "flush the DNS cache" || return 1
  change "flush the DNS cache" sudo dscacheutil -flushcache || return 1
  change "make mDNSResponder reload its settings (HUP)" sudo killall -HUP mDNSResponder || return 1
  sleep 1
  return 0
}

dns_fix_restart_mdns() {
  confirm "Restart mDNSResponder (macOS's DNS service; launchd starts it again within a second)?" || return 1
  need_sudo "restart mDNSResponder" || return 1
  change "restart mDNSResponder" sudo killall mDNSResponder || return 1
  (( NETFIX_DRYRUN )) || wait_until 5 pgrep -x mDNSResponder >/dev/null
  return 0
}

# Saved DNS settings: one "SERVICE<TAB>servers|empty" line per service. The
# first save for a service wins (it is the original), so a second netfix change
# never overwrites what --restore-dns must put back.
dns_saved_file() { printf '%s/dns-servers.saved' "${STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/netfix}"; }

# dns_save_servers SVC "servers or empty"
dns_save_servers() {
  local f; f=$(dns_saved_file)
  mkdir -p "${f%/*}" || return 1
  if [[ -f $f ]] && awk -F'\t' -v s="$1" '$1 == s { found = 1 } END { exit !found }' "$f"; then
    info "  (keeping the earlier saved original for \"$1\")"
    return 0
  fi
  printf '%s\t%s\n' "$1" "${2:-empty}" >> "$f"
}

# dns_forget_saved SVC — drop SVC's saved line (file removed when empty).
dns_forget_saved() {
  local f; f=$(dns_saved_file)
  [[ -f $f ]] || return 0
  awk -F'\t' -v s="$1" '$1 != s' "$f" > "$f.tmp" && mv "$f.tmp" "$f"
  [[ -s $f ]] || rm -f "$f"
}

dns_fix_clear_manual() {
  local svc manual r1 s
  [[ $(dns_resolver1_if) == utun* ]] && return 1   # a VPN's resolver is in charge, not these
  svc=$(fact dns_service); [[ -n $svc ]] || svc=$(dns_service)
  manual=$(fact dns_manual); [[ -n $manual ]] || manual=$(dns_manual_servers "$svc")
  [[ -n $manual ]] || return 1
  # Only when the hand-set servers are the ones macOS uses and they're dead.
  r1=" $(dns_resolver1_servers) "
  for s in $manual; do
    [[ $r1 == *" $s "* ]] || return 1
    dns_dig_alive "$s" www.apple.com && return 1
  done
  info "  \"$svc\" has DNS servers typed in by hand: $manual — they don't answer."
  confirm "Set \"$svc\" back to the network's own DNS servers (undo with netfix --restore-dns)?" || return 1
  need_sudo "change the DNS servers" || return 1
  change "remember the current DNS servers for --restore-dns" dns_save_servers "$svc" "$manual" || return 1
  change "set \"$svc\" DNS back to automatic" sudo networksetup -setdnsservers "$svc" empty || return 1
  return 0
}

dns_fix_vpn_servers() {
  [[ $(dns_resolver1_if) == utun* ]] || return 1
  tell "The DNS server macOS is using comes from a VPN and doesn't answer. Disconnect the VPN (Cisco Secure Client: Disconnect; Tailscale: turn off or pick no exit node), then run netfix again."
  return 3
}

dns_fix_public_dns() {
  local svc manual
  svc=$(fact dns_service); [[ -n $svc ]] || svc=$(dns_service)
  manual=$(fact dns_manual); [[ -n $manual ]] || manual=$(dns_manual_servers "$svc")
  [[ -z $manual ]] || return 1          # hand-set servers: dns_fix_clear_manual's job
  [[ $(dns_resolver1_if) == utun* ]] && return 1   # a VPN's resolver outranks Wi-Fi's servers
  info "  This network hands out DNS servers that don't answer; public DNS (1.1.1.1) works."
  confirm "Use public DNS (1.1.1.1, 8.8.8.8) on \"$svc\" for now? Undo with netfix --restore-dns (do that before using campus/work-only sites)." || return 1
  need_sudo "change the DNS servers" || return 1
  change "remember the current DNS servers for --restore-dns" dns_save_servers "$svc" empty || return 1
  change "use 1.1.1.1 and 8.8.8.8 on \"$svc\"" sudo networksetup -setdnsservers "$svc" 1.1.1.1 8.8.8.8 || return 1
  return 0
}

dns_fix_hosts_tell() {
  local hfail l
  hfail=$(fact dns_hosts_fail)
  [[ -n $hfail ]] || hfail=$(dns_hosts_scan | awk -F'\t' '$1 == "F" { print $2 }')
  [[ -n $hfail ]] || return 1
  tell "Remove (or put a # in front of) these lines in /etc/hosts, then run netfix again:"
  while read -r l; do [[ -n $l ]] && tell "    $l"; done < <(head -20 <<<"$hfail")
  tell "Edit with: sudo nano /etc/hosts   (save Ctrl-O, quit Ctrl-X), then: sudo dscacheutil -flushcache; sudo killall -HUP mDNSResponder"
  return 3
}

dns_fix_resolver_tell() {
  local rb dom file where l any=0
  rb=$(fact dns_resolver_bad)
  while IFS=$'\t' read -r dom file where; do
    [[ -n $dom && -f $file ]] || continue
    any=1
    tell "$file sends *.$dom lookups to $where, which doesn't answer. Contents:"
    while read -r l; do [[ -n $l ]] && tell "    $l"; done < "$file"
    tell "Move it aside (keeps a copy): sudo mv $file ~/resolver-$dom.disabled   then run netfix again."
  done <<<"$rb"
  (( any )) && return 3
  return 1
}

dns_fix_blocked_tell() {
  tell "This network isn't letting DNS through. Try in order:"
  tell "  1. Open http://captive.apple.com in a browser — if a login/terms page appears, complete it."
  tell "  2. Switch to your iPhone hotspot to confirm the Mac is fine (if it works there, it's this network)."
  tell "  3. On a managed network (campus, hotel, office) it may only allow its own DNS: if you set DNS by hand, run netfix --restore-dns."
  return 3
}

# ─── command: --restore-dns [SERVICE] ────────────────────────────────────────

dns_cmd_restore() {
  local f svc old want=${1-} n=0 rc=0
  f=$(dns_saved_file)
  if [[ ! -s $f ]]; then info "netfix hasn't changed any DNS servers (nothing saved in $f)."; return 0; fi
  if ! can_change; then
    while IFS=$'\t' read -r svc old; do
      [[ -n $svc ]] || continue
      [[ -n $want && $svc != "$want" ]] && continue
      n=$((n + 1))
      info "--check: would restore DNS servers on \"$svc\" to: ${old/empty/automatic (from the network)}"
    done < "$f"
    (( n )) || info "--check: nothing saved for \"$want\" in $f."
    return 0
  fi
  need_sudo "change the DNS servers" || return 1
  while IFS=$'\t' read -r svc old; do
    [[ -n $svc ]] || continue
    [[ -n $want && $svc != "$want" ]] && continue
    n=$((n + 1))
    info "Restoring DNS servers on \"$svc\" to: ${old/empty/automatic (from the network)}"
    # shellcheck disable=SC2086
    if change "restore \"$svc\" DNS servers" sudo networksetup -setdnsservers "$svc" $old; then
      change "forget the saved DNS servers for \"$svc\"" dns_forget_saved "$svc"
    else
      rc=1; bad "couldn't restore \"$svc\" (kept the saved entry)"
    fi
  done < <(cat "$f")
  if (( n == 0 )); then info "nothing saved for \"$want\" in $f."; return 0; fi
  (( rc )) || ok "restored."
  return "$rc"
}

# ─── evidence ────────────────────────────────────────────────────────────────

dns_evidence() {
  local svc dom file port srv
  echo "# scutil --dns (resolvers with nameservers)"
  bg_timeout 5 scutil --dns 2>/dev/null | awk '
    function flush() { if (blk != "" && has) printf "%s\n", blk; blk = ""; has = 0 }
    /^DNS configuration/ { flush(); print; next }
    /^resolver #/ { flush(); blk = $0 "\n"; next }
    /nameserver\[/ { has = 1 }
    blk != "" && NF { blk = blk $0 "\n" }
    END { flush() }'
  echo; echo "# /etc/resolver"
  if [[ -d $DNS_RESOLVER_DIR ]]; then
    ls -l "$DNS_RESOLVER_DIR" 2>&1
    while IFS=$'\t' read -r dom file port srv; do
      [[ -n $dom ]] && { echo "## $file"; cat "$file"; }
    done < <(dns_resolver_files)
  else
    echo "(none)"
  fi
  echo; echo "# /etc/hosts (non-default lines, first 50; F=breaks common sites W=common subdomain O=other)"
  dns_hosts_scan | head -50 | sed 's/^/  /'
  echo; echo "# networksetup -getdnsservers (every service)"
  bg_timeout 5 networksetup -listallnetworkservices 2>/dev/null | tail -n +2 | sed 's/^\*//' | while read -r svc; do
    printf '%s: %s\n' "$svc" "$(bg_timeout 5 networksetup -getdnsservers "$svc" 2>/dev/null | tr '\n' ' ')"
  done
  echo; echo "# mDNSResponder errors, last 10 min (newest 40)"
  log_since 600 'process == "mDNSResponder" AND (messageType == error OR messageType == fault OR eventMessage CONTAINS[c] "timing out" OR eventMessage CONTAINS "failed:")' | tail -40
}

# ─── registration ────────────────────────────────────────────────────────────

register_check 500 dns dns_check "names resolve for apps (system path vs direct DNS vs the DNS servers macOS uses)"

register_fix DNS_LOCAL_PATH     10 dns_fix_flush        "flush the DNS cache and reload mDNSResponder"
register_fix DNS_LOCAL_PATH     50 dns_fix_restart_mdns "restart mDNSResponder (asks first)"
register_fix DNS_SLOW           10 dns_fix_flush        "flush the DNS cache and reload mDNSResponder"
register_fix DNS_SLOW           50 dns_fix_restart_mdns "restart mDNSResponder (asks first)"
register_fix DNS_BAD_SERVERS    20 dns_fix_clear_manual "set dead hand-typed DNS servers back to automatic (asks first)"
register_fix DNS_BAD_SERVERS    30 dns_fix_vpn_servers  "a VPN's DNS server is dead: tell you to disconnect it"
register_fix DNS_BAD_SERVERS    60 dns_fix_public_dns   "use 1.1.1.1/8.8.8.8 until --restore-dns (asks first)"
register_fix DNS_HOSTS_OVERRIDE 10 dns_fix_hosts_tell   "show the /etc/hosts lines to remove"
register_fix DNS_RESOLVER_FILE  10 dns_fix_resolver_tell "show the /etc/resolver file to move aside"
register_fix DNS_ALL_BLOCKED    50 dns_fix_blocked_tell "tell you how to get past a network that blocks DNS"
register_fix ANY                20 dns_fix_flush        "flush the DNS cache and reload mDNSResponder"

register_evidence 500 dns_evidence "DNS configuration (scutil, /etc/resolver, /etc/hosts, servers, mDNSResponder)"
register_command restore-dns dns_cmd_restore "[SERVICE] undo DNS-server changes netfix made"
