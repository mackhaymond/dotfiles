# shellcheck shell=bash
# netfix/95-watch.sh — the unattended recorder ("flight recorder").
#
# A user LaunchAgent runs `netfix --watch run`, which keeps two things going:
#   1. a rolling packet capture of the few packets that explain an outage
#      (DHCP, ARP, IPv6 router/neighbor discovery; see WATCH_LEVEL below), in
#      ~/.local/state/netfix/watch/ring/, capped at ~100 MB;
#   2. an event watcher (one long-lived `scutil` session, n.watch — no polling)
#      that notices this Mac losing IPv4, getting a 169.254 address or losing
#      its default route while Wi-Fi is connected. If it is still broken 45 s
#      later it saves an incident (packets, DHCP classification, a
#      `netfix --check --report`, a summary) and posts ONE notification.
# No sudo anywhere (tcpdump works through the access_bpf group / ChmodBPF).
# Never fixes anything: incidents run netfix in --check mode only.
#
# Commands:
#   netfix --watch on|off          install+start / stop+remove the LaunchAgent
#   netfix --watch status          running? pid, ring size and span, events, CPU
#   netfix --watch captures [--since T]   ring files and their time spans
#   netfix --watch incidents       saved incidents
#   netfix --watch run             the daemon itself (what the LaunchAgent runs)
#
# ─── API for other modules (90-evidence / --postmortem) ─────────────────────
#   watch_pcap_window START_EPOCH END_EPOCH OUTFILE
#       Writes one pcap holding the ring packets with START ≤ time ≤ END
#       (mergecap+editcap when present; else `tcpdump -V` over the whole ring
#       files that overlap the window, untrimmed). Asks a running recorder to
#       flush first. Returns 0 if OUTFILE has packets, 1 if the ring has no
#       file covering the window, 2 on a tool error. Prints nothing on stdout.
#   watch_incidents_between START_EPOCH END_EPOCH
#       Prints one line per saved incident that overlaps the window, oldest
#       first: "START_EPOCH<TAB>INCIDENT_DIR<TAB>one-line summary". Each dir
#       holds summary.txt, meta (key=value; the last value of a key wins),
#       events (later breakages folded into it), ring.pcap, dhcp.txt,
#       check.txt. An incident ends at recovered=, else ended= (recorder
#       stopped / rebooted before it recovered: recovered=unknown), else now
#       if the running recorder still has it open, else its meta's mtime.
#       Returns 0 if any line was printed, 1 if none.
#   watch_mac_at EPOCH
#       Prints the MAC address the captured interface had at EPOCH (Wi-Fi uses
#       a private MAC per network), for dhcp_pcap_classify FILE MAC. Empty if
#       unknown. Always returns 0.
#   watch_installed               0 if the LaunchAgent plist exists.
#   watch_ring_dir / watch_dir    print the ring / state directory.
#
# Env overrides (tests): NETFIX_WATCH_DIR (state dir), NETFIX_WATCH_SCUTIL
# (command that stands in for scutil), NETFIX_WATCH_TCPDUMP, NETFIX_WATCH_NOTIFY
# (command run instead of osascript, gets the text as $1), NETFIX_WATCH_SETTLE
# (seconds a bad state must last, default 45), NETFIX_WATCH_LEVEL (1–3),
# NETFIX_WATCH_PLIST, NETFIX_WATCH_BIN (the netfix to run), NETFIX_WATCH_IFACE.

WATCH_LABEL=com.mackhaymond.netfix-watch
# Capture level. Measured on this Mac (8 Dec 2026, Wi-Fi at home, browsing +
# agents): level 3 ≈ 48 MB/day (TCP SYN/RST alone ≈ 25), over Mack's 20 MB/day
# budget; level 2 ≈ 9–12 MB/day (other devices' DHCP/DHCPv6 broadcasts and
# this Mac's ICMP port-unreachables to QUIC servers are most of it); level 1
# ≈ 8 MB/day. tcpdump + recorder CPU ≈ 0.1–0.3 s/hour; idle wakeups ≈ 0.
WATCH_LEVEL=${NETFIX_WATCH_LEVEL:-2}          # 1 DHCP+ARP+ND · 2 +DNS+ICMP errors · 3 +TCP SYN/RST
WATCH_SNAPLEN=400                              # DHCP options start at byte 282; 200 cut them off
WATCH_FILE_MB=${NETFIX_WATCH_FILE_MB:-2}       # tcpdump -C (millions of bytes per ring file)
WATCH_CAP_BYTES=$(( ${NETFIX_WATCH_CAP_MB:-100} * 1000000 ))
WATCH_SETTLE=${NETFIX_WATCH_SETTLE:-45}
WATCH_HEARTBEAT=${NETFIX_WATCH_HEARTBEAT:-1800}  # idle safety re-check / ring prune (s)
WATCH_MAX_INCIDENTS=20
WATCH_NOTIFY_GAP=1800                          # never two notifications within 30 min
WATCH_INCIDENT_GAP=${NETFIX_WATCH_INCIDENT_GAP:-1800}  # a new outage within 30 min folds into the last incident
WATCH_INCIDENTS_PER_DAY=6                      # full incidents (each runs a ~12 CPU-s check) per 24 h
WATCH_DHCP_PROBE=${NETFIX_WATCH_DHCP_PROBE:-12}  # s into an outage: did the Mac ignore DHCP answers?

watch_dir()      { printf '%s' "${NETFIX_WATCH_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/netfix/watch}"; }
watch_ring_dir() { printf '%s/ring' "$(watch_dir)"; }
watch__plist()   { printf '%s' "${NETFIX_WATCH_PLIST:-$HOME/Library/LaunchAgents/$WATCH_LABEL.plist}"; }
watch__bin()     { printf '%s' "${NETFIX_WATCH_BIN:-$HOME/.local/bin/netfix}"; }
watch__now()     { printf '%s' "${EPOCHSECONDS:-$(date +%s)}"; }
watch__ts()      { printf '%(%Y-%m-%d %H:%M:%S)T' "${1:--1}"; }
watch__hm()      { printf '%(%H:%M)T' "$1"; }
watch__dur() {
  local s=$1
  if (( s >= 86400 )); then printf '%d d %d h' $((s / 86400)) $((s % 86400 / 3600))
  elif (( s >= 3600 )); then printf '%d h %d min' $((s / 3600)) $((s % 3600 / 60))
  elif (( s >= 60 )); then printf '%d min' $((s / 60))
  else printf '%d s' "$s"; fi
}
watch__mb() { awk -v b="$1" 'BEGIN { if (b < 1e6) printf "%d KB", b / 1e3; else printf "%.1f MB", b / 1e6 }'; }

# watch__event KIND TEXT — append to events.log (one line, epoch first).
watch__event() {
  local now; now=$(watch__now)
  printf '%s %s %-10s %s\n' "$now" "$(watch__ts "$now")" "$1" "$2" >> "$(watch_dir)/events.log"
}

# BPF filter for a level and this interface's MAC (Wi-Fi uses a per-network
# private MAC; the recorder restarts tcpdump when it changes).
#   level 1: DHCPv4/v6, ARP this Mac sends + unicast ARP to it, ICMPv6 router/
#            neighbor discovery and redirects (types 133–137)
#   level 2: + ICMPv4 errors (not echo), all other ICMPv6 but echo, DNS on 53
#   level 3: + TCP SYN, SYN-ACK and RST (v4 and v6), no data packets
watch__filter() {
  local lvl=$1 mac=${2-} arp f
  if [[ -n $mac ]]; then arp="(arp and (not ether broadcast or ether src $mac))"; else arp=arp; fi
  f="(udp and (port 67 or port 68 or port 546 or port 547)) or $arp"
  if (( lvl >= 2 )); then
    f+=" or (icmp and icmp[0] != 0 and icmp[0] != 8)"
    f+=" or (icmp6 and icmp6[icmp6type] != 128 and icmp6[icmp6type] != 129)"
    f+=" or port 53"
  else
    f+=" or (icmp6 and icmp6[icmp6type] >= 133 and icmp6[icmp6type] <= 137)"
  fi
  if (( lvl >= 3 )); then
    f+=" or (tcp and tcp[13] & 0x06 != 0) or (ip6 and ip6[6] == 6 and ip6[53] & 0x06 != 0)"
  fi
  printf '%s' "$f"
}

