# shellcheck shell=bash
# netfix/90-evidence.sh — cross-cutting evidence, the after-the-fact postmortem,
# and --last.
#
#   evidence 900          system snapshot for every saved report (uptime, reboots,
#                         sleep/wake, active interfaces, scutil --nwi, extensions)
#   netfix --postmortem [WHEN]
#                         rebuild a past outage from the unified log (which
#                         survives reboots) and say in plain English what broke.
#                         WHEN: omitted = the 12 h before the last boot ("why did
#                         I have to reboot"); a duration (3h, 90m, 2d); or
#                         "YYYY-MM-DD HH:MM[ to YYYY-MM-DD HH:MM]" (HH:MM alone
#                         means today / the start's day).
#   netfix --last         the newest saved report and postmortem, with verdicts.
#
# Everything here is read-only.

ev_state_dir() { printf '%s' "${STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/netfix}"; }

# ─── evidence: system snapshot ───────────────────────────────────────────────

# ev_pmset_power SINCE — keep only sleep / wake / dark-wake / boot lines of
# `pmset -g log` (stdin) at or after SINCE ("YYYY-MM-DD HH:MM:SS").
ev_pmset_power() {
  awk -v since="$1" '
    /^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] / {
      if (substr($0, 1, 19) < since) next
      rest = substr($0, 27); p = index(rest, "\t"); if (!p) next
      typ = substr(rest, 1, p - 1); sub(/ +$/, "", typ)
      if (typ != "Sleep" && typ != "Wake" && typ != "DarkWake" && typ != "Start") next
      msg = substr(rest, p + 1); sub(/ +$/, "", msg)
      printf "%s  %-8s %s\n", substr($0, 1, 19), typ, substr(msg, 1, 120)
    }'
}

ev_snapshot() {
  local i out since
  echo "macOS $(sw_vers -productVersion 2>/dev/null) ($(sw_vers -buildVersion 2>/dev/null)), $(uname -m)"
  echo "now: $(date '+%Y-%m-%d %H:%M:%S %Z')"
  echo "uptime:$(uptime)"
  echo; echo "-- last reboots / shutdowns (last -y reboot)"
  bg_timeout 5 last -y reboot 2>/dev/null | grep -E '^(reboot|shutdown)' | head -8
  echo; echo "-- sleep / wake / dark wake in the last 6 h (pmset -g log)"
  since=$(date -v-6H '+%Y-%m-%d %H:%M:%S')
  bg_timeout 8 pmset -g log 2>/dev/null | ev_pmset_power "$since" | tail -n 60
  echo; echo "-- active interfaces (ifconfig)"
  for i in $(ifconfig -lu 2>/dev/null); do
    [[ $i == lo0 ]] && continue
    out=$(ifconfig "$i" 2>/dev/null) || continue
    if [[ $out == *"status: active"* ]] || [[ $out != *"status:"* && $out == *"inet "* ]]; then
      printf '%s\n' "$out"
    fi
  done
  echo; echo "-- scutil --nwi"
  bg_timeout 5 scutil --nwi 2>&1
  echo; echo "-- systemextensionsctl list"
  bg_timeout 5 systemextensionsctl list 2>&1
}

register_evidence 900 ev_snapshot "system snapshot (macOS, uptime, reboots, sleep/wake, interfaces, extensions)"

# ─── postmortem ──────────────────────────────────────────────────────────────

# ev_pm_mk Y M D h m [s] → epoch; fails on impossible dates (02-30, 25:00 …).
ev_pm_mk() {
  local Y=$1 M=$((10#$2)) D=$((10#$3)) h=$((10#$4)) m=$((10#$5)) sec=$((10#${6:-0})) ep day
  (( M >= 1 && M <= 12 && D >= 1 && D <= 31 && h <= 23 && m <= 59 && sec <= 59 )) || return 1
  day=$(printf '%04d-%02d-%02d' "$Y" "$M" "$D")
  ep=$(date -j -f '%Y-%m-%d %H:%M:%S' "$(printf '%s %02d:%02d:%02d' "$day" "$h" "$m" "$sec")" +%s 2>/dev/null) || return 1
  [[ $(date -r "$ep" '+%Y-%m-%d') == "$day" ]] || return 1
  printf '%s' "$ep"
}

# ev_pm_parse_time TEXT [DAY] → "EPOCH BARE"
#   TEXT: YYYY-M-D[ |T]HH:MM[:SS] | YYYY-M-D | [today|yesterday] HH:MM[:SS] | HH:MM[:SS]
#   A bare time takes DAY (default today); BARE=1 tells the caller it may move it a day.
ev_pm_parse_time() {
  local t=${1,,} day=${2:-} bare=0 kw='' Y M D ep
  case $t in
    yesterday\ *) kw=$(date -v-1d '+%Y-%m-%d'); t=${t#yesterday } ;;
    today\ *)     kw=$(date '+%Y-%m-%d');       t=${t#today } ;;
  esac
  t=${t#"${t%%[![:space:]]*}"}
  if [[ $t =~ ^([0-9]{1,2}):([0-9]{2})(:([0-9]{2}))?$ ]]; then
    if [[ -n $kw ]]; then day=$kw; else bare=1; day=${day:-$(date '+%Y-%m-%d')}; fi
    IFS=- read -r Y M D <<<"$day"
    ep=$(ev_pm_mk "$Y" "$M" "$D" "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[4]}") || return 1
  elif [[ -z $kw && $t =~ ^([0-9]{4})-([0-9]{1,2})-([0-9]{1,2})([t\ ]+([0-9]{1,2}):([0-9]{2})(:([0-9]{2}))?)?$ ]]; then
    ep=$(ev_pm_mk "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}" \
      "${BASH_REMATCH[5]:-0}" "${BASH_REMATCH[6]:-0}" "${BASH_REMATCH[8]}") || return 1
  else
    return 1
  fi
  printf '%s %s\n' "$ep" "$bare"
}

# ev_pm_window "WHEN" → "START_EPOCH END_EPOCH [NOTE…]"
ev_pm_window() {
  local when=$1 lw=${1,,} now s e n u boot a b r bare note=''
  now=$(date +%s)
  if [[ -z $when ]]; then
    boot=$(sysctl -n kern.boottime 2>/dev/null | sed -nE 's/^[{ ]*sec = ([0-9]+).*/\1/p')
    [[ $boot =~ ^[0-9]{9,}$ ]] || return 1
    if (( now - boot > 86400 )); then
      s=$((now - 43200)) e=$now
      note="the last boot was $(( (now - boot) / 86400 )) days ago, so this looks at the last 12 h instead"
    else
      s=$((boot - 43200)) e=$boot note="the 12 h before the last boot"
    fi
  elif [[ $lw =~ ^([0-9]{1,5})([smhd]?)$ ]]; then
    n=${BASH_REMATCH[1]} u=${BASH_REMATCH[2]:-h}
    case $u in m) n=$((n * 60)) ;; h) n=$((n * 3600)) ;; d) n=$((n * 86400)) ;; esac
    s=$((now - n)) e=$now
  elif [[ $lw == yesterday ]]; then
    read -r s _ < <(ev_pm_parse_time "yesterday 00:00") || return 1
    read -r e _ < <(ev_pm_parse_time "today 00:00") || return 1
  elif [[ $lw == today ]]; then
    read -r s _ < <(ev_pm_parse_time "today 00:00") || return 1
    e=$now
  elif [[ $lw =~ ^(.*[^[:space:]])[[:space:]]+(to|-)[[:space:]]+(.*[^[:space:]])$ ]]; then
    a=${BASH_REMATCH[1]} b=${BASH_REMATCH[3]}
    r=$(ev_pm_parse_time "$a") || return 1; read -r s bare <<<"$r"
    if (( bare && s > now )); then                       # "23:00 to 01:00" at 09:00 = last night
      r=$(ev_pm_parse_time "$a" "$(date -v-1d '+%Y-%m-%d')") || return 1; read -r s bare <<<"$r"
    fi
    r=$(ev_pm_parse_time "$b" "$(date -r "$s" '+%Y-%m-%d')") || return 1; read -r e bare <<<"$r"
    if (( bare && e <= s )); then                         # the end time is on the next day
      r=$(ev_pm_parse_time "$b" "$(date -r "$((s + 86400))" '+%Y-%m-%d')") || return 1; read -r e bare <<<"$r"
    fi
  else
    r=$(ev_pm_parse_time "$when") || return 1; read -r s bare <<<"$r"
    if (( bare && s > now )); then                       # a time later than now means yesterday
      r=$(ev_pm_parse_time "$when" "$(date -v-1d '+%Y-%m-%d')") || return 1; read -r s bare <<<"$r"
    fi
    e=$now
  fi
  [[ -n ${s:-} && -n ${e:-} ]] || return 1
  (( e > now )) && e=$now
  (( s < e )) || return 1
  printf '%s %s %s\n' "$s" "$e" "$note"
}

# ev_pm_step LABEL OUTFILE CMD… — run one log read, show progress on stderr.
ev_pm_step() {
  local label=$1 outf=$2 t0 dt rc n; shift 2
  t0=$SECONDS
  printf '  %s… ' "$label" >&2
  rm -f "$outf.trunc"
  "$@" > "$outf" 2>/dev/null; rc=$?
  n=$(wc -l < "$outf" | tr -d ' ')
  dt=$((SECONDS - t0))
  if (( rc == 124 )); then
    # Incomplete: remember the last timestamp we did get; the analysis stops there.
    awk '/^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] [0-9][0-9]:[0-9][0-9]:[0-9][0-9]/ { l = substr($0, 1, 19) }
         END { print (l == "" ? "-" : l) }' "$outf" > "$outf.trunc"
    printf '%stimed out%s after %ss (%s lines kept, up to %s)\n' "$_Y" "$_N" "$dt" "$n" "$(cat "$outf.trunc")" >&2
  else
    printf '%s lines %s(%ss)%s\n' "$n" "$_D" "$dt" "$_N" >&2
  fi
}

