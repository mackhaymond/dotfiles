# shellcheck shell=bash
# netfix/40-internet.sh — reachability past the router.
#
# Checks
#   400 reach    ping anycast IPs, ask outside DNS servers directly (bypasses
#                AdGuard), a plain HTTP request and a TCP connect to a known IP.
#                NET_NO_INTERNET only when ping, outside DNS AND the HTTP probe
#                all fail (campus/hotel networks block ping and outside DNS),
#                AND a capture during the probes doesn't put the fault on this
#                Mac: no probe left it → MAC_PROBES_NOT_SENT (also when the
#                address / default route vanished mid-check); answers reached
#                the wire but the programs got none → MAC_INBOUND_DROPPED.
#   405 captive  Apple's captive-portal probe → NET_CAPTIVE_PORTAL
#   410 loss     packet loss / latency, gateway side vs internet side → NET_PACKET_LOSS
#   480 clock    clock vs time.apple.com → NET_CLOCK_SKEW (fail > 1 h, warn > 10 s)
# Facts published: inet_icmp inet_raw_dns (NOERROR + an A record) inet_dns53
#   (anything answered on :53) raw_dns_ip inet_http inet_tcp inet_ipv6
#   inet_router_page captive captive_url inet_loss_side clock_offset inet_ntp_ip

INET_PING_TARGETS=(1.1.1.1 8.8.8.8 9.9.9.9)
INET_DNS_SERVERS=(1.1.1.1 8.8.8.8)
INET_HTTP_TARGETS=(1.1.1.1 1.0.0.1)
INET_TCP_TARGETS=(1.1.1.1 8.8.8.8)
INET_CAPTIVE_URL=http://captive.apple.com/hotspot-detect.html
# The home router's MAC lives outside this public repo, in ~/.config/netfix/local.sh
# (sourced by the driver): NETFIX_HOME_ROUTER_MAC=aa:bb:cc:dd:ee:ff
INET_HOME_ROUTER_MAC=${NETFIX_HOME_ROUTER_MAC:-}
INET_LOSS_FAIL=40 INET_RTT_FAIL=1500     # severe: fail
INET_LOSS_WARN=10 INET_RTT_WARN=300      # internet-side warn (gateway: 100 ms)
INET_SKEW_FAIL=3600 INET_SKEW_WARN=10    # seconds
INET_TRACE_HOPS=6                        # failure-path traceroute depth

# ─── helpers ─────────────────────────────────────────────────────────────────
inet_dir() { mkdir -p "$RUN_DIR/inet"; printf '%s' "$RUN_DIR/inet"; }

inet_gateway() {
  local gw; gw=$(fact gateway)
  [[ -n $gw ]] || gw=$(bg_timeout 5 route -n get default 2>/dev/null | awk '/gateway:/ {print $2; exit}')
  printf '%s' "$gw"
}

# inet_is_hotspot — 30-route's fact, else the iPhone hotspot's gateway address.
inet_is_hotspot() {
  local h; h=$(fact hotspot)
  [[ -n $h ]] && { [[ $h == 1 ]]; return; }
  [[ $(inet_gateway) == 172.20.10.1 ]]
}

# inet_ping_stats FILE → "TX RX LOSS% AVG_MS" (AVG "-" when no replies)
inet_ping_stats() {
  awk '
    /packets transmitted/ { tx = $1; for (i = 1; i <= NF; i++) if ($i ~ /^received/) rx = $(i-2) }
    /packet loss/ { for (i = 1; i <= NF; i++) if ($i ~ /%$/) { l = $i; sub(/%/, "", l) } }
    /round-trip|rtt / { split($0, a, "="); split(a[2], b, "/"); avg = b[2] + 0 }
    END {
      if (tx == "") { tx = 0; rx = 0; l = 100 }
      if (l == "") l = 100
      printf "%d %d %d %s\n", tx, rx, l + 0.5, (avg == "" ? "-" : sprintf("%.0f", avg))
    }' "$1" 2>/dev/null
}

# inet_gt A B — numeric A > B (floats ok)
inet_gt() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a + 0 > b + 0) }'; }

inet_wifi_dev() {
  local d; d=$(fact wifi_dev)
  [[ -n $d ]] || d=$(bg_timeout 5 networksetup -listallhardwareports 2>/dev/null \
    | awk '/Hardware Port: (Wi-Fi|AirPort)/ {getline; print $2; exit}')
  printf '%s' "${d:-en0}"
}

# inet_on_wifi — is the PHYSICAL link Wi-Fi? (default_iface is utunN under a
# VPN, so prefer 10-link's facts and look through tunnels.)
inet_on_wifi() {
  local k i w; k=$(fact iface_kind)
  [[ -n $k ]] && { [[ $k == wifi ]]; return; }
  w=$(inet_wifi_dev)
  i=$(fact iface); [[ -n $i ]] || i=$(fact default_iface)
  if [[ -z $i || $i =~ ^(utun|ipsec|ppp|gif|stf|tun|tap) ]]; then
    bg_timeout 5 ipconfig getifaddr "$w" >/dev/null 2>&1; return
  fi
  [[ $i == "$w" ]]
}

inet_is_private_ip() {
  [[ $1 =~ ^(10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.|169\.254\.|127\.) ]]
}