watch__pid_alive() { [[ $1 =~ ^[0-9]+$ ]] && kill -0 "$1" 2>/dev/null; }
# Pid files are only trusted when the live process's command line is the one
# we started (a recycled pid must never get our signals).
watch__daemon_pid() {
  local p; p=$(cat "$(watch_dir)/daemon.pid" 2>/dev/null)
  watch__pid_alive "$p" || return 1
  [[ $(ps -o command= -p "$p" 2>/dev/null) == *'--watch run'* ]] || return 1
  printf '%s' "$p"
}
watch__tcpdump_pid() {   # tcpdump writing into OUR ring (any other process: no)
  local p; p=$(cat "$(watch_dir)/tcpdump.pid" 2>/dev/null)
  watch__pid_alive "$p" || return 1
  [[ $(ps -o command= -p "$p" 2>/dev/null) == *"-w $(watch_ring_dir)/r-"* ]] || return 1
  printf '%s' "$p"
}
watch_installed() { [[ -e $(watch__plist) ]]; }

# watch__meta FILE KEY — the last value of KEY in a meta file.
watch__meta() { awk -F= -v k="$2" '$1 == k { v = substr($0, length(k) + 2) } END { print v }' "$1" 2>/dev/null; }

# MAC history: "EPOCH MAC IFACE" lines in $dir/macs, appended when it changes.
watch__mac_record() {   # MAC IFACE
  local f last; f="$(watch_dir)/macs"
  [[ -n $1 ]] || return 0
  last=$(tail -n 1 "$f" 2>/dev/null)
  [[ $last == *" $1 $2" ]] && return 0
  printf '%s %s %s\n' "$(watch__now)" "$1" "$2" >> "$f"
}
watch_mac_at() {
  local f; f="$(watch_dir)/macs"
  if [[ -s $f ]]; then
    awk -v t="$1" 'NR == 1 { first = $2 } $1 <= t { m = $2 } END { print (m != "" ? m : first) }' "$f"
  else
    cat "$(watch_dir)/mac" 2>/dev/null
  fi
  return 0
}

# ─── ring files ──────────────────────────────────────────────────────────────
# Each tcpdump run writes r-YYYYmmdd-HHMMSS-IFACE.pcap, then .pcap1, .pcap2 …
# (tcpdump -C without -W never reuses a name); the recorder deletes the
# oldest files so the ring stays under the cap.

# watch__ring_list — "BIRTH MTIME SIZE PATH" per ring file, oldest first.
watch__ring_list() {
  local d; d=$(watch_ring_dir)
  compgen -G "$d/r-*.pcap*" >/dev/null || return 0
  stat -f '%B %m %z %N' "$d"/r-*.pcap* 2>/dev/null | sort -n -k2,2 -k1,1
}