# ev_pm_log START_EPOCH END_EPOCH PREDICATE — a tight unified-log query, run in
# ≤ 24 h chunks (each with its own time limit). Lines outside each chunk are
# dropped: `log show --end` lets post-reboot entries through. Returns 124 if a
# chunk timed out; what came back before that is kept.
ev_pm_log() {
  local a=$1 z=$2 pred=$3 c A Z rc
  while (( a < z )); do
    c=$(( a + 86400 < z ? a + 86400 : z ))
    A=$(date -r "$a" '+%Y-%m-%d %H:%M:%S') Z=$(date -r "$c" '+%Y-%m-%d %H:%M:%S')
    bg_timeout 120 log show --start "$A" --end "$Z" --style compact --predicate "$pred" 2>/dev/null \
      | awk -v A="$A" -v Z="$Z" '/^[0-9][0-9][0-9][0-9]-/ { t = substr($0, 1, 19); if (t >= A && t < Z) print }'
    rc=${PIPESTATUS[0]}
    (( rc == 124 )) && return 124
    a=$c
  done
  return 0
}

# ev_pm_log_starts PREDICATE SINCE_EPOCH → timestamp of the oldest matching
# entry the unified log still holds (empty if none).
ev_pm_log_starts() {
  bg_timeout 30 log show --start "$(date -r "$2" '+%Y-%m-%d %H:%M:%S')" --style compact --predicate "$1" 2>/dev/null \
    | awk '/^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] / { print substr($0, 1, 19); exit }'
}

# ev_pm_epoch "YYYY-MM-DD HH:MM:SS" → epoch
ev_pm_epoch() { date -j -f '%Y-%m-%d %H:%M:%S' "$1" +%s 2>/dev/null; }

ev_pm_adguard_reloads() {
  local d="$HOME/Library/Group Containers/TC3Q7MAJXF.com.adguard.mac/Library/Logs/com.adguard.mac.adguard" f
  for f in "$d"/Adguard-group.1.log "$d"/Adguard-group.log; do
    [[ -f $f ]] || continue
    LC_ALL=C grep -a -E 'Reload (filtering|DNS) configuration started' "$f" | LC_ALL=C tr -d '\000\036'
  done
}

# Turn every raw source into "TIMESTAMP<TAB>KIND<TAB>DETAIL" lines.
ev_pm_normalize() {
  awk '
    function out(ts, k, d) { gsub(/\t/, " ", d); print ts "\t" k "\t" d }
    function ulmsg(s) {
      sub(/^[^ ]+ [^ ]+ +[^ ]+ +[^ ]+ /, "", s)
      if (substr(s, 1, 1) == "[") sub(/^\[[^]]*\] /, "", s)
      return s
    }
    FNR == 1 { src = FILENAME; sub(/.*\//, "", src); sub(/\.log$/, "", src) }
    src == "power" {
      if ($0 !~ /^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] [0-9][0-9]:[0-9][0-9]:[0-9][0-9] [-+][0-9]+ /) next
      ts = substr($0, 1, 19); rest = substr($0, 27); p = index(rest, "\t"); if (!p) next
      typ = substr(rest, 1, p - 1); sub(/ +$/, "", typ); msg = substr(rest, p + 1); sub(/ +$/, "", msg)
      if (typ == "Sleep") out(ts, (msg ~ /^Entering DarkWake/) ? "PWR_DARK" : "PWR_SLEEP", msg)
      else if (typ == "Wake") out(ts, (msg ~ /^DarkWake to FullWake/ || msg ~ /^Wake/) ? "PWR_WAKE" : "PWR_DARK", msg)
      else if (typ == "DarkWake") out(ts, "PWR_DARK", msg)
      else if (typ == "Start") out(ts, "PWR_START", msg)
      next
    }
    src == "boots" {
      if ($1 != "reboot" && $1 != "shutdown") next
      mon = index("JanFebMarAprMayJunJulAugSepOctNovDec", $4); if (!mon || $6 !~ /^[0-9][0-9][0-9][0-9]$/) next
      out(sprintf("%s-%02d-%02d %s:00", $6, (mon + 2) / 3, $5, $7), ($1 == "reboot") ? "BOOT" : "SHUTDOWN", $1)
      next
    }
    src == "agrel" {
      if ($0 !~ /^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] /) next
      ts = substr($0, 1, 19)
      if ($0 ~ /Reload filtering configuration started/) out(ts, "AG_RELOAD_FILTER", "AdGuard: Reload filtering configuration started")
      else if ($0 ~ /Reload DNS configuration started/) out(ts, "AG_RELOAD_DNS", "AdGuard: Reload DNS configuration started")
      next
    }
    $0 !~ /^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9] / { next }
    { ts = substr($0, 1, 19) }
    src == "flows" { print ts "\tFLOW\t"; next }
    src == "mdns"  { print ts "\tMDNS_TO\t"; next }
    src == "tcpm"  { rx = 0; if (match($0, /rxbytes=[0-9]+/)) rx = substr($0, RSTART + 8, RLENGTH - 8); print ts "\tTCPM\t" rx; next }
    src == "dhcp" {
      m = ulmsg($0); k = ""
      if (m ~ /^DHCP en[0-9]+: BOUND/) k = "DHCP_BOUND"
      else if (m ~ /INIT-REBOOT .* timed out/) k = "DHCP_TIMEOUT"
      else if (m ~ /^DHCP .*status = \047server not responding\047/) k = "DHCP_NOREPLY"
      else if (m ~ /^DHCP .*status = \047no server\047/) k = "DHCP_NOSERVER"
      else if (m ~ /^DHCP .*status = \047lease expired\047/) k = "DHCP_EXPIRED"
      else if (m ~ /^DHCP .*status = \047media inactive\047/) k = "DHCP_MEDIA"
      else if (m ~ /^DHCP .*status = \047(success|network changed)\047/) k = ""
      else if (m ~ /^DHCP .*status = \047/) k = "DHCP_STATUS"
      else if (m ~ /^DHCP en[0-9]+: (INIT\/REBOOT|INIT)$/) k = "DHCP_TRY"
      else if (m ~ /^DHCP en[0-9]+: SELECT$/) k = "DHCP_SELECT"
      else if (m ~ /^DHCP en[0-9]+: REQUEST$/) k = "DHCP_REQUEST"
      else if (m ~ /^LINKLOCAL en[0-9]+: setting 169\.254/) k = "DHCP_LL"
      else if (m ~ /^DHCP en[0-9]+: setting /) k = "DHCP_SET"
      else if (m ~ /^DHCP en[0-9]+: removing /) k = "DHCP_REMOVE"
      else if (m ~ /got response for sender/) k = "ARP_OK"
      else if (m ~ /^en[0-9]+ link INACTIVE/) k = "LINK_DOWN"
      else if (m ~ /Wi-Fi switched networks/) k = "WIFI_SWITCH"
      if (k != "") out(ts, k, m)
      next
    }
    src == "wifi" {
      m = ulmsg($0); k = ""
      if (m ~ /\[DISASSOC\] Disassociate succeeded/) { k = "WIFI_DISASSOC"; sub(/, info=.*/, ")", m) }
      else if (m ~ /END REQ \[ASSOC\]/) {
        e = ""; if (match(m, /err=-?[0-9]+/)) e = substr(m, RSTART + 4, RLENGTH - 4)
        k = (e == "" || e == "0") ? "WIFI_ASSOC_OK" : "WIFI_ASSOC_FAIL"; m = "Wi-Fi join request finished, err=" e
      }
      else if (m ~ /interface is OFF/) k = "WIFI_OFF"
      else if (m ~ /[Aa]ssociation (failed|failure)/) k = "WIFI_ASSOC_FAIL"
      if (k != "") out(ts, k, substr(m, 1, 160))
      next
    }
    src == "ne" {
      m = ulmsg($0)
      p = index(m, "status changed to "); if (!p || m ~ /networkprivacy/) next
      st = substr(m, p + 18); sub(/, last stop reason.*/, "", st)
      if (m ~ /AdGuard/) {
        k = (st == "reasserting") ? "AG_REASSERT" : (st == "connected") ? "AG_CONNECTED" : "AG_STATE"
        out(ts, k, "AdGuard proxy " st); next
      }
      if (m ~ /Tailscale/) nm = "Tailscale VPN"
      else if (m ~ /Cisco/) nm = (m ~ /^NESMVPNSession/) ? "Cisco VPN" : (m ~ /^NESMFilterSession/) ? "Cisco socket filter" : (m ~ /^NESMDNSProxySession/) ? "Cisco DNS proxy" : "Cisco proxy"
      else { nm = m; sub(/: status changed.*/, "", nm); sub(/\[Primary Tunnel:/, " ", nm); sub(/:.*/, "", nm) }
      out(ts, "VPN_STATE", nm " " st)
      next
    }
  ' "$@"
}