# inet_url_host URL → host part (no port/userinfo)
inet_url_host() {
  local h=${1#*://}; h=${h%%[/?#]*}; h=${h##*@}; h=${h%%:*}; printf '%s' "$h"
}

# inet_url_ok URL — only plain http(s) URLs with ordinary characters, so a
# hostile hotspot can't make `open` launch another URL scheme or app.
INET_URL_RE='^https?://[A-Za-z0-9.-]+(:[0-9]+)?([/?#][]A-Za-z0-9._~:/?#@!$&()*+,;=%[-]*)?$'
inet_url_ok() { [[ $1 =~ $INET_URL_RE ]]; }

# inet_abs_url BASE LOCATION → absolute URL (Location may be relative)
inet_abs_url() {
  local base=$1 loc=$2 scheme rest hostport
  scheme=${base%%://*}; rest=${base#*://}; hostport=${rest%%/*}
  case $loc in
    http://*|https://*) printf '%s' "$loc" ;;
    //*) printf '%s:%s' "$scheme" "$loc" ;;
    *://*|*:*) ;;                     # another scheme (javascript:, x-app://…): refuse
    /*)  printf '%s://%s%s' "$scheme" "$hostport" "$loc" ;;
    '')  ;;
    *)   local dir=${rest#"$hostport"}; dir=${dir%%[?#]*}; dir=${dir%/*}
         printf '%s://%s%s/%s' "$scheme" "$hostport" "$dir" "$loc" ;;
  esac
}

# inet_router_mac → the gateway's MAC (30-route's fact, else the ARP cache)
inet_router_mac() {
  local m; m=$(fact gateway_mac)
  [[ -n $m ]] || m=$(bg_timeout 5 arp -n "$(inet_gateway)" 2>/dev/null | awk '{for (i = 1; i < NF; i++) if ($i == "at") {print $(i+1); exit}}')
  printf '%s' "${m,,}"
}
inet_is_home() { [[ -n $INET_HOME_ROUTER_MAC && $(inet_router_mac) == "$INET_HOME_ROUTER_MAC" ]]; }

# inet_human SECS → "3 min" / "2 h 5 min" / "4 days"
inet_human() {
  local s=${1%.*}; s=${s#-}; s=${s:-0}
  if (( s < 90 )); then printf '%d s' "$s"
  elif (( s < 5400 )); then printf '%d min' $(( (s + 30) / 60 ))
  elif (( s < 172800 )); then printf '%d h %d min' $(( s / 3600 )) $(( s % 3600 / 60 ))
  else printf '%d days' $(( s / 86400 )); fi
}

# ─── captive-portal probe (shared by 400, 405 and the fix) ───────────────────
# inet_captive_probe → 0 portal (sets INET_PORTAL_URL, INET_PORTAL_HOW),
#                      1 no portal (Apple's "Success" page came back),
#                      2 could not tell. Raw response in $(inet_dir)/captive.
INET_PORTAL_URL='' INET_PORTAL_HOW=''
# inet_portal_url CANDIDATE — a safe absolute URL for `open`, else Apple's probe URL.
inet_portal_url() {
  local u; u=$(inet_abs_url "$INET_CAPTIVE_URL" "$1")
  if [[ -n $u ]] && inet_url_ok "$u"; then printf '%s' "$u"; else printf '%s' "$INET_CAPTIVE_URL"; fi
}

inet_captive_parse() {
  local f=$1 status loc
  status=$(awk 'toupper($1) ~ /^HTTP\// {s = $2} END {print s}' "$f" | tr -d '\r')
  loc=$(awk 'tolower($1) == "location:" {l = $2} END {print l}' "$f" | tr -d '\r')
  case $status in
    200)
      grep -q '<TITLE>Success</TITLE>' "$f" && return 1
      INET_PORTAL_URL=$INET_CAPTIVE_URL
      INET_PORTAL_HOW="Apple's test page came back replaced by different content"; return 0 ;;
    301|302|303|307|308)
      INET_PORTAL_URL=$(inet_portal_url "$loc")
      if [[ $INET_PORTAL_URL == "$INET_CAPTIVE_URL" ]]; then
        INET_PORTAL_HOW="Apple's test page was redirected to another page"
      else
        INET_PORTAL_HOW="Apple's test page was redirected to $INET_PORTAL_URL"
      fi
      return 0 ;;
    511)
      INET_PORTAL_URL=$(inet_portal_url "$loc")
      INET_PORTAL_HOW="the network answered 'sign-in required' (HTTP 511)"; return 0 ;;
  esac
  return 2
}

inet_captive_probe() {
  local d f rc ip s dns pids=()
  d=$(inet_dir); f="$d/captive"
  INET_PORTAL_URL='' INET_PORTAL_HOW=''
  rm -f "$d"/cdig_*
  # Plain curl (system DNS, through AdGuard's proxy). In parallel, ask the
  # network's own DNS server and 1.1.1.1 for the name directly, in case the
  # system resolver can't (portals often block AdGuard's encrypted DNS).
  # Worst case ≈ 5 s here + 5 s for the --resolve retry.
  bg_timeout 5 "${NF_CURL[@]}" -sS -i --max-time 4 "$INET_CAPTIVE_URL" >"$f" 2>"$d/captive.err" & pids+=($!)
  dns=$(fact dhcp_offer_dns)
  [[ -n $dns ]] || dns=$(bg_timeout 5 ipconfig getoption "$(inet_wifi_dev)" domain_name_server 2>/dev/null)
  for s in ${dns//,/ } 1.1.1.1; do
    bg_timeout 3 dig +short +time=2 +tries=1 @"$s" captive.apple.com A >"$d/cdig_$s" 2>/dev/null & pids+=($!)
  done
  wait "${pids[0]}" 2>/dev/null; rc=$?
  wait "${pids[@]:1}" 2>/dev/null
  if (( rc == 0 )); then inet_captive_parse "$f"; return; fi
  if (( rc == 6 )) || { (( rc == 28 )) && grep -qi 'resolv' "$d/captive.err"; }; then
    ip=$(cat "$d"/cdig_* 2>/dev/null | grep -Em1 '^[0-9]+(\.[0-9]+){3}$')
    if [[ -n $ip ]]; then
      bg_timeout 5 "${NF_CURL[@]}" -sS -i --max-time 4 --resolve "captive.apple.com:80:$ip" \
        "$INET_CAPTIVE_URL" >"$f" 2>>"$d/captive.err" && { inet_captive_parse "$f"; return; }
    fi
  fi
  # Last resort: where the plain-HTTP probe to 1.1.1.1 (check 400) was sent,
  # unless that was the router's own page (then it's the router, not a portal).
  local redir; redir=$(cat "$d/http_redirect" 2>/dev/null)
  if [[ -n $redir && ! $redir =~ ^https?://(1\.1\.1\.1|1\.0\.0\.1|one\.one\.one\.one)(/|:|$) \
        && $(inet_url_host "$redir") != "$(inet_gateway)" ]]; then
    INET_PORTAL_URL=$(inet_portal_url "$redir")
    INET_PORTAL_HOW="a plain web request to 1.1.1.1 was redirected to $INET_PORTAL_URL"; return 0
  fi
  return 2
}

# ─── wire evidence for the probes ────────────────────────────────────────────
# Before netfix blames the provider it must know the probes left this Mac and
# nothing came back (10 Dec 2026: the probes never left, and netfix told Mack
# to power-cycle a modem that was fine).

# inet__cap_dev — where the probes leave: the default route's interface (a VPN
# tunnel under a VPN), else the physical one.
inet__cap_dev() {
  local d; d=$(fact default_iface)
  [[ -n $d ]] || d=$(fact iface)
  [[ -n $d ]] || d=$(inet_wifi_dev)
  printf '%s' "$d"
}

# BPF filter: ICMP to/from the ping targets, DNS to/from the DNS servers, and
# the TCP SYNs of the web/TCP probes going out (SYNs are retried, so they are
# a second sign that traffic leaves the Mac at all).
inet__cap_filter() {
  local t i='' u='' w=''
  for t in "${INET_PING_TARGETS[@]}"; do i+="${i:+ or }host $t"; done
  for t in "${INET_DNS_SERVERS[@]}"; do u+="${u:+ or }host $t"; done
  for t in $(printf '%s\n' "${INET_HTTP_TARGETS[@]}" "${INET_TCP_TARGETS[@]}" | sort -u); do w+="${w:+ or }dst host $t"; done
  printf '(icmp and (%s)) or (udp port 53 and (%s)) or (tcp and (%s) and (dst port 80 or dst port 443) and tcp[tcpflags] & (tcp-syn|tcp-ack) == tcp-syn)' "$i" "$u" "$w"
}

# inet__my_addrs DEV — this Mac's IPv4 addresses that probes leave from: the
# DHCP check's address plus DEV's own (a VPN tunnel has its own).
inet__my_addrs() {
  { fact ipv4; echo; bg_timeout 2 ifconfig "$1" 2>/dev/null | awk '$1 == "inet" {print $2}'; } \
    | awk 'NF && !s[$1]++ {printf "%s%s", (n++ ? " " : ""), $1}'
}

# inet__cap_counts FILE "ADDR…" → "ICMP_OUT ICMP_IN DNS_OUT DNS_IN TCP_OUT"
# from `tcpdump -n -q -tt` lines. OUT: echo requests to the ping targets, DNS
# questions to the DNS servers, TCP SYNs, sent FROM one of this Mac's ADDRs.
# IN counts only answers the probe that asked was still waiting for: an echo
# reply TO that address with the id/seq of a captured request, inside ping's
# 4 s (-t 4; 3.8 s from that ping's first request); a DNS answer to the same
# address and port the question left from, inside dig's 2 s (+time=2; 1.8 s).
inet__cap_counts() {
  awk -v pt="${INET_PING_TARGETS[*]}" -v dt="${INET_DNS_SERVERS[*]}" -v my="${2-}" '
    function idseq(   k) { k = ""; if (match($0, /id [0-9]+, seq [0-9]+/)) k = substr($0, RSTART, RLENGTH); return k }
    function idonly(k) { sub(/, seq.*/, "", k); return k }
    BEGIN { n = split(pt, a, " "); for (i = 1; i <= n; i++) P[a[i]] = 1
            n = split(dt, a, " "); for (i = 1; i <= n; i++) D[a[i] ".53"] = 1
            n = split(my, a, " "); for (i = 1; i <= n; i++) M[a[i]] = 1 }
    $2 == "IP" && $4 == ">" {
      t = $1 + 0; src = $3; dst = $5; sub(/:$/, "", dst)
      sip = src; sub(/\.[0-9]+$/, "", sip); dip = dst; sub(/\.[0-9]+$/, "", dip)
      if ($0 ~ / ICMP echo request/ && (dst in P) && (src in M)) {
        io++; k = src ">" dst " " idseq(); Q[k] = t
        f = src ">" dst " " idonly(idseq()); if (!(f in F)) F[f] = t
      } else if ($0 ~ / ICMP echo reply/ && (src in P) && (dst in M)) {
        k = dst ">" src " " idseq(); f = dst ">" src " " idonly(idseq())
        if ((k in Q) && t >= Q[k] && t - F[f] < 3.8 && !(k in R)) { R[k] = 1; ii++ }
      } else if ((dst in D) && (sip in M)) {
        dout++; DQ[src ">" dst] = t
      } else if ((src in D) && (dip in M)) {
        k = dst ">" src
        if ((k in DQ) && t >= DQ[k] && t - DQ[k] < 1.8 && !(k in DR)) { DR[k] = 1; din++ }
      } else if ($0 ~ / tcp / && (sip in M)) tout++
    }
    END { printf "%d %d %d %d %d\n", io, ii, dout, din, tout }' "$1" 2>/dev/null || echo "0 0 0 0 0"
}