# watch__prune — drop the oldest ring files (never the newest) over the cap.
watch__prune() {
  local total=0 b m s p lines=() i
  mapfile -t lines < <(watch__ring_list)
  (( ${#lines[@]} > 1 )) || return 0
  for i in "${lines[@]}"; do read -r b m s p <<<"$i"; total=$(( total + s )); done
  for (( i = 0; i < ${#lines[@]} - 1 && total > WATCH_CAP_BYTES; i++ )); do
    read -r b m s p <<<"${lines[i]}"
    rm -f -- "$p" && total=$(( total - s ))
  done
}

# watch__first_ts FILE — epoch of the first packet (empty if none).
watch__first_ts() {
  bg_timeout 10 tcpdump -r "$1" -c 1 -tt -n 2>/dev/null | awk 'NR == 1 { split($1, a, "."); print a[1] }'
}
watch__last_ts() {
  bg_timeout 20 tcpdump -r "$1" -tt -n 2>/dev/null | awk 'END { split($1, a, "."); print a[1] }'
}

# watch__flush — ask a running recorder to restart tcpdump so its buffered
# packets reach disk (tcpdump writes in 4 KB blocks, not per packet). Waits ≤5 s.
watch__flush() {
  local d tp i
  [[ -n ${NETFIX_WATCH_NOFLUSH:-} ]] && return 0
  d=$(watch__daemon_pid) || return 0
  tp=$(watch__tcpdump_pid)
  if [[ $d == "$$" ]]; then watch__capture_restart      # we are the recorder
  else kill -USR1 "$d" 2>/dev/null || return 0; fi
  for (( i = 0; i < 25; i++ )); do
    sleep 0.2
    [[ $(watch__tcpdump_pid) != "$tp" && -n $(watch__tcpdump_pid) ]] && return 0
  done
  return 0
}

watch_pcap_window() {
  local start=$1 end=$2 out=$3 b m s p files=() tmp rc
  [[ $start =~ ^[0-9]+$ && $end =~ ^[0-9]+$ && -n $out ]] || return 2
  watch__flush
  while read -r b m s p; do
    [[ -n $p ]] || continue
    # ≤ 24 bytes = no packets yet (a fresh file whose header is still buffered).
    (( s > 24 && b <= end + 5 && m >= start - 5 )) && files+=("$p")
  done < <(watch__ring_list)
  (( ${#files[@]} )) || return 1
  tmp="$out.tmp.$$"
  if command -v mergecap >/dev/null && command -v editcap >/dev/null; then
    if ! bg_timeout 60 mergecap -F pcap -w "$tmp" "${files[@]}" 2>/dev/null; then
      # A file cut short (crash, power loss) makes mergecap give up; tcpdump
      # copies whatever whole packets it can read.
      local i clean=()
      for i in "${!files[@]}"; do
        tcpdump -r "${files[i]}" -w "$tmp.$i" 2>/dev/null; [[ -s $tmp.$i ]] && clean+=("$tmp.$i")
      done
      (( ${#clean[@]} )) && bg_timeout 60 mergecap -F pcap -w "$tmp" "${clean[@]}" 2>/dev/null
      rm -f "$tmp".[0-9]*
    fi
    [[ -s $tmp ]] && bg_timeout 60 editcap -F pcap -A "$start" -B "$((end + 1))" "$tmp" "$out" 2>/dev/null
    rc=$?
  elif command -v mergecap >/dev/null; then
    bg_timeout 60 mergecap -F pcap -w "$out" "${files[@]}" 2>/dev/null; rc=$?
  else
    # No Wireshark tools: tcpdump reads the whole overlapping files in order.
    printf '%s\n' "${files[@]}" > "$tmp.list"
    bg_timeout 60 tcpdump -V "$tmp.list" -w "$out" >/dev/null 2>&1; rc=$?
    rm -f "$tmp.list"
  fi
  rm -f "$tmp"
  (( rc == 0 )) || return 2
  [[ $(stat -f %z "$out" 2>/dev/null || echo 0) -gt 24 ]] || return 1
  return 0
}

# watch__incident_end DIR — when the incident ended (see the API note above).
watch__incident_end() {
  local d=$1 v
  v=$(watch__meta "$d/meta" recovered); [[ $v =~ ^[0-9]+$ ]] && { echo "$v"; return; }
  v=$(watch__meta "$d/meta" ended);     [[ $v =~ ^[0-9]+$ ]] && { echo "$v"; return; }
  if watch__daemon_pid >/dev/null && [[ $(watch__meta "$(watch_dir)/status" incident) == "$d" ]]; then
    watch__now; return
  fi
  stat -f %m "$d/meta" 2>/dev/null
}

# watch__close_open_incidents WHEN — give every incident without recovered=
# an end (recorder stopping, or starting after a crash / reboot).
watch__close_open_incidents() {
  local when=$1 d e
  for d in "$(watch_dir)"/incidents/*/; do
    d=${d%/}
    [[ -f $d/meta ]] || continue
    [[ -n $(watch__meta "$d/meta" recovered) ]] && continue
    e=$when
    [[ $e =~ ^[0-9]+$ ]] || e=$(stat -f %m "$d/meta")
    { echo "ended=$e"; echo "recovered=unknown"; } >> "$d/meta"
    echo "$(watch__ts "$e"): the recorder stopped before the internet came back; recovery time unknown." >> "$d/summary.txt"
  done
}

watch_incidents_between() {
  local start=$1 end=$2 d st rec any=1
  [[ -d "$(watch_dir)/incidents" ]] || return 1
  for d in "$(watch_dir)"/incidents/*/; do
    d=${d%/}
    [[ -f $d/meta ]] || continue
    st=$(watch__meta "$d/meta" start)
    [[ $st =~ ^[0-9]+$ ]] || continue
    (( st <= end )) || continue
    rec=$(watch__incident_end "$d")
    [[ $rec =~ ^[0-9]+$ ]] && (( rec < start )) && continue
    printf '%s\t%s\t%s\n' "$st" "$d" "$(head -1 "$d/summary.txt" 2>/dev/null)"
    any=0
  done
  return "$any"
}

# ─── the daemon ──────────────────────────────────────────────────────────────
# One bash process: a background capture supervisor (tcpdump, restarted with
# back-off), a coproc `scutil` session in n.watch mode (the kernel/configd
# push changes; nothing polls), and this loop, which blocks in `read` on
# scutil's output. The read timeout is only a safety net (every 30 min, or
# the remaining settle time while a bad state is pending). Deadlines are kept
# in wall-clock seconds and re-armed after a sleep, so a timer that slept
# through hibernate can't be lost or fire early: every loop recomputes them.

W_IFC='' W_WIFI='' W_PRIMARY='' W_ROUTER='' W_ADDR='' W_LINK='' W_V6ROUTER='' W_V6ADDR='' W_DIRTY=0
W_STATE='' W_BAD_SINCE=0 W_DEADLINE=0 W_EPISODE=0 W_INCIDENT='' W_SUP_PID='' W_STOP=0 W_LAST_SUP=0
W_SC=() W_SC_PID='' W_SC_FAILS=0 W_SC_BACKOFF=5
W_PROBE_AT=0 W_IPCONF=''

watch__scutil_start() {
  local cmd=${NETFIX_WATCH_SCUTIL:-scutil}
  # shellcheck disable=SC2086  # NETFIX_WATCH_SCUTIL may carry arguments
  coproc WSC { exec $cmd 2>&1; }
  W_SC=("${WSC[0]}" "${WSC[1]}")
  # shellcheck disable=SC2153 # WSC_PID is set by coproc
  W_SC_PID=$WSC_PID
  watch__scutil_keys "$W_IFC"
  printf 'n.watch\n' 1>&"${W_SC[1]}"
}
watch__scutil_keys() {
  printf 'n.add State:/Network/Global/IPv4\nn.add State:/Network/Interface/%s/IPv4\nn.add State:/Network/Interface/%s/Link\n' \
    "$1" "$1" 1>&"${W_SC[1]}" 2>/dev/null
}
watch__scutil_stop() {
  local r=${W_SC[0]-} w=${W_SC[1]-}
  [[ $w =~ ^[0-9]+$ ]] && exec {w}>&-
  [[ $r =~ ^[0-9]+$ ]] && exec {r}<&-
  W_SC=()
  if [[ -n $W_SC_PID ]]; then kill "$W_SC_PID" 2>/dev/null; wait "$W_SC_PID" 2>/dev/null; fi
  W_SC_PID=''
}

# watch__scutil_failed WHY — scutil died or stopped answering: restart it
# after a back-off (5 s doubling to 10 min). Logs the first failure, then a
# count each time the back-off doubles. Heartbeat chores keep running.
watch__scutil_failed() {
  local sp
  W_SC_FAILS=$(( W_SC_FAILS + 1 ))
  if (( W_SC_FAILS == 1 )); then watch__event error "scutil $1; restarting it in ${W_SC_BACKOFF}s"
  else watch__event error "scutil failed again ($W_SC_FAILS times in a row); next try in ${W_SC_BACKOFF}s"; fi
  watch__scutil_stop
  watch__supervise_due
  sleep "$W_SC_BACKOFF" & sp=$!; wait "$sp"     # waited on, so TERM is handled at once
  W_SC_BACKOFF=$(( W_SC_BACKOFF * 2 > 600 ? 600 : W_SC_BACKOFF * 2 ))
  (( W_STOP )) && return 0
  watch__scutil_start
  W_DIRTY=1
}
watch__scutil_ok() {
  (( W_SC_FAILS > 1 )) && watch__event error "scutil working again after $W_SC_FAILS failures"
  W_SC_FAILS=0 W_SC_BACKOFF=5
}

# watch__query — read the live state through the scutil session (no fork).
# Sets W_PRIMARY W_ROUTER W_ADDR W_LINK W_V6ROUTER W_V6ADDR. Returns 1 if
# scutil stopped answering.
watch__query() {
  local line sect=1 inaddr=0
  W_PRIMARY='' W_ROUTER='' W_ADDR='' W_LINK='' W_V6ROUTER='' W_V6ADDR=''
  [[ ${W_SC[1]-} =~ ^[0-9]+$ ]] || return 1
  printf 'show State:/Network/Global/IPv4\nshow State:/Network/Interface/%s/IPv4\nshow State:/Network/Interface/%s/Link\nshow State:/Network/Global/IPv6\nshow State:/Network/Interface/%s/IPv6\nshow State:/NetfixWatch/End\n' \
    "$W_IFC" "$W_IFC" "$W_IFC" 1>&"${W_SC[1]}" 2>/dev/null || return 1
  while (( sect <= 6 )); do
    IFS= read -r -t 10 line <&"${W_SC[0]}" || return 1
    line=${line%$'\r'}
    case $line in
      *'notification callback'*|*'changed key'*) W_DIRTY=1; continue ;;
      *'No such key'*|'}') sect=$(( sect + 1 )); inaddr=0; continue ;;
    esac
    case $sect in
      1) [[ $line =~ ^\ +PrimaryInterface\ :\ ([^ ]+) ]] && W_PRIMARY=${BASH_REMATCH[1]}
         [[ $line =~ ^\ +Router\ :\ ([^ ]+) ]] && W_ROUTER=${BASH_REMATCH[1]} ;;
      2) [[ $line =~ ^\ +Addresses\ : ]] && inaddr=1
         if (( inaddr )) && [[ -z $W_ADDR && $line =~ ^\ +0\ :\ ([0-9.]+) ]]; then W_ADDR=${BASH_REMATCH[1]}; inaddr=0; fi ;;
      3) [[ $line =~ ^\ +Active\ :\ ([A-Z]+) ]] && W_LINK=${BASH_REMATCH[1]} ;;
      4) [[ $line =~ ^\ +Router\ :\ ([^ ]+) ]] && W_V6ROUTER=${BASH_REMATCH[1]} ;;
      5) [[ -z $W_V6ADDR && $line =~ ^\ +[0-9]+\ :\ ([23][0-9a-fA-F]{0,3}:[0-9a-fA-F:]+)$ ]] && W_V6ADDR=${BASH_REMATCH[1]} ;;
    esac
  done
  return 0
}

# watch__classify — one word for the state just queried.
#   gone      the interface has no Link key (unplugged adapter, no Wi-Fi hw)
#   nolink    Wi-Fi off / not joined (not an outage netfix can explain)
#   v6only    no IPv4 at all, but a global IPv6 address and an IPv6 router:
#             an IPv6-only network (DHCP option 108), not an outage. (A failed
#             DHCP still shows up: macOS then self-assigns 169.254.)
#   noipv4    joined, but no IPv4 address
#   linklocal joined, only a self-assigned 169.254 address (DHCP failed)
#   noroute   an address but no default route
#   ok
watch__classify() {
  if [[ -z $W_LINK ]]; then echo gone
  elif [[ $W_LINK != TRUE ]]; then echo nolink
  elif [[ -z $W_ADDR && -n $W_V6ROUTER && -n $W_V6ADDR ]]; then echo v6only
  elif [[ -z $W_ADDR ]]; then echo noipv4
  elif [[ $W_ADDR == 169.254.* ]]; then echo linklocal
  elif [[ -z $W_ROUTER ]]; then echo noroute
  else echo ok; fi
}
watch__is_bad() { [[ $1 == noipv4 || $1 == linklocal || $1 == noroute ]]; }
watch__state_text() {
  case $1 in
    gone) echo "interface $W_IFC is gone" ;;
    nolink) echo "Wi-Fi not connected to a network" ;;
    v6only) echo "IPv6-only network ($W_V6ADDR via $W_V6ROUTER), no IPv4 offered" ;;
    noipv4) echo "connected to Wi-Fi but no IPv4 address" ;;
    linklocal) echo "only a self-assigned address ($W_ADDR): DHCP failed" ;;
    noroute) echo "an address ($W_ADDR) but no default route" ;;
    ok) echo "IPv4 $W_ADDR via ${W_ROUTER:-?}" ;;
  esac
}