# ev_pm_analyze DAYS S E BW FACTS TIMELINE < events.tsv  → notable events on stdout
ev_pm_analyze() {
  awk -v days="$1" -v S="$2" -v E="$3" -v BW="$4" -v FACTS="$5" -v TL="$6" '
    BEGIN {
      FS = "\t"
      n = split(days, DL, ",")
      # "DATE=midnight-epoch" per day; on DST-change days also "DATE@HH=epoch" per hour
      for (i = 1; i <= n; i++) if (DL[i] != "") {
        split(DL[i], kv, "=")
        if (index(kv[1], "@")) { HR[kv[1]] = kv[2] + 0; HRDAY[substr(kv[1], 1, 10)] = 1 }
        else { DAY[kv[1]] = kv[2] + 0; DN++; DNAME[DN] = kv[1] }
      }
      W = E - S; NM = int((W + 59) / 60)
      OFF = clocksec(S) % BW            # buckets start on round clock times
      NB = int((W + OFF + BW - 1) / BW)
      pst = "?"; ipok = -1; nch = 0; N = 0; started = 0
    }
    # local "YYYY-MM-DD HH:MM:SS" → seconds since the window start (DST-aware)
    function rel(ts,  d, h) {
      d = substr(ts, 1, 10); if (!(d in DAY)) return "x"
      if (d in HRDAY) { h = d "@" substr(ts, 12, 2); if (h in HR) return HR[h] + substr(ts, 15, 2) * 60 + substr(ts, 18, 2) - S }
      return DAY[d] + substr(ts, 12, 2) * 3600 + substr(ts, 15, 2) * 60 + substr(ts, 18, 2) - S
    }
    # epoch → local seconds since midnight; sets CLKDATE
    function clocksec(a,  i, best, bd, hh, hb, hk) {
      best = -1
      for (i = 1; i <= DN; i++) if (DAY[DNAME[i]] <= a && DAY[DNAME[i]] > best) { best = DAY[DNAME[i]]; bd = DNAME[i] }
      CLKDATE = bd
      if (best < 0) return 0
      if (bd in HRDAY) {
        hb = -1
        for (hh = 0; hh < 24; hh++) { hk = bd "@" sprintf("%02d", hh); if ((hk in HR) && HR[hk] <= a && HR[hk] > hb) { hb = HR[hk]; HH = hh } }
        if (hb >= 0) return HH * 3600 + (a - hb) % 3600
      }
      return a - best
    }
    function clock(t,  c) { c = clocksec(S + t); return sprintf("%02d:%02d", int(c / 3600), int((c % 3600) / 60)) }
    function pstate(k) { return (k == "PWR_WAKE" || k == "PWR_START" || k == "BOOT") ? "awake" : (k == "PWR_DARK") ? "dark" : "asleep" }
    function addto(arr, b, s) { if (index("|" arr[b] "|", "|" s "|") == 0) arr[b] = (arr[b] == "" ? s : arr[b] "|" s) }
    function pf(k, v) { print k "=" v > FACTS }
    function fsum(arr, a, z,  s, j) { s = 0; if (a < 0) a = 0; if (z >= NM) z = NM - 1; for (j = a; j <= z; j++) s += arr[j]; return s }
    function resume(a,  j) { for (j = a; j < NM; j++) if (FL[j]) return j; return NM }
    function allok(a, z,  j) { if (a < 0) a = 0; if (z >= NM) z = NM - 1; if (a > z) return 0; for (j = a; j <= z; j++) if (!AWM[j] || !IPM[j]) return 0; return 1 }
    {
      t = rel($1); if (t == "x") next
      k = $2
      if (t < 0) {
        if (k ~ /^PWR_/ || k == "BOOT" || k == "SHUTDOWN") pst = pstate(k)
        if (k == "DHCP_BOUND") { ipok = 1; PREBOUND = $1 }
        else if (k == "DHCP_SET") ipok = 1
        else if (k == "AG_REASSERT") PREAG = $1
        else if (k ~ /^(DHCP_EXPIRED|DHCP_REMOVE|DHCP_NOSERVER|DHCP_LL|DHCP_MEDIA|LINK_DOWN)$/) ipok = 0
        next
      }
      if (t >= W && !((k == "BOOT" || k == "SHUTDOWN") && t < W + 900)) next
      if (!started) { started = 1; IP0 = pst; II0 = ipok }
      m = int(t / 60); b = int((t + OFF) / BW); inb = (t < W)
      if (inb && k !~ /^(PWR_|BOOT$|SHUTDOWN$|AG_RELOAD)/) NUL++   # unified-log entries in the window
      if (k == "FLOW")    { if (inb) { FL[m]++; FB[b]++; NFLOW++ } next }
      if (k == "MDNS_TO") { if (inb) { MD[m]++; MB[b]++; NMDNS++ } next }
      if (k == "TCPM")    { if (inb) { TM[m]++; TB[b]++; TRX[b] += $3; NTCPM++ } next }
      N++; T[N] = t; TS[N] = $1; K[N] = k; X[N] = $3
      op = pst; oi = ipok
      if (k ~ /^PWR_/ || k == "BOOT" || k == "SHUTDOWN") {
        if (k == "PWR_WAKE") { WK[b]++; NWAKE++ } else if (k == "PWR_DARK") { DK[b]++; NDARK++ }
        else if (k == "PWR_SLEEP") SL[b]++
        else { RB[b]++; if (k == "BOOT") NBOOT++ }
        pst = pstate(k)
      }
      if (k == "DHCP_BOUND" || k == "DHCP_SET") ipok = 1
      else if (k ~ /^(DHCP_EXPIRED|DHCP_REMOVE|DHCP_NOSERVER|DHCP_LL|DHCP_MEDIA|LINK_DOWN)$/) ipok = 0
      PST[N] = pst
      if (pst != op || ipok != oi) { nch++; CT[nch] = t; CP[nch] = pst; CI[nch] = ipok }
      if (!inb) next
      if (k == "DHCP_BOUND") addto(TAG, b, "lease OK")
      else if (k == "DHCP_NOREPLY") addto(TAG, b, "renewal: no reply")
      else if (k == "DHCP_EXPIRED") addto(TAG, b, "LEASE EXPIRED")
      else if (k == "DHCP_NOSERVER") addto(TAG, b, "no DHCP server")
      else if (k == "DHCP_STATUS") addto(TAG, b, "DHCP error")
      else if (k == "DHCP_LL") addto(TAG, b, "169.254 self-assigned")
      else if (k == "DHCP_TRY") addto(TRY, b, "asking")
      else if (k == "LINK_DOWN") addto(TAG, b, "link down")
      else if (k == "WIFI_SWITCH") addto(TAG, b, "network switch")
      else if (k == "WIFI_OFF") addto(TAG, b, "Wi-Fi off")
      else if (k == "WIFI_ASSOC_FAIL") { addto(TAG, b, "join failed"); NASSOCF++ }
      else if (k == "AG_RELOAD_FILTER") addto(MARK, b, "AdGuard filter reload")
      else if (k == "AG_STATE") addto(MARK, b, X[N])
      else if (k == "VPN_STATE") addto(MARK, b, X[N])
      if (k == "LINK_DOWN" && PST[N] == "awake") NLINKDOWN++
    }
    END {
      if (!started) { IP0 = pst; II0 = ipok }
      # per-minute and per-bucket power / address state
      ci = 1; cp = IP0; cii = II0; pb = -1
      for (mm = 0; mm < NM; mm++) {
        s0 = cp; i0 = cii; lim = (mm + 1) * 60
        while (ci <= nch && CT[ci] < lim) { cp = CP[ci]; cii = CI[ci]; ci++ }
        AWM[mm] = (s0 == "awake" && cp == "awake"); IPM[mm] = (i0 == 1 && cii == 1)
        bb = int((mm * 60 + OFF) / BW)
        if (bb != pb) { BST[bb] = s0; pb = bb }
        BIP[bb] = cii
      }

      # ── timeline
      printf "  %-5s  %-15s %-40s %7s %6s %5s  %s\n", "time", "power", "Wi-Fi / DHCP", "AdGuard", "DNS", "TCP", "other" > TL
      printf "  %-5s  %-15s %-40s %7s %6s %5s\n", "", "", "", "flows", "t/out", "stats" > TL
      lastday = ""
      for (b = 0; b < NB; b++) {
        hh = clock(b * BW - OFF)
        if (CLKDATE != lastday) { printf "  ── %s\n", CLKDATE > TL; lastday = CLKDATE }
        if (RB[b]) pw = "REBOOT"
        else if (WK[b]) pw = "woke up" (SL[b] ? ", slept" : "")
        else if (DK[b]) pw = "dark wake" (DK[b] > 1 ? " x" DK[b] : "")
        else if (SL[b] && BST[b] == "awake") pw = "went to sleep"
        else pw = (BST[b] == "?" ? "" : BST[b] == "dark" ? "dark wake" : BST[b])
        net = TAG[b]; gsub(/\|/, ", ", net)
        if (net == "" && TRY[b] != "") net = "asking for a lease"
        if (net == "" && BIP[b] == 0) net = "no IPv4 address"
        if (length(net) > 40) net = substr(net, 1, 39) "~"
        tcp = TB[b] ? TB[b] (TRX[b] == 0 ? "!" : "") : "."
        mk = MARK[b]; gsub(/\|/, ", ", mk)
        if (TB[b] && TRX[b] == 0) mk = "TCP stalled (0 bytes in)" (mk == "" ? "" : ", " mk)
        if (length(mk) > 60) mk = substr(mk, 1, 59) "~"
        printf "  %-5s  %-15s %-40s %7s %6s %5s  %s\n", hh, pw, net, (FB[b] ? FB[b] : "."), (MB[b] ? MB[b] : "."), tcp, mk > TL
      }

      # ── DHCP outage episodes. One starts at a DHCP failure and ends at the
      # next BOUND, the next reboot, or the window end. One that recovered
      # within 2 min is a blip. The longest real episode (the later one on a
      # tie) is the one described.
      ne_ = 0; i = 1
      while (i <= N) {
        if (!(T[i] < W && K[i] ~ /^DHCP_(NOREPLY|TIMEOUT|NOSERVER|EXPIRED|STATUS)$/)) { i++; continue }
        r = 0; bt = 0
        for (j = i + 1; j <= N; j++) { if (K[j] == "DHCP_BOUND") { r = j; break } if (K[j] == "BOOT") { bt = j; break } }
        ne_++; EF[ne_] = i; ER[ne_] = r; EB[ne_] = bt
        ee = r ? T[r] : bt ? T[bt] : W; if (ee > W) ee = W
        ED[ne_] = ee - T[i]; EBLIP[ne_] = (r && T[r] - T[i] <= 120)
        i = (r ? r : bt ? bt : N) + 1
      }
      M = 0; nblip = 0; fb = 0
      for (q = 1; q <= ne_; q++) {
        if (EBLIP[q]) { nblip++; if (!fb) fb = q; continue }
        if (!M || ED[q] >= ED[M]) M = q
      }
      pf("dhcp_episodes", ne_ - nblip); pf("dhcp_blips", nblip)
      if (fb) { pf("blip_ts", TS[EF[fb]]); pf("blip_dur", ED[fb]) }
      pf("dhcp_fail", M ? 1 : 0)
      if (M) {
        F = EF[M]; R = ER[M]; BT = EB[M]
        endi = R ? R : BT ? BT : N
        LB = 0; for (i = F - 1; i >= 1; i--) if (K[i] == "DHCP_BOUND") { LB = i; break }
        pf("dhcp_dur", ED[M])
        pf("lb_ts", LB ? TS[LB] : PREBOUND); pf("lb_inwin", LB ? 1 : 0); if (LB) pf("lb_msg", X[LB])
        RC = R; if (!RC) for (i = endi + 1; i <= N; i++) if (K[i] == "DHCP_BOUND") { RC = i; break }
        pf("rec_ts", RC ? TS[RC] : "")
        FT = 0; nnr = 0; nns = 0; nexp = 0; narp = 0; nsel = 0; nmed = 0; nsw = 0; nfail = 0; nlinkc = 0; noth = 0
        for (i = (LB ? LB + 1 : 1); i <= endi; i++) {
          k = K[i]
          if (k == "DHCP_TRY" && !FT) FT = i
          if (k == "DHCP_TIMEOUT" && !FTO) FTO = i
          if (k == "DHCP_NOREPLY") { nnr++; if (!FNR_) FNR_ = i; LNR = i }
          if (k == "DHCP_NOSERVER") { nns++; if (!FNS) FNS = i; LNS = i }
          if (k == "DHCP_EXPIRED") { nexp++; if (!FEX) FEX = i }
          if (k == "DHCP_STATUS") { noth++; if (!FOT) FOT = i }
          if (k == "DHCP_LL" && !FLL) FLL = i
          if (k == "ARP_OK") narp++
          if (k == "DHCP_SELECT" || k == "DHCP_REQUEST") {   # an Offer heard; skip the ones that led to a lease
            ok = 0; for (j = i + 1; j <= N && T[j] <= T[i] + 10; j++) if (K[j] == "DHCP_BOUND") { ok = 1; break }
            if (!ok) nsel++
          }
          if (k == "DHCP_MEDIA" || k == "LINK_DOWN") nmed++
          if (k == "WIFI_SWITCH") nsw++
          if (k ~ /^DHCP_(NOREPLY|NOSERVER|EXPIRED|STATUS)$/) {
            # link-caused: within 150 s of a Wi-Fi drop / re-join (configd gives
            # up on a fresh network ~65-70 s after joining it)
            nfail++
            for (j = i - 1; j >= 1 && T[j] >= T[i] - 150; j--) if (K[j] ~ /^(LINK_DOWN|DHCP_MEDIA|WIFI_OFF|WIFI_ASSOC_FAIL|WIFI_SWITCH|WIFI_DISASSOC)$/) { nlinkc++; break }
          }
        }
        if (FT) { pf("first_try_ts", TS[FT]); pf("first_try_power", PST[FT]) }
        if (FTO) { pf("first_timeout_ts", TS[FTO]); pf("first_timeout_msg", X[FTO]) }
        pf("noreply_n", nnr); if (FNR_) { pf("noreply_first", TS[FNR_]); pf("noreply_last", TS[LNR]); pf("noreply_msg", X[FNR_]) }
        pf("noserver_n", nns); if (FNS) { pf("noserver_first", TS[FNS]); pf("noserver_last", TS[LNS]); pf("noserver_msg", X[FNS]) }
        if (FEX) { pf("expired_ts", TS[FEX]); pf("expired_msg", X[FEX]) }
        if (FOT) { pf("other_ts", TS[FOT]); pf("other_msg", X[FOT]) }
        if (FLL) { pf("ll_ts", TS[FLL]); a = X[FLL]; sub(/.*setting /, "", a); sub(/ .*/, "", a); pf("ll_addr", a) }
        pf("arp_n", narp); pf("selreq_n", nsel); pf("media_n", nmed); pf("switch_n", nsw)
        pf("fail_n", nfail); pf("linkcaused_n", nlinkc)
        pf("first_fail_ts", TS[F]); pf("first_fail_power", PST[F])
        fm = int(T[F] / 60); lm = int(((R || BT) ? T[endi] : W) / 60)
        pf("flows_after_fail", fsum(FL, fm, lm))
        if (BT) {
          pf("boot_ts", TS[BT])
          for (i = BT - 1; i > F; i--) if (K[i] == "SHUTDOWN") { pf("shutdown_ts", TS[i]); break }
        }
        # Probable trigger: AdGuard re-asserting / reloading its proxy within
        # 60 s before (or in the same second as) the first DHCP attempt that
        # never completed, else the first failure. Correlation only.
        tg = FT ? FT : F; tr = 0
        for (i = 1; i <= N && T[i] <= T[tg]; i++) if ((K[i] == "AG_REASSERT" || K[i] == "AG_RELOAD_FILTER") && T[i] >= T[tg] - 60) tr = i
        if (tr) {
          pf("trig_ts", TS[tr]); pf("trig_msg", X[tr]); pf("trig_target_ts", TS[tg])
          pf("trig_target", FT ? "the DHCP renewal that never got a reply began" : "the first DHCP failure")
          pf("trig_gap", T[tg] - T[tr])
          pv = PREAG
          for (j = tr - 1; j >= 1; j--) if (K[j] == "AG_REASSERT" && T[tr] - T[j] > 120) { pv = TS[j]; break }
          if (pv != "") pf("trig_prev_ts", pv)
        }
      }

      # ── AdGuard wedge right after a reload / re-assert (incident 2)
      for (i = 1; i <= N; i++) {
        if (T[i] >= W || (K[i] != "AG_RELOAD_FILTER" && K[i] != "AG_REASSERT")) continue
        mm = int(T[i] / 60)
        before = fsum(FL, mm - 5, mm - 1); after = fsum(FL, mm + 1, mm + 5)
        if (before >= 3 && after == 0 && allok(mm + 1, mm + 5)) {
          bad = 0; for (j = 1; j <= N; j++) if (K[j] ~ /^DHCP_(NOREPLY|NOSERVER|EXPIRED|STATUS|TIMEOUT)$/ && T[j] > T[i] - 600 && T[j] < T[i] + 300) bad = 1
          if (bad) continue
          pf("reload_wedge_ts", TS[i]); pf("reload_wedge_kind", K[i]); pf("reload_wedge_msg", X[i])
          pf("reload_wedge_before", before); pf("reload_wedge_mdns", fsum(MD, mm, mm + 10)); pf("reload_wedge_tcpm", fsum(TM, mm, mm + 10))
          z = resume(mm + 1); pf("reload_wedge_dur", z * 60 - T[i]); pf("reload_wedge_end", z < NM ? clock(z * 60) : "")
          break
        }
      }

      # ── AdGuard wedge after a Wi-Fi network switch (incident 1)
      for (i = 1; i <= N; i++) {
        if (T[i] >= W || K[i] != "WIFI_SWITCH") continue
        jb = 0; for (j = i + 1; j <= N && T[j] <= T[i] + 180; j++) if (K[j] == "DHCP_BOUND" || K[j] == "DHCP_SET") { jb = j; break }
        if (!jb) continue
        mb = int(T[jb] / 60); after = fsum(FL, mb + 1, mb + 10)
        aw = 0; for (j = mb + 1; j <= mb + 10 && j < NM; j++) if (AWM[j] && IPM[j]) aw++
        if (aw >= 8 && after == 0) {
          woke = 0; for (j = i; j >= 1 && T[j] >= T[i] - 600; j--) if (K[j] == "PWR_WAKE") woke = 1
          pf("switch_wedge_ts", TS[i]); pf("switch_wedge_bound", TS[jb]); pf("switch_wedge_woke", woke)
          pf("switch_wedge_mdns", fsum(MD, mb, mb + 10)); pf("switch_wedge_tcpm", fsum(TM, mb, mb + 10))
          z = resume(mb + 1); pf("switch_wedge_dur", z * 60 - T[i]); pf("switch_wedge_end", z < NM ? clock(z * 60) : "")
          break
        }
      }

      # ── awake, with an address, yet AdGuard opened nothing for 10+ minutes
      run = 0
      for (mm = 0; mm <= NM; mm++) {
        if (mm < NM && AWM[mm] && IPM[mm] && !FL[mm]) { if (!run) rs = mm; run++; continue }
        if (run >= 10) {
          pf("silent_from", clock(rs * 60)); pf("silent_to", clock(mm * 60)); pf("silent_min", run); pf("silent_mdns", fsum(MD, rs, mm - 1))
          pf("silent_before", fsum(FL, rs - 5, rs - 1))
          break
        }
        run = 0
      }

      # ── DNS timeouts while the rest worked
      dn = 0; for (mm = 0; mm < NM; mm++) if (AWM[mm] && IPM[mm] && FL[mm]) { dn += MD[mm]; if (MD[mm] && dnf == "") dnf = clock(mm * 60) }
      pf("dns_to_up", dn); pf("dns_to_first", dnf)

      pf("n_events", NUL + 0)
      pf("n_flows", NFLOW + 0); pf("n_mdns", NMDNS + 0); pf("n_tcpm", NTCPM + 0)
      pf("n_wake", NWAKE + 0); pf("n_dark", NDARK + 0); pf("n_boot", NBOOT + 0)
      pf("n_assoc_fail", NASSOCF + 0); pf("n_linkdown_awake", NLINKDOWN + 0)

      # ── notable events, consecutive repeats collapsed
      for (i = 1; i <= N; i++) {
        k = K[i]; g = ""; lab = ""
        if (k == "DHCP_BOUND") { g = k; lab = "DHCP lease confirmed (BOUND)" }
        else if (k == "DHCP_NOREPLY") { g = k; lab = "DHCP renewal timed out: \047server not responding\047" }
        else if (k == "DHCP_EXPIRED") { g = k; lab = "DHCP lease EXPIRED: the Mac lost its IP address" }
        else if (k == "DHCP_NOSERVER") { g = k; lab = "DHCP gave up: \047no server\047 (no usable Offer heard)" }
        else if (k == "DHCP_STATUS") { g = k; lab = X[i] }
        else if (k == "DHCP_LL") { g = k; lab = "self-assigned a 169.254 address (no DHCP): " X[i] }
        else if (k == "WIFI_SWITCH") { g = k; lab = "Wi-Fi switched networks" }
        else if (k == "LINK_DOWN") { g = k; lab = "Wi-Fi link went down" }
        else if (k == "WIFI_OFF") { g = k; lab = "Wi-Fi turned off" }
        else if (k == "WIFI_ASSOC_FAIL") { g = k; lab = "Wi-Fi join failed: " X[i] }
        else if (k == "AG_RELOAD_FILTER") { g = k; lab = "AdGuard reloaded its filters" }
        else if (k == "AG_STATE" || k == "VPN_STATE") { g = "NE"; lab = X[i] }
        else if (k == "PWR_WAKE") { g = k; lab = "woke up (full wake: lid / keyboard)" }
        else if (k == "PWR_START") { g = k; lab = "macOS power manager started (boot)" }
        else if (k == "SHUTDOWN") { g = k; lab = "shutdown" }
        else if (k == "BOOT") { g = k; lab = "reboot" }
        if (i == FT && FT && (!F || FT < F)) { g = "FT"; lab = "first DHCP renewal after the last good lease; it never completed" (PST[i] == "dark" ? " (during a dark wake)" : "") }
        if (g == "") continue
        if (g == "NE" && pg == "NE") {   # VPN / proxy state changes: one line per second
          if (substr(TS[i], 1, 19) == substr(plast, 1, 19)) { if (index(plab, lab) == 0) plab = plab "; " lab; continue }
          flushev(); pg = g; pc = 1; pts = TS[i]; plab = lab; plast = TS[i]; continue
        }
        if (g == pg) { pc++; plast = TS[i]; continue }
        if (pg != "") flushev()
        pg = g; pc = 1; pts = TS[i]; plab = lab; plast = TS[i]
      }
      if (pg != "") flushev()
    }
    function flushev() {
      if (substr(pts, 1, 10) != evday) { evday = substr(pts, 1, 10); printf "  ── %s\n", evday }
      printf "  %s  %s%s\n", substr(pts, 12, 8), plab, (pc > 1 ? sprintf("  (x%d, last %s)", pc, substr(plast, 12, 8)) : "")
    }
  '
}