# inet__mac_side_signs → "; "-joined plain-English signs that THIS Mac (not the
# network) has no working path out right now. Returns 0 if one is "hard" (the
# address or the default route went away, or macOS has no IPv4 network at all).
inet__mac_side_signs() {
  local phys before now nwi sigs=() hard=1
  phys=$(fact iface); [[ -n $phys ]] || phys=$(inet_wifi_dev)
  before=$(fact ipv4)
  now=$(bg_timeout 3 ipconfig getifaddr "$phys" 2>/dev/null)
  if [[ -n $before && $before != 169.254.* ]] && [[ -z $now || $now == 169.254.* ]]; then
    sigs+=("$phys lost its address $before while netfix was checking (it has ${now:-none} now)"); hard=0
  fi
  if ! bg_timeout 3 route -n get default >/dev/null 2>&1; then
    sigs+=("the routing table has no default route any more"); hard=0
  fi
  nwi=$(bg_timeout 3 scutil --nwi 2>/dev/null)
  if grep -q 'No IPv4 states found' <<<"$nwi"; then
    sigs+=("macOS itself reports no working IPv4 network (scutil --nwi: \"No IPv4 states found\")"); hard=0
  fi
  local out='' x
  for x in "${sigs[@]+"${sigs[@]}"}"; do out+="${out:+; }$x"; done
  printf '%s' "$out"
  return "$hard"
}

