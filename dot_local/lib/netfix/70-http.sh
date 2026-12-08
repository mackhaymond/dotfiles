# shellcheck shell=bash
# netfix/70-http.sh — can apps actually load things? (end-to-end HTTPS)
#
# The top layer and the classifier of last resort. Fetches a few small HTTPS
# pages the way apps do (system resolver + whatever AdGuard / Cisco put in the
# path), and when that fails, takes the path apart with bypass experiments:
#   * --resolve with an IP learned via dig @1.1.1.1   → is it the name lookup?
#   * curl -4 vs -6                                    → is it broken IPv6?
#   * plain HTTP vs HTTPS, curl's exit code, -k        → is it TLS / certificates?
#   * symptomsd "TCP metrics" lines                    → is TCP moving at all?
# Verdicts: HTTP_APP_PATH HTTP_TLS HTTP_IPV6_PATH HTTP_ENV_PROXY HTTP_SLOW
# (plus DNS_LOCAL_PATH when only a DNS-bypassed fetch works).
#
# The probes ignore http_proxy & co. (--noproxy '*'), ~/.curlrc (-q) and the
# SSL_CERT_FILE / CURL_CA_BUNDLE style overrides (env -u), because apps read
# none of them; the environment proxies get their own check (720).
# System proxies (System Settings → Network → Proxies) belong to 60-intercept.

HTTP_ENDPOINTS=(
  "apple|https://www.apple.com/library/test/success.html"
  "google|https://www.google.com/generate_204"
  "cloudflare|https://www.cloudflare.com/cdn-cgi/trace"
)
HTTP_PLAIN_URL=http://captive.apple.com/hotspot-detect.html
HTTP_SLOW_WARN=5      # seconds: fastest working fetch slower than this → warn
HTTP_SLOW_BAD=10      # seconds: … slower than this → HTTP_SLOW verdict
HTTP_SKEW_MAX=300     # seconds of clock error that breaks certificates
HTTP_ENV_VARS=(https_proxy HTTPS_PROXY http_proxy HTTP_PROXY all_proxy ALL_PROXY)
HTTP_DIR=''           # this round's probe results: $RUN_DIR/http/<n>/TAG.{w,err,rc}
HTTP_ROUND=0
declare -gA HTTP_PIDS=()

# ─── probe plumbing ──────────────────────────────────────────────────────────
http_new_round() {
  (( HTTP_ROUND++ ))
  HTTP_DIR=$RUN_DIR/http/$HTTP_ROUND
  mkdir -p "$HTTP_DIR"
  HTTP_PIDS=()
}

# HTTP_CURL — curl without the caller's CA/backend overrides, which would
# otherwise make every HTTPS probe fail (rc 77) for reasons apps never see.
# An array, not a function: under bg_timeout a function would run in an extra
# subshell, leaving curl a grandchild that http_wait's `pkill -P` can't reach.
HTTP_CURL=(env -u SSL_CERT_FILE -u SSL_CERT_DIR -u CURL_CA_BUNDLE -u CURL_SSL_BACKEND curl -q)

# http_probe [-p NOPROXY] TAG OUT URL [extra curl args…] — start one bounded
# curl in the background. Writes TAG.w (code dns connect tls total ip),
# TAG.err, TAG.rc. NOPROXY defaults to '*' (ignore proxy variables, as apps
# do); the env-proxy probes pass '' so their -x is honoured. Extra args come
# last so they can override -m / --connect-timeout.
http_probe() {
  local np='*'
  [[ $1 == -p ]] && { np=$2; shift 2; }
  local tag=$1 out=$2 url=$3; shift 3
  (
    bg_timeout 14 "${HTTP_CURL[@]}" -sS -o "$out" --noproxy "$np" --connect-timeout 6 -m 12 \
      -w '%{http_code} %{time_namelookup} %{time_connect} %{time_appconnect} %{time_total} %{remote_ip}' \
      "$@" "$url" > "$HTTP_DIR/$tag.w" 2> "$HTTP_DIR/$tag.err"
    printf '%s' "$?" > "$HTTP_DIR/$tag.rc.tmp" 2>/dev/null \
      && mv -f "$HTTP_DIR/$tag.rc.tmp" "$HTTP_DIR/$tag.rc" 2>/dev/null
  ) 2>/dev/null &
  HTTP_PIDS[$tag]=$!
  printf '%s\n' "$url" > "$HTTP_DIR/$tag.url"
}

# http_mains [CURL ARGS…] — start the three endpoint probes; prints their tags.
http_mains() {
  local e
  for e in "${HTTP_ENDPOINTS[@]}"; do http_probe "${e%%|*}" /dev/null "${e#*|}" "$@"; done
}
http_main_tags() { local e; for e in "${HTTP_ENDPOINTS[@]}"; do printf '%s ' "${e%%|*}"; done; }