# ev_pm_t "YYYY-MM-DD HH:MM:SS" → "HH:MM:SS" (with the date if not the window's first day)
ev_pm_t() {
  local ts=$1 day0=$2
  [[ -z $ts ]] && return 0
  if [[ ${ts:0:10} == "$day0" ]]; then printf '%s' "${ts:11:8}"; else printf '%s %s' "${ts:5:5}" "${ts:11:8}"; fi
}

ev_times() { if [[ $1 == 1 ]]; then printf 'once'; else printf '%s times' "$1"; fi; }

# ev_pm_days START END → the day map ev_pm_analyze needs: "DATE=midnight-epoch,"
# for every day around the window, plus "DATE@HH=epoch," for each hour of a
# day whose length isn't 24 h (DST changes).
ev_pm_days() {
  local ep d mid late hh out=''
  for (( ep = $1 - 3 * 86400; ep <= $2 + 86400; ep += 86400 )); do
    d=$(date -r "$ep" '+%Y-%m-%d')
    mid=$(ev_pm_epoch "$d 00:00:00") late=$(ev_pm_epoch "$d 23:00:00")
    out+="$d=$mid,"
    if (( late - mid != 23 * 3600 )); then
      for hh in 00 01 02 03 04 05 06 07 08 09 10 11 12 13 14 15 16 17 18 19 20 21 22 23; do
        out+="$d@$hh=$(ev_pm_epoch "$d $hh:00:00"),"
      done
    fi
  done
  printf '%s' "$out"
}