# ─── 400: reachability past the router ───────────────────────────────────────
inet_check_reach() {
  local d t s gw pids=() capdev capf
  d=$(inet_dir); rm -f "$d"/ping_* "$d"/dig_* "$d"/http_* "$d"/tcp_* "$d"/probe-cap*
  gw=$(inet_gateway)

  # Watch the wire while probing: on failure, did the probes leave this Mac,
  # and did answers come back that the programs never got?
  capdev=$(inet__cap_dev); capf="$d/probe-cap"
  printf '%s' "$capdev" > "$d/probe-cap.dev"
  # Returns only once tcpdump listens (≤2 s); one that didn't attach in time
  # leaves no .ready mark, and its capture is not used as evidence.
  nf_cap_start "$capf" "$capf.err" 15 -l -n -q -tt -i "$capdev" "$(inet__cap_filter)"

  # Everything in parallel; the slowest probe bounds the check (~1 s healthy).
  for t in "${INET_PING_TARGETS[@]}"; do
    bg_timeout 6 ping -n -c 10 -i 0.1 -t 4 "$t" >"$d/ping_$t" 2>&1 & pids+=($!)
  done
  if [[ -n $gw ]]; then bg_timeout 6 ping -n -c 10 -i 0.1 -t 4 "$gw" >"$d/ping_gw" 2>&1 & pids+=($!); fi
  for s in "${INET_DNS_SERVERS[@]}"; do
    bg_timeout 5 dig +time=2 +tries=1 +nocmd +noquestion +nostats @"$s" www.apple.com A \
      >"$d/dig_$s" 2>&1 & pids+=($!)
  done
  for t in "${INET_HTTP_TARGETS[@]}"; do
    bg_timeout 5 "${NF_CURL[@]}" -sS -o /dev/null --max-time 3 \
      -w '%{http_code} %{redirect_url}' "http://$t/" >"$d/http_$t" 2>/dev/null & pids+=($!)
  done
  for t in "${INET_TCP_TARGETS[@]}"; do
    { bg_timeout 4 nc -z -G 2 "$t" 443 >/dev/null 2>&1; echo $? >"$d/tcp_$t"; } & pids+=($!)
  done
  local v6; v6=$(fact ipv6_global)
  if [[ -n $v6 ]]; then bg_timeout 4 ping6 -n -c 3 -i 0.2 2606:4700:4700::1111 >"$d/ping_v6" 2>&1 & pids+=($!); fi
  wait "${pids[@]}" 2>/dev/null
  sleep 0.2; nf_cap_stop

  # ICMP
  local icmp=0 best_loss=101 best_t='' rx loss avg summary=()
  for t in "${INET_PING_TARGETS[@]}"; do
    read -r _ rx loss avg < <(inet_ping_stats "$d/ping_$t")
    (( rx > 0 )) && icmp=1
    (( loss < best_loss )) && { best_loss=$loss; best_t=$t; }
    if (( rx > 0 )); then summary+=("$t ${loss}% lost ${avg} ms"); else summary+=("$t no reply"); fi
  done
  fact_set inet_icmp "$icmp"
  printf '%s' "$best_t" >"$d/best_target"
  if (( icmp )); then
    s=$(printf '%s; ' "${summary[@]}")
    ok "ping past the router works (${s%; })"
  else
    warn "no reply to ping from 1.1.1.1, 8.8.8.8 or 9.9.9.9 (some networks block ping, so not proof on its own)"
  fi

  # Raw DNS straight to public servers (bypasses AdGuard and the router's DNS)
  # Only a real answer (NOERROR with an address) proves the internet; a
  # SERVFAIL/REFUSED can come from a router that hijacks port 53 while its own
  # uplink is dead, so that only counts as "something answered on :53".
  local rawdns=0 dns53=0 rawip='' st ans badst=''
  for s in "${INET_DNS_SERVERS[@]}"; do
    st=$(grep -o 'status: [A-Z]*' "$d/dig_$s" 2>/dev/null | head -1); st=${st#status: }
    ans=$(awk '$4 == "A" && $5 ~ /^[0-9.]+$/ {print $5}' "$d/dig_$s" 2>/dev/null | head -1)
    [[ -n $st ]] && dns53=1
    if [[ $st == NOERROR && -n $ans ]]; then
      rawdns=1; [[ -n $rawip ]] || rawip=$ans
    elif [[ -n $st ]]; then
      badst=$st
    fi
    note "dig @$s www.apple.com → ${st:-no answer}${ans:+ ($ans)}"
  done
  fact_set inet_raw_dns "$rawdns"
  fact_set inet_dns53 "$dns53"
  fact_set raw_dns_ip "$rawip"
  if (( rawdns )); then
    ok "public DNS servers answer when asked directly (www.apple.com → $rawip)"
  elif (( dns53 )); then
    warn "asked directly, 1.1.1.1/8.8.8.8 came back with ${badst:-an empty answer} and no address — something on this network answers DNS in their place, so that proves nothing about the internet"
  else
    warn "public DNS servers (1.1.1.1, 8.8.8.8) didn't answer when asked directly (some networks block outside DNS; the Mac's own DNS is checked later)"
  fi

  # Plain HTTP to a known IP (no DNS needed; goes through AdGuard's proxy).
  # A redirect to the router or another private address is the router's own
  # page (e.g. "internet down"), not the internet.
  local http=0 code redir='' rpage='' lpage='' host gw_ip
  gw_ip=$(inet_gateway)
  for t in "${INET_HTTP_TARGETS[@]}"; do
    code='' s=''
    # curl's -w output has no trailing newline, so read "fails" yet still assigns.
    [[ -f $d/http_$t ]] && read -r code s <"$d/http_$t"
    code=${code:-000}
    note "http://$t/ → HTTP ${code}${s:+ → $s}"
    [[ $code == 000 ]] && continue
    host=$(inet_url_host "${s:-}")
    if [[ -n $host && $host == "$gw_ip" ]]; then
      [[ -n $rpage ]] || rpage=$(inet_portal_url "$s")      # the router's own page
      continue
    fi
    if [[ -n $host ]] && inet_is_private_ip "$host"; then
      [[ -n $lpage ]] || lpage=$(inet_portal_url "$s")      # a local (portal?) server
      [[ -n $redir ]] || redir=$s
      continue
    fi
    http=1; [[ -n $redir ]] || redir=${s:-}
  done
  printf '%s' "$redir" >"$d/http_redirect"
  fact_set inet_http "$http"
  fact_set inet_router_page "$rpage"
  if (( http )); then ok "a plain web request to 1.1.1.1 got an answer (no DNS involved)"
  elif [[ -n $rpage$lpage ]]; then warn "a plain web request to 1.1.1.1 was answered by a page on this network (${rpage:-$lpage}), not by the internet"
  else warn "a plain web request to 1.1.1.1 got no answer"; fi

  # TCP connect to a known IP (evidence only: AdGuard's proxy accepts locally)
  local tcp=0
  for t in "${INET_TCP_TARGETS[@]}"; do [[ $(cat "$d/tcp_$t" 2>/dev/null) == 0 ]] && tcp=1; done
  fact_set inet_tcp "$tcp"
  note "TCP connect to 1.1.1.1/8.8.8.8 port 443: $( ((tcp)) && echo works || echo fails) (passes through AdGuard's proxy, so this is a hint, not proof)"

  local v6ok=0
  if [[ -f $d/ping_v6 ]]; then
    read -r _ rx loss avg < <(inet_ping_stats "$d/ping_v6")
    (( rx > 0 )) && v6ok=1
    note "IPv6 ping to 2606:4700:4700::1111: $( ((v6ok)) && echo "works (${avg} ms)" || echo fails)"
  fi
  fact_set inet_ipv6 "$v6ok"

  (( icmp || rawdns || http )) && return 0

  # Nothing answered. A sign-in page explains that best, so look for one first
  # (but a redirect to the router itself is the router's own status page).
  if inet_captive_probe && [[ $(inet_url_host "$INET_PORTAL_URL") != "$gw_ip" ]]; then
    fact_set captive 1; fact_set captive_url "$INET_PORTAL_URL"
    bad "this network wants you to sign in first ($INET_PORTAL_HOW)"
    verdict NET_CAPTIVE_PORTAL "This network has a sign-in page (captive portal) and blocks the internet until you log in: $INET_PORTAL_HOW. Nothing is wrong with the Mac."
    return 1
  fi
  [[ -n $INET_PORTAL_URL && -z $rpage ]] && { rpage=$INET_PORTAL_URL; fact_set inet_router_page "$rpage"; }
  if (( v6ok )); then
    warn "nothing past the router answers over IPv4, but IPv6 works — later checks decide whether apps get through"
    return 0
  fi
  # Networks that only allow the web through a proxy (set in System Settings)
  # block every direct probe; 60-intercept's proxy check and 70-http decide.
  if bg_timeout 5 scutil --proxy 2>/dev/null | grep -Eq '(HTTPEnable|HTTPSEnable|ProxyAutoConfigEnable|SOCKSEnable) : 1'; then
    warn "nothing answers directly, but a web proxy is configured for this network — whether the internet works through it is checked later"
    return 0
  fi

  # Before blaming the router's uplink: did the probes leave this Mac at all,
  # and did answers come back that the programs never got? (10 Dec 2026.)
  local cap_ok=0 io=0 ii=0 dout=0 din=0 tout=0 sent=0 signs hard=1 dev wire=''
  dev=$(cat "$d/probe-cap.dev" 2>/dev/null)
  if nf_cap_ok "$capf.err"; then
    cap_ok=1
    read -r io ii dout din tout < <(inet__cap_counts "$capf" "$(inet__my_addrs "$dev")")
    sent=$(( io + dout + tout ))
    note "probe capture on $dev: $io ping(s) out, $ii answered in time; $dout DNS question(s) out, $din answered in time; $tout TCP connection attempt(s) out"
  else
    note "couldn't watch the probes on the wire (tcpdump wasn't listening in time: $(head -c 120 "$capf.err" 2>/dev/null | tr '\n' ' '))"
  fi
  signs=$(inet__mac_side_signs); hard=$?
  # (30-route's MAC_INBOUND_DROPPED stops the diagnosis before this check runs.)
  if (( cap_ok && (ii > 0 || (din > 0 && ! dns53)) )); then
    fact_set inbound_dropped 1
    if (( ii > 0 )); then wire="$ii ping repl$( ((ii == 1)) && echo y || echo ies) from the internet"; fi
    if (( din > 0 && ! dns53 )); then wire+="${wire:+ and }$din DNS answer(s) from ${INET_DNS_SERVERS[*]}"; fi
    bad "answers came back to this Mac ($wire on $dev, in time), but the programs that asked never got them"
    wire="$wire reached this Mac's $dev during netfix's probes (packet capture), while ping and dig were still waiting for them, yet they reported no answer at all"
    if declare -F route_why_inbound >/dev/null; then
      verdict MAC_INBOUND_DROPPED "$(route_why_inbound "$wire")"
    else
      verdict MAC_INBOUND_DROPPED "Incoming packets are being lost inside this Mac: $wire. The router and the internet provider are fine."
    fi
    return 1
  fi
  # The probes demonstrably left and THEN the way out went away (the access
  # point dropped this Mac, a cable came out, the lease went): that is not a
  # Mac that can't send, so never MAC_PROBES_NOT_SENT.
  local lost=0 phys
  if (( hard == 0 && cap_ok && sent > 0 )); then
    lost=1
    phys=$(fact iface); [[ -n $phys ]] || phys=$(inet_wifi_dev)
    if [[ $(bg_timeout 2 ifconfig "$phys" 2>/dev/null | awk '$1 == "status:" {print $2; exit}') == inactive ]]; then
      bad "the $phys link went down while netfix was checking${signs:+ ($signs)}"
      if [[ $phys == "$(inet_wifi_dev)" ]]; then
        verdict LINK_NOT_ASSOCIATED "Wi-Fi dropped its connection while netfix was checking: netfix watched $sent of its requests leave this Mac on $dev, then $phys went inactive${signs:+ ($signs)}. The access point or router dropped this Mac (or the signal went), so nothing above Wi-Fi can work until it joins a network again. Run netfix again once it has."
      else
        verdict NET_NO_INTERNET "The $phys link went down while netfix was checking: netfix watched $sent of its requests leave this Mac on $dev, then $phys went inactive${signs:+ ($signs)}. The cable, the adapter or the device at the other end dropped the link; this Mac was sending fine until then. Check the cable and adapter, then run netfix again."
      fi
      return 1
    fi
  fi
  if (( cap_ok && sent == 0 )) || (( hard == 0 && ! lost )); then
    local how
    if (( cap_ok && sent == 0 )); then
      how="netfix's internet probes never left this Mac: the packet capture on $dev shows not one of its pings, DNS questions or connection attempts going out"
      bad "the probes never left this Mac: not one ping, DNS question or connection attempt to the internet went out on $dev"
    else
      how="this Mac's own network setup fell apart while netfix was checking"
      bad "this Mac lost its way out while netfix was checking${signs:+ ($signs)}"
    fi
    verdict MAC_PROBES_NOT_SENT "${how}${signs:+; also, ${signs}}. So this is not the router or the internet provider — this Mac isn't sending internet traffic out: it has no usable address or default route right now, or a network filter on the Mac (AdGuard, Cisco Secure Client) swallows the traffic. On 10 Dec 2026 this was the Mac repeatedly losing its address because it ignored the router's DHCP answers; only a reboot cured it. Running netfix again shortly usually shows the DHCP side directly."
    return 1
  fi

  # Where does it stop? A short traceroute (failure path only).
  local tr last_hop='' last_n=0 where=''
  tr=$(bg_timeout 8 traceroute -n -m "$INET_TRACE_HOPS" -w 1 -q 1 1.1.1.1 2>/dev/null)
  printf '%s\n' "$tr" >"$d/traceroute"
  read -r last_n last_hop < <(awk '$1 ~ /^[0-9]+$/ && $2 != "*" {n = $1; h = $2} END {print n + 0, h}' <<<"$tr")
  if [[ $last_hop == 1.1.1.1 ]]; then
    where=" A traceroute does reach 1.1.1.1, so packets get out but replies to ping, DNS and web requests don't come back — this network filters them."
  elif (( last_n >= INET_TRACE_HOPS )); then
    where=" A traceroute still gets answers $last_n hops out (from $last_hop), so packets do leave the router; the trouble is further out."
  elif (( last_n >= 2 )); then
    where=" A traceroute gets answers up to $last_n hops out (last: $last_hop), then nothing."
  elif (( last_n == 1 )); then
    where=" A traceroute gets an answer from the router only; nothing beyond it."
  fi
  local vpn=''; [[ $(fact vpn_default) == 1 ]] && vpn=" All traffic goes through a VPN right now, so the VPN tunnel itself may be what's dead."
  local page=''; [[ -n $rpage ]] && page=" Web requests get the router's own page instead ($rpage) — routers show that when their internet connection is down."
  # Only proof that the requests left and nothing came back clears the Mac.
  local proof=''
  if (( lost )); then
    proof=" netfix watched $sent of its requests leave this Mac on $dev, but then, while it was still checking, ${signs}. So the Mac isn't cleared: run netfix again in a minute — its DHCP check shows whether the router or this Mac lost the address."
  elif (( cap_ok )) && [[ -n $tr ]] && (( last_n == 0 )); then
    proof=" netfix watched $sent of its requests leave this Mac on $dev and no answer come back — but a traceroute got no answer even from the router, which answered moments earlier, so this Mac losing incoming packets isn't ruled out."
  elif (( cap_ok && tout == 0 )); then
    proof=" netfix watched $sent of its pings and DNS questions leave this Mac on $dev and no answer come back, but its web/TCP connection attempts never left this Mac (not one TCP SYN on the wire), so a filter on this Mac (AdGuard's proxy, Cisco Secure Client) may be holding them; the Mac itself isn't cleared."
  elif (( cap_ok )); then
    proof=" netfix watched $sent of its requests leave this Mac on $dev and not one answer come back in time, so nothing on the Mac itself is broken."
  else
    proof=" (netfix couldn't watch the wire this time, so it can't rule out this Mac losing the answers.)"
  fi
  bad "nothing past the router answers: no ping, no outside DNS, no plain web request"
  if inet_is_hotspot; then
    verdict NET_NO_INTERNET "The Mac is connected to the iPhone hotspot, but nothing past the phone answers (ping, outside DNS and a direct web request all failed): the phone's cellular data isn't working.${where}${vpn}${proof}"
  else
    local who="This network's router" net; net=$(fact ssid)
    inet_is_home && who="Your home router"
    verdict NET_NO_INTERNET "${who}${net:+ ($net)} answers, but nothing past it does (ping, outside DNS and a direct web request all failed): its internet connection — the modem or the internet provider — is down (or, with a mesh system, the node this Mac is joined to lost its link).${page}${where}${vpn}${proof}"
  fi
  return 1
}

# ─── 405: captive portal ─────────────────────────────────────────────────────
inet_check_captive() {
  inet_captive_probe; local rc=$?
  case $rc in
    0)
      fact_set captive 1; fact_set captive_url "$INET_PORTAL_URL"
      bad "this network wants you to sign in ($INET_PORTAL_HOW)"
      verdict NET_CAPTIVE_PORTAL "This network has a sign-in page (captive portal) and holds back the internet until you log in: $INET_PORTAL_HOW. Nothing is wrong with the Mac."
      return 1 ;;
    1) fact_set captive 0; ok "no sign-in page in the way (Apple's captive-portal test page came back intact)"; return 0 ;;
    *)
      fact_set captive 0
      warn "couldn't fetch Apple's captive-portal test page ($(head -c 120 "$(inet_dir)/captive.err" 2>/dev/null | tr '\n' ' ')) — the Mac's DNS and app path are checked later"
      return 0 ;;
  esac
}