http_done() { [[ -f $HTTP_DIR/$1.rc ]]; }
http_rc()   { [[ -f $HTTP_DIR/$1.rc ]] && cat "$HTTP_DIR/$1.rc"; return 0; }
# http_f TAG N — field N of TAG.w: 1 code 2 dns 3 connect 4 tls 5 total 6 ip
http_f()    { [[ -f $HTTP_DIR/$1.w ]] && awk -v n="$2" '{print $n}' "$HTTP_DIR/$1.w"; return 0; }
http_err()  { [[ -f $HTTP_DIR/$1.err ]] && grep -m1 '^curl: ([0-9]*)' "$HTTP_DIR/$1.err" | sed 's/^curl: ([0-9]*) //'; return 0; }
http_ok() {
  [[ $(http_rc "$1") == 0 ]] || return 1
  local c; c=$(http_f "$1" 1); [[ $c == [23]?? ]]
}
http_gt()  { awk -v a="${1:-0}" -v b="${2:-0}" 'BEGIN{exit !(a+0 > b+0)}'; }
http_sec() { printf '%.2f' "${1:-0}" 2>/dev/null || printf '%s' "$1"; }
http_host() { local u=${1#*://}; printf '%s' "${u%%/*}"; }

# http_wait GRACE "EARLY TAGS" "MUST TAGS" — return when every tag is done, or,
# once an EARLY tag succeeded and every MUST tag is done, after GRACE tenths of
# a second more. Tags still running then are stopped and marked rc=cut.
http_wait() {
  local grace=$1 early=$2 must=$3 t i okat=-1 all mustdone
  for (( i = 0; i < 160; i++ )); do
    all=1 mustdone=1
    for t in $early $must; do http_done "$t" || all=0; done
    for t in $must; do http_done "$t" || mustdone=0; done
    (( all )) && return 0
    if (( okat < 0 )); then
      for t in $early; do http_ok "$t" && { okat=$i; break; }; done
    fi
    (( okat >= 0 && mustdone && i - okat >= grace )) && break
    sleep 0.1
  done
  for t in $early $must; do
    http_done "$t" && continue
    if [[ -n ${HTTP_PIDS[$t]-} ]]; then
      pkill -TERM -P "${HTTP_PIDS[$t]}" 2>/dev/null
      kill -TERM "${HTTP_PIDS[$t]}" 2>/dev/null
    fi
    printf 'cut' > "$HTTP_DIR/$t.rc"
  done
  return 0
}

# http_phase TAG — where a failed fetch died:
#   dns | connect | tls | http | cut | tool (curl's own TLS setup, not the network)
http_phase() {
  local rc err conn tls
  rc=$(http_rc "$1"); err=$(http_err "$1")
  conn=$(http_f "$1" 3); tls=$(http_f "$1" 4)
  case $rc in
    cut) echo cut; return ;;
    6) echo dns; return ;;
    7) echo connect; return ;;
  esac
  http_is_tool_rc "$rc" && { echo tool; return; }
  http_is_cert_rc "$rc" && { echo tls; return; }
  [[ $rc == 35 || $rc == 59 ]] && { echo tls; return; }
  if [[ $err == *"Resolving timed out"* || $err == *"resolve host"* ]]; then echo dns
  elif ! http_gt "$conn" 0; then echo connect
  elif [[ $1 != plain* ]] && ! http_gt "$tls" 0; then echo tls
  else echo http
  fi
}
# Codes meaning "the server presented a certificate that isn't right/trusted".
http_is_cert_rc() { [[ " 51 60 83 90 91 " == *" $1 "* ]]; }
# Codes meaning curl's own TLS setup failed (CA file, engine, client cert…).
http_is_tool_rc() { [[ " 53 54 58 66 77 80 82 " == *" $1 "* ]]; }

# http_why TAG — plain English for a failed fetch.
http_why() {
  local rc ph; rc=$(http_rc "$1"); ph=$(http_phase "$1")
  case $rc in
    cut) echo "still loading when the others had finished (not waited for)"; return ;;
    124) echo "hung completely (netfix had to kill it)"; return ;;
    6) echo "couldn't look up the name (DNS)"; return ;;
    7) echo "connection refused or failed at once"; return ;;
    35) echo "the secure (TLS) handshake failed"; return ;;
    51|60) echo "the site's certificate isn't trusted"; return ;;
    52) echo "the server closed without answering"; return ;;
    56) echo "the connection was reset partway through"; return ;;
    5|97) echo "couldn't use the proxy"; return ;;
  esac
  http_is_cert_rc "$rc" && { echo "the site's certificate isn't right (curl: $(http_err "$1"))"; return; }
  http_is_tool_rc "$rc" && { echo "curl itself couldn't set up TLS (curl error $rc: $(http_err "$1")) — a tool problem on this Mac, not the network"; return; }
  if [[ $rc == 28 ]]; then
    case $ph in
      dns) echo "timed out looking up the name" ;;
      connect) echo "timed out connecting (no answer to the connection request)" ;;
      tls) echo "connected, then timed out in the TLS handshake" ;;
      *) echo "connected, then timed out waiting for the page" ;;
    esac
    return
  fi
  echo "failed (curl error $rc${1:+: $(http_err "$1")})"
}

# http_line TAG LABEL — one ok/bad line for a finished probe; returns 0 if it worked.
http_line() {
  local tag=$1 label=$2 code t
  if http_ok "$tag"; then
    code=$(http_f "$tag" 1); t=$(http_f "$tag" 5)
    ok "$label: $code in $(http_sec "$t") s (name $(http_sec "$(http_f "$tag" 2)") s, connect $(http_sec "$(http_f "$tag" 3)") s, TLS $(http_sec "$(http_f "$tag" 4)") s)"
    return 0
  fi
  if [[ $(http_rc "$tag") == cut ]]; then note "$label: $(http_why "$tag")"; return 1; fi
  bad "$label: $(http_why "$tag")"
  [[ -n $(http_err "$tag") ]] && note "curl: $(http_err "$tag")"
  return 1
}

# ─── facts we may need to find ourselves ─────────────────────────────────────
http_iface() {
  local i; i=$(fact default_iface); [[ -n $i ]] || i=$(fact iface)
  [[ -n $i ]] || i=$(bg_timeout 5 netstat -rn -f inet 2>/dev/null | awk '$1=="default" && $3 !~ /I/ {print $4; exit}')
  printf '%s' "$i"
}

# http_has_v6 — does the active interface have a global IPv6 address?
http_has_v6() {
  local g iface; g=$(fact ipv6_global)
  [[ $(fact ipv6_default) == 0 ]] && return 1
  [[ -n $g && $g != 0 ]] && return 0
  iface=$(http_iface); [[ -n $iface ]] || return 1
  bg_timeout 5 ifconfig "$iface" 2>/dev/null \
    | awk '$1=="inet6" && $2 ~ /^[23][0-9a-fA-F]*:/ && !/deprecated|detached|tentative|duplicated/ {f=1} END{exit !f}'
}