# ev_pm_pkt_short CLASS → the verdict sentence for a packet-level DHCP failure class
ev_pm_pkt_short() {
  case $1 in
    DHCP_REPLIES_DROPPED) printf '%s' "the Mac stopped hearing DHCP replies (router fine, the replies were lost inside this Mac)" ;;
    DHCP_NO_OFFER)        printf '%s' "the router stopped answering DHCP (no reply reached the Mac)" ;;
    DHCP_NAK)             printf '%s' "the router refused the Mac's DHCP request (NAK)" ;;
    DHCP_IP_CONFLICT)     printf '%s' "another device was already using the address the router gave this Mac" ;;
    DHCP_CLIENT_SILENT)   printf '%s' "the Mac's DHCP client stopped sending requests (a fault inside this Mac)" ;;
    *) return 1 ;;
  esac
}

# ev_pm_pkt_weigh CLASS WHERE — set the packet class against the log verdict.
# Uses ev_postmortem's locals (code, short, rec) through bash's dynamic scope.
# Packets are direct proof, so for DHCP verdicts (and for ones the logs
# couldn't make) the packet class wins.
ev_pm_pkt_weigh() {
  local cls=$1 where=$2 ps
  [[ $cls == DHCP_* ]] || return 0
  if [[ $cls == "$code" ]]; then
    rec+=("The packets confirm the verdict: $where shows $cls on the wire.")
  elif ps=$(ev_pm_pkt_short "$cls"); then
    if [[ $code == DHCP_* || $code == NO_DATA || $code == UNCLEAR || $code == NONE ]]; then
      rec+=("The packets overrule the logs: $where shows $cls on the wire, while the logs alone said $code. The verdict follows the packets.")
      code=$cls short="$ps (proved by netfix's packet recording)"
    else
      rec+=("${where^} also shows $cls on the wire, next to the $code verdict from the logs.")
    fi
  elif [[ $cls == DHCP_OK && $code == DHCP_* ]]; then
    rec+=("The packets overrule the logs: $where shows a normal DHCP exchange (DHCP_OK), so DHCP worked on the wire; the logs alone said $code.")
    code=UNCLEAR short="the logs pointed at DHCP, but netfix's packet recording shows DHCP working"
  else
    rec+=("${where^} shows $cls on the wire.")
  fi
}