# ─── 410: packet loss / latency ──────────────────────────────────────────────
inet_check_loss() {
  local d grx=0 gloss=0 gavg=- irx=0 iloss=0 iavg=- best
  d=$(inet_dir)
  [[ -f $d/ping_gw || -f $d/best_target ]] || return 2
  [[ -f $d/ping_gw ]] && read -r _ grx gloss gavg < <(inet_ping_stats "$d/ping_gw")
  best=$(cat "$d/best_target" 2>/dev/null)
  [[ -n $best && $(fact inet_icmp) == 1 ]] && read -r _ irx iloss iavg < <(inet_ping_stats "$d/ping_$best")

  local gw_ok=$(( grx > 0 )) in_ok=$(( irx > 0 ))
  (( gw_ok || in_ok )) || { note "no ping replies to judge packet loss by"; return 2; }

  local gw_bad=0 in_bad=0 gw_warn=0 in_warn=0
  if (( in_ok )); then
    (( iloss > INET_LOSS_FAIL )) || inet_gt "$iavg" "$INET_RTT_FAIL" && in_bad=1
    (( iloss >= INET_LOSS_WARN )) || inet_gt "$iavg" "$INET_RTT_WARN" && in_warn=1
  fi
  if (( gw_ok )); then
    (( gloss > INET_LOSS_FAIL )) || inet_gt "$gavg" "$INET_RTT_FAIL" && gw_bad=1
    (( gloss >= INET_LOSS_WARN )) || inet_gt "$gavg" 100 && gw_warn=1
    # Routers police ping addressed to themselves. If pings THROUGH the same
    # hop are fine, the router's own replies are just rate-limited.
    if (( gw_bad && in_ok && ! in_bad )); then
      gw_bad=0
      warn "router: ${gloss}% of pings to it lost, ${gavg} ms — but pings through it to the internet are fine, so the router just rate-limits ping to itself"
    elif (( gw_bad )); then bad "router: ${gloss}% of pings lost, ${gavg} ms average"
    elif (( gw_warn )); then warn "router: ${gloss}% of pings lost, ${gavg} ms average (the Wi-Fi side is a bit rough)"
    else ok "router: ${gloss}% loss, ${gavg} ms"; fi
  else
    note "the router doesn't answer ping (it may just ignore ping); judging the internet side only"
  fi
  if (( in_ok )); then
    if (( in_bad )); then bad "internet ($best): ${iloss}% of pings lost, ${iavg} ms average"
    elif (( in_warn )); then warn "internet ($best): ${iloss}% of pings lost, ${iavg} ms average"
    else ok "internet ($best): ${iloss}% loss, ${iavg} ms"; fi
  fi

  if (( gw_bad )); then
    fact_set inet_loss_side local
    local how="Wi-Fi" dev="the router"
    inet_on_wifi || how="local network"
    inet_is_hotspot && dev="the iPhone hotspot"
    verdict NET_PACKET_LOSS "The connection between this Mac and ${dev} is very lossy or slow (${gloss}% of pings lost, ${gavg} ms average). The problem is on the ${how} side — signal, interference, or ${dev} itself — not the internet provider."
    return 1
  fi
  if (( in_bad )); then
    fact_set inet_loss_side internet
    local where="the router's internet connection (modem or provider)"
    inet_is_hotspot && where="the phone's cellular connection"
    local gwpart="The link to the router is fine (${gloss}% loss, ${gavg} ms), but past it"
    (( gw_ok )) || gwpart="Past the router"
    verdict NET_PACKET_LOSS "${gwpart} the connection is very lossy or slow (${iloss}% of pings to ${best} lost, ${iavg} ms average): the trouble is ${where}, not this Mac or its Wi-Fi."
    return 1
  fi
  fact_set inet_loss_side none
  return 0
}