watch__wifi_dev() {
  bg_timeout 5 networksetup -listallhardwareports 2>/dev/null \
    | awk '/^Hardware Port: (Wi-Fi|AirPort)$/ { w = 1; next } w && /^Device:/ { print $2; exit }'
}
watch__mac_of() { bg_timeout 5 ifconfig "$1" 2>/dev/null | awk '$1 == "ether" { print $2; exit }'; }

# watch__capture_loop — runs in a background subshell; one tcpdump at a time.
watch__capture_loop() {
  local d ifc mac t0 lived delay=5 tp='' sp='' f
  d=$(watch_dir)
  trap '[[ -n $tp ]] && kill -TERM "$tp" 2>/dev/null; [[ -n $sp ]] && kill "$sp" 2>/dev/null; exit 0' TERM INT HUP
  while :; do
    ifc=$(cat "$d/iface" 2>/dev/null); ifc=${ifc:-en0}
    mac=$(watch__mac_of "$ifc"); printf '%s' "$mac" > "$d/mac"; watch__mac_record "$mac" "$ifc"
    f="$(watch_ring_dir)/r-$(printf '%(%Y%m%d-%H%M%S)T' -1)-$ifc.pcap"
    [[ -f $d/tcpdump.log && $(stat -f %z "$d/tcpdump.log") -gt 200000 ]] && : > "$d/tcpdump.log"
    t0=$(watch__now)
    # -p: no promiscuous mode (on Wi-Fi it would wake the CPU for other
    # stations' frames). No -U/-l: tcpdump writes in 4 KB blocks and the BPF
    # buffer batches wakeups; the recorder flushes on demand by restarting it.
    ${NETFIX_WATCH_TCPDUMP:-tcpdump} -p -n -i "$ifc" -s "$WATCH_SNAPLEN" -B 512 -C "$WATCH_FILE_MB" -w "$f" \
      "$(watch__filter "$WATCH_LEVEL" "$mac")" >> "$d/tcpdump.log" 2>&1 &
    tp=$!
    printf '%s' "$tp" > "$d/tcpdump.pid"
    wait "$tp"; tp=''
    rm -f "$d/tcpdump.pid"      # never leave a pid that the OS may hand to someone else
    lived=$(( $(watch__now) - t0 ))
    if [[ -e $d/.restart ]]; then
      rm -f "$d/.restart"; delay=0
    elif (( lived < 30 )); then
      delay=$(( delay < 5 ? 5 : (delay * 2 > 300 ? 300 : delay * 2) ))
      printf '%s tcpdump on %s exited after %ss; retry in %ss\n' "$(watch__ts)" "$ifc" "$lived" "$delay" >> "$d/tcpdump.log"
    else
      delay=5
    fi
    [[ -s $f ]] || rm -f "$f"
    watch__prune
    if (( delay > 0 )); then
      sleep "$delay" & sp=$!
      printf '%s' "$sp" > "$d/backoff.pid"; wait "$sp"; sp=''; rm -f "$d/backoff.pid"
    fi
  done
}

watch__capture_restart() {   # [IFACE] — switch interface and/or flush
  local d tp; d=$(watch_dir)
  [[ -n ${1-} ]] && printf '%s' "$1" > "$d/iface"
  : > "$d/.restart"
  tp=$(watch__tcpdump_pid) && kill -TERM "$tp" 2>/dev/null
  # Waiting out a back-off (e.g. the old interface vanished)? Cut it short.
  tp=$(cat "$d/backoff.pid" 2>/dev/null)
  if watch__pid_alive "$tp" && [[ $(ps -o comm= -p "$tp" 2>/dev/null) == *sleep ]]; then
    rm -f "$d/.restart"; kill "$tp" 2>/dev/null
  fi
  return 0
}

watch__status_write() {
  printf 'heartbeat=%s\nstate=%s\niface=%s\naddr=%s\nrouter=%s\nbad_since=%s\nincident=%s\n' \
    "$(watch__now)" "$W_STATE" "$W_IFC" "$W_ADDR" "$W_ROUTER" "$W_BAD_SINCE" "$W_INCIDENT" > "$(watch_dir)/status"
}