http_raw_ip() {
  local ip; ip=$(fact raw_dns_ip)
  if [[ -z $ip ]]; then
    ip=$(bg_timeout 5 dig +short +time=2 +tries=1 @1.1.1.1 www.apple.com A 2>/dev/null \
         | grep -E '^[0-9]+(\.[0-9]+){3}$' | tail -1)
    [[ -n $ip ]] || ip=$(bg_timeout 5 dig +short +time=2 +tries=1 @8.8.8.8 www.apple.com A 2>/dev/null \
         | grep -E '^[0-9]+(\.[0-9]+){3}$' | tail -1)
    [[ -n $ip ]] && fact_set raw_dns_ip "$ip"
  fi
  printf '%s' "$ip"
}

# http_raw_ip6 — an AAAA record for www.apple.com straight from Cloudflare's
# IPv6 resolver (for IPv6-only networks such as the hotspot without DHCP).
http_raw_ip6() {
  bg_timeout 5 dig +short +time=2 +tries=1 @2606:4700:4700::1111 www.apple.com AAAA 2>/dev/null \
    | grep -E '^[0-9a-fA-F:]+:[0-9a-fA-F:]*$' | tail -1
}

# http_on_vpn — the default route goes through a VPN (which often drops IPv6 on purpose).
http_on_vpn() {
  [[ $(fact vpn_default) == 1 ]] && return 0
  [[ $(http_iface) == utun* ]]
}
http_vpn_name() {
  local i; i=$(http_iface)
  if [[ $(fact cisco_vpn) == connected ]]; then printf 'the Cisco (UCLA) VPN'
  elif [[ -n $(fact tailscale_exit) ]]; then printf 'a Tailscale exit node'
  elif [[ $i == utun* ]]; then printf 'a VPN (%s)' "$i"
  else printf 'a VPN'
  fi
}

# http_service_for IFACE — the network service name (e.g. "Wi-Fi") for a device.
http_service_for() {
  local s
  s=$(bg_timeout 5 networksetup -listnetworkserviceorder 2>/dev/null | awk -v d="$1" '
      /^\([0-9*]+\) / { sub(/^\([0-9*]+\) /, ""); name = $0; next }
      index($0, "Device: " d ")") { print name; exit }')
  [[ -z $s && $1 == "$(fact wifi_dev)" ]] && s=$(fact wifi_svc)
  printf '%s' "$s"
}

# http_symptoms — "LINES RXBYTES TXBYTES" from symptomsd's TCP metrics in the
# last 2 min. Each line covers the previous ~30 s and one arrives every ~5 s,
# so summing would overcount ~6×: the bytes are the LATEST line's window.
http_symptoms() {
  log_since 120 'process == "symptomsd" AND eventMessage CONTAINS "TCP metrics"' \
    | awk '/TCP metrics/ { n++; rx = 0; tx = 0
             if (match($0, /rxbytes=[0-9]+/)) rx = substr($0, RSTART + 8, RLENGTH - 8)
             if (match($0, /txbytes=[0-9]+/)) tx = substr($0, RSTART + 8, RLENGTH - 8) }
           END { printf "%d %d %d\n", n, rx, tx }'
}

# http_symptoms_text — one plain-English sentence about the symptomsd signal.
http_symptoms_text() {
  local n rx tx
  read -r n rx tx <<<"$(http_symptoms)"
  fact_set http_symptoms "${n:-0} ${rx:-0} ${tx:-0}"
  if (( ${n:-0} == 0 )); then
    echo "macOS's TCP monitor (symptomsd) logged no TCP traffic stats in the last 2 minutes"
  elif (( ${rx:-0} == 0 && ${tx:-0} > 0 )); then
    echo "macOS's TCP monitor sees this Mac sending ($(( tx / 1024 )) KB in its latest 30-s window) but receiving nothing over TCP"
  else
    echo "macOS's TCP monitor sees data still arriving on existing connections ($(( rx / 1024 )) KB in its latest 30-s window)"
  fi
}

# http_symptoms_meaning — what the symptomsd signal says about a dead app path
# (tie-breaker for HTTP_APP_PATH; reads the fact http_symptoms_text stored).
http_symptoms_meaning() {
  local n rx tx
  read -r n rx tx <<<"$(fact http_symptoms)"
  if (( ${n:-0} == 0 )); then
    echo "that fits TCP being dead for every app: on Nov 28 those lines stopped the moment all TCP died (a quiet Mac can also log none, so it's a hint, not proof)"
  elif (( ${rx:-0} == 0 && ${tx:-0} > 0 )); then
    echo "TCP is dead on the way back in: data leaves but nothing comes back"
  else
    echo "existing connections still work but new ones don't open — like Oct 19, when AdGuard's proxy stopped opening new outbound connections"
  fi
}

http_redact() { sed -E 's#(://)[^/@]*@#\1…@#g'; }

# http_clock_skew — seconds the Mac's clock is off (Mac − true time; positive =
# Mac ahead), or empty. Prefers 40-internet's clock_offset (true − Mac, so
# negated here); else the Date (+Age, for CDN caches) header of the plain probe.
http_clock_skew() {
  local d age now t
  t=$(fact clock_offset)
  if [[ $t =~ ^[+-]?[0-9]+(\.[0-9]+)?$ ]]; then   # sntp writes e.g. +0.069625
    t=$(printf '%.0f' "$t"); printf '%d' "$(( -t ))"; return
  fi
  [[ -f $HTTP_DIR/plain.hdr ]] || return 0
  d=$(tr -d '\r' < "$HTTP_DIR/plain.hdr" | awk -F': ' 'tolower($1)=="date" {print $2; exit}')
  age=$(tr -d '\r' < "$HTTP_DIR/plain.hdr" | awk -F': ' 'tolower($1)=="age" {print $2+0; exit}')
  [[ -n $d ]] || return 0
  t=$(LC_ALL=C date -j -u -f '%a, %d %b %Y %H:%M:%S GMT' "$d" +%s 2>/dev/null) || return 0
  now=$(date -u +%s)
  printf '%d' "$(( now - t - ${age:-0} ))"
}