# ─── 480: clock ──────────────────────────────────────────────────────────────
# inet_clock_offset → prints "OFFSET_SECS SOURCE" (offset = correct − Mac; + = Mac behind)
inet_clock_offset() {
  local d off ip
  d=$(inet_dir)
  bg_timeout 6 sntp -t 2 time.apple.com >"$d/sntp" 2>&1
  off=$(grep -Em1 '^[+-]?[0-9]+(\.[0-9]+)? \+/-' "$d/sntp" | awk '{print $1}')
  if [[ -n $off ]]; then
    ip=$(grep -Em1 '^[+-]?[0-9]' "$d/sntp" | awk '{print $NF}')
    fact_set inet_ntp_ip "$ip"; printf '%s time.apple.com\n' "$off"; return 0
  fi
  # time.apple.com didn't resolve through the Mac's DNS (a skewed clock breaks
  # AdGuard's encrypted DNS): resolve it directly and ask by address.
  ip=$(bg_timeout 4 dig +short +time=2 +tries=1 @1.1.1.1 time.apple.com A 2>/dev/null \
    | grep -Em1 '^[0-9]+(\.[0-9]+){3}$')
  if [[ -n $ip ]]; then
    bg_timeout 6 sntp -t 2 "$ip" >>"$d/sntp" 2>&1
    off=$(grep -E '^[+-]?[0-9]+(\.[0-9]+)? \+/-' "$d/sntp" | head -1 | awk '{print $1}')
    [[ -n $off ]] && { fact_set inet_ntp_ip "$ip"; printf '%s time.apple.com (%s)\n' "$off" "$ip"; return 0; }
  fi
  # NTP blocked: the Date header of an HTTP answer (±1 s is plenty here). Ask
  # for a fresh copy, and add Age in case a cache answered anyway.
  local hdrs dt age srv now
  hdrs=$(bg_timeout 5 "${NF_CURL[@]}" -sSI --max-time 3 -H 'Cache-Control: no-cache' \
    http://1.1.1.1/ 2>/dev/null | tr -d '\r')
  dt=$(awk 'tolower($1) == "date:" {$1 = ""; sub(/^ /, ""); print; exit}' <<<"$hdrs")
  age=$(awk 'tolower($1) == "age:" {print $2 + 0; exit}' <<<"$hdrs")
  [[ -n $dt ]] || return 1
  srv=$(date -j -u -f '%a, %d %b %Y %H:%M:%S GMT' "$dt" +%s 2>/dev/null) || return 1
  now=$(date -u +%s)
  printf "%s 1.1.1.1's web server clock\n" $(( srv + ${age:-0} - now ))
}

inet_check_clock() {
  [[ $(fact inet_icmp) == 1 || $(fact inet_raw_dns) == 1 || $(fact inet_http) == 1 ]] || return 2
  local off src
  read -r off src < <(inet_clock_offset) || true
  if [[ -z ${off:-} ]]; then
    warn "couldn't compare the clock with time.apple.com (time service unreachable)"
    return 0
  fi
  fact_set clock_offset "$off"
  local abs dir
  abs=$(awk -v o="$off" 'BEGIN { printf "%.0f", (o < 0 ? -o : o) }')
  dir=$(awk -v o="$off" 'BEGIN { print (o > 0 ? "behind" : "ahead of") }')
  if (( abs > INET_SKEW_FAIL )); then
    bad "the Mac's clock is $(inet_human "$abs") $dir the real time ($src)"
    verdict NET_CLOCK_SKEW "The Mac's clock is $(inet_human "$abs") $dir the real time (checked against $src). Secure websites check their certificates against the Mac's clock, so a clock this far off makes HTTPS connections fail with 'certificate not valid' errors, and sign-in codes stop working, even though the network itself is fine."
    return 1
  fi
  if (( abs > INET_SKEW_WARN )); then
    warn "the Mac's clock is $(inet_human "$abs") $dir the real time ($src) — it isn't syncing; two-factor codes and some logins may fail"
  elif (( abs >= 1 )); then ok "the clock is right (off by $(inet_human "$abs") from $src)"
  else ok "the clock is right (within a second of $src)"; fi
  return 0
}

# ─── fixes ───────────────────────────────────────────────────────────────────
inet_captive_cleared() { inet_captive_probe; [[ $? == 1 ]]; }

inet_fix_captive_open() {
  local url opened=0; url=$(fact captive_url)
  inet_url_ok "$url" || url=$INET_CAPTIVE_URL      # never hand `open` anything else
  change "open the network's sign-in page in your browser" open "$url" && opened=1
  if (( NETFIX_DRYRUN )) || ! is_tty; then
    (( opened )) || tell "Open $url in your browser."
    tell "Sign in on the network's page (accept the terms or log in), then run netfix again."
    return 3
  fi
  info "  ${_Y}→${_N} sign in on the page that just opened (accept the terms or log in); waiting up to 3 minutes…"
  local end=$(( SECONDS + 180 ))
  while (( SECONDS < end )); do
    inet_captive_cleared && { ok "signed in — the sign-in page is out of the way"; return 0; }
    sleep 3
  done
  (( opened )) || tell "Open $url in your browser."
  tell "Sign in on the network's page (accept the terms or log in), then run netfix again."
  return 3
}

inet_fix_captive_help() {
  tell "If the sign-in page won't load: turn off Tailscale and the Cisco VPN, and iCloud Private Relay for this network (System Settings → Wi-Fi → (i) → Limit IP Address Tracking off), then open http://neverssl.com in Safari to make the page appear."
  return 3
}

# inet_rejoin_covered — another module already registered a Wi-Fi rejoin for
# NET_NO_INTERNET, so ours would only repeat it.
inet_rejoin_covered() {
  local c f
  for c in "${_FIXES[@]+"${_FIXES[@]}"}"; do
    IFS=$'\t' read -r c _ f _ <<<"$c"
    [[ $c == "$1" && $f != inet_* && $f =~ (rejoin|reassoc|wifi_cycle|wifi_toggle|wifi_restart) ]] && return 0
  done
  return 1
}

# inet_rejoin_wifi — off, then on. Once Wi-Fi is off it never returns 1: the
# ladder must not carry on with Wi-Fi left off.
inet_rejoin_wifi() {
  local dev; dev=$(inet_wifi_dev)
  change "turn Wi-Fi off" networksetup -setairportpower "$dev" off || return 1
  (( NETFIX_DRYRUN )) || sleep 2
  if ! change "turn Wi-Fi back on (rejoins the network, possibly a closer mesh node)" \
      networksetup -setairportpower "$dev" on; then
    sleep 2
    if ! change "turn Wi-Fi back on (second try)" networksetup -setairportpower "$dev" on; then
      bad "couldn't turn Wi-Fi back on"
      tell "Turn Wi-Fi back on: menu bar → Wi-Fi (or System Settings → Wi-Fi), then run netfix again."
      return 3
    fi
  fi
  (( NETFIX_DRYRUN )) && return 0
  info "  ${_D}waiting for Wi-Fi to rejoin and get an address…${_N}"
  wait_until 30 bg_timeout 3 ipconfig getifaddr "$dev" >/dev/null
  sleep 2
  return 0
}

inet_fix_rejoin() {
  inet_on_wifi || return 1
  inet_rejoin_covered NET_NO_INTERNET && { note "a Wi-Fi rejoin is already in the ladder"; return 1; }
  inet_rejoin_wifi
}

inet_fix_upstream() {
  if inet_is_hotspot; then
    tell "On the iPhone: check it has cellular signal and that Settings → Cellular → Cellular Data is on; toggle Airplane Mode on and off, then reconnect the Mac to the hotspot."
    tell "If cellular stays dead, join a Wi-Fi network instead (home Wi-Fi if it works)."
    return 3
  fi
  local rpage; rpage=$(fact inet_router_page)
  [[ -n $rpage ]] && tell "Open $rpage in your browser: it's the router's own page and may say why it's offline (or ask you to sign in)."
  if inet_is_home; then
    tell "Check your internet provider's outage page or app from your phone (on cellular) — if there's an outage, nothing at home will fix it."
    tell "Power-cycle in order: unplug the modem AND the router, wait 30 s, plug in the modem first and wait until its online light is steady (~2 min), then plug in the router and give it ~2 min."
    tell "Meanwhile, switch the Mac to the iPhone hotspot if you need to be online now."
  else
    tell "This network's router/modem has no internet past it. If it's your own network, power-cycle the modem first, then the router, and check the provider's outage page; if it's someone else's (campus, hotel, café), try another of its networks or tell whoever runs it."
    tell "To get online now, switch the Mac to the iPhone hotspot."
  fi
  return 3
}

inet_fix_loss_rejoin() {
  [[ $(fact inet_loss_side) == local ]] || return 1
  inet_on_wifi || return 1
  inet_rejoin_covered NET_PACKET_LOSS && return 1
  inet_rejoin_wifi
}

inet_fix_loss_help() {
  case $(fact inet_loss_side) in
    local)
      tell "The Wi-Fi link to the router is bad: move closer to the router or a mesh node, away from microwaves/thick walls; if it stays bad, restart the router."
      ;;
    *)
      if inet_is_hotspot; then
        tell "The phone's cellular link is lossy: move somewhere with better signal (window, outside), or toggle Airplane Mode on the phone."
      else
        tell "The loss is past the router (modem or provider): power-cycle the modem, then the router; if it persists, check the provider's outage page — nothing on this Mac will help."
      fi ;;
  esac
  return 3
}