watch__notify() {   # TEXT [STAMP] — STAMP: its own rate limit (default last-notify)
  local text=$1 stamp=${2:-last-notify} d last now
  d=$(watch_dir); now=$(watch__now)
  last=$(cat "$d/$stamp" 2>/dev/null); [[ $last =~ ^[0-9]+$ ]] || last=0
  if (( now - last < WATCH_NOTIFY_GAP )); then watch__event notify "skipped (one already shown $(( (now - last) / 60 )) min ago): $text"; return 0; fi
  printf '%s' "$now" > "$d/$stamp"
  watch__event notify "$text"
  if [[ -n ${NETFIX_WATCH_NOTIFY:-} ]]; then
    "$NETFIX_WATCH_NOTIFY" "$text"
  else
    text=${text//\\/\\\\}; text=${text//\"/\\\"}
    bg_timeout 10 osascript -e "display notification \"$text\" with title \"netfix\"" >/dev/null 2>&1
  fi
}

# watch__children_cpu — set W_CCPU to the CPU seconds used so far by this
# shell's reaped children (bash `times`, second line). Must run in THIS shell
# (never inside $(…), which would measure a fresh subshell).
W_CCPU=0
watch__children_cpu() {
  times > "$RUN_DIR/times" 2>/dev/null
  W_CCPU=$(awk 'NR == 2 { s = 0; for (i = 1; i <= 2; i++) { split($i, a, "m"); sub(/s$/, "", a[2]); s += a[1] * 60 + a[2] } printf "%.2f", s }' "$RUN_DIR/times")
}

# watch__incident_fold DIR — another outage soon after the last full one, or
# over the daily cap: note it in DIR (no new check, no new packet copy).
watch__incident_fold() {   # DIR REASON
  local dir=$1 why=$2 t0=$W_BAD_SINCE line
  grep -v -E '^(recovered|duration|ended)=' "$dir/meta" > "$dir/meta.tmp" && mv "$dir/meta.tmp" "$dir/meta"
  echo "reopened=$t0" >> "$dir/meta"
  line="$(watch__ts "$t0"): broke again — $(watch__state_text "$W_STATE") on $W_IFC (folded in: no new check)."
  echo "$line" >> "$dir/events"; echo "$line" >> "$dir/summary.txt"
  W_INCIDENT=$dir
  watch__event incident "$(watch__state_text "$W_STATE") since $(watch__hm "$t0") — folded into $dir ($why)"
}

# watch__dhcp_probe — runs once, WATCH_DHCP_PROBE s into an outage (a timer
# set by the state change, not a poll). If the ring shows the router answering
# this Mac's DHCP (Offer/ACK to its MAC) and the Mac ignoring it — the 8/10 Dec
# 2026 bug — save IPConfiguration's info/debug log now (macOS discards it
# within minutes) and tell Mack to run netfix while it is still happening.
# Every attempt is rate-limited (one per WATCH_PROBE_GAP, hit or not: a
# flapping link must not re-read the ring each time), a saved log to one per
# WATCH_INCIDENT_GAP; the incident copies the newest one. Its notification has
# its own stamp, so it doesn't swallow the incident's.
WATCH_PROBE_GAP=${NETFIX_WATCH_PROBE_GAP:-600}
watch__dhcp_probe() {
  local d now from f out ign mac last log rc
  declare -F dhcp_pcap_classify >/dev/null || return 0
  d=$(watch_dir); now=$(watch__now); from=$(( now - 180 ))
  last=$(cat "$d/last-probe" 2>/dev/null)
  [[ $last =~ ^[0-9]+$ ]] && (( now - last < WATCH_PROBE_GAP )) && return 0
  last=$(cat "$d/last-ipconf" 2>/dev/null)
  [[ $last =~ ^[0-9]+$ ]] && (( now - last < WATCH_INCIDENT_GAP )) && return 0
  mac=$(cat "$d/mac" 2>/dev/null)
  [[ -n $mac ]] || return 0
  printf '%s' "$now" > "$d/last-probe"
  f="$RUN_DIR/probe.pcap"
  trap '' USR1                       # we flush the ring ourselves
  watch_pcap_window "$from" "$now" "$f"; rc=$?
  trap watch__capture_restart USR1
  (( rc == 0 )) || { rm -f "$f"; return 0; }
  out=$(bg_timeout 20 dhcp_pcap_classify "$f" "$mac" "$now" "" "" "$from" 2>/dev/null); rm -f "$f"
  ign=$(awk -F= '$1 == "ignored" { print $2; exit }' <<<"$out")
  [[ $ign =~ ^[0-9]+$ ]] && (( ign > 0 )) || return 0
  printf '%s' "$now" > "$d/last-ipconf"
  mkdir -p "$d/ipconf"
  log="$d/ipconf/$(printf '%(%Y-%m-%d_%H%M%S)T' "$now").log"
  {
    echo "# $(watch__ts "$now"): $W_IFC $(watch__state_text "$W_STATE") for $(( now - W_BAD_SINCE )) s; DHCP on the wire, last 3 min:"
    printf '%s\n' "$out"
    echo; echo "# log show --last 5m --info --debug --predicate 'subsystem == \"com.apple.IPConfiguration\"'"
    bg_timeout 60 log show --last 5m --info --debug --style compact --predicate 'subsystem == "com.apple.IPConfiguration"' 2>&1 \
      | grep -vE '^(Timestamp|Filtering the log)'
  } > "$log" 2>&1
  W_IPCONF=$log
  local logs=(); mapfile -t logs < <(compgen -G "$d/ipconf/*.log" | sort)
  local i; for (( i = 0; i < ${#logs[@]} - WATCH_MAX_INCIDENTS; i++ )); do rm -f -- "${logs[i]}"; done
  watch__event dhcp "the router answered this Mac's DHCP and the Mac ignored $ign answer(s); IPConfiguration log saved in $log"
  watch__notify "this Mac is ignoring the router's DHCP answers — run netfix now (logs saved)" last-notify-probe
}

# watch__incident — the bad state outlived the settle time: save evidence.
watch__incident() {
  local d dir t0 kind=$W_STATE mac cls why verdict rpt nb last lastdir n=0 m c0 dirs=()
  d=$(watch_dir); t0=$W_BAD_SINCE
  # Rate limits: one full incident per 30 min, at most 6 per 24 h; the rest
  # fold into the newest one (survives restarts: kept in last-incident).
  last='' lastdir=''
  [[ -f $d/last-incident ]] && read -r last lastdir < "$d/last-incident"
  mapfile -t dirs < <(compgen -G "$d/incidents/*/" | sort)
  for m in "${dirs[@]}"; do
    m=$(watch__meta "${m%/}/meta" confirmed); [[ $m =~ ^[0-9]+$ ]] && (( m > t0 - 86400 )) && n=$(( n + 1 ))
  done
  if [[ $last =~ ^[0-9]+$ && -f $lastdir/meta ]] && (( $(watch__now) - last < WATCH_INCIDENT_GAP )); then
    watch__incident_fold "$lastdir" "last full incident $(( ($(watch__now) - last) / 60 )) min ago"; return 0
  fi
  if (( n >= WATCH_INCIDENTS_PER_DAY )) && (( ${#dirs[@]} )); then
    lastdir=${dirs[-1]}
    watch__incident_fold "${lastdir%/}" "daily cap of $WATCH_INCIDENTS_PER_DAY full incidents reached"; return 0
  fi
  watch__children_cpu; c0=$W_CCPU
  dir="$d/incidents/$(printf '%(%Y-%m-%d_%H%M%S)T' "$t0")"
  printf '%s %s\n' "$(watch__now)" "$dir" > "$d/last-incident"
  mkdir -p "$dir"
  W_INCIDENT=$dir
  {
    echo "start=$t0"; echo "confirmed=$(watch__now)"; echo "kind=$kind"
    echo "iface=$W_IFC"; echo "addr=$W_ADDR"; echo "router=$W_ROUTER"
  } > "$dir/meta"
  watch__event incident "$(watch__state_text "$kind") since $(watch__hm "$t0") — saving evidence in $dir"
  # Packets: 15 min before it broke (or before Wi-Fi first dropped, if it
  # flapped on the way) until now, at most 12 h.
  local from now; now=$(watch__now)
  from=$(( W_EPISODE && W_EPISODE < t0 ? W_EPISODE : t0 ))
  echo "episode_start=$from" >> "$dir/meta"
  from=$(( from - 900 ))
  (( now - from > 43200 )) && from=$(( now - 43200 ))
  # Flush requests from outside would interrupt our own waits; ignore them
  # while the incident is saved (we flush the ring ourselves just below).
  trap '' USR1
  watch_pcap_window "$from" "$now" "$dir/ring.pcap"; nb=$?
  echo "pcap_rc=$nb" >> "$dir/meta"
  mac=$(watch_mac_at "$t0")
  if (( nb == 0 )) && declare -F dhcp_pcap_classify >/dev/null; then
    dhcp_pcap_classify "$dir/ring.pcap" "$mac" > "$dir/dhcp.txt" 2>&1
    cls=$(awk -F= '$1 == "class" { print $2 }' "$dir/dhcp.txt")
  elif (( nb != 0 )); then
    echo "class=NO_PACKETS" > "$dir/dhcp.txt"; cls=NO_PACKETS
  else
    echo "class=UNAVAILABLE (20-dhcp.sh not loaded)" > "$dir/dhcp.txt"; cls=UNAVAILABLE
  fi
  echo "dhcp_class=$cls" >> "$dir/meta"
  why=''
  if declare -F dhcp__why >/dev/null && declare -F dhcp__pc_load >/dev/null && (( nb == 0 )); then
    dhcp__pc_load "$dir/ring.pcap" "$mac" && why=$(dhcp__why "$cls")
  fi
  # A read-only diagnosis: --check never fixes, never asks for sudo / Touch ID.
  local crc
  NO_COLOR=1 NETFIX_WATCH_NOFLUSH=1 bg_timeout "${NETFIX_WATCH_CHECK_TIMEOUT:-180}" \
    "${BASH:-bash}" "$(watch__bin)" --check --report </dev/null > "$dir/check.txt" 2>&1
  crc=$?
  trap watch__capture_restart USR1
  echo "check_rc=$crc" >> "$dir/meta"
  verdict=$(grep -m1 -E '^Broken:' "$dir/check.txt" | sed 's/^Broken: *//')
  (( crc == 124 )) && verdict="(timed out after ${NETFIX_WATCH_CHECK_TIMEOUT:-180} s)${verdict:+ $verdict}"
  rpt=$(grep -m1 -E '^report: ' "$dir/check.txt" | sed 's/^report: *//')
  {
    echo "$(watch__ts "$t0"): lost internet — $(watch__state_text "$kind") on $W_IFC; still broken $(watch__dur $(( $(watch__now) - t0 ))) later."
    if [[ $cls == NO_PACKETS ]]; then
      echo "DHCP on the wire: the recorder has no packets for that time."
    else
      echo "DHCP on the wire (from 15 min before): $cls${why:+ — $why}"
    fi
    echo "netfix --check said: ${verdict:-every layer passed by the time it ran}"
    [[ -n $rpt ]] && echo "report: $rpt"
    echo "packets: $dir/ring.pcap  (open in Wireshark, or: netfix --pcap $dir/ring.pcap)"
  } > "$dir/summary.txt"
  if [[ -n $W_IPCONF && -s $W_IPCONF ]]; then
    cp "$W_IPCONF" "$dir/ipconfiguration.log" \
      && echo "IPConfiguration debug log from when the Mac ignored the router's answers: $dir/ipconfiguration.log" >> "$dir/summary.txt"
  fi
  watch__children_cpu
  echo "incident_cpu_s=$(awk -v a="$c0" -v b="$W_CCPU" 'BEGIN { printf "%.2f", b - a }')" >> "$dir/meta"
  watch__notify "lost internet at $(watch__hm "$t0") — evidence saved, run netfix"
  watch__incidents_prune
}

watch__incidents_prune() {
  local dirs=() i
  mapfile -t dirs < <(compgen -G "$(watch_dir)/incidents/*/" | sort)
  for (( i = 0; i < ${#dirs[@]} - WATCH_MAX_INCIDENTS; i++ )); do rm -rf -- "${dirs[i]}"; done
}

watch__recovered() {   # STATE (ok | v6only)
  local now dur st; now=$(watch__now); dur=$(( now - W_BAD_SINCE )); st=$(watch__state_text "${1:-ok}")
  if [[ -n $W_INCIDENT ]]; then
    { echo "recovered=$now"; echo "duration=$dur"; } >> "$W_INCIDENT/meta"
    echo "$(watch__ts "$now"): internet back ($st) after $(watch__dur "$dur")." >> "$W_INCIDENT/summary.txt"
    watch__event recovered "after $(watch__dur "$dur") — $st"
  else
    watch__event recovered "after $(watch__dur "$dur") (too short for an incident) — $st"
  fi
  W_INCIDENT='' W_BAD_SINCE=0 W_DEADLINE=0 W_PROBE_AT=0 W_IPCONF=''
}

# watch__evaluate — query, react to transitions.
watch__evaluate() {
  local new now
  W_DIRTY=0
  watch__query || return 1
  # Follow the primary interface when it moves to another physical one.
  if [[ -z ${NETFIX_WATCH_IFACE:-} && $W_PRIMARY =~ ^en[0-9]+$ && $W_PRIMARY != "$W_IFC" ]]; then
    watch__event iface "primary interface $W_IFC → $W_PRIMARY"
    W_IFC=$W_PRIMARY
    watch__scutil_keys "$W_IFC"
    watch__capture_restart "$W_IFC"
    watch__query || return 1
  fi
  # The interface vanished (no Link key: adapter unplugged)? Fall back to Wi-Fi.
  if [[ -z $W_LINK && -z ${NETFIX_WATCH_IFACE:-} && -n $W_WIFI && $W_IFC != "$W_WIFI" ]]; then
    watch__event iface "$W_IFC is gone; back to Wi-Fi ($W_WIFI)"
    W_IFC=$W_WIFI
    watch__scutil_keys "$W_IFC"
    watch__capture_restart "$W_IFC"
    watch__query || return 1
  fi
  new=$(watch__classify); now=$(watch__now)
  # A new Wi-Fi network means a new private MAC: the ARP filter (and the MAC
  # history used to classify old packets) must follow, however fast the switch.
  if [[ $W_LINK == TRUE ]]; then
    local cur; cur=$(ifconfig "$W_IFC" 2>/dev/null | awk '$1 == "ether" { print $2; exit }')
    if [[ -n $cur && $cur != "$(cat "$(watch_dir)/mac" 2>/dev/null)" ]]; then
      watch__event mac "$W_IFC now uses MAC $cur; restarting capture"
      printf '%s' "$cur" > "$(watch_dir)/mac"; watch__mac_record "$cur" "$W_IFC"
      watch__capture_restart
    fi
  fi
  [[ $new != "$W_STATE" ]] && watch__event state "$W_IFC: $(watch__state_text "$new")"
  if watch__is_bad "$new"; then
    if (( ! W_BAD_SINCE )); then
      W_BAD_SINCE=$now W_DEADLINE=$(( now + WATCH_SETTLE )) W_PROBE_AT=$(( now + WATCH_DHCP_PROBE ))
    fi
    (( W_EPISODE )) || W_EPISODE=$now
  elif [[ $new == ok || $new == v6only ]]; then
    if (( W_BAD_SINCE )); then watch__recovered "$new"; fi
    W_EPISODE=0
  else   # nolink / gone: not an outage netfix can explain
    if (( W_BAD_SINCE )) && [[ -z $W_INCIDENT ]]; then
      watch__event state "not an outage: $(watch__state_text "$new") before $WATCH_SETTLE s passed"
      W_BAD_SINCE=0 W_DEADLINE=0 W_PROBE_AT=0
    fi
    (( W_EPISODE )) || W_EPISODE=$now
  fi
  W_STATE=$new
  watch__status_write
  return 0
}

watch__daemon_stop() {
  W_STOP=1
  [[ -n $W_SUP_PID ]] && kill -TERM "$W_SUP_PID" 2>/dev/null
  watch__scutil_stop
  # An outage still open when we stop (logout, reboot): end it here, so a
  # later postmortem doesn't treat it as lasting forever.
  watch__close_open_incidents "$(watch__now)"
  watch__event stop "recorder stopped"
  [[ $(cat "$(watch_dir)/daemon.pid" 2>/dev/null) == "$$" ]] && rm -f "$(watch_dir)/daemon.pid"
  exit 0
}

watch_daemon() {
  local d line rc t tstart now p hb
  d=$(watch_dir)
  mkdir -p "$d/ring" "$d/incidents" "$d/run/facts" || return 1
  # Traps first: a flush (USR1) or stop arriving while we start must not kill us.
  trap watch__daemon_stop TERM INT HUP
  # USR1 = "flush the ring" (another netfix wants the newest packets). Acted
  # on inside the trap: bash resumes a blocked `read` after running it.
  trap watch__capture_restart USR1
  if p=$(watch__daemon_pid) && [[ $p != "$$" ]]; then
    # Exit 0 so launchd (KeepAlive SuccessfulExit=false) doesn't respawn us.
    echo "netfix watch: already running (pid $p)" >&2; return 0
  fi
  printf '%s' "$$" > "$d/daemon.pid"
  # Our own scratch dir: the driver's lives in $TMPDIR, which macOS cleans
  # after days unused. Remove the driver's so it isn't orphaned.
  if [[ $RUN_DIR != "$d/run" && $RUN_DIR == */netfix.* ]]; then rm -rf "$RUN_DIR"; fi
  RUN_DIR="$d/run"
  rm -f "$d/.restart" "$d/tcpdump.pid" "$d/backoff.pid"
  # Incidents left open by a crash / reboot end at our last sign of life.
  hb=$(watch__meta "$d/status" heartbeat)
  watch__close_open_incidents "$hb"
  W_WIFI=$(watch__wifi_dev)
  W_IFC=${NETFIX_WATCH_IFACE:-$(cat "$d/iface" 2>/dev/null)}
  W_IFC=${W_IFC:-${W_WIFI:-en0}}
  printf '%s' "$W_IFC" > "$d/iface"
  watch__event start "recorder started (pid $$, level $WATCH_LEVEL, $W_IFC)"
  watch__capture_loop </dev/null &
  W_SUP_PID=$!
  watch__scutil_start
  if watch__evaluate; then watch__scutil_ok; else watch__scutil_failed "didn't answer at start"; fi
  W_LAST_SUP=$(watch__now)
  while (( ! W_STOP )); do
    now=${EPOCHSECONDS:-$(watch__now)}
    if (( W_DIRTY )); then t=2
    elif (( W_BAD_SINCE )) && [[ -z $W_INCIDENT ]]; then t=$(( W_DEADLINE - now )); (( t < 1 )) && t=1
    else t=$WATCH_HEARTBEAT; fi
    # The one-shot DHCP probe of this outage (set when it began; no polling).
    if (( W_PROBE_AT && ! W_DIRTY && W_PROBE_AT - now < t )); then
      t=$(( W_PROBE_AT - now )); (( t < 1 )) && t=1
    fi
    tstart=$now
    IFS= read -r -t "$t" line <&"${W_SC[0]}"; rc=$?
    now=${EPOCHSECONDS:-$(watch__now)}
    # Slept in between? read's timer stops while the Mac sleeps, so the wall
    # clock jumps past it: give a pending outage a fresh settle window of
    # awake time, so the network coming back up after a wake isn't an incident.
    if (( W_BAD_SINCE )) && [[ -z $W_INCIDENT ]] && (( now - tstart > t + 20 )); then
      W_DEADLINE=$(( now + WATCH_SETTLE ))
      watch__event sleep "slept ~$(watch__dur $(( now - tstart - t ))) while waiting; re-checking for $WATCH_SETTLE s"
    fi
    if (( rc == 0 )); then
      [[ $line == *'changed key'* || $line == *'notification callback'* ]] && W_DIRTY=1
      continue
    fi
    if (( rc <= 128 )); then           # EOF: scutil died (or never started)
      watch__scutil_failed "session ended"; continue
    fi
    if ! watch__evaluate; then watch__scutil_failed "stopped answering"; continue; fi
    watch__scutil_ok
    if (( W_PROBE_AT && now >= W_PROBE_AT )); then
      W_PROBE_AT=0
      watch__is_bad "$W_STATE" && watch__dhcp_probe
    fi
    if (( W_BAD_SINCE )) && [[ -z $W_INCIDENT ]] && (( now >= W_DEADLINE )) && watch__is_bad "$W_STATE"; then
      watch__incident
      watch__status_write
    fi
    watch__supervise_due
  done
}

watch__supervise_due() {
  local now; now=$(watch__now)
  (( now - W_LAST_SUP >= WATCH_HEARTBEAT )) || return 0
  W_LAST_SUP=$now
  watch__supervise
}

# Heartbeat chores: capture supervisor alive, ring under its cap (a long
# tcpdump run keeps adding files), events.log and daemon.log bounded.
watch__supervise() {
  local d; d=$(watch_dir)
  watch__prune
  watch__status_write
  # launchd keeps daemon.log open (append mode): copy, then truncate in place.
  if [[ $(stat -f %z "$d/daemon.log" 2>/dev/null || echo 0) -gt 262144 ]]; then
    cp "$d/daemon.log" "$d/daemon.log.1" && : > "$d/daemon.log"
  fi
  if ! watch__pid_alive "$W_SUP_PID"; then
    watch__event error "capture loop died; restarting it"
    watch__capture_loop </dev/null & W_SUP_PID=$!
  fi
  if [[ $(stat -f %z "$d/events.log" 2>/dev/null || echo 0) -gt 300000 ]]; then
    tail -n 2000 "$d/events.log" > "$d/events.log.tmp" && mv "$d/events.log.tmp" "$d/events.log"
  fi
}

# ─── LaunchAgent ─────────────────────────────────────────────────────────────
watch__plist_text() {
  local bash=/opt/homebrew/bin/bash d
  [[ -x $bash ]] || bash=${BASH:-/bin/bash}
  d=$(watch_dir)
  cat <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$WATCH_LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$bash</string>
    <string>$(watch__bin)</string>
    <string>--watch</string>
    <string>run</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key><false/>
  </dict>
  <key>ThrottleInterval</key><integer>60</integer>
  <key>ProcessType</key><string>Background</string>
  <key>LowPriorityIO</key><true/>
  <key>ExitTimeOut</key><integer>10</integer>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key><string>/opt/homebrew/bin:/usr/sbin:/sbin:/usr/bin:/bin</string>
    <key>NO_COLOR</key><string>1</string>
  </dict>
  <key>StandardOutPath</key><string>$d/daemon.log</string>
  <key>StandardErrorPath</key><string>$d/daemon.log</string>
</dict>
</plist>
EOF
}

watch__write_plist() { mkdir -p "$(dirname "$1")" "$(watch_dir)" && watch__plist_text > "$1"; }
watch__loaded() { launchctl print "gui/$(id -u)/$WATCH_LABEL" >/dev/null 2>&1; }

watch__on() {
  local pl; pl=$(watch__plist)
  can_change || { info "--check: not changing anything (netfix --watch on would install $pl)"; return 1; }
  [[ -e "$(watch__bin)" ]] || warn "$(watch__bin) doesn't exist yet (run chezmoi apply first)"
  if watch__loaded; then
    change "stop the running recorder first" launchctl bootout "gui/$(id -u)/$WATCH_LABEL" \
      || { bad "couldn't stop the running recorder"; return 1; }
  fi
  change "write the recorder's LaunchAgent ($pl)" watch__write_plist "$pl" \
    || { bad "couldn't write $pl"; return 1; }
  change "start the recorder (launchctl bootstrap)" launchctl bootstrap "gui/$(id -u)" "$pl" \
    || { bad "launchctl couldn't start the recorder"; return 1; }
  (( NETFIX_DRYRUN )) && return 0
  ok "recorder on: packets go to $(watch_ring_dir), incidents to $(watch_dir)/incidents"
}

watch__off() {
  local pl; pl=$(watch__plist)
  can_change || { info "--check: not changing anything"; return 1; }
  if watch__loaded || (( NETFIX_DRYRUN )); then
    change "stop the recorder (launchctl bootout)" launchctl bootout "gui/$(id -u)/$WATCH_LABEL" \
      || { bad "launchctl couldn't stop the recorder"; return 1; }
  fi
  if [[ -e $pl ]] || (( NETFIX_DRYRUN )); then
    change "remove $pl" rm -f "$pl" || { bad "couldn't remove $pl"; return 1; }
  fi
  (( NETFIX_DRYRUN )) && return 0
  ok "recorder off (the saved ring and incidents stay in $(watch_dir))"
}

# ─── status / captures / incidents ───────────────────────────────────────────
watch__cpu_secs() {   # ps TIME (M:SS.ss / H:MM:SS / D-HH:MM:SS) → seconds
  awk -v t="$1" 'BEGIN { d = 0; if (index(t, "-")) { split(t, x, "-"); d = x[1]; t = x[2] }
    n = split(t, a, ":"); s = 0; for (i = 1; i <= n; i++) s = s * 60 + a[i]; printf "%.2f", s + d * 86400 }'
}
watch__etime_secs() { watch__cpu_secs "$1"; }

watch__status() {
  local d p tp='' sp='' pl lines=() b m s n total=0 oldest='' newest_m=0 cpu=0 el=0 x c='' e=''
  d=$(watch_dir); pl=$(watch__plist)
  info "${_B}netfix recorder${_N}"
  if [[ -e $pl ]]; then
    if watch__loaded; then ok "LaunchAgent installed and loaded ($WATCH_LABEL)"; else warn "LaunchAgent installed but NOT loaded"; fi
  else
    info "  LaunchAgent not installed (turn it on with: netfix --watch on)"
  fi
  if p=$(watch__daemon_pid); then
    tp=$(watch__tcpdump_pid)
    sp=$(pgrep -P "$p" -x scutil 2>/dev/null | head -1)
    ok "recorder running: pid $p, tcpdump pid ${tp:-none}${sp:+, scutil pid $sp}, interface $(cat "$d/iface" 2>/dev/null)"
    for x in "$p" "$tp" "$sp" $(pgrep -P "$p" 2>/dev/null); do
      [[ -n $x ]] || continue
      [[ " $c " == *" $x "* ]] && continue; c+=" $x"
      read -r e n <<<"$(ps -o etime=,time= -p "$x" 2>/dev/null)"
      [[ -n $n ]] || continue
      cpu=$(awk -v a="$cpu" -v b="$(watch__cpu_secs "$n")" 'BEGIN { printf "%.2f", a + b }')
      [[ $x == "$p" ]] && el=$(watch__etime_secs "$e")
    done
    info "  CPU used: ${cpu} s in $(watch__dur "${el%.*}") of running ($(awk -v c="$cpu" -v e="$el" 'BEGIN { printf "%.2f", (e > 0 ? c * 3600 / e : 0) }') CPU-s per hour; recorder + tcpdump + scutil, not counting incidents)"
    local icpu=0 ninc=0 m since cf
    since=$(( $(watch__now) - ${el%.*} ))
    for m in "$d"/incidents/*/meta; do
      [[ -f $m ]] || continue
      cf=$(watch__meta "$m" confirmed)
      [[ $cf =~ ^[0-9]+$ ]] || continue
      (( cf >= since )) || continue
      ninc=$(( ninc + 1 ))
      icpu=$(awk -v a="$icpu" -v b="$(watch__meta "$m" incident_cpu_s)" 'BEGIN { printf "%.2f", a + b }')
    done
    (( ninc )) && info "  incidents since it started: $ninc, using $icpu CPU-s (their netfix --check runs and packet copies)"
    [[ -f $d/status ]] && info "  last state: $(awk -F= '$1 == "state" { print $2 }' "$d/status") (checked $(watch__ts "$(awk -F= '$1 == "heartbeat" { print $2 }' "$d/status")"))"
  elif [[ -e $pl ]]; then
    bad "recorder is NOT running"
  else
    info "  recorder not running"
  fi
  mapfile -t lines < <(watch__ring_list)
  if (( ${#lines[@]} )); then
    for x in "${lines[@]}"; do read -r b m s n <<<"$x"; total=$(( total + s )); (( m > newest_m )) && newest_m=$m; done
    read -r b m s n <<<"${lines[0]}"; oldest=$(watch__first_ts "$n")
    info "  ring: ${#lines[@]} file(s), $(watch__mb "$total") of $(watch__mb "$WATCH_CAP_BYTES") cap"
    if [[ -n $oldest ]]; then
      info "  span: $(watch__ts "$oldest") → $(watch__ts "$newest_m") ($(watch__dur $(( newest_m - oldest ))))"
      (( newest_m > oldest + 600 )) && info "  rate: $(awk -v t="$total" -v s="$(( newest_m - oldest ))" 'BEGIN { printf "%.1f MB/day → the cap holds about %.0f days", t / s * 86400 / 1e6, (t > 0 ? '"$WATCH_CAP_BYTES"' / (t / s * 86400) : 0) }')"
    fi
  else
    info "  ring: empty"
  fi
  if [[ -s $d/events.log ]]; then
    info "  recent events:"
    grep -E ' (incident|recovered|state|iface|error|notify) ' "$d/events.log" | tail -n 8 | cut -d' ' -f2- | sed 's/^/    /'
  fi
  local inc; inc=$(compgen -G "$d/incidents/*/" | wc -l | tr -d ' ')
  info "  incidents saved: $inc (netfix --watch incidents)"
  return 0
}

watch__parse_since() {   # 3h | 90m | 2d | "YYYY-MM-DD HH:MM" → epoch
  local w=$1 n u
  if [[ $w =~ ^([0-9]+)([smhd]?)$ ]]; then
    n=${BASH_REMATCH[1]} u=${BASH_REMATCH[2]:-h}
    case $u in m) n=$((n * 60)) ;; h) n=$((n * 3600)) ;; d) n=$((n * 86400)) ;; esac
    echo $(( $(watch__now) - n ))
  elif [[ $w =~ ^[0-9]{1,2}:[0-9]{2}$ ]]; then date -j -f '%Y-%m-%d %H:%M' "$(date +%F) $w" +%s 2>/dev/null
  else date -j -f '%Y-%m-%d %H:%M' "$w" +%s 2>/dev/null
  fi
}

watch__captures() {
  local since=0 b m s p first lines=() newest=''
  if [[ ${1-} == --since ]]; then
    since=$(watch__parse_since "${2-}") || { echo "netfix --watch captures: can't read time '${2-}'" >&2; return 2; }
    [[ -n $since ]] || { echo "netfix --watch captures: can't read time '${2-}'" >&2; return 2; }
  fi
  mapfile -t lines < <(watch__ring_list)
  (( ${#lines[@]} )) || { info "the ring is empty ($(watch_ring_dir))"; return 0; }
  read -r b m s newest <<<"${lines[-1]}"
  printf '%-19s  %-19s  %9s  %s\n' "first packet" "last write" "size" "file"
  for p in "${lines[@]}"; do
    read -r b m s p <<<"$p"
    (( m >= since )) || continue
    first=$(watch__first_ts "$p")
    printf '%-19s  %-19s  %9s  %s%s\n' "${first:+$(watch__ts "$first")}" "$(watch__ts "$m")" "$(watch__mb "$s")" \
      "$(basename "$p")" "$([[ $p == "$newest" ]] && watch__daemon_pid >/dev/null && echo '  (being written)')"
  done
  return 0
}

watch__incidents() {
  local d any=0 dirs=()
  mapfile -t dirs < <(compgen -G "$(watch_dir)/incidents/*/" | sort)
  for d in "${dirs[@]}"; do
    any=1; info "${_B}$(basename "$d")${_N}"; sed 's/^/  /' "$d/summary.txt" 2>/dev/null
  done
  (( any )) || info "no incidents saved yet"
  return 0
}

watch_cmd() {
  local sub=${1:-status}; shift 2>/dev/null
  case $sub in
    on) watch__on ;;
    off) watch__off ;;
    status) watch__status ;;
    captures) watch__captures "$@" ;;
    incidents) watch__incidents ;;
    run) watch_daemon ;;
    *) echo "usage: netfix --watch on|off|status|captures [--since T]|incidents|run" >&2; return 2 ;;
  esac
}

# ─── evidence and health ─────────────────────────────────────────────────────
watch_evidence() {
  local d now f any=0 dirs=(); d=$(watch_dir); now=$(watch__now)
  watch__status 2>&1
  echo; echo "### recorder events (last 30)"
  tail -n 30 "$d/events.log" 2>/dev/null
  echo; echo "### last incidents"
  mapfile -t dirs < <(compgen -G "$d/incidents/*/" | sort | tail -3)
  for f in "${dirs[@]}"; do any=1; echo "-- $f"; cat "$f/summary.txt" 2>/dev/null; done
  (( any )) || echo "(none)"
  echo; echo "### DHCP on the wire, last 30 min of the ring"
  f="$RUN_DIR/watch-30m.pcap"
  if watch_pcap_window $(( now - 1800 )) "$now" "$f"; then
    if declare -F dhcp_pcap_classify >/dev/null; then dhcp_pcap_classify "$f" "$(watch_mac_at "$now")"
    else echo "(20-dhcp.sh not loaded)"; fi
  else
    echo "(no ring packets for the last 30 min)"
  fi
}

watch_check() {
  watch_installed || return 2
  if watch__daemon_pid >/dev/null; then
    note "background recorder running ($(watch_ring_dir))"; return 0
  fi
  warn "netfix's background recorder is installed but not running, so an outage now wouldn't be recorded (netfix --watch status)"
  return 0
}

register_check 190 watch watch_check "background recorder running (warns only)"
register_evidence 950 watch_evidence "background recorder (status, incidents, DHCP in the last 30 min)"
register_command watch watch_cmd "on|off|status|captures [--since T]|incidents  the background packet recorder"