# ─── check 700: apps can load web pages ──────────────────────────────────────
http_check_apps() {
  section "Apps: loading web pages over HTTPS"
  http_new_round
  local e tag url t early must='' best='' bt=999 v6=0 failed=''
  http_mains
  early=$(http_main_tags)
  if http_has_v6; then
    v6=1
    http_probe v6 /dev/null "${HTTP_ENDPOINTS[1]#*|}" -6 --connect-timeout 5 -m 8
    must+="v6 "
  fi
  http_wait 15 "$early" "$must"

  for e in "${HTTP_ENDPOINTS[@]}"; do
    tag=${e%%|*} url=${e#*|}
    if http_line "$tag" "$(http_host "$url")"; then
      t=$(http_f "$tag" 5)
      http_gt "$bt" "$t" && { bt=$t; best=$tag; }
    elif [[ $(http_rc "$tag") != cut ]]; then
      failed+="$(http_host "$url") ($(http_why "$tag")); "
    fi
  done
  fact_set http_ok "$([[ -n $best ]] && echo 1 || echo 0)"

  if [[ -z $best ]]; then
    http_classify
    return $?
  fi
  fact_set http_fastest "$bt"
  [[ -n $failed ]] && warn "some test sites failed while others loaded: ${failed%; } — likely those sites (or a filter rule), not your connection"

  # IPv6: works over the dual-stack fetch, but is the v6 path itself broken?
  # Needs two independent IPv6 failures (google, then apple) before blaming it.
  if (( v6 )) && ! http_ok v6; then
    http_probe v6r /dev/null "${HTTP_ENDPOINTS[0]#*|}" -6 --connect-timeout 5 -m 8
    http_wait 0 "" "v6r"
    if http_ok v6r; then
      warn "an IPv6-only fetch failed once ($(http_why v6)) but worked on a second site — a blip, not treating IPv6 as broken"
    elif http_on_vpn; then
      warn "IPv6-only fetches fail ($(http_why v6r)), but your traffic goes through $(http_vpn_name), and VPNs often block IPv6 on purpose; apps fall back to IPv4, so this isn't a fault"
    else
      if [[ $(http_why v6) == "$(http_why v6r)" ]]; then
        bad "the same pages over IPv6 only (google, apple): $(http_why v6)"
      else
        bad "the same pages over IPv6 only: google $(http_why v6); apple $(http_why v6r)"
      fi
      verdict HTTP_IPV6_PATH "pages load over IPv4, but this network's IPv6 path is broken (two sites failed over IPv6 only: $(http_why v6r)). Apps that try IPv6 first stall or time out before falling back (browsers usually recover after a pause; git, ssh, npm and older apps hang). It's the network's IPv6, not AdGuard or the Mac's Wi-Fi."
      return 1
    fi
  elif (( v6 )); then
    ok "IPv6-only fetch works too ($(http_sec "$(http_f v6 5)") s)"
  fi

  if http_gt "$bt" "$HTTP_SLOW_BAD"; then
    verdict HTTP_SLOW "web pages do load, but even the fastest test page took $(http_sec "$bt") s (normal is well under 1 s) — the connection is nearly unusable; $(http_slow_where "$best")."
    return 1
  elif http_gt "$bt" "$HTTP_SLOW_WARN"; then
    warn "pages load but slowly: fastest took $(http_sec "$bt") s — $(http_slow_where "$best")"
  fi
  return 0
}

# http_slow_where TAG — which phase ate the time.
http_slow_where() {
  local d c t tot
  d=$(http_f "$1" 2) c=$(http_f "$1" 3) t=$(http_f "$1" 4) tot=$(http_f "$1" 5)
  awk -v d="$d" -v c="$c" -v t="$t" -v x="$tot" 'BEGIN {
    p[1] = d; n[1] = "looking up the name (DNS)"
    p[2] = c - d; n[2] = "connecting"
    p[3] = t - c; n[3] = "the TLS handshake"
    p[4] = x - t; n[4] = "waiting for the page itself"
    m = 1; for (i = 2; i <= 4; i++) if (p[i] > p[m]) m = i
    printf "most of it (%.1f s) went to %s", p[m], n[m] }'
}

# http_all_phase PHASE TAG… — every TAG that ran failed in PHASE.
http_all_phase() {
  local p=$1 t; shift
  for t in "$@"; do
    http_done "$t" || continue
    [[ $(http_phase "$t") == "$p" ]] || return 1
  done
  return 0
}