inet_fix_clock() {
  local srv auto="System Settings → General → Date & Time → 'Set time and date automatically' (source: time.apple.com)"
  srv=$(fact inet_ntp_ip); srv=${srv:-time.apple.com}
  if need_sudo "set the clock from Apple's time server" \
     && change "set the clock from Apple's time server ($srv)" sudo sntp -sS "$srv"; then
    info "  ${_D}so it doesn't drift again, make sure $auto is on${_N}"
    return 0
  fi
  tell "Set the clock: turn on $auto, or turn it off and on again to force a sync."
  return 3
}

# ─── evidence ────────────────────────────────────────────────────────────────
inet_ev_ping() {
  local d gw t pids=()
  d="$(inet_dir)/ev"; mkdir -p "$d"
  gw=$(inet_gateway)
  for t in ${gw:+"$gw"} "${INET_PING_TARGETS[@]}"; do
    bg_timeout 6 ping -n -c 5 -i 0.2 -t 4 "$t" >"$d/$t" 2>&1 & pids+=($!)
  done
  wait "${pids[@]}" 2>/dev/null
  for t in ${gw:+"$gw"} "${INET_PING_TARGETS[@]}"; do
    echo "# ping $t"; grep -E 'transmitted|round-trip' "$d/$t" || echo "(no summary)"
  done
}