# ev_pm_recorder RUNDIR KEEP_PCAP — packet evidence from 95-watch.sh's
# recorder, appended to ev_postmortem's rec[] (dynamic scope; also reads F,
# day0, s_req, e_req and may change code/short). Bounded to about 20 s.
ev_pm_recorder() {
  local dir=$1 keep=$2 ff_e='' ln ist iend idir isum icls best='' bcls='' ringf mac pcls installed=0 k
  declare -F watch_pcap_window >/dev/null && declare -F watch_incidents_between >/dev/null || return 0
  if declare -F watch_installed >/dev/null; then
    watch_installed >/dev/null 2>&1 && installed=1
  else
    if declare -F watch__plist >/dev/null && [[ -e $(watch__plist) ]]; then installed=1; fi
    declare -F watch_ring_dir >/dev/null && [[ -d $(watch_ring_dir) ]] && installed=1
  fi
  [[ -n ${F[first_fail_ts]:-} ]] && ff_e=$(ev_pm_epoch "${F[first_fail_ts]}")

  # 1. Incidents the watcher saved in the window: each carries its own DHCP
  #    classification from the packets.
  local inc=()
  mapfile -t inc < <(bg_timeout 5 watch_incidents_between "$s_req" "$e_req" 2>/dev/null)
  for ln in "${inc[@]+"${inc[@]}"}"; do
    IFS=$'\t' read -r ist idir isum <<<"$ln"
    [[ $ist =~ ^[0-9]+$ && -n $idir ]] || continue
    icls=$(awk -F= '$1 == "dhcp_class" { print $2; exit }' "$idir/meta" 2>/dev/null)
    [[ $isum =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}\ [0-9:]{8}:\ (.*)$ ]] && isum=${BASH_REMATCH[1]}
    rec+=("$(ev_pm_t "$(date -r "$ist" '+%Y-%m-%d %H:%M:%S')" "$day0"): ${isum:-incident} (packets: ${icls:-?}; evidence in $idir)")
    # The incident's own `netfix --check` may have caught the Mac losing
    # packets itself (ev_postmortem explains those codes; pm_mac is its local).
    for k in MAC_INBOUND_DROPPED MAC_PROBES_NOT_SENT; do
      grep -q "\[$k\]" "$idir/summary.txt" "$idir/check.txt" 2>/dev/null && [[ " ${pm_mac-} " != *" $k "* ]] && pm_mac+=" $k"
    done
    [[ $icls == DHCP_* ]] || continue
    if [[ -n $ff_e ]]; then
      # Weigh only an incident whose packets cover the first DHCP failure:
      # they start 15 min before the incident and end when it recovered
      # (else ended, else when it was last written). A missing end is NOT
      # "still going".
      iend=''
      for k in recovered ended; do
        iend=$(awk -F= -v k="$k" '$1 == k { print $2; exit }' "$idir/meta" 2>/dev/null)
        [[ $iend =~ ^[0-9]+$ ]] && break
        iend=''
      done
      [[ -n $iend ]] || iend=$(stat -f %m "$idir/meta" 2>/dev/null)
      [[ $iend =~ ^[0-9]+$ ]] || iend=$ist
      (( ist - 900 <= ff_e && ff_e <= iend )) || continue
      [[ -n $best ]] || { best=$ist bcls=$icls; }
    else
      best=$ist bcls=$icls   # no DHCP failure in the logs: the latest incident
    fi
  done
  if [[ -n $best ]]; then
    ev_pm_pkt_weigh "$bcls" "the incident the watcher recorded at $(ev_pm_t "$(date -r "$best" '+%Y-%m-%d %H:%M:%S')" "$day0")"
    return 0
  fi

  # 2. No incident covers the first DHCP failure; the packet ring still may.
  if [[ -n $ff_e ]] && declare -F dhcp_pcap_classify >/dev/null; then
    ringf="$dir/ring.pcap"
    if bg_timeout 12 watch_pcap_window $(( ff_e - 300 )) $(( ff_e + 600 )) "$ringf" 2>/dev/null; then
      mac=''
      declare -F watch_mac_at >/dev/null && mac=$(bg_timeout 3 watch_mac_at $(( ff_e - 300 )) 2>/dev/null)
      [[ -n $mac ]] || mac=$(cat "$(watch_dir)/mac" 2>/dev/null)
      pcls=$(bg_timeout 8 dhcp_pcap_classify "$ringf" "$mac" 2>/dev/null | awk -F= '$1 == "class" { print $2; exit }')
      if [[ -n $pcls ]] && mv -f "$ringf" "$keep" 2>/dev/null; then
        rec+=("The packet ring covers the first DHCP failure ($(ev_pm_t "${F[first_fail_ts]}" "$day0"), from 5 min before to 10 min after): $pcls. Saved as $keep (netfix --pcap $keep).")
        ev_pm_pkt_weigh "$pcls" "the packet ring around $(ev_pm_t "${F[first_fail_ts]}" "$day0")"
        return 0
      fi
    fi
    rm -f "$ringf"
  fi

  # 3. Nothing recorded.
  (( ${#inc[@]} )) && return 0
  (( installed )) || rec+=("No packet recording covers this window (turn it on with \`netfix --watch on\`).")
  return 0
}

ev_postmortem() {
  local when="$*" win s e S E dir days bw rpt short day0 k v nsteps=10 i=0 note=''
  local cov='' cov_e=0 e_req s_req src lt lte notes=()
  local -A F=()
  if ! win=$(ev_pm_window "$when"); then
    echo "netfix --postmortem: can't read the time window '$when'." >&2
    echo "  use e.g.  netfix --postmortem            (the 12 h before the last boot)" >&2
    echo "            netfix --postmortem 3h         (also 90m, 2d)" >&2
    echo "            netfix --postmortem \"yesterday 23:00 to 01:30\"" >&2
    echo "            netfix --postmortem \"2026-12-08 00:00 to 2026-12-08 08:26\"" >&2
    return 2
  fi
  read -r s e note <<<"$win"
  if (( e - s > 72 * 3600 )); then
    notes+=("The window was longer than 72 h; only its last 72 h were read.")
    s=$((e - 72 * 3600))
  fi
  s_req=$s e_req=$e
  S=$(date -r "$s" '+%Y-%m-%d %H:%M:%S') E=$(date -r "$e" '+%Y-%m-%d %H:%M:%S')
  dir="$RUN_DIR/postmortem"; rm -rf "$dir"; mkdir -p "$dir"

  info "${_B}netfix postmortem${_N} — $S → $E ($(( (e - s) / 3600 ))h$(( (e - s) % 3600 / 60 ))m${note:+, $note})" >&2
  info "${_D}reading the logs (one tight query per subsystem)…${_N}" >&2
  ev_pm_step "[$((++i))/$nsteps] how far back the system log goes" "$dir/coverage.txt" \
    ev_pm_log_starts 'process == "configd"' $((s - 30 * 86400))
  ev_pm_step "[$((++i))/$nsteps] sleep / wake history (pmset)" "$dir/power.log" bg_timeout 30 pmset -g log
  ev_pm_step "[$((++i))/$nsteps] reboots" "$dir/boots.log" bg_timeout 5 last -y reboot
  ev_pm_step "[$((++i))/$nsteps] DHCP, Wi-Fi link, network switches (configd)" "$dir/dhcp.log" \
    ev_pm_log $((s - 6 * 3600)) "$e" 'process == "configd" AND (eventMessage CONTAINS "DHCP en" OR eventMessage CONTAINS "LINKLOCAL en" OR eventMessage CONTAINS "switched networks" OR eventMessage CONTAINS " link INACTIVE")'
  ev_pm_step "[$((++i))/$nsteps] Wi-Fi joins / drops (airportd)" "$dir/wifi.log" \
    ev_pm_log "$s" "$e" 'process == "airportd" AND (eventMessage CONTAINS "[DISASSOC] Disassociate succeeded" OR eventMessage CONTAINS "END REQ [ASSOC]" OR eventMessage CONTAINS "interface is OFF" OR eventMessage CONTAINS "ssociation failed")'
  ev_pm_step "[$((++i))/$nsteps] AdGuard / Cisco / Tailscale session changes" "$dir/ne.log" \
    ev_pm_log $((s - 6 * 3600)) "$e" 'process == "nesessionmanager" AND eventMessage CONTAINS "status changed to"'
  ev_pm_step "[$((++i))/$nsteps] connections AdGuard opened" "$dir/flows.log" \
    ev_pm_log "$s" "$e" 'process == "com.adguard.mac.adguard.network-extension" AND eventMessage CONTAINS "New flow:"'
  ev_pm_step "[$((++i))/$nsteps] DNS lookups that timed out (mDNSResponder)" "$dir/mdns.log" \
    ev_pm_log "$s" "$e" 'process == "mDNSResponder" AND eventMessage CONTAINS "timing out"'
  ev_pm_step "[$((++i))/$nsteps] TCP health reports (symptomsd)" "$dir/tcpm.log" \
    ev_pm_log "$s" "$e" 'process == "symptomsd" AND eventMessage CONTAINS "TCP metrics"'
  ev_pm_step "[$((++i))/$nsteps] AdGuard filter reloads (its own log)" "$dir/agrel.log" ev_pm_adguard_reloads

  # Coverage: the unified log drops old entries (configd's DHCP lines only go
  # back about a day here). Judge only the part of the window it still covers.
  cov=$(head -1 "$dir/coverage.txt" 2>/dev/null)
  [[ -n $cov ]] && cov_e=$(ev_pm_epoch "$cov")
  if [[ -z $cov ]] || (( cov_e >= e )); then
    s=$e   # nothing covered
  elif (( cov_e > s )); then
    s=$(( cov_e - cov_e % 60 ))
    notes+=("The system log only covers from $(date -r "$s" '+%m-%d %H:%M') (older entries have been deleted); the part of the window before that can't be judged.")
  fi
  # A query that timed out is incomplete: stop the analysis at its last entry.
  for src in dhcp wifi ne flows mdns tcpm; do
    [[ -f $dir/$src.log.trunc ]] || continue
    lt=$(cat "$dir/$src.log.trunc")
    if [[ $lt == - ]]; then lte=$s; else lte=$(ev_pm_epoch "$lt"); fi
    (( lte < e )) && e=$lte
    case $src in
      dhcp) src="DHCP (configd)" ;; wifi) src="Wi-Fi (airportd)" ;; ne) src="AdGuard/VPN session" ;;
      flows) src="AdGuard connections" ;; mdns) src="DNS timeout" ;; tcpm) src="TCP health" ;;
    esac
    notes+=("The $src log query timed out, so the analysis stops at $(date -r "$e" '+%m-%d %H:%M') (its last entry); later trouble isn't covered.")
  done
  (( e < s )) && e=$s
  S=$(date -r "$s" '+%Y-%m-%d %H:%M:%S') E=$(date -r "$e" '+%Y-%m-%d %H:%M:%S')
  day0=${E:0:10}   # times on the window's last day print bare; earlier days get MM-DD
  bw=600; (( e - s > 86400 )) && bw=1800; (( e - s > 172800 )) && bw=3600
  days=$(ev_pm_days "$s" "$e")

  : > "$dir/facts"; : > "$dir/timeline"; : > "$dir/notable"
  if (( e > s )); then
    ev_pm_normalize "$dir"/{power,boots,dhcp,wifi,ne,flows,mdns,tcpm,agrel}.log \
      | LC_ALL=C sort -s -t $'\t' -k1,1 > "$dir/events.tsv"
    ev_pm_analyze "$days" "$s" "$e" "$bw" "$dir/facts" "$dir/timeline" < "$dir/events.tsv" > "$dir/notable"
  fi
  while IFS='=' read -r k v; do [[ -n $k ]] && F[$k]=$v; done < "$dir/facts"

  # ── classification ────────────────────────────────────────────────────────
  # The EARLIEST anomaly is the cause: DHCP trouble that starts after AdGuard
  # already wedged is usually Mack re-joining Wi-Fi while trying to fix it.
  local code='' lines=() also=() t1 t2 primary='' best_d=-1 best_t='' cand c_d c_t
  local -i fail=${F[fail_n]:-0} linkc=${F[linkcaused_n]:-0}
  # Candidates are the DHCP outage and the two AdGuard wedges. The longest
  # outage wins; on a tie, the later one (nearer the reboot or the window
  # end). Brief DHCP blips that recovered within 2 min are never candidates.
  for cand in dhcp reload switch; do
    case $cand in
      dhcp)   [[ ${F[dhcp_fail]:-0} == 1 ]] || continue; c_d=${F[dhcp_dur]:-0} c_t=${F[first_fail_ts]} ;;
      reload) [[ -n ${F[reload_wedge_ts]:-} ]] || continue; c_d=${F[reload_wedge_dur]:-0} c_t=${F[reload_wedge_ts]} ;;
      switch) [[ -n ${F[switch_wedge_ts]:-} ]] || continue; c_d=${F[switch_wedge_dur]:-0} c_t=${F[switch_wedge_ts]} ;;
    esac
    if (( c_d > best_d )) || { (( c_d == best_d )) && [[ $c_t > $best_t ]]; }; then
      primary=$cand best_d=$c_d best_t=$c_t
    fi
  done
  [[ $primary == dhcp ]] && (( fail > 0 && linkc * 2 >= fail )) && primary="link"
  if [[ -z $primary ]] && (( ${F[n_assoc_fail]:-0} >= 3 || ${F[n_linkdown_awake]:-0} >= 6 )); then primary="link"; fi
  if [[ -z $primary && -n ${F[silent_from]:-} && ${F[silent_before]:-0} -gt 0 ]]; then primary=silent; fi
  if [[ -z $primary ]] && (( ${F[dns_to_up]:-0} >= 10 )); then primary=dns; fi

  if [[ $primary == dhcp ]]; then
    t1=$(ev_pm_t "${F[lb_ts]:-}" "$day0")
    if (( ${F[arp_n]:-0} > 0 && ${F[selreq_n]:-0} == 0 )); then
      code=DHCP_REPLIES_DROPPED
      short="the Mac stopped hearing DHCP replies (router fine, the replies were lost inside this Mac)"
    elif (( ${F[selreq_n]:-0} > 0 )); then
      code=DHCP_NAK
      short="DHCP heard Offers but never got a lease confirmed"
    else
      code=DHCP_NO_OFFER
      short="DHCP got no answers (router down, or this Mac dropped the replies; the logs can't tell which)"
    fi
    [[ -n $t1 ]] && lines+=("The Mac's last good DHCP lease was confirmed at $t1.")
    [[ -z $t1 ]] && lines+=("No DHCP lease was confirmed in this window or the 6 h before it.")
    if [[ -n ${F[first_try_ts]:-} && ${F[first_try_ts]} < ${F[first_fail_ts]} ]]; then
      lines+=("The next renewal began at $(ev_pm_t "${F[first_try_ts]}" "$day0")$([[ ${F[first_try_power]} == dark ]] && echo ' during a dark wake (the Mac waking briefly in its sleep)') and never completed.")
    fi
    if [[ -n ${F[trig_ts]:-} ]]; then
      lines+=("Probable trigger (correlated, not proven): AdGuard reconfiguring its proxy. $(ev_pm_t "${F[trig_ts]}" "$day0")  ${F[trig_msg]}  →  $(ev_pm_t "${F[trig_target_ts]}" "$day0")  ${F[trig_target]} (${F[trig_gap]} s later)${F[trig_prev_ts]:+; the proxy had not re-asserted since $(ev_pm_t "${F[trig_prev_ts]}" "$day0")}. The Nov 28 outage also began right at an AdGuard reload.")
    fi
    if [[ -n ${F[first_timeout_ts]:-} ]]; then
      lines+=("From $(ev_pm_t "${F[first_timeout_ts]}" "$day0") every renewal timed out ('server not responding', $(ev_times "${F[noreply_n]:-0}"), last at $(ev_pm_t "${F[noreply_last]:-}" "$day0")).")
    elif (( ${F[noreply_n]:-0} > 0 )); then
      lines+=("From $(ev_pm_t "${F[noreply_first]}" "$day0") renewals got no reply ('server not responding', $(ev_times "${F[noreply_n]}")).")
    fi
    [[ -n ${F[expired_ts]:-} ]] && lines+=("The lease expired at $(ev_pm_t "${F[expired_ts]}" "$day0"), so the Mac lost its IP address.")
    if (( ${F[noserver_n]:-0} > 0 )); then
      lines+=("From $(ev_pm_t "${F[noserver_first]}" "$day0") onward DHCP gave up with 'no server' ($(ev_times "${F[noserver_n]}"), last at $(ev_pm_t "${F[noserver_last]}" "$day0"))${F[ll_ts]:+ and the Mac self-assigned ${F[ll_addr]} at $(ev_pm_t "${F[ll_ts]}" "$day0")}.")
    elif [[ -n ${F[ll_ts]:-} ]]; then
      lines+=("The Mac self-assigned ${F[ll_addr]} at $(ev_pm_t "${F[ll_ts]}" "$day0") (no DHCP).")
    fi
    [[ -n ${F[other_ts]:-} ]] && lines+=("DHCP also reported: ${F[other_msg]} at $(ev_pm_t "${F[other_ts]}" "$day0").")
    (( ${F[selreq_n]:-0} == 0 )) && lines+=("The Mac never got as far as SELECT/REQUEST: it did not register a single DHCP Offer the whole time.")
    (( ${F[arp_n]:-0} > 0 )) && lines+=("The router kept answering this Mac's ARP probes ($(ev_times "${F[arp_n]}") after the last good lease), so the Wi-Fi link and the router were alive.")
    (( fail > 0 && linkc == 0 )) && lines+=("None of the DHCP failures came within 150 s of a Wi-Fi drop or network change: the link was steady.")
    (( fail > 0 && linkc > 0 )) && lines+=("$linkc of $fail DHCP failures came within 150 s of a Wi-Fi drop / re-join (e.g. you toggling Wi-Fi or switching networks); the other $((fail - linkc)) happened on a steady link.")
    if (( ${F[flows_after_fail]:-0} > 0 )); then
      lines+=("AdGuard kept opening app connections (${F[flows_after_fail]} new flows after the first failure), so this was NOT the AdGuard proxy wedge.")
    fi
    case $code in
      DHCP_REPLIES_DROPPED)
        lines+=("So: the router was up and answering, but DHCP replies never reached the Mac's DHCP client. They were lost inside this Mac (the UDP port-68 path), not at the router. Suspects: the Cisco socket filter, AdGuard's flow divert, or a macOS networking bug. Same as the 8 and 10 Dec 2026 incidents (a reboot ended both; netfix now tries the no-reboot fixes first, and healed.log below says which worked)." ) ;;
      DHCP_NO_OFFER)
        lines+=("So: DHCP got no answers, and the logs don't show whether the router answered. Next time run netfix while it's broken (it captures the DHCP exchange), or save a Wireshark capture and run 'netfix --pcap FILE'.") ;;
      DHCP_NAK)
        lines+=("So: the Mac heard DHCP Offers but never confirmed a lease (the router refused it, or an address conflict).") ;;
    esac
    if [[ -n ${F[shutdown_ts]:-}${F[boot_ts]:-} ]]; then
      t2="$(ev_pm_t "${F[shutdown_ts]:-${F[boot_ts]}}" "$day0")"; t2=${t2%:00}
      [[ -n ${F[boot_ts]:-} && ${F[boot_ts]} != "${F[shutdown_ts]:-}" ]] && t2="${t2}–$(ev_pm_t "${F[boot_ts]}" "$day0" | sed 's/:00$//')"
      lines+=("It ended with the reboot at ~$t2${F[rec_ts]:+ (next good lease $(ev_pm_t "${F[rec_ts]}" "$day0"))}.")
    elif [[ -n ${F[rec_ts]:-} ]]; then
      lines+=("It recovered at $(ev_pm_t "${F[rec_ts]}" "$day0") when a lease was confirmed again.")
    else
      lines+=("It had not recovered by the end of the window.")
    fi
  elif [[ $primary == link ]]; then
    code=LINK_PROBLEM
    short="the Wi-Fi link kept dropping (a link / router-radio problem, not DHCP or AdGuard)"
    (( ${F[n_assoc_fail]:-0} )) && lines+=("Wi-Fi join attempts failed $(ev_times "${F[n_assoc_fail]}").")
    (( ${F[n_linkdown_awake]:-0} )) && lines+=("The Wi-Fi link went down $(ev_times "${F[n_linkdown_awake]}") while the Mac was awake.")
    (( fail )) && lines+=("$linkc of $fail DHCP failures came within 150 s of a Wi-Fi drop or re-join, so DHCP was a victim, not the cause.")
    lines+=("Check signal / move closer, forget and re-join the network, or reboot the router if other devices dropped too.")
  elif [[ $primary == switch ]]; then
    code=PROXY_ADGUARD_WEDGED
    short="AdGuard's proxy stopped opening connections after a Wi-Fi network switch"
    lines+=("At $(ev_pm_t "${F[switch_wedge_ts]}" "$day0") Wi-Fi switched networks$([[ ${F[switch_wedge_woke]} == 1 ]] && echo ' right after the Mac woke up').")
    lines+=("DHCP got a lease at $(ev_pm_t "${F[switch_wedge_bound]}" "$day0"), so Wi-Fi and DHCP were fine.")
    lines+=("But in the next 10 minutes, awake and with an address, AdGuard opened 0 new connections; DNS lookups timed out $(ev_times "${F[switch_wedge_mdns]:-0}").")
    lines+=("Same as the Oct 19 2026 incident (AdGuard's DNS socket left dead after the switch). Restarting AdGuard fixes it; netfix does that for PROXY_ADGUARD_WEDGED.")
  elif [[ $primary == reload ]]; then
    code=PROXY_ADGUARD_WEDGED
    short="AdGuard's proxy wedged right after it reloaded its filters / re-asserted its tunnel"
    lines+=("At $(ev_pm_t "${F[reload_wedge_ts]}" "$day0"): ${F[reload_wedge_msg]}.")
    lines+=("AdGuard opened ${F[reload_wedge_before]} connections in the 5 min before and 0 in the 5 min after, with the Mac awake and holding an address; Wi-Fi and DHCP were fine.")
    (( ${F[reload_wedge_mdns]:-0} )) && lines+=("DNS lookups then timed out $(ev_times "${F[reload_wedge_mdns]}") in the next 10 min.")
    (( ${F[reload_wedge_tcpm]:-0} )) && lines+=("macOS logged ${F[reload_wedge_tcpm]} TCP-trouble reports (symptomsd 'TCP metrics') in the next 10 min.")
    lines+=("Same as the Nov 28 2026 incident. Restarting AdGuard fixes it; netfix does that for PROXY_ADGUARD_WEDGED.")
  elif [[ $primary == silent ]]; then
    code=PROXY_ADGUARD_WEDGED
    short="AdGuard stopped opening connections while the Mac was awake and online (no obvious trigger)"
    lines+=("From ${F[silent_from]} to ${F[silent_to]} (${F[silent_min]} min) the Mac was awake with an IP address, but AdGuard opened 0 new connections (it had opened ${F[silent_before]} in the 5 min before).")
    (( ${F[silent_mdns]:-0} )) && lines+=("DNS lookups timed out $(ev_times "${F[silent_mdns]}") in that stretch.")
    lines+=("No filter reload or network switch right before it. Restarting AdGuard is the fix to try first.")
  elif [[ $primary == dns ]]; then
    code=DNS_SLOW
    short="DNS lookups timed out while the network itself was up"
    lines+=("${F[dns_to_up]} DNS lookups timed out (first around ${F[dns_to_first]}) while the Mac was awake, had an address, and AdGuard was carrying traffic.")
    lines+=("Points at AdGuard's DNS upstream (unfiltered.adguard-dns.com over DoH) or the network's DNS, not the link.")
  fi
  # Secondary findings worth a line even when another rule won.
  if [[ $primary != dhcp && $primary != link && ${F[dhcp_fail]:-0} == 1 ]]; then
    also+=("DHCP failed $(ev_times "$fail") from $(ev_pm_t "${F[first_fail_ts]}" "$day0") ($((${F[dhcp_dur]:-0} / 60)) min without a lease)$([[ ${F[first_fail_ts]} > "$best_t" ]] && echo ', after AdGuard had already gone quiet; likely from re-joining Wi-Fi while trying to fix it').")
  fi
  (( ${F[dhcp_blips]:-0} )) && also+=("A brief DHCP blip at $(ev_pm_t "${F[blip_ts]}" "$day0") recovered within ${F[blip_dur]} s$( (( F[dhcp_blips] > 1 )) && echo " (${F[dhcp_blips]} such blips)"); harmless on its own.")
  [[ $primary != reload && -n ${F[reload_wedge_ts]:-} ]] && also+=("AdGuard went quiet right after a reload at $(ev_pm_t "${F[reload_wedge_ts]}" "$day0") ($((${F[reload_wedge_dur]:-0} / 60)) min).")
  [[ $primary != switch && -n ${F[switch_wedge_ts]:-} ]] && also+=("AdGuard went quiet after the network switch at $(ev_pm_t "${F[switch_wedge_ts]}" "$day0") ($((${F[switch_wedge_dur]:-0} / 60)) min).")
  [[ $code != DNS_SLOW ]] && (( ${F[dns_to_up]:-0} >= 10 )) && also+=("${F[dns_to_up]} DNS timeouts while the network was otherwise up.")
  if [[ -z $code ]]; then
    if (( e <= s || ${F[n_events]:-0} == 0 )); then
      code=NO_DATA
      short="the system log has nothing for this window"
      if [[ -n $cov ]] && (( cov_e >= e_req )); then
        lines+=("The system log only covers from $(date -r "$cov_e" '+%m-%d %H:%M'); everything before that has been deleted, so this window can't be judged.")
      else
        lines+=("No DHCP, Wi-Fi, AdGuard or DNS entries were found in the system log between $S and $E.")
      fi
      lines+=("macOS keeps network log entries for only about a day here (less for busy subsystems); pick a more recent window.")
    elif (( s > s_req || e < e_req )); then
      code=UNCLEAR
      short="no failure found in the part of the window the logs cover, but part of it isn't covered"
      lines+=("Between $(ev_pm_t "$S" "$day0") and $(ev_pm_t "$E" "$day0") DHCP leases held, Wi-Fi didn't drop while awake and AdGuard kept carrying traffic (${F[n_flows]:-0} connections).")
      lines+=("The rest of the window can't be judged (see the notes below).")
    elif (( ${F[n_mdns]:-0} + ${F[n_assoc_fail]:-0} + ${F[n_linkdown_awake]:-0} == 0 )) && [[ -z ${F[silent_from]:-} ]]; then
      code=NONE
      short="no network failure found in the logs for this window"
      lines+=("DHCP leases held, Wi-Fi didn't drop while awake, AdGuard kept carrying traffic (${F[n_flows]:-0} connections) and no DNS lookups timed out.")
    else
      code=UNCLEAR
      short="unclear: no rule matched; strongest leads below"
      (( ${F[n_mdns]:-0} )) && lines+=("${F[n_mdns]} DNS lookups timed out in the window (some may have been while asleep or offline).")
      (( ${F[n_linkdown_awake]:-0} )) && lines+=("The Wi-Fi link went down $(ev_times "${F[n_linkdown_awake]}") while awake.")
      (( ${F[n_assoc_fail]:-0} )) && lines+=("${F[n_assoc_fail]} failed Wi-Fi joins.")
      [[ -n ${F[silent_from]:-} ]] && lines+=("AdGuard opened nothing from ${F[silent_from]} to ${F[silent_to]} while the Mac was awake with an address.")
      lines+=("Look at the timeline for the stretch where it broke; running netfix while it's broken gives a definite answer.")
    fi
  fi

  local sd; sd=$(ev_state_dir); mkdir -p "$sd"
  rpt="$sd/postmortem-$(date '+%Y-%m-%d_%H%M%S')-$$.txt"

  # ── packet evidence from netfix's watcher (95-watch.sh), if present ───────
  local rec=() pm_mac='' mc
  ev_pm_recorder "$dir" "${rpt%.txt}.pcap"
  for mc in $pm_mac; do
    case $mc in
      MAC_INBOUND_DROPPED)
        lines+=("So: during the outage netfix's own check found answers (from the router or the internet) reaching this Mac's network interface while the programs that asked never got them [MAC_INBOUND_DROPPED]. They were lost inside this Mac — a network filter (AdGuard, Cisco's socket filter) or the macOS network stack — not at the router or the provider. Same family as the 8 and 10 Dec 2026 incidents.") ;;
      MAC_PROBES_NOT_SENT)
        lines+=("So: during the outage netfix's own check saw its internet probes never leave this Mac [MAC_PROBES_NOT_SENT]: the Mac had no usable address or route, or a filter on it swallowed the traffic. The router and the provider weren't the problem. On 10 Dec 2026 this was the Mac losing its address because it ignored the router's DHCP answers.") ;;
    esac
  done

  # ── write it out ──────────────────────────────────────────────────────────
  {
    echo "netfix postmortem — $(date -r "$s_req" '+%Y-%m-%d %H:%M:%S') → $(date -r "$e_req" '+%Y-%m-%d %H:%M:%S')${note:+ ($note)} — written $(date '+%Y-%m-%d %H:%M:%S %Z')"
    echo "Verdict: $short [$code]"
    echo
    echo "What happened:"
    for v in "${lines[@]+"${lines[@]}"}"; do echo "  • $v"; done
    for v in "${also[@]+"${also[@]}"}"; do echo "  • Also: $v"; done
    for v in "${notes[@]+"${notes[@]}"}"; do echo "  • Note: $v"; done
    if (( ${#rec[@]} )); then
      echo
      echo "Recorded by netfix's watcher:"
      for v in "${rec[@]}"; do echo "  • $v"; done
    fi
    ev_pm_healed
    echo
    echo "Key log lines:"
    {
      for k in lb first_timeout noreply expired noserver other; do
        v=${F[${k}_ts]:-${F[${k}_first]:-}}
        [[ -n $v && -n ${F[${k}_msg]:-} ]] && printf '%s\t%s\n' "$v" "${F[${k}_msg]}"
      done
      [[ -n ${F[trig_ts]:-} ]] && printf '%s\t%s   (probable trigger)\n' "${F[trig_ts]}" "${F[trig_msg]}"
      [[ $code == DHCP_* && -n ${F[first_try_ts]:-} && ${F[first_try_ts]} < ${F[first_fail_ts]:-9} ]] \
        && printf '%s\t%s\n' "${F[first_try_ts]}" "DHCP renewal started; it never got a reply"
      [[ -n ${F[ll_ts]:-} ]] && printf '%s\t%s\n' "${F[ll_ts]}" "self-assigned ${F[ll_addr]}"
      [[ -n ${F[reload_wedge_ts]:-} ]] && printf '%s\t%s\n' "${F[reload_wedge_ts]}" "${F[reload_wedge_msg]}"
      [[ -n ${F[switch_wedge_ts]:-} ]] && printf '%s\t%s\n' "${F[switch_wedge_ts]}" "Wi-Fi switched networks"
      [[ -n ${F[switch_wedge_bound]:-} ]] && printf '%s\t%s\n' "${F[switch_wedge_bound]}" "DHCP gave the Mac an address (after the switch)"
      [[ -n ${F[shutdown_ts]:-} ]] && printf '%s\t%s\n' "${F[shutdown_ts]}" "shutdown (minute resolution)"
      [[ -n ${F[boot_ts]:-} ]] && printf '%s\t%s\n' "${F[boot_ts]}" "reboot (minute resolution)"
    } | LC_ALL=C sort -s -t $'\t' -k1,1 > "$dir/keylines"
    [[ -s $dir/keylines ]] || echo "  (none)"
    while IFS=$'\t' read -r k v; do
      printf '  %s  %s\n' "$(ev_pm_t "$k" "$day0")" "$v"
    done < "$dir/keylines"
    echo
    echo "Totals: full wakes ${F[n_wake]:-0}, dark wakes ${F[n_dark]:-0}, reboots ${F[n_boot]:-0}, AdGuard connections ${F[n_flows]:-0}, DNS timeouts ${F[n_mdns]:-0}, TCP-trouble reports ${F[n_tcpm]:-0}"
    echo
    echo "Notable events:"
    if [[ -s $dir/notable ]]; then
      if (( $(wc -l < "$dir/notable") > 80 )); then
        head -40 "$dir/notable"; echo "  …"; tail -40 "$dir/notable"
      else cat "$dir/notable"; fi
    else echo "  (none)"; fi
    echo
    echo "Timeline ($((bw / 60))-minute buckets; '.' = none; TCP '!' = reports with 0 bytes received):"
    cat "$dir/timeline"
    echo
    echo "Sources: pmset -g log, last, unified log (configd, airportd, nesessionmanager, AdGuard extension, mDNSResponder, symptomsd), AdGuard's group log."
  } > "$rpt"
  echo >&2
  cat "$rpt"
  echo
  info "saved: $rpt"
  declare -F rotate_reports >/dev/null && rotate_reports
  for v in "$sd"/postmortem-*.pcap; do   # a kept capture goes when its report is rotated away
    [[ -f $v && ! -f ${v%.pcap}.txt ]] && rm -f "$v"
  done
  return 0
}

# ev_pm_healed — what has fixed which failure before (the driver appends
# "DATE<TAB>FIRST_CODE<TAB>CODE<TAB>FUNC<TAB>DESC" to healed.log after each run
# that ended healthy), newest 12. Prints nothing when there is no log yet.
ev_pm_healed() {
  local f; f="$(ev_state_dir)/healed.log"
  [[ -s $f ]] || return 0
  echo
  echo "What fixed it before (netfix runs that ended healthy, from $f):"
  tail -12 "$f" | awk -F'\t' '
    NF >= 5 { printf "  • %s  %s ← %s%s\n", substr($1, 1, 16), $2, $5, ($3 != $2 ? " (by then " $3 ")" : "") }
    NF == 4 { printf "  • %s  %s ← %s\n", substr($1, 1, 16), $2, $4 }'
}

register_command postmortem ev_postmortem "[WHEN]  explain an earlier outage from the logs (default: the 12 h before the last boot; or 3h, 90m, \"yesterday 23:00 to 01:30\", \"YYYY-MM-DD HH:MM to YYYY-MM-DD HH:MM\")"

# ─── --last ──────────────────────────────────────────────────────────────────

ev_newest() {
  local f best=''
  for f in "$@"; do [[ -f $f ]] || continue; [[ -z $best || $f -nt $best ]] && best=$f; done
  printf '%s' "$best"
}

ev_last() {
  local sd r p any=0
  sd=$(ev_state_dir)
  r=$(ev_newest "$sd"/[0-9]*.txt)
  p=$(ev_newest "$sd"/postmortem-*.txt)
  if [[ -n $r ]]; then
    any=1
    info "${_B}last report:${_N}     $r"
    info "  $(head -1 "$r")"
    info "  $(grep -m1 '^Verdict:' "$r")"
  fi
  if [[ -n $p ]]; then
    any=1
    info "${_B}last postmortem:${_N} $p"
    info "  $(head -1 "$p")"
    info "  $(grep -m1 '^Verdict:' "$p")"
  fi
  (( any )) || { info "no saved reports yet in $sd (netfix saves one when something is broken, or with --report)"; return 0; }
  return 0
}

register_command last ev_last "show the newest saved report and postmortem with their verdicts"