# http_classify — every app-style fetch failed: find out why. Sets the verdict
# and returns 1; returns 0 if the pages load on a re-try (intermittent), 2 if
# curl itself can't do TLS here (a tool problem netfix can't judge past).
http_classify() {
  local ip ip6='' byp_to='' tags='' t main_tls=0 main_cert=0 main_dns=1 main_tool=1 ph rc e v6=0 sym
  local apple=${HTTP_ENDPOINTS[0]#*|} cf=${HTTP_ENDPOINTS[2]#*|} mains
  mains=$(http_main_tags)
  for t in $mains; do
    ph=$(http_phase "$t"); rc=$(http_rc "$t")
    [[ $ph == tls ]] && main_tls=1
    [[ $ph == dns ]] || main_dns=0
    [[ $ph == tool ]] || main_tool=0
    http_is_cert_rc "$rc" && main_cert=1
  done
  if (( main_tool )); then
    warn "curl on this Mac can't set up secure connections at all ($(http_err apple)) — that's a problem with the curl tool or its certificate settings, not the network; netfix can't test HTTPS past it"
    return 2
  fi

  info "  ${_D}every test page failed — running bypass experiments…${_N}"
  http_has_v6 && v6=1
  ip=$(http_raw_ip)
  if [[ -n $ip ]]; then
    byp_to=$ip
    http_probe byp /dev/null "$apple" --resolve "www.apple.com:443:$ip" --connect-timeout 5 -m 8; tags+="byp "
  elif (( v6 )); then
    ip6=$(http_raw_ip6)
    if [[ -n $ip6 ]]; then
      byp_to=$ip6
      http_probe byp /dev/null "$apple" --resolve "www.apple.com:443:[$ip6]" --connect-timeout 5 -m 8; tags+="byp "
    fi
  fi
  http_probe v4 /dev/null "$apple" -4 --connect-timeout 5 -m 8; tags+="v4 "
  if (( v6 )); then
    http_probe v6 /dev/null "$apple" -6 --connect-timeout 5 -m 8
    http_probe v6c /dev/null "$cf" -6 --connect-timeout 5 -m 8
    tags+="v6 v6c "
  fi
  http_probe plain "$HTTP_DIR/plain.body" "$HTTP_PLAIN_URL" -D "$HTTP_DIR/plain.hdr" --max-filesize 200000 --connect-timeout 5 -m 8
  tags+="plain "
  sym=$(http_symptoms_text)        # runs while the probes do
  http_wait 0 "" "$tags"

  [[ -n $byp_to ]] && http_line byp "same page, skipping DNS (www.apple.com → $byp_to)"
  http_line v4 "same page, IPv4 only"
  (( v6 )) && { http_line v6 "same page, IPv6 only"; http_line v6c "www.cloudflare.com, IPv6 only"; }
  local plain_ok=0 portal=0
  if http_ok plain; then
    plain_ok=1
    if [[ $(http_f plain 1) != 200 ]] || ! grep -q 'Success' "$HTTP_DIR/plain.body" 2>/dev/null; then
      portal=1
      bad "plain HTTP (captive.apple.com): answered, but not with Apple's page — something (a sign-in portal or filter) is rewriting web traffic"
    else
      ok "plain HTTP (captive.apple.com, no encryption): works in $(http_sec "$(http_f plain 5)") s"
    fi
  else
    bad "plain HTTP (captive.apple.com, no encryption): $(http_why plain)"
  fi
  [[ $(fact captive) == 1 ]] && portal=1
  note "$sym"

  # 0. A probe through the normal (resolver) path works now: re-try the three
  #    test pages once before blaming anything — it may have been a blip.
  if http_ok v4 || http_ok v6 || http_ok v6c; then
    local re='' good=''
    for e in "${HTTP_ENDPOINTS[@]}"; do
      http_probe "re_${e%%|*}" /dev/null "${e#*|}" --connect-timeout 5 -m 8; re+="re_${e%%|*} "
    done
    http_wait 0 "" "$re"
    for t in $re; do http_ok "$t" && good+="${t#re_} "; done
    if [[ -n $good ]]; then
      warn "the test pages failed, then loaded on a second try (${good% }) — the connection is intermittent, dropping in and out. Nothing to fix right now; if it keeps happening, run netfix again while it's down."
      fact_set http_intermittent 1
      return 0
    fi
    note "tried the three test pages again: still failing"
  fi

  # 1. A wrong certificate is definitive: something presents the wrong one.
  if (( main_cert )); then
    http_tls_verdict "$portal"
    return 1
  fi

  # 2. IPv6 is the broken part: IPv4-only works, two IPv6-only fetches fail.
  #    Before the handshake rule: an IPv6 path that connects and then stalls
  #    (MTU black hole) also dies in the TLS phase.
  if (( v6 )) && http_ok v4 && ! http_ok v6 && ! http_ok v6c; then
    if http_on_vpn; then
      verdict HTTP_IPV6_PATH "pages fail normally but load when forced onto IPv4. IPv6 fails ($(http_why v6)) and your traffic goes through $(http_vpn_name), which blocks IPv6 — apps get stuck trying it instead of falling back. Disconnecting the VPN or turning IPv6 off avoids it."
    else
      verdict HTTP_IPV6_PATH "pages fail normally but load when forced onto IPv4 — this network's IPv6 path is broken (two sites failed over IPv6 only: $(http_why v6)) and apps get stuck on it. It's the network's IPv6, not AdGuard or the Mac's Wi-Fi."
    fi
    return 1
  fi

  # 3. TCP works (plain HTTP answers) but the TLS handshake dies.
  if (( main_tls && plain_ok )); then
    http_tls_verdict "$portal"
    return 1
  fi

  # 4. The name lookup is the broken part.
  if (( main_dns )) && http_ok byp; then
    verdict DNS_LOCAL_PATH "apps can't look up names: every fetch failed at the DNS step, but the same page loads fine when netfix hands curl the address itself (asked of Cloudflare's DNS directly). So the internet and HTTPS work; the Mac's own resolver path (mDNSResponder → AdGuard's DNS proxy → its upstream) is broken, even if the DNS check above passed with a direct query."
    return 1
  fi

  # 5. The real address works but the one the Mac's resolver gave doesn't.
  if http_ok byp && ! http_ok v4; then
    local mip; mip=$(http_f apple 6)
    [[ $mip == "$byp_to" ]] && mip=''
    verdict DNS_LOCAL_PATH "the page loads when netfix supplies the address itself, but not through the Mac's own resolver${mip:+ (which gave $mip)} — the resolver path (AdGuard's DNS proxy or a blocklist) is giving apps bad answers."
    return 1
  fi

  # 6a. Every failure was a name lookup (typically: no direct answer from
  #     1.1.1.1 / 2606:4700:4700::1111 either, so nothing to test past DNS).
  # shellcheck disable=SC2086
  if http_all_phase dns $mains v4 v6 v6c plain byp; then
    verdict DNS_LOCAL_PATH "every fetch failed at the name lookup (HTTPS, plain HTTP, IPv4 and IPv6 alike), and netfix couldn't get an address from a public DNS server directly to test past it — apps can't resolve names, so it's the DNS path (the Mac's resolver → AdGuard's DNS proxy → its upstream), not web traffic itself."
    return 1
  fi

  # 6b. Nothing over TCP gets through the Mac's own stack.
  local icmp why list="HTTPS to all three test sites"
  http_ok plain || list+=", plain HTTP"
  http_ok v4 || list+=", IPv4-only"
  (( v6 )) && ! http_ok v6 && list+=", IPv6-only"
  [[ -n $byp_to ]] && ! http_ok byp && list+=", DNS-skipping"
  icmp=$(fact inet_icmp)
  case $icmp in
    1) why="the internet answers ping and DNS" ;;
    0) why="ping is blocked on this network (so it can't help here) and the lower layers passed" ;;
    *) why="the lower layers (Wi-Fi, router, internet, DNS) passed" ;;
  esac
  verdict HTTP_APP_PATH "$why, but web connections don't get through — $list fetches all fail$( (( plain_ok )) && printf ' (only plain HTTP answered)'). That points at the AdGuard / Cisco interception layer inside this Mac, which every app connection passes through (AdGuard claims every flow) — not the router or the internet provider. Also: $sym; $(http_symptoms_meaning)."
  return 1
}