inet_ev_dns() {
  local s
  for s in "${INET_DNS_SERVERS[@]}"; do
    echo "# dig @$s www.apple.com A (bypasses AdGuard)"
    bg_timeout 5 dig +time=2 +tries=1 +nocmd +noquestion +nostats @"$s" www.apple.com A 2>&1
  done
}

inet_ev_trace() { bg_timeout 10 traceroute -n -m 10 -w 1 -q 1 1.1.1.1 2>&1; }

inet_ev_sntp() { bg_timeout 8 sntp -t 2 time.apple.com 2>&1 | head -4; date -u '+Mac clock (UTC): %Y-%m-%d %H:%M:%S'; }

inet_ev_captive() {
  bg_timeout 8 "${NF_CURL[@]}" -sS -i --max-time 5 "$INET_CAPTIVE_URL" 2>&1 | head -40 | tr -d '\r'
}

inet_ev_probe_cap() {
  local d; d=$(inet_dir)
  if ! nf_cap_ok "$d/probe-cap.err"; then
    echo "(no usable capture: tcpdump wasn't listening in time. $(head -c 200 "$d/probe-cap.err" 2>/dev/null | tr '\n' ' '))"; return 0
  fi
  local dev; dev=$(cat "$d/probe-cap.dev" 2>/dev/null)
  echo "# on $dev: pings out, replies in time, DNS out, DNS answers in time, TCP SYNs out = $(inet__cap_counts "$d/probe-cap" "$(inet__my_addrs "$dev")")"
  head -80 "$d/probe-cap"
}

# ─── registration ────────────────────────────────────────────────────────────
register_check 400 internet   inet_check_reach   "reachability past the router: ping, direct DNS, plain HTTP to a known IP"
register_check 405 captive    inet_check_captive "captive portal (Apple's hotspot-detect page)"
register_check 410 loss       inet_check_loss    "packet loss and latency, router side vs internet side"
register_check 480 clock      inet_check_clock   "clock vs time.apple.com (a wrong clock breaks HTTPS)"

register_fix NET_CAPTIVE_PORTAL 10 inet_fix_captive_open "open the network's sign-in page and wait for you to log in"
register_fix NET_CAPTIVE_PORTAL 30 inet_fix_captive_help "how to get a stuck sign-in page to appear"
register_fix NET_NO_INTERNET    15 inet_fix_rejoin       "rejoin Wi-Fi (clears a stale link to a mesh node)"
register_fix NET_NO_INTERNET    50 inet_fix_upstream     "steps for a dead modem/provider or a hotspot without cellular data"
register_fix NET_PACKET_LOSS    20 inet_fix_loss_rejoin  "rejoin Wi-Fi when the loss is on the Wi-Fi side"
register_fix NET_PACKET_LOSS    50 inet_fix_loss_help    "what to do about loss on the Wi-Fi side vs the provider side"
register_fix NET_CLOCK_SKEW     10 inet_fix_clock        "set the clock from time.apple.com (admin, Touch ID)"

register_evidence 400 inet_ev_ping    "ping: router and anycast IPs"
register_evidence 401 inet_ev_dns     "raw DNS to 1.1.1.1 / 8.8.8.8"
register_evidence 402 inet_ev_trace   "traceroute -n -m 10 1.1.1.1"
register_evidence 403 inet_ev_sntp    "clock vs time.apple.com (sntp)"
register_evidence 404 inet_ev_captive "captive-portal probe (raw response)"
register_evidence 405 inet_ev_probe_cap "internet probes on the wire (did they leave the Mac, did answers come back?)"