# http_tls_verdict PORTAL — classify a TLS/certificate failure and set HTTP_TLS.
http_tls_verdict() {
  local portal=$1 skew issuer='' url tag e cause why rc
  for e in "${HTTP_ENDPOINTS[@]}"; do
    tag=${e%%|*}; url=${e#*|}
    [[ $(http_phase "$tag") == tls ]] && break
  done
  rc=$(http_rc "$tag")
  issuer=$(bg_timeout 8 "${HTTP_CURL[@]}" -sv -k -o /dev/null --noproxy '*' --connect-timeout 4 -m 6 "$url" 2>&1 \
           | sed -n 's/^\*  *issuer: *//p' | head -1)
  fact_set http_tls_issuer "$issuer"
  skew=$(http_clock_skew)
  if [[ -n $skew ]] && (( ${skew#-} > HTTP_SKEW_MAX )); then
    cause=clock
    why="the Mac's clock is off by $(( ${skew#-} / 60 )) minutes ($( (( skew > 0 )) && echo ahead || echo behind)), so every site's certificate looks expired or not yet valid"
  elif (( portal )); then
    cause=portal
    why="this network has a sign-in (captive) portal that intercepts secure connections until you log in — plain HTTP gets the portal's page instead of Apple's"
  elif [[ ${issuer,,} == *adguard* ]]; then
    cause=adguard
    why="AdGuard's HTTPS filtering is re-signing secure connections with its own certificate (issuer: $issuer), and that certificate isn't trusted — AdGuard's certificate needs re-trusting or reinstalling"
  elif [[ -n $issuer ]] && http_is_cert_rc "$rc"; then
    cause=middlebox
    why="something between this Mac and the internet presents its own certificate (issuer: $issuer) instead of the sites' real ones — a network filter, campus/VPN inspection, or a portal"
  else
    cause=handshake
    why="connections are made, but the secure (TLS) handshake is cut off (curl: $(http_err "$tag")) — something in the path is interfering with HTTPS (a portal, AdGuard's HTTPS filtering, or a network filter)"
  fi
  fact_set http_tls_cause "$cause"
  [[ -n $skew ]] && fact_set http_clock_skew "$skew"
  [[ -n $issuer ]] && note "certificate issuer seen: $issuer"
  verdict HTTP_TLS "secure web pages fail: $why. Basic connectivity is fine (not the router, not DNS)."
}

# ─── check 720: shell proxy variables ────────────────────────────────────────
http_env_set() {
  local v; for v in "${HTTP_ENV_VARS[@]}"; do [[ -n ${!v-} ]] && printf '%s\n' "$v"; done; return 0
}

http_check_env_proxy() {
  local vars v val i=0 bad_vars='' seen=' ' tags=''
  vars=$(http_env_set)
  [[ -n $vars ]] || return 2
  section "Terminal proxy variables"
  [[ -n $HTTP_DIR ]] || http_new_round
  local -A tag_of=()
  for v in $vars; do
    val=${!v}
    if [[ $seen != *" $val "* ]]; then
      (( i++ )); seen+="$val "; tag_of[$val]=env$i
      http_probe -p '' "env$i" /dev/null "${HTTP_ENDPOINTS[0]#*|}" -x "$val" --connect-timeout 5 -m 8
      tags+="env$i "
    fi
  done
  http_wait 0 "" "$tags"
  for v in $vars; do
    val=${!v}
    if http_ok "${tag_of[$val]}"; then
      ok "\$$v → $(printf '%s' "$val" | http_redact): the proxy works"
    else
      bad "\$$v → $(printf '%s' "$val" | http_redact): $(http_why "${tag_of[$val]}")"
      bad_vars+="$v "
    fi
  done
  fact_set http_env_bad "${bad_vars% }"
  if [[ -n $bad_vars ]]; then
    verdict HTTP_ENV_PROXY "the proxy set in this shell's environment (${bad_vars% }) doesn't work. This only affects terminal tools (curl, git, brew, npm, pip…) started from this shell — apps like Safari ignore these variables and are fine (the checks above passed)."
    return 1
  fi
  return 0
}

# ─── fixes ───────────────────────────────────────────────────────────────────
# HTTP_IPV6_PATH: turn IPv6 off on the active service (asks), undo with --restore-ipv6.
http_state_dir() { printf '%s' "${STATE_DIR:-${NETFIX_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/netfix}}"; }

http_fix_ipv6_off() {
  local iface svc mode sf
  iface=$(http_iface); svc=$(http_service_for "$iface")
  if [[ -z $svc ]]; then
    tell "Turn IPv6 off for the network you're on: System Settings → Network → (your connection) → Details → TCP/IP → Configure IPv6: Link-Local Only. Set it back to Automatically later."
    return 3
  fi
  mode=$(bg_timeout 5 networksetup -getinfo "$svc" 2>/dev/null | awk -F': ' '$1=="IPv6" {print $2; exit}')
  if [[ $mode != Automatic ]]; then
    note "IPv6 on \"$svc\" is '${mode:-unknown}', not Automatic — not touching it"
    tell "IPv6 on \"$svc\" is set to '${mode:-unknown}' by hand. Turn it off in System Settings → Network → $svc → Details → TCP/IP if apps keep stalling."
    return 3
  fi
  if ! confirm "Turn IPv6 off on \"$svc\" for now? Apps will use IPv4 only (undo with: netfix --restore-ipv6)"; then
    tell "To stop apps stalling on the broken IPv6: networksetup -setv6off \"$svc\" (undo: networksetup -setv6automatic \"$svc\", or netfix --restore-ipv6)."
    return 3
  fi
  need_sudo "turn IPv6 off on $svc" || return 3
  sf=$(http_state_dir)/ipv6-off
  change "turn IPv6 off on $svc" sudo networksetup -setv6off "$svc" || return 1
  if (( NETFIX_DRYRUN )); then
    printf '  %s[dry-run]%s would remember "%s" in %s for --restore-ipv6\n' "$_D" "$_N" "$svc" "$sf"
    return 0
  fi
  # Recorded only after the change worked, so --restore-ipv6 undoes real changes only.
  mkdir -p "${sf%/*}" && printf '%s\t%s\n' "$svc" "$(date '+%Y-%m-%d %H:%M:%S')" > "$sf"
  tell "IPv6 is OFF on \"$svc\" (netfix turned it off because the network's IPv6 was broken). Turn it back on with: netfix --restore-ipv6 — e.g. once you're on a different network."
  return 0
}

# netfix --restore-ipv6 [SERVICE] — undo http_fix_ipv6_off. With SERVICE,
# re-enable that service instead; the record of netfix's own change is only
# forgotten when the service restored is the one it recorded.
http_cmd_restore_ipv6() {
  local sf svc rec='' when=''
  sf=$(http_state_dir)/ipv6-off
  [[ -f $sf ]] && IFS=$'\t' read -r rec when < "$sf"
  svc=${1:-$rec}
  if [[ -z $rec ]]; then
    info "netfix hasn't turned IPv6 off anywhere (no $sf)."
  else
    info "netfix turned IPv6 off on \"$rec\" at $when."
  fi
  [[ -n $svc ]] || return 0
  if ! can_change; then
    info "--check: would turn IPv6 back on (Automatic) for \"$svc\"$([[ $svc == "$rec" ]] && printf ' and forget the record')."
    return 0
  fi
  need_sudo "turn IPv6 back on for $svc" || return 1
  change "turn IPv6 back on (Automatic) for $svc" sudo networksetup -setv6automatic "$svc" || return 1
  if [[ $svc != "$rec" ]]; then
    [[ -n $rec ]] && info "kept the record for \"$rec\" (netfix's own change): run 'netfix --restore-ipv6' to undo that one."
  elif (( NETFIX_DRYRUN )); then
    printf '  %s[dry-run]%s would forget %s\n' "$_D" "$_N" "$sf"
  else
    rm -f "$sf"
  fi
  (( NETFIX_DRYRUN )) || ok "IPv6 is back to Automatic on \"$svc\""
  return 0
}

# HTTP_TLS: say exactly what to do for the cause found.
http_fix_tls() {
  local cause skew
  cause=$(fact http_tls_cause); skew=$(fact http_clock_skew)
  case $cause in
    clock)
      tell "Fix the clock (off by $(( ${skew#-} / 60 )) min): System Settings → General → Date & Time → turn on 'Set time and date automatically' (source: time.apple.com). If it's already on, turn it off and on again; then run netfix again." ;;
    portal)
      tell "Log into this network's sign-in page: open http://captive.apple.com in a browser and complete the portal (accept terms / sign in). Then run netfix again." ;;
    adguard)
      tell "Re-trust AdGuard's certificate: AdGuard → Settings → Network → HTTPS filtering → reinstall the certificate (follow its prompts). If Keychain Access shows 'Adguard Personal CA' as not trusted, set it to Always Trust. As a quick test, turn HTTPS filtering off there — if pages load, it was the certificate." ;;
    *)
      tell "Something is breaking secure connections${cause:+ ($cause)}. Try in order: 1) open http://captive.apple.com in a browser in case a sign-in page appears; 2) AdGuard → Settings → Network → turn HTTPS filtering off as a test; 3) disconnect Cisco Secure Client if it's connected; 4) try another network (iPhone hotspot)." ;;
  esac
  return 3
}

# HTTP_ENV_PROXY: the exact unset + where it is set.
http_fix_env_proxy() {
  local vars v f hits='' names
  vars=$(fact http_env_bad); [[ -n $vars ]] || vars=$(http_env_set | tr '\n' ' ')
  [[ -n ${vars// } ]] || return 1
  names=$(printf '%s' "$vars" | xargs | tr ' ' '|')
  tell "In this terminal, right now: unset $(printf '%s' "$vars" | xargs)"
  for f in "${ZDOTDIR:-$HOME}"/.zshenv "${ZDOTDIR:-$HOME}"/.zshenv.private "${ZDOTDIR:-$HOME}"/.zprofile \
           "${ZDOTDIR:-$HOME}"/.zshrc "${ZDOTDIR:-$HOME}"/.zlogin "$HOME"/.bash_profile "$HOME"/.bashrc \
           "$HOME"/.profile /etc/zshenv /etc/zprofile /etc/zshrc /etc/profile; do
    [[ -r $f ]] || continue
    while IFS= read -r v; do
      [[ -n $v ]] || continue
      hits+=x
      tell "Then delete (or comment out) line ${v%%:*} of ${f/#$HOME/\~}: ${v#*:}"
    done < <(grep -nE "(^|[^A-Za-z0-9_])($names)=" "$f" 2>/dev/null | http_redact | cut -c1-160)
  done
  for v in $vars; do
    if [[ -n $(bg_timeout 3 launchctl getenv "$v" 2>/dev/null) ]]; then
      hits+=x; tell "It's also set for every app via launchctl: launchctl unsetenv $v"
    fi
  done
  [[ -n $hits ]] || tell "It isn't set in your shell startup files, so it came from whatever started this terminal (an ssh session, a tool's wrapper, or a .env file) — open a fresh terminal tab and check: env | grep -i proxy"
  tell "If a line is in a chezmoi-managed file, edit the source with 'chezmoi edit <file>' so it doesn't come back."
  return 3
}

# HTTP_SLOW: nothing safe to change automatically; say what to look at.
http_fix_slow() {
  tell "Pages load but very slowly. Check in order: 1) Wi-Fi signal (hold ⌥ and click the Wi-Fi icon: RSSI better than -70); 2) something hogging the link (big downloads, iCloud/Time Machine backups, a cloud sync); 3) quit AdGuard for a minute as a test — if it's fast without it, restart AdGuard; 4) try the iPhone hotspot to tell whether it's this network."
  return 3
}

# HTTP_APP_PATH ladder: 10 DNS flush (50-dns's dns_fix_flush, registered
# below), 20 restart AdGuard and 60 AdGuard off (60-intercept), then this last
# rung at 90 — a reboot, then a postmortem.
http_fix_reboot() {
  tell "Reboot the Mac (Apple menu → Restart). The connection layer inside this Mac (AdGuard's / Cisco's filters) is wedged and restarting AdGuard didn't clear it; a reboot is what fixed this on Nov 28 and Dec 8."
  tell "After the reboot, run: netfix --postmortem — it reads the logs from before the restart and records what broke."
  tell "If it breaks again: first quit AdGuard (if pages load right away, it's AdGuard), then disconnect/quit Cisco Secure Client, then Tailscale — the first one whose quitting brings pages back is the culprit."
  return 3
}

# ─── evidence ────────────────────────────────────────────────────────────────
# Budget: ≤ ~20 s even when everything hangs (probes reused from the check;
# fresh ones only if none ran, 6 s each in parallel; one 6 s trace; one log read).
http_evidence() {
  local t f any=0 fail='' n rx tx i
  local -a v
  if [[ -z $HTTP_DIR || ! -d $HTTP_DIR ]]; then
    http_new_round
    http_mains --connect-timeout 4 -m 6
    http_wait 0 "" "$(http_main_tags)"
  fi
  echo "probe timings (seconds; code 000 = no HTTP answer; - = none recorded):"
  printf '  %-11s %-4s %-4s %-9s %-9s %-9s %-9s %-16s %s\n' tag rc code dns connect tls total ip error
  for f in "$HTTP_DIR"/*.rc; do
    [[ -f $f ]] || continue
    t=$(basename "$f" .rc); any=1
    v=()
    for i in 1 2 3 4 5 6; do v+=("$(http_f "$t" "$i")"); [[ -n ${v[-1]} ]] || v[-1]=-; done
    printf '  %-11s %-4s %-4s %-9s %-9s %-9s %-9s %-16s %s\n' "$t" "$(http_rc "$t")" \
      "${v[0]}" "${v[1]}" "${v[2]}" "${v[3]}" "${v[4]}" "${v[5]}" "$(http_err "$t")"
    [[ -z $fail && $t != env* ]] && ! http_ok "$t" && [[ -f $HTTP_DIR/$t.url ]] && fail=$(cat "$HTTP_DIR/$t.url")
  done
  (( any )) || echo "  (no probes ran)"
  echo
  echo "environment proxy variables set: $(http_env_set | xargs)"
  [[ -n $(http_env_set) ]] || echo "  (none)"
  read -r n rx tx <<<"$(fact http_symptoms)"
  [[ -n ${n:-} ]] || read -r n rx tx <<<"$(http_symptoms)"
  echo "symptomsd 'TCP metrics' lines in the last 2 min: ${n:-0} (latest 30-s window: rxbytes ${rx:-0}, txbytes ${tx:-0})"
  [[ -n $(fact http_tls_issuer) ]] && echo "TLS issuer seen: $(fact http_tls_issuer)"
  echo
  if [[ -n $fail ]]; then
    echo "curl -sv trace of a failing endpoint ($fail), headers only:"
  else
    fail=${HTTP_ENDPOINTS[0]#*|}
    echo "every endpoint worked; curl -sv trace of $fail for reference, headers only:"
  fi
  [[ $fail == http://* ]] || [[ $fail == https://* ]] || return 0
  bg_timeout 8 "${HTTP_CURL[@]}" -sv -o /dev/null --noproxy '*' --connect-timeout 4 -m 6 "$fail" 2>&1 \
    | grep -E '^[*<>]|^curl:' | grep -viE '^[<>] *(set-)?cookie' | tr -d '\r' | head -80
}

# ─── registration ────────────────────────────────────────────────────────────
register_check 700 apps       http_check_apps      "apps can load web pages over HTTPS (3 sites; bypass experiments on failure)"
register_check 720 env-proxy  http_check_env_proxy "proxy variables in this shell (http_proxy, https_proxy, ALL_PROXY) work"

register_fix HTTP_IPV6_PATH 50 http_fix_ipv6_off  "turn IPv6 off on this network service for now (asks; undo: netfix --restore-ipv6)"
register_fix HTTP_TLS       50 http_fix_tls       "say how to fix the clock / log into the portal / re-trust AdGuard's certificate"
register_fix HTTP_ENV_PROXY 50 http_fix_env_proxy "say the exact unset and which startup-file line sets the proxy"
register_fix HTTP_SLOW      90 http_fix_slow      "say what to check when pages load but very slowly"
register_fix HTTP_APP_PATH  10 dns_fix_flush      "flush the DNS cache and reload mDNSResponder (cheap first rung; 50-dns)"
register_fix HTTP_APP_PATH  90 http_fix_reboot   "last resort: reboot, then 'netfix --postmortem' (and what to check first)"

register_evidence 700 http_evidence "HTTPS probes (timings, curl trace, proxy vars, symptomsd)"
register_command restore-ipv6 http_cmd_restore_ipv6 "[SERVICE]  turn IPv6 back on where netfix turned it off"
