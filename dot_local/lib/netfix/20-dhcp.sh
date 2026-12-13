# shellcheck shell=bash
# netfix/20-dhcp.sh — IPv4 addressing and DHCP.
#
# Reads the interface's IPv4 state (address, mask, how it was configured, the
# DHCP lease), warns early when lease renewals are silently failing, and when
# there is no usable address it watches the wire to say WHICH side is broken:
#   DHCP_CLIENT_SILENT    the Mac sends no Discover/Request at all
#   DHCP_NO_OFFER         Discovers go out, nothing comes back (router/AP side)
#   DHCP_REPLIES_DROPPED  the router's Offer/ACK reaches this Mac, the DHCP
#                         client never acts on it (8 Dec 2026: a Mac bug);
#                         also when the Mac binds while netfix listens but the
#                         recorder's ring / configd show it keeps losing the
#                         address that way (10 Dec 2026)
#   DHCP_NAK              the router refuses the address the Mac asks for
#   DHCP_IP_CONFLICT      another device already uses the offered address
#   DHCP_MANUAL_MISCONFIG a manual IP/router that doesn't fit this network
#   DHCP_NO_ADDRESS       no address, cause not pinned down yet
# Commands: --pcap FILE [--mac MAC], --restore-dhcp.

# ─── small helpers ───────────────────────────────────────────────────────────
DHCP_CAPTURE_SECS=${DHCP_CAPTURE_SECS:-20}   # live wire probe length
DHCP_EXPIRY_FAIL_SECS=600                    # lease this close to expiry + failing renewals = broken
declare -gA DHCP_S=()    # parsed `ipconfig getsummary`
declare -gA DHCP_PC=()   # parsed pcap classification
declare -gA DHCP_LG=()   # parsed recent configd log
DHCP_CAP_PID='' DHCP_CAP_WD=''

dhcp__state_dir() { printf '%s' "${STATE_DIR:-${NETFIX_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/netfix}}"; }
dhcp__static_file() { printf '%s/static-ip.saved' "$(dhcp__state_dir)"; }

# Interface: 10-link's fact, else the Wi-Fi device, else en0.
dhcp__iface() {
  local i
  i=$(fact iface); [[ -n $i ]] || i=$(fact wifi_dev)
  if [[ -z $i ]]; then
    i=$(bg_timeout 5 networksetup -listallhardwareports 2>/dev/null \
        | awk '/^Hardware Port: (Wi-Fi|AirPort)$/ {w=1; next} w && /^Device:/ {print $2; exit}')
  fi
  printf '%s' "${i:-en0}"
}

# Network service name ("Wi-Fi") for a device.
dhcp__service() {
  local ifc=$1 s=''
  [[ $ifc == "$(fact wifi_dev)" ]] && s=$(fact wifi_svc)
  if [[ -z $s ]]; then
    s=$(bg_timeout 5 networksetup -listnetworkserviceorder 2>/dev/null | awk -v dev="$ifc" '
      /^\([0-9*]+\) / { n = $0; sub(/^\([0-9*]+\) /, "", n) }
      index($0, "Device: " dev ")") { print n; exit }')
  fi
  [[ -z $s && $ifc == "$(fact wifi_dev)" ]] && s=Wi-Fi
  [[ -z $s && $ifc == en0 ]] && s=Wi-Fi
  printf '%s' "$s"
}

dhcp__is_wifi() {
  local ifc=$1
  [[ $(fact iface_kind) == wifi || $ifc == "$(fact wifi_dev)" ]] && return 0
  bg_timeout 5 networksetup -listallhardwareports 2>/dev/null \
    | awk -v dev="$ifc" '/^Hardware Port:/ {p=$0} $0 == "Device: " dev {print p; exit}' \
    | grep -qE 'Wi-Fi|AirPort'
}

# Lower-case, zero-padded MAC (a2:8:c9… → a2:08:c9…).
dhcp__norm_mac() {
  local m=${1,,} o='' p
  local IFS=:
  for p in $m; do [[ ${#p} == 1 ]] && p=0$p; o+=${o:+:}$p; done
  printf '%s' "$o"
}

dhcp__mac() {
  local m
  m=$(fact mac)
  [[ -n $m ]] || m=$(bg_timeout 5 ifconfig "$1" 2>/dev/null | awk '$1 == "ether" {print $2; exit}')
  [[ -n $m ]] && dhcp__norm_mac "$m"
}

dhcp__ip2int() { local IFS=. a b c d; read -r a b c d <<<"$1"; printf '%d' $(( (a << 24) | (b << 16) | (c << 8) | d )); }
dhcp__int2ip() { printf '%d.%d.%d.%d' $(( $1 >> 24 & 255 )) $(( $1 >> 16 & 255 )) $(( $1 >> 8 & 255 )) $(( $1 & 255 )); }
dhcp__prefix() {   # 255.255.254.0 → 23
  local n b=0; n=$(dhcp__ip2int "$1")
  while (( n & 0x80000000 )); do (( b++, n = (n << 1) & 0xffffffff )); done
  printf '%d' "$b"
}
dhcp__same_net() {  # IP1 IP2 MASK
  local m; m=$(dhcp__ip2int "$3")
  (( ($(dhcp__ip2int "$1") & m) == ($(dhcp__ip2int "$2") & m) ))
}
dhcp__is_ip() { [[ $1 =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]]; }
dhcp__hm() { date -r "$1" '+%H:%M' 2>/dev/null; }
dhcp__hms() { date -r "${1%.*}" '+%H:%M:%S' 2>/dev/null; }
dhcp__when() {     # epoch → "14:05" today, "Tue 14:05" otherwise
  if [[ $(date -r "$1" +%F 2>/dev/null) == "$(date +%F)" ]]; then dhcp__hm "$1"
  else date -r "$1" '+%a %H:%M' 2>/dev/null; fi
}
dhcp__dur() {      # seconds → "3 h 25 min" / "12 min" / "40 s"
  local s=$1
  if (( s >= 3600 )); then printf '%d h %d min' $(( s / 3600 )) $(( s % 3600 / 60 ))
  elif (( s >= 60 )); then printf '%d min' $(( s / 60 ))
  else printf '%d s' "$s"; fi
}

# ─── reading the current IPv4 state ──────────────────────────────────────────
# dhcp__parse_summary IF — fills DHCP_S from `ipconfig getsummary`:
#   method state expire start addr mask router server lease
dhcp__parse_summary() {
  local k v line
  DHCP_S=()
  while IFS='=' read -r k v; do [[ -n $k ]] && DHCP_S[$k]=$v; done < <(
    bg_timeout 5 ipconfig getsummary "$1" 2>/dev/null | awk '
      /^ *IPv6 : </ { exit }
      /ConfigMethod : / && m == ""   { m = $3 }
      /^ *Addresses : </             { ia = 1; next }
      ia && /^ *0 : /                { if (a == "") a = $3; ia = 0 }
      /^ *SubnetMasks : </           { im = 1; next }
      im && /^ *0 : /                { if (k == "") k = $3; im = 0 }
      /^ *Router : / && r == ""      { r = $3 }
      /LeaseExpirationTime : /       { e = $3 " " $4 }
      /LeaseStartTime : /            { s = $3 " " $4 }
      /lease_time \(uint32\): /      { lt = $NF }
      /^ *State : / && st == ""      { st = $3 }
      /server_identifier \(ip\): /   { sid = $NF }
      END {
        printf "method=%s\nstate=%s\nexpire=%s\nstart=%s\naddr=%s\nmask=%s\nrouter=%s\nserver=%s\nlease_hex=%s\n",
          m, st, e, s, a, k, r, sid, lt
      }')
  # Epoch versions of the lease times (format is MM/DD/YYYY HH:MM:SS).
  for k in expire start; do
    v=${DHCP_S[$k]-}
    [[ -n $v ]] && DHCP_S[${k}_epoch]=$(date -j -f '%m/%d/%Y %H:%M:%S' "$v" +%s 2>/dev/null)
  done
  line=${DHCP_S[lease_hex]-}
  [[ $line == 0x* ]] && DHCP_S[lease]=$(( line ))
  return 0
}

# dhcp__ifaddr IF — "ADDR MASK" from ifconfig: the first non-169.254 address,
# else the link-local one; empty if the interface has no IPv4 address.
dhcp__ifaddr() {
  bg_timeout 5 ifconfig "$1" 2>/dev/null | awk '
    $1 == "inet" {
      m = $4; mask = m
      if (m ~ /^0x/) {
        mask = ""
        for (i = 0; i < 4; i++) {
          h = substr(m, 3 + 2 * i, 2)
          d = index("0123456789abcdef", tolower(substr(h, 1, 1))) * 16 + index("0123456789abcdef", tolower(substr(h, 2, 1))) - 17
          mask = mask (i ? "." : "") d
        }
      }
      if ($2 !~ /^169\.254\./) { print $2, mask; found = 1; exit }
      if (ll == "") { ll = $2 " " mask }
    }
    END { if (!found && ll != "") print ll }'
}

# networksetup -getinfo SVC → "method ip mask router" (method: dhcp|manual|bootp|manualdhcp|off|unknown)
dhcp__ns_info() {
  bg_timeout 5 networksetup -getinfo "$1" 2>/dev/null | awk '
    NR == 1 {
      if ($0 ~ /^DHCP Configuration/) m = "dhcp"
      else if ($0 ~ /^Manually Using DHCP Router/) m = "manualdhcp"
      else if ($0 ~ /^Manual Configuration/) m = "manual"
      else if ($0 ~ /^BOOTP/) m = "bootp"
      else m = "unknown"
    }
    /^IP address: / && ip == "" { ip = $3 }
    /^Subnet mask: / { mk = $3 }
    /^Router: / && rt == "" { rt = $2 }
    END { if (m == "") m = "off"; print m, (ip == "" ? "-" : ip), (mk == "" ? "-" : mk), (rt == "" ? "-" : rt) }'
}

# Current DNS servers set on the service: space-separated, "Empty" (none set),
# or "unknown" if networksetup failed — never guess "Empty", since restoring
# that would wipe DNS servers Mack set by hand.
dhcp__ns_dns() {
  local out rc
  out=$(bg_timeout 5 networksetup -getdnsservers "$1" 2>/dev/null); rc=$?
  if (( rc != 0 )) || [[ -z $out ]]; then printf 'unknown'
  elif [[ $out == *"aren't any"* ]]; then printf 'Empty'
  elif [[ $out =~ ^[0-9a-fA-F.:[:space:]]+$ ]]; then printf '%s' "$out" | tr '\n' ' ' | sed 's/ *$//'
  else printf 'unknown'; fi
}

dhcp__bound() {   # IF — DHCP client is BOUND with a real address
  local s a
  s=$(bg_timeout 5 ipconfig getsummary "$1" 2>/dev/null | awk '/^ *IPv6 : </ {exit} /^ *State : / {print $3; exit}')
  a=$(dhcp__ifaddr "$1"); a=${a%% *}
  [[ $s == BOUND && -n $a && $a != 169.254.* ]]
}

# ─── configd log ─────────────────────────────────────────────────────────────
dhcp__log_pred() { printf 'process=="configd" AND eventMessage CONTAINS "DHCP %s:"' "$1"; }

# dhcp__renewals IF SECS — how recent renewal attempts ended. An attempt starts
# at "INIT/REBOOT" or "RENEW", succeeds at "BOUND", fails at "timed out" /
# 'server not responding' / the next attempt with no BOUND in between, and is
# neutral when the link went away. Prints: fails first_fail last_bound (TS strings with _).
dhcp__renewals() {
  local recent
  recent=$(date -v-90S '+%Y-%m-%d %H:%M:%S' 2>/dev/null)
  log_since "$2" "$(dhcp__log_pred "$1")" | awk -v recent="$recent" '
    function ts() { return $1 " " substr($2, 1, 8) }
    function failed() { fails++; if (first == "") first = at; open = 0 }
    / BOUND$/ { open = 0; fails = 0; first = ""; lb = ts(); next }
    /: (INIT\/REBOOT|RENEW)$/ {
      if (open && ts() == at) next      # configd logs RENEW twice in the same instant
      if (open) failed(); open = 1; at = ts(); next
    }
    /timed out$|status = .server not responding./ { if (open) failed(); next }
    /status = .(media inactive|network changed).|: INACTIVE$/ { open = 0; next }
    /status = .lease expired./ { expired = ts() }
    END {
      if (open && at < recent) failed()
      gsub(/ /, "_", first); gsub(/ /, "_", lb); gsub(/ /, "_", expired)
      print fails + 0, (first == "" ? "-" : first), (lb == "" ? "-" : lb), (expired == "" ? "-" : expired)
    }'
}

# dhcp__recent_log IF SECS [SINCE] [UNTIL] — fills DHCP_LG with counts from the
# last SECS. tx_window counts the DHCP client's sends logged between SINCE and
# UNTIL ("Y-m-d H:M:S": while netfix was capturing); without SINCE it is 0.
dhcp__recent_log() {
  local k v since=${3:-9999} until=${4:-9999}
  DHCP_LG=()
  while IFS='=' read -r k v; do [[ -n $k ]] && DHCP_LG[$k]=$v; done < <(
    log_since "$2" "$(dhcp__log_pred "$1")" | awk -v since="$since" -v until="$until" '
      { t = $1 " " substr($2, 1, 8); lines++ }
      /INIT waiting at|SELECT waiting at|INIT-REBOOT .* waiting at|RENEW\/REBIND waiting at/ { tx++; if (t >= since && t <= until) txw++ }
      /gathering began|: SELECT$/       { got++ }
      / BOUND$/                         { bound++ }
      /got DHCP NAK|received NAK|NAK.d lease/ { nak++ }
      / in use by |address in use|DECLINE/    { conf++; if (cl == "") cl = $0 }
      /transmit failed/                 { txfail++ }
      /status = .no server./            { nos++; lastnos = t }
      /status = .server not responding./ { nresp++ }
      /status = .media inactive.|: INACTIVE$/ { inact = 1 }
      /status = .network changed.|: INIT$|INIT\/REBOOT/ { inact = 0 }
      /172\.20\.10\.[0-9]/              { hot = 1 }   # iPhone Personal Hotspot range
      END {
        printf "lines=%d\ntx=%d\ntx_window=%d\ngot=%d\nbound=%d\nnak=%d\nconflict=%d\ntxfail=%d\nnoserver=%d\nnoresp=%d\ninactive=%d\nlast_noserver=%s\nhotspot=%d\n",
          lines, tx, txw, got, bound, nak, conf, txfail, nos, nresp, inact, lastnos, hot
        sub(/^.*DHCP [a-z0-9]+: /, "", cl); printf "conflict_line=%s\n", cl
      }')
  return 0
}

# ─── wire: classify a DHCP exchange from a capture ───────────────────────────
# dhcp_pcap_classify FILE [MAC] [END] [FALLBACK_MAC] [GATEWAY] [START] — reads a
# pcap/pcapng (live capture or saved Wireshark file) and prints key=value lines:
#   class   DHCP_OK | DHCP_NO_OFFER | DHCP_REPLIES_DROPPED | DHCP_NAK |
#           DHCP_IP_CONFLICT | DHCP_UNCLEAR | DHCP_NONE (no DHCP for MAC)
#           — decided by how the exchange ENDS (a NAK early on doesn't beat a
#           later accepted ACK, and the other way round)
#   mac clients discover request decline release replies offer ack nak
#   ignored ignored_offer ignored_ack accepted first last (epoch) lat_min lat_max
#   offer_ip offer_mask offer_router offer_dns server server_mac servers
#   offer_disagree offers others
# MAC: the client to judge. Default: the client the replies are addressed to,
# else FALLBACK_MAC (the live interface's) if it's in the file, else the
# client that sent the most. END: when the capture stopped (epoch; default the
# file's last packet) — an Offer left unanswered for >3 s before END was ignored.
# An ACK followed within 60 s by a fresh Discover (or the same Request again)
# was ignored; a Discover later than that starts a new exchange.
# GATEWAY picks whose offer to report when several DHCP servers answer.
# START (epoch): packets before it are ignored (the recorder's ring hands
# back whole files, which can reach back further than the window asked for).
# Returns 2 (and prints nothing) if tcpdump can't read FILE.
dhcp_pcap_classify() {
  local file=$1 mac=${2:-} cend=${3:-} fb=${4:-} gw=${5:-} cstart=${6:-} out rc
  [[ -n $mac ]] && mac=$(dhcp__norm_mac "$mac")
  [[ -n $fb ]] && fb=$(dhcp__norm_mac "$fb")
  out=$(bg_timeout 20 tcpdump -r "$file" -tt -n -e -vv 'udp port 67 or udp port 68' 2>/dev/null); rc=$?
  (( rc == 0 )) || return 2
  if [[ -z $cend ]]; then
    cend=$(bg_timeout 20 tcpdump -r "$file" -tt -n -q 2>/dev/null | tail -1 | awk '{print $1}')
  fi
  [[ $cend =~ ^[0-9]+(\.[0-9]+)?$ ]] || cend=''
  awk -v want="$mac" -v fb="$fb" -v cend="$cend" -v gw="$gw" -v cstart="$cstart" '
    function norm(m,   a, n, i, o) {
      m = tolower(m); n = split(m, a, ":"); if (n != 6) return m
      o = ""; for (i = 1; i <= 6; i++) { if (length(a[i]) == 1) a[i] = "0" a[i]; o = o (i > 1 ? ":" : "") a[i] }
      return o
    }
    function ismac(s) { return s ~ /^[0-9a-fA-F][0-9a-fA-F]?(:[0-9a-fA-F][0-9a-fA-F]?)+$/ }
    function flush() {
      if (!have || op == "" || (cstart != "" && t < cstart + 0)) { have = 0; return }   # START: ignore older packets
      N++; T[N] = t; L2S[N] = l2s; L2D[N] = l2d; OP[N] = op; X[N] = xid; CH[N] = ch; MT[N] = mt
      YI[N] = yi; SID[N] = sid; MK[N] = mk; RT[N] = rt; DN[N] = dn; SIP[N] = sip
      have = 0
    }
    /^[0-9]+\.[0-9]+ / {
      flush(); have = 1; t = $1 + 0
      l2s = l2d = op = xid = ch = mt = yi = sid = mk = rt = dn = sip = ""
      if (ismac($2) && $3 == ">") { l2s = norm($2); l2d = $4; sub(/,$/, "", l2d); l2d = norm(l2d) }
    }
    /BOOTP\/DHCP/ {
      op = ($0 ~ /BOOTP\/DHCP, Reply/) ? "reply" : "request"
      if (match($0, /xid 0x[0-9a-fA-F]+/)) xid = substr($0, RSTART + 4, RLENGTH - 4)
      for (i = 2; i <= NF; i++) if ($i == ">") { s = $(i - 1); sub(/\.[0-9]+$/, "", s); sip = s; break }
    }
    /Client-Ethernet-Address /          { ch = norm($2) }
    /Your-IP /                          { yi = $2 }
    /DHCP-Message \(53\), length/       { mt = $NF }
    /Server-ID \(54\), length/          { sid = $NF }
    /Subnet-Mask \(1\), length/         { mk = $NF }
    /Default-Gateway \(3\), length/     { rt = $NF; sub(/,.*/, "", rt) }
    /Domain-Name-Server \(6\), length/  { dn = $NF; gsub(/,/, " ", dn) }
    END {
      flush()
      for (i = 1; i <= N; i++) if (CH[i] != "" && !(CH[i] in cseen)) { cseen[CH[i]] = 1; nclients++ }
      mac = want
      if (mac == "") {                       # the client the router is answering
        best = 0
        for (i = 1; i <= N; i++) if (OP[i] == "reply" && CH[i] != "") rcnt[CH[i]]++
        for (m in rcnt) if (rcnt[m] > best) { best = rcnt[m]; mac = m }
      }
      if (mac == "" && fb != "" && (fb in cseen)) mac = fb
      if (mac == "") {                       # else the client that asked most
        best = 0
        for (i = 1; i <= N; i++) if (OP[i] == "request" && CH[i] != "") qcnt[CH[i]]++
        for (m in qcnt) if (qcnt[m] > best) { best = qcnt[m]; mac = m }
      }
      pend = ""; lastc = 0; latmin = -1; latmax = 0; res = ""; po = 0
      for (i = 1; i <= N; i++) {
        if (CH[i] != mac) {
          if (OP[i] == "request" && !(CH[i] in oseen)) { oseen[CH[i]] = 1; others++ }
          continue
        }
        if (first == "") first = T[i]; last = T[i]
        if (OP[i] == "request") {
          cl++
          if (MT[i] == "Discover") {
            disc++
            if (pend == "ack") {
              # Back to Discover within 60 s of an ACK: the ACK was ignored.
              # Later, the lease was in use and lost for some other reason.
              if (T[i] - pt < 60) { iga++; res = "ignored" } else { acc++; res = "ok" }
              pend = ""
            }
            else if (pend == "offer" && T[i] - po > 0.5) { igo++; res = "ignored"; pend = "" }
            # (a Discover within 0.5 s of the Offer crossed it in flight: keep waiting)
          } else if (MT[i] == "Request") {
            req++
            if (pend == "offer") { acc++; pend = "" }                       # took the offer
            else if (pend == "ack") {
              if (X[i] == pxid && T[i] - pt < 60) { iga++; res = "ignored" } # asked again: ACK ignored
              else { acc++; res = "ok" }
              pend = ""
            }
          } else if (MT[i] == "Decline") { dec++; res = "decline"; pend = "" }
          else if (MT[i] == "Release") { rel++; pend = "" }
          lastc = T[i]
        } else {
          rep++
          if (lastc > 0) { l = int((T[i] - lastc) * 1000 + 0.5); if (latmin < 0 || l < latmin) latmin = l; if (l > latmax) latmax = l }
          srv = (SID[i] != "") ? SID[i] : SIP[i]
          if (MT[i] == "Offer" || MT[i] == "ACK") {
            if (MT[i] == "Offer") {
              if (pend == "offer" && T[i] - po > 3) { igo++; res = "ignored" }   # previous offer sat unanswered
              off++; pend = "offer"; po = T[i]
            }
            else { ack++; pend = "ack"; pxid = X[i]; pt = T[i]; acksrv = srv }
            if (!(srv in SO)) { SO[srv] = 1; nsrv++ }
            if (YI[i] != "" && YI[i] != "0.0.0.0") SIPA[srv] = YI[i]
            if (MK[i] != "") SMK[srv] = MK[i]
            if (RT[i] != "") SRT[srv] = RT[i]
            if (DN[i] != "") SDN[srv] = DN[i]
            if (L2S[i] != "") SMAC[srv] = L2S[i]
            lastsrv = srv
          } else if (MT[i] == "NACK" || MT[i] == "NAK") {
            nak++; res = "nak"; pend = ""; naksrv = srv; if (L2S[i] != "") nakmac = L2S[i]
          }
        }
      }
      if (cend == "") cend = (N ? T[N] : 0)
      if (pend == "ack" && iga + 0 == 0) { acc++; res = "ok" }   # a last ACK counts as taken unless ACKs were being ignored
      else if (pend == "offer" && cend - po > 3) { igo++; res = "ignored" }
      # Whose offer to report: the server that last ACKed, else the gateway, else the last one.
      sel = acksrv
      if (sel == "" && gw != "") for (s in SO) if (s == gw || SRT[s] == gw) sel = s
      if (sel == "") sel = lastsrv
      dis = 0; offs = ""
      for (s in SO) {
        offs = offs (offs == "" ? "" : "; ") s " offered " SIPA[s] " router " SRT[s]
        if (SIPA[s] != SIPA[sel] || SRT[s] != SRT[sel]) dis = 1
      }
      server = sel; smac = SMAC[sel]
      if (server == "" && naksrv != "") { server = naksrv; smac = nakmac }
      ign = igo + iga
      if (cl + 0 == 0 && rep + 0 == 0) c = "DHCP_NONE"
      else if (res == "ok") c = "DHCP_OK"
      else if (res == "nak") c = "DHCP_NAK"
      else if (res == "decline") c = "DHCP_IP_CONFLICT"
      else if (res == "ignored") c = "DHCP_REPLIES_DROPPED"
      else if (cl + 0 > 0 && off + ack + nak == 0) c = "DHCP_NO_OFFER"
      else c = "DHCP_UNCLEAR"
      printf "class=%s\nmac=%s\nclients=%d\ndiscover=%d\nrequest=%d\ndecline=%d\nrelease=%d\nclient=%d\n", c, mac, nclients, disc, req, dec, rel, cl
      printf "replies=%d\noffer=%d\nack=%d\nnak=%d\nignored=%d\nignored_offer=%d\nignored_ack=%d\naccepted=%d\n", rep, off, ack, nak, ign, igo, iga, acc
      printf "first=%.6f\nlast=%.6f\nlat_min=%s\nlat_max=%s\n", first, last, (latmin < 0 ? "" : latmin), (latmin < 0 ? "" : latmax)
      printf "offer_ip=%s\noffer_mask=%s\noffer_router=%s\noffer_dns=%s\nserver=%s\nserver_mac=%s\n", SIPA[sel], SMK[sel], SRT[sel], SDN[sel], server, smac
      printf "servers=%d\noffer_disagree=%d\noffers=%s\nothers=%d\npackets=%d\n", nsrv, dis, offs, others, N
    }' <<<"$out"
}

# dhcp__pc_load FILE [MAC] [END] [FALLBACK_MAC] [GATEWAY] — classifier into DHCP_PC.
# Returns 1 if the file couldn't be read as a capture.
dhcp__pc_load() {
  local k v out
  DHCP_PC=()
  out=$(dhcp_pcap_classify "$@") || return 1
  while IFS='=' read -r k v; do [[ -n $k ]] && DHCP_PC[$k]=$v; done <<<"$out"
  [[ -n ${DHCP_PC[class]-} ]]
}

dhcp__pc_facts() {
  local k
  for k in offer_ip offer_mask offer_router offer_dns; do
    [[ -n ${DHCP_PC[$k]-} ]] && fact_set "dhcp_$k" "${DHCP_PC[$k]}"
  done
  [[ -n ${DHCP_PC[server]-} ]] && fact_set dhcp_server "${DHCP_PC[server]}"
  [[ -n ${DHCP_PC[server_mac]-} ]] && fact_set dhcp_server_mac "${DHCP_PC[server_mac]}"
  fact_set dhcp_offer_disagree "${DHCP_PC[offer_disagree]:-0}"
  fact_set dhcp_offers "${DHCP_PC[offers]-}"
  return 0
}

# One-line summary of what the wire showed.
dhcp__pc_line() {
  local asked=$(( ${DHCP_PC[discover]:-0} + ${DHCP_PC[request]:-0} )) s
  s="this Mac asked $asked time(s) (${DHCP_PC[discover]:-0} Discover, ${DHCP_PC[request]:-0} Request)"
  if (( ${DHCP_PC[replies]:-0} > 0 )); then
    if (( ${DHCP_PC[servers]:-0} > 1 )); then
      s+="; ${DHCP_PC[servers]} DHCP servers answered ${DHCP_PC[replies]} time(s)"
    else
      s+="; ${DHCP_PC[server]:-the router}${DHCP_PC[server_mac]:+ (${DHCP_PC[server_mac]})} answered ${DHCP_PC[replies]} time(s)"
    fi
    [[ -n ${DHCP_PC[lat_min]-} ]] && s+=", within ${DHCP_PC[lat_min]}–${DHCP_PC[lat_max]} ms"
  else
    s+="; nothing came back"
  fi
  printf '%s' "$s"
}

dhcp__offer_desc() {
  local s=${DHCP_PC[offer_ip]:-?}
  [[ -n ${DHCP_PC[offer_mask]-} ]] && s+=" / ${DHCP_PC[offer_mask]}"
  [[ -n ${DHCP_PC[offer_router]-} ]] && s+=", router ${DHCP_PC[offer_router]}"
  [[ -n ${DHCP_PC[offer_dns]-} ]] && s+=", DNS ${DHCP_PC[offer_dns]// /, }"
  printf '%s' "$s"
}

# dhcp__why CODE — the plain-English verdict text (uses DHCP_PC / DHCP_LG).
dhcp__why() {
  local n=$(( ${DHCP_PC[discover]:-0} + ${DHCP_PC[request]:-0} ))
  case $1 in
    DHCP_REPLIES_DROPPED)
      printf '%s' "The router IS answering: ${DHCP_PC[server]:-it} answered this Mac $(( ${DHCP_PC[offer]:-0} + ${DHCP_PC[ack]:-0} )) time(s)${DHCP_PC[offer_ip]:+ (giving it ${DHCP_PC[offer_ip]})}${DHCP_PC[lat_max]:+, each within ${DHCP_PC[lat_max]} ms of being asked}, and those answers reached this Mac's network card, but the Mac's DHCP client never acted on them. This is a fault inside this Mac, NOT the router — other devices (your phone) working proves nothing here. Suspects: AdGuard's or Cisco Secure Client's network filter, or a macOS bug after sleep. netfix works through it without a reboot: re-arming the DHCP client, resetting the interface, restarting configd and the network extensions, then a temporary static IP." ;;
    DHCP_NO_OFFER)
      printf '%s' "This Mac asked for an address $n time(s) and nothing came back — the router (or Wi-Fi access point / hotspot) isn't answering DHCP. The Mac's side is fine; the problem is on the router's side." ;;
    DHCP_CLIENT_SILENT)
      printf '%s' "This Mac's DHCP client isn't putting any requests on the network (nothing left the Mac while netfix listened), so it can't get an address. The fault is inside this Mac, not the router." ;;
    DHCP_NAK)
      printf '%s' "The router refused the address this Mac asked for (DHCP NAK)${DHCP_PC[server]:+ from ${DHCP_PC[server]}} — usually the Mac is asking for an address from a different network it was on before, or the router's address pool changed." ;;
    DHCP_IP_CONFLICT)
      printf '%s' "Another device on this network is already using the address the router handed this Mac${DHCP_LG[conflict_line]:+ (${DHCP_LG[conflict_line]})}, so the Mac refused it." ;;
    DHCP_NO_ADDRESS)
      printf '%s' "This Mac has no usable IPv4 address and netfix couldn't watch a DHCP exchange to tell whose fault it is." ;;
    DHCP_OK) printf '%s' "A normal DHCP exchange: the router offered ${DHCP_PC[offer_ip]:-an address} and this Mac accepted it." ;;
    DHCP_UNCLEAR)
      if (( ${DHCP_PC[client]:-0} == 0 )); then
        printf '%s' "${DHCP_PC[server]:-The router} sent ${DHCP_PC[replies]:-some} DHCP answer(s) to this Mac, but none of the Mac's own requests are in the capture, so it can't say whether the Mac acted on them."
      else
        printf '%s' "The router answered (${DHCP_PC[offer_ip]:-an address}) but the capture ends before the Mac's next move, so it can't say whether the Mac acted on it."
      fi ;;
    DHCP_NONE) printf '%s' "No DHCP traffic from this device was captured." ;;
  esac
  if (( ${DHCP_PC[offer_disagree]:-0} )) && [[ $1 != DHCP_NONE ]]; then
    printf '%s' " Note: more than one DHCP server is answering on this network (${DHCP_PC[offers]-}) — an extra router or extender may be part of the problem."
  fi
}

# ─── live wire probe ─────────────────────────────────────────────────────────
# dhcp__cap_start IF FILE [MAXSECS] — background capture of DHCP on IF. A
# watchdog stops it after MAXSECS (default 90); like bg_timeout's killer, its
# sleep is a waited-on child, so stopping the watchdog leaves no sleep behind.
dhcp__cap_start() {
  tcpdump -i "$1" -n -U -w "$2" 'udp port 67 or udp port 68' >/dev/null 2>&1 &
  DHCP_CAP_PID=$!
  local pid=$DHCP_CAP_PID secs=${3:-90}
  (
    s=''
    trap 'kill "$s" 2>/dev/null; exit 0' TERM
    sleep "$secs" & s=$!; wait "$s"
    kill -TERM "$pid" 2>/dev/null
  ) >/dev/null 2>&1 &
  DHCP_CAP_WD=$!
}
dhcp__cap_stop() {
  [[ -n $DHCP_CAP_PID ]] || return 0
  kill -TERM "$DHCP_CAP_PID" 2>/dev/null; wait "$DHCP_CAP_PID" 2>/dev/null
  kill "$DHCP_CAP_WD" 2>/dev/null; wait "$DHCP_CAP_WD" 2>/dev/null
  DHCP_CAP_PID='' DHCP_CAP_WD=''
}

# dhcp__listen IF FILE MAC MAXSECS — capture DHCP on IF for up to MAXSECS; stop
# early once this Mac has sent 2+ DHCP packets and 3 s have passed for the
# answers. Sets DHCP_LISTEN_END (epoch). Returns 1 if nothing was captured.
DHCP_LISTEN_END=''
dhcp__listen() {
  local ifc=$1 f=$2 mac=$3 max=$4 t0=$SECONDS two=0 n filt='udp src port 68'
  [[ -n $mac ]] && filt+=" and ether src $mac"
  rm -f "$f"
  dhcp__cap_start "$ifc" "$f" $(( max + 5 ))
  while (( SECONDS - t0 < max )); do
    sleep 1
    kill -0 "$DHCP_CAP_PID" 2>/dev/null || break
    n=$(bg_timeout 5 tcpdump -r "$f" -n "$filt" 2>/dev/null | wc -l)
    if (( n >= 2 )); then
      (( two )) || two=$SECONDS
      (( SECONDS - two >= 3 )) && break
    fi
  done
  dhcp__cap_stop
  DHCP_LISTEN_END=$(date +%s)
  printf '%s' "$DHCP_LISTEN_END" > "$f.end"
  [[ -f $f ]]
}

# dhcp__wire IF MAC [MAXSECS] — classify DHCP on the wire into DHCP_PC. Reuses a
# capture a fix just made (it forced a fresh exchange); else listens up to
# MAXSECS (default DHCP_CAPTURE_SECS). Sets DHCP_WIRE_SINCE ("Y-m-d H:M:S",
# when the capture started). Returns 1 if no capture could be made.
DHCP_WIRE_SINCE=''
dhcp__wire() {
  local ifc=$1 mac=$2 max=${3:-$DHCP_CAPTURE_SECS} f="$RUN_DIR/dhcp-fix.pcap" age gw b e rc
  gw=${DHCP_S[router]:-$(fact gateway)}
  if [[ -s $f ]]; then
    age=$(( $(date +%s) - $(stat -f %m "$f" 2>/dev/null || echo 0) ))
    if (( age < 120 )); then
      note "using the DHCP traffic captured during the last fix"
      b=$(stat -f %B "$f" 2>/dev/null); e=$(cat "$f.end" 2>/dev/null)
      DHCP_WIRE_SINCE=$(date -r "${b:-$(date +%s)}" '+%Y-%m-%d %H:%M:%S')
      dhcp__pc_load "$f" "$mac" "$e" "" "$gw"; rc=$?
      mv -f "$f" "$RUN_DIR/dhcp-used.pcap"
      # Its stop time travels with it, so the report judges it the same way.
      if [[ -n $e ]]; then mv -f "$f.end" "$RUN_DIR/dhcp-used.pcap.end"; else rm -f "$RUN_DIR/dhcp-used.pcap.end"; fi
      return "$rc"
    fi
  fi
  f="$RUN_DIR/dhcp-live.pcap"
  DHCP_WIRE_SINCE=$(date '+%Y-%m-%d %H:%M:%S')
  info "  ${_D}… listening on $ifc for DHCP traffic (up to $max s)${_N}"
  dhcp__listen "$ifc" "$f" "$mac" "$max" || { note "couldn't capture on $ifc (tcpdump failed)"; return 1; }
  dhcp__pc_load "$f" "$mac" "$DHCP_LISTEN_END" "" "$gw" && return 0
  # A header-only capture file (nothing at all was seen) may not be readable
  # back; that still means "no DHCP traffic", not "no capture".
  if (( $(stat -f %z "$f" 2>/dev/null || echo 999) < 256 )); then
    DHCP_PC=([class]=DHCP_NONE [client]=0 [replies]=0)
    return 0
  fi
  note "couldn't read back the capture from $ifc"
  return 1
}

# How long to listen: normally DHCP_CAPTURE_SECS, but if the DHCP client just
# logged 'no server' it is pausing ~60 s, so listen until it retries (≤75 s).
# Sets DHCP_LISTEN_MAX.
DHCP_LISTEN_MAX=''
dhcp__listen_secs() {
  local max=$DHCP_CAPTURE_SECS ns now
  if [[ -n ${DHCP_LG[last_noserver]-} ]]; then
    ns=$(date -j -f '%Y-%m-%d %H:%M:%S' "${DHCP_LG[last_noserver]}" +%s 2>/dev/null)
    now=$(date +%s)
    if [[ -n $ns ]] && (( now - ns < 60 )); then
      max=$(( ns + 70 - now )); (( max > 75 )) && max=75
      (( max < DHCP_CAPTURE_SECS )) && max=$DHCP_CAPTURE_SECS
      info "  ${_D}… the DHCP client gave up $(( now - ns )) s ago ('no server') and retries in about a minute; waiting for that${_N}"
    fi
  fi
  DHCP_LISTEN_MAX=$max
}

# ─── checks ──────────────────────────────────────────────────────────────────
dhcp_check() {
  local ifc svc addr mask kind method ns mac line
  ifc=$(dhcp__iface); svc=$(dhcp__service "$ifc"); mac=$(dhcp__mac "$ifc")
  dhcp__parse_summary "$ifc"
  line=$(dhcp__ifaddr "$ifc"); addr=${line%% *}; mask=${line#* }
  [[ $line == *' '* ]] || mask=''
  [[ -z $mask && -n ${DHCP_S[mask]-} ]] && mask=${DHCP_S[mask]}
  method=${DHCP_S[method]-}
  ns=$(dhcp__ns_info "$svc")
  if [[ -z $method ]]; then
    case ${ns%% *} in dhcp|bootp) method=DHCP ;; manual) method=Manual ;; manualdhcp) method=Inform ;; *) method='' ;; esac
  fi
  if [[ -z $addr ]]; then kind=none
  elif [[ $addr == 169.254.* ]]; then kind=linklocal
  elif [[ $method == Manual || $method == Inform || $method == Failover ]]; then kind=manual
  else kind=dhcp; fi
  fact_set ipv4 "$addr"; fact_set ipv4_mask "$mask"; fact_set ipv4_kind "$kind"
  fact_set dhcp_state "${DHCP_S[state]-}"; fact_set dhcp_server "${DHCP_S[server]-}"
  note "$ifc (${svc:-no service}): method=${method:-none} state=${DHCP_S[state]:--} addr=${addr:--}/${mask:--} server=${DHCP_S[server]:--}"

  if [[ -f $(dhcp__static_file) ]]; then
    if [[ $method == Manual || $method == Inform ]]; then
      dhcp__check_static "$ifc" "$addr"; return
    fi
    dhcp__read_saved
    warn "netfix's temporary static IP record for ${DHCP_SV[svc]:-$svc} is stale (${DHCP_SV[svc]:-$svc} is back on ${method:-automatic}); run 'netfix --restore-dhcp' to clear it"
  fi
  if [[ $method == Manual || $method == Inform || $method == Failover ]]; then
    dhcp__check_manual "$ifc" "$svc" "$addr" "$mask"; return
  fi
  case $kind in
    dhcp) dhcp__check_lease "$ifc" "$addr" "$mask" "$mac" ;;
    *)    dhcp__check_noaddr "$ifc" "$addr" "$mac" ;;
  esac
}

dhcp__check_lease() {
  local ifc=$1 addr=$2 mask=$3 mac=$4 now exp left lease win fails first lb srv
  now=$(date +%s); exp=${DHCP_S[expire_epoch]-}; srv=${DHCP_S[server]:-the router}
  if [[ -n $exp ]]; then
    left=$(( exp - now ))
    ok "IPv4 $addr/$(dhcp__prefix "${mask:-255.255.255.0}") from DHCP server $srv (lease good until $(dhcp__when "$exp"))"
  else
    left=''
    ok "IPv4 $addr${mask:+/$(dhcp__prefix "$mask")} from DHCP${DHCP_S[server]:+ server $srv}"
  fi
  [[ ${DHCP_S[state]-} != BOUND && -n ${DHCP_S[state]-} ]] && note "DHCP client state: ${DHCP_S[state]}"

  # Early warning: the lease is valid, but are renewals getting answered?
  lease=${DHCP_S[lease]:-14400}
  win=$(( lease < 3600 ? 3600 : (lease > 21600 ? 21600 : lease) ))
  read -r fails first lb _ < <(dhcp__renewals "$ifc" "$win")
  fails=${fails:-0}
  if (( fails == 0 )); then
    [[ $lb == - ]] && lb=''
    note "no failed lease renewals in the last $(dhcp__dur "$win")${lb:+ (last renewed ${lb#*_})}"
    return 0
  fi
  local since=${first//_/ }; since=${since#* }; since=${since%:*}
  if [[ -n $left ]] && (( left <= DHCP_EXPIRY_FAIL_SECS )); then
    bad "the router hasn't answered this Mac's last $fails lease renewal(s) (since $since) and the lease runs out in $(dhcp__dur $(( left < 0 ? 0 : left )))"
    dhcp__renew_wire "$ifc" "$mac"
    return 1
  fi
  warn "lease is valid${exp:+ until $(dhcp__when "$exp")}, but the router hasn't answered this Mac's last $fails renewal attempt(s) (since $since)"
  warn "if that continues the Mac loses its address${exp:+ at $(dhcp__when "$exp")} — that is how the 8 Dec outage started. If pages stop loading, run 'netfix'"
  return 0
}

# dhcp__watch IF MAC — the wire probe plus the configd log around it, in the
# right order: read the log (is the client pausing after 'no server'?), listen
# (longer if so), then re-read the log and count only sends logged WHILE netfix
# listened. Fills DHCP_PC (class "" when no capture) and DHCP_LG.
dhcp__watch() {
  local ifc=$1 mac=$2 until=''
  dhcp__recent_log "$ifc" 300
  dhcp__listen_secs
  if dhcp__wire "$ifc" "$mac" "$DHCP_LISTEN_MAX"; then
    dhcp__pc_facts
    [[ ${DHCP_PC[class]} != DHCP_NONE ]] && info "  ${_D}wire: $(dhcp__pc_line)${_N}"
    [[ -n $DHCP_LISTEN_END ]] && until=$(date -r $(( DHCP_LISTEN_END - 1 )) '+%Y-%m-%d %H:%M:%S')
  else
    DHCP_PC=([class]='')
  fi
  dhcp__recent_log "$ifc" 300 "$DHCP_WIRE_SINCE" "$until"
}

# Lease about to die with failing renewals: try to see who is at fault.
dhcp__renew_wire() {
  local ifc=$1 mac=$2 c
  dhcp__watch "$ifc" "$mac"
  c=${DHCP_PC[class]}
  case $c in
    DHCP_NO_OFFER|DHCP_REPLIES_DROPPED|DHCP_NAK|DHCP_IP_CONFLICT)
      verdict "$c" "$(dhcp__why "$c") The lease runs out soon." ;;
    DHCP_UNCLEAR)
      verdict DHCP_NO_ADDRESS "This Mac's DHCP lease is about to run out and the router hasn't answered its renewals. $(dhcp__why DHCP_UNCLEAR) Running 'netfix' (not --check) forces a fresh request and watches it." ;;
    *)
      verdict DHCP_NO_ADDRESS "This Mac's DHCP lease is about to run out and the router hasn't answered its renewals; the Mac isn't renewing right now, so netfix couldn't watch an exchange to tell whose fault it is. Running 'netfix' (not --check) forces a fresh request and watches it." ;;
  esac
}

# dhcp__history IF MAC SERVER — is this Mac's address coming and going? Fills
# DHCP_HX from (a) the background recorder's ring, last 30 min (never before
# this boot), only this
# MAC's frames and SERVER's (Wi-Fi uses a private MAC per network, so an
# earlier network's DHCP drops out), classified like a live capture; and (b)
# configd's 'server not responding' / 'timed out' count, last 15 min.
#   ring(0|1: the ring had DHCP for this MAC) replies ignored_ack ignored_offer
#   offer_ip offer_mask offer_router offer_dns server server_mac  fails
declare -gA DHCP_HX=()
dhcp__history() {
  local ifc=$1 mac=$2 srv=${3-} now f k v out filt from boot
  DHCP_HX=([ring]=0 [replies]=0 [ignored_ack]=0 [ignored_offer]=0 [fails]=0)
  DHCP_HX[fails]=$(log_since 900 "$(dhcp__log_pred "$ifc")" | awk '
    /status = .server not responding./ { n++ } / timed out$/ { t++ }
    END { print (n > t ? n : t) + 0 }')
  [[ -n $mac ]] && declare -F watch_pcap_window >/dev/null || return 0
  now=$(date +%s); f="$RUN_DIR/dhcp-ring.pcap"
  # Not before this boot: answers ignored before the reboot that cured it
  # say nothing about now.
  from=$(( now - 1800 ))
  boot=$(bg_timeout 3 sysctl -n kern.boottime 2>/dev/null | awk -F'[ ,]+' '{ for (i = 1; i < NF; i++) if ($i == "sec") { print $(i + 2); exit } }')
  [[ $boot =~ ^[0-9]+$ ]] && (( boot > from )) && from=$boot
  (( from < now )) || return 0
  bg_timeout 20 watch_pcap_window "$from" "$now" "$f" 2>/dev/null || return 0
  filt="(udp port 67 or udp port 68) and (ether src $mac${srv:+ or src host $srv})"
  bg_timeout 10 tcpdump -r "$f" -w "$f.mine" "$filt" >/dev/null 2>&1 || return 0
  out=$(dhcp_pcap_classify "$f.mine" "$mac" "$now" "" "$srv" "$from") || return 0
  printf '%s\n' "$out" > "$RUN_DIR/dhcp-ring.txt"
  while IFS='=' read -r k v; do
    case $k in
      class|replies|ignored_ack|ignored_offer|offer_ip|offer_mask|offer_router|offer_dns|server|server_mac) DHCP_HX[$k]=$v ;;
    esac
  done <<<"$out"
  [[ ${DHCP_HX[class]-} == DHCP_NONE || -z ${DHCP_HX[class]-} ]] || DHCP_HX[ring]=1
  rm -f "$f" "$f.mine"
  return 0
}

# dhcp__flapping IF MAC — the Mac is bound right now: is that a real recovery,
# or one of the brief binds of an address that keeps getting lost (10 Dec
# 2026)? Returns 0 (and sets DHCP_FLAP_WHY) if it keeps getting lost.
DHCP_FLAP_WHY=''
dhcp__flapping() {
  local ifc=$1 mac=$2 srv ign ev=()
  srv=${DHCP_PC[server]:-${DHCP_S[server]:-$(fact dhcp_server)}}
  dhcp__history "$ifc" "$mac" "$srv"
  ign=$(( ${DHCP_HX[ignored_ack]:-0} + ${DHCP_HX[ignored_offer]:-0} ))
  DHCP_FLAP_WHY=''
  # Only packets showing answers TO THIS MAC being ignored count: the ring
  # (which covers the configd failures too), or the live listen catching one.
  # configd timing out while the router answers now is just as much a router
  # that rebooted or dropped out for a while: worth a warning, not a verdict.
  if (( ${DHCP_HX[ring]:-0} && ign > 0 )); then
    ev+=("in the last 30 minutes netfix's background recorder saw ${DHCP_HX[server]:-the router} answer this Mac ${DHCP_HX[replies]} time(s), and this Mac ignored ${DHCP_HX[ignored_ack]} of its ACKs and ${DHCP_HX[ignored_offer]} of its offers")
  elif [[ ${DHCP_PC[class]-} == DHCP_REPLIES_DROPPED ]]; then
    ev+=("while netfix listened, ${DHCP_PC[server]:-the router} answered this Mac and the Mac ignored ${DHCP_PC[ignored]:-it} of those answers")
  else
    if (( ! ${DHCP_HX[ring]:-0} && ${DHCP_HX[fails]:-0} >= 2 )); then
      warn "macOS's DHCP client gave up with 'server not responding' ${DHCP_HX[fails]} times in the last 15 minutes, though the router answers now: if the address keeps dropping, run netfix again while it's gone (no packet recording covers that time; 'netfix --watch on' records it)"
    fi
    return 1
  fi
  (( ${DHCP_HX[fails]:-0} > 0 )) && ev+=("macOS's DHCP client gave up on it with 'server not responding' ${DHCP_HX[fails]} time(s) in the last 15 minutes")
  local x; for x in "${ev[@]}"; do DHCP_FLAP_WHY+="${DHCP_FLAP_WHY:+; }$x"; done
  # The ring's offer is the one to copy for the static-IP stopgap.
  for x in offer_ip offer_mask offer_router offer_dns; do
    [[ -z $(fact "dhcp_$x") && -n ${DHCP_HX[$x]-} ]] && fact_set "dhcp_$x" "${DHCP_HX[$x]}"
  done
  [[ -z $(fact dhcp_server_mac) && -n ${DHCP_HX[server_mac]-} ]] && fact_set dhcp_server_mac "${DHCP_HX[server_mac]}"
  return 0
}

dhcp__check_noaddr() {
  local ifc=$1 addr=$2 mac=$3 code='' c now
  if [[ -z $addr ]]; then
    bad "$ifc has no IPv4 address"
  else
    bad "$ifc only has a self-assigned address ($addr): the Mac gives itself one of these when DHCP gets it no address"
  fi
  dhcp__watch "$ifc" "$mac"
  c=${DHCP_PC[class]}
  # Whatever the wire showed, the Mac may have got its address meanwhile.
  if dhcp__bound "$ifc"; then
    now=$(dhcp__ifaddr "$ifc"); now=${now%% *}
    ok "the Mac got $now while netfix was listening"
    fact_set ipv4 "$now"; fact_set ipv4_kind dhcp; fact_set dhcp_state BOUND
    # …but a bind during the listen is not a fix when the recent history
    # shows the address being lost again and again (10 Dec 2026).
    if dhcp__flapping "$ifc" "$mac"; then
      warn "this address keeps getting lost: $DHCP_FLAP_WHY"
      verdict DHCP_REPLIES_DROPPED "This Mac has $now right now, but it keeps losing it: $DHCP_FLAP_WHY. The router IS answering, and its answers reach this Mac's network card, but the Mac's DHCP client keeps ignoring them, so the address comes and goes. This is a fault inside this Mac, NOT the router or the internet provider — other devices working proves nothing here. Suspects: AdGuard's or Cisco Secure Client's network filter, or a macOS bug after sleep."
      return 1
    fi
    return 0
  fi
  case $c in
    DHCP_OK)
      verdict DHCP_NO_ADDRESS "The router gave this Mac ${DHCP_PC[offer_ip]:-an address} and the Mac accepted it on the wire, but the address never got applied to $ifc. That is a fault inside this Mac (its network configuration service), not the router."
      return 1 ;;
    DHCP_UNCLEAR)
      verdict DHCP_NO_ADDRESS "This Mac has no usable IPv4 address. $(dhcp__why DHCP_UNCLEAR) Running 'netfix' (not --check) forces a fresh request and watches it."
      return 1 ;;
    DHCP_NO_OFFER|DHCP_REPLIES_DROPPED|DHCP_NAK|DHCP_IP_CONFLICT) code=$c ;;
  esac
  if [[ -z $code ]]; then   # nothing from this Mac on the wire (or no capture): ask the log
    if (( ${DHCP_LG[nak]:-0} )); then code=DHCP_NAK
    elif (( ${DHCP_LG[conflict]:-0} )); then code=DHCP_IP_CONFLICT
    elif (( ${DHCP_LG[txfail]:-0} )); then code=DHCP_CLIENT_SILENT
    elif [[ $c == DHCP_NONE ]] && (( ${DHCP_LG[tx_window]:-0} )); then
      code=DHCP_CLIENT_SILENT   # configd says it sent while netfix listened; nothing reached the wire
    elif (( ${DHCP_LG[lines]:-0} == 0 )) && [[ $c == DHCP_NONE || -z $c ]]; then
      code=DHCP_CLIENT_SILENT   # no configd DHCP activity at all and nothing on the wire
    fi
  fi
  case $code in
    DHCP_CLIENT_SILENT)
      if (( ${DHCP_LG[inactive]:-0} )); then
        verdict DHCP_NO_ADDRESS "The DHCP client reports the network link as inactive, so it isn't asking for an address — the Wi-Fi/Ethernet link itself is down."
      elif (( ${DHCP_LG[lines]:-0} == 0 )); then
        verdict "$code" "$(dhcp__why "$code") The DHCP client hasn't logged anything in 5 minutes: it isn't even trying."
      elif (( ${DHCP_LG[tx_window]:-0} )); then
        verdict "$code" "$(dhcp__why "$code") Its DHCP client logged ${DHCP_LG[tx_window]} send attempt(s) while netfix listened, yet nothing reached the network: the send path inside the Mac is broken."
      else
        verdict "$code" "$(dhcp__why "$code")"
      fi ;;
    '')
      local extra=''
      if (( ${DHCP_LG[noserver]:-0} )); then
        extra=" Its DHCP client tried ${DHCP_LG[tx]:-several} time(s) in the last 5 minutes and got no offer it could use ('no server'), then paused before retrying."
      fi
      verdict DHCP_NO_ADDRESS "$(dhcp__why DHCP_NO_ADDRESS)$extra Running 'netfix' (not --check) forces a fresh request and watches it."
      ;;
    *) verdict "$code" "$(dhcp__why "$code")" ;;
  esac
  return 1
}

# Manual (static) configuration that is not netfix's own.
dhcp__check_manual() {
  local ifc=$1 svc=$2 addr=$3 mask=$4 ip mk rt
  read -r _ ip mk rt <<<"$(dhcp__ns_info "$svc")"
  [[ $ip == - ]] && ip=$addr; [[ $mk == - ]] && mk=$mask; [[ $rt == - ]] && rt=${DHCP_S[router]-}
  fact_set ipv4_kind manual
  if [[ -z $addr || $addr == 169.254.* ]]; then
    bad "$svc is set to a manual IP ($ip) but $ifc has no usable address"
    verdict DHCP_MANUAL_MISCONFIG "$svc is set to a manual IP address ($ip) instead of getting one automatically, and that address isn't active. Switching $svc back to automatic (DHCP) fixes it."
    return 1
  fi
  if ! dhcp__is_ip "$rt"; then
    bad "$svc has a manual IP ($addr) but no router"
    verdict DHCP_MANUAL_MISCONFIG "$svc is set to a manual IP address ($addr) with no router, so nothing beyond this network is reachable. Switching $svc back to automatic (DHCP) fixes it."
    return 1
  fi
  if ! dhcp__same_net "$addr" "$rt" "${mk:-255.255.255.0}"; then
    bad "manual IP $addr/$(dhcp__prefix "${mk:-255.255.255.0}") and router $rt are on different subnets"
    verdict DHCP_MANUAL_MISCONFIG "$svc is set to a manual IP ($addr, mask $mk) whose router ($rt) isn't on the same subnet — that can't work. Switching $svc back to automatic (DHCP) fixes it."
    return 1
  fi
  if ! dhcp__router_answers "$rt"; then
    bad "manual IP $addr: the router it names ($rt) doesn't answer on this network"
    verdict DHCP_MANUAL_MISCONFIG "$svc is set to a manual IP ($addr, router $rt) and that router doesn't answer — most likely the manual setting is for a different network than the one you're on (or the router is down). Switching $svc back to automatic (DHCP) fixes the first case."
    return 1
  fi
  warn "$svc uses a manual IP ($addr/$(dhcp__prefix "${mk:-255.255.255.0}"), router $rt), not DHCP — fine if you set it on purpose"
  return 0
}

# Does ROUTER answer ARP? (one ping to fill the ARP cache; ARP reply is what counts)
dhcp__router_answers() {
  local rt=$1 m
  bg_timeout 3 ping -c 1 -t 2 "$rt" >/dev/null 2>&1 && return 0
  m=$(bg_timeout 3 arp -n "$rt" 2>/dev/null | awk '{print $4; exit}')
  [[ -n $m && $m != '(incomplete)' && $m == *:* ]]
}

# Saved static-IP record → DHCP_SV (key=value file; never sourced).
declare -gA DHCP_SV=()
dhcp__read_saved() {
  local k v f; f=$(dhcp__static_file); DHCP_SV=()
  [[ -f $f ]] || return 1
  while IFS='=' read -r k v; do [[ $k =~ ^[a-z_]+$ ]] && DHCP_SV[$k]=$v; done < "$f"
  return 0
}

# netfix's own temporary static IP is active: warn every run; fail if it no
# longer matches the network.
dhcp__check_static() {
  local addr=$2 since m
  dhcp__read_saved
  since=${DHCP_SV[saved_at]:-}; [[ -n $since ]] && since=" since $(dhcp__when "$since")"
  fact_set ipv4_kind manual
  if [[ -z $addr || $addr == 169.254.* || $addr != "${DHCP_SV[static_ip]:-$addr}" ]] \
     || ! dhcp__router_answers "${DHCP_SV[static_router]:-}"; then
    bad "netfix's temporary static IP (${DHCP_SV[static_ip]:-?}, router ${DHCP_SV[static_router]:-?})$since doesn't work on the network you're on now"
    verdict DHCP_MANUAL_MISCONFIG "netfix set a temporary static IP (${DHCP_SV[static_ip]:-?}, router ${DHCP_SV[static_router]:-?}) to get around the DHCP bug, but this isn't that network any more (its router doesn't answer — e.g. you moved to the hotspot or campus). Run 'netfix' to switch back to automatic (DHCP), or 'netfix --restore-dhcp'."
    return 1
  fi
  m=$(bg_timeout 3 arp -n "${DHCP_SV[static_router]}" 2>/dev/null | awk '{print $4; exit}')
  if [[ -n ${DHCP_SV[router_mac]-} && $m == *:* && $(dhcp__norm_mac "$m") != "${DHCP_SV[router_mac]}" ]]; then
    bad "netfix's temporary static IP is for a different network: router ${DHCP_SV[static_router]} has another hardware address than when it was set"
    verdict DHCP_MANUAL_MISCONFIG "netfix set a temporary static IP (${DHCP_SV[static_ip]}) for your home network, but the router at ${DHCP_SV[static_router]} here is a different box. Run 'netfix' to switch back to automatic (DHCP), or 'netfix --restore-dhcp'."
    return 1
  fi
  warn "netfix's TEMPORARY static IP is on$since: $addr, router ${DHCP_SV[static_router]:-?} (stopgap for the DHCP bug)"
  warn "run 'netfix --restore-dhcp' within a day to go back to automatic (DHCP); if DHCP fails again, run netfix"
  return 0
}

# ─── fixes ───────────────────────────────────────────────────────────────────
# Renew the lease, watching the exchange so the next check knows who's at fault.
dhcp__renew() {   # IF RELEASE(0|1)
  local ifc=$1 rel=$2 got
  need_sudo "renew the DHCP lease" || return 1
  if (( ! NETFIX_DRYRUN )); then rm -f "$RUN_DIR/dhcp-fix.pcap"{,.end}; dhcp__cap_start "$ifc" "$RUN_DIR/dhcp-fix.pcap"; fi
  if (( rel )); then
    if ! change "drop $ifc's current address" sudo ipconfig set "$ifc" NONE; then dhcp__cap_stop; return 1; fi
    : > "$RUN_DIR/dhcp-rearmed"   # the DHCP client was restarted from scratch this run
    (( NETFIX_DRYRUN )) || sleep 2
  fi
  if ! change "ask the router for a fresh address on $ifc" sudo ipconfig set "$ifc" DHCP; then
    dhcp__cap_stop
    (( rel )) && bad "$ifc may be left without an address: run 'sudo ipconfig set $ifc DHCP'"
    return 1
  fi
  (( NETFIX_DRYRUN )) && return 0
  if wait_until 20 dhcp__bound "$ifc"; then
    got=$(dhcp__ifaddr "$ifc"); ok "got an address: ${got%% *}"
    dhcp__cap_stop; rm -f "$RUN_DIR/dhcp-fix.pcap"{,.end}
  else
    sleep 1; dhcp__cap_stop
    date +%s > "$RUN_DIR/dhcp-fix.pcap.end"
    warn "still no address after 20 s"
  fi
  return 0
}
dhcp_fix_renew() { dhcp__renew "$(dhcp__iface)" 0; }
# Release+renew drops the address first: only when there's no real one left
# (a lease that is merely failing to renew still works until it expires).
dhcp_fix_release_renew() {
  local ifc a; ifc=$(dhcp__iface); a=$(dhcp__ifaddr "$ifc"); a=${a%% *}
  if [[ -n $a && $a != 169.254.* ]]; then
    note "the Mac still has $a; not dropping it (renewing only)"; return 1
  fi
  dhcp__renew "$ifc" 1
}

# ─── no-reboot recovery (DHCP_REPLIES_DROPPED, MAC_INBOUND_DROPPED,
# MAC_PROBES_NOT_SENT) ────────────────────────────────────────────────────────
# The router answers and the answers reach the Wi-Fi, but something inside
# the Mac loses them. Each rung below resets one more layer of the Mac's own
# stack, gentlest first: the DHCP client (re-arm), the interface (bounce),
# configd, the network extensions (60-intercept), then a static copy of the
# router's last answer. The driver's re-check after each rung is the proof.

# dhcp__svc_is_dhcp IF — the interface's network service is configured by DHCP
# (not Manual, not netfix's own temporary static IP, not manual-with-DHCP-
# router). `ipconfig set IF DHCP` on a manual service would leave the
# interface on DHCP while networksetup still says Manual.
dhcp__svc_is_dhcp() {
  local svc m k
  svc=$(dhcp__service "$1")
  [[ -n $svc ]] && read -r m _ <<<"$(dhcp__ns_info "$svc")"
  if [[ -z ${m-} || $m == off || $m == unknown ]]; then
    k=$(fact ipv4_kind); [[ $k == manual ]] && m=manual
  fi
  if [[ ${m-} == manual || ${m-} == manualdhcp || ${m-} == bootp ]]; then
    note "${svc:-$1} is set up by hand ($m), not by DHCP: leaving its DHCP client alone"; return 1
  fi
  return 0
}

# Re-arm the DHCP client even when the Mac still shows an address (release+
# renew refuses then): on 10 Dec 2026 the router ACKed every request at the
# Mac's own address while the client kept asking. Skipped when release+renew
# already restarted the client from scratch this run.
dhcp_fix_rearm() {
  local ifc a; ifc=$(dhcp__iface)
  if [[ -e $RUN_DIR/dhcp-rearmed ]]; then
    note "the DHCP client was already restarted from scratch this run"; return 1
  fi
  dhcp__svc_is_dhcp "$ifc" || return 1

  a=$(dhcp__ifaddr "$ifc"); a=${a%% *}
  confirm "Restart this Mac's DHCP client on $ifc from scratch (${a:+drops $a and }asks the router again; a few seconds offline)?" || return 1
  dhcp__renew "$ifc" 1
}

# Take the interface down and up: clears the interface's addresses, its
# autoconfiguration state and the per-interface socket/filter state a Wi-Fi
# power toggle may keep. Works on Ethernet too.
dhcp_fix_bounce_iface() {
  local ifc; ifc=$(dhcp__iface)
  [[ $ifc =~ ^en[0-9]+$ ]] || return 1
  confirm "Take $ifc down and back up (resets its addresses; the network drops for ~10 s)?" || return 1
  need_sudo "take $ifc down and back up" || return 1
  change "take $ifc down" sudo ifconfig "$ifc" down || return 1
  (( NETFIX_DRYRUN )) || sleep 2
  if ! change "bring $ifc back up" sudo ifconfig "$ifc" up; then
    (( NETFIX_DRYRUN )) || sleep 1
    if ! change "bring $ifc back up (second try)" sudo ifconfig "$ifc" up; then
      bad "$ifc may still be DOWN"
      tell "Bring the network interface back up: run 'sudo ifconfig $ifc up' (or turn Wi-Fi off and on from the menu bar)."
      return 0
    fi
  fi
  (( NETFIX_DRYRUN )) && return 0
  # Watch the exchange that follows, so the re-check judges it from the wire.
  rm -f "$RUN_DIR/dhcp-fix.pcap"{,.end}; dhcp__cap_start "$ifc" "$RUN_DIR/dhcp-fix.pcap"
  info "  ${_D}… waiting for $ifc to rejoin and get an address (up to 30 s)${_N}"
  # Any real address counts: a Manual service never shows a DHCP "BOUND".
  if wait_until 30 dhcp__has_ipv4 "$ifc"; then
    local got; got=$(dhcp__ifaddr "$ifc"); ok "$ifc is back with ${got%% *}"
    dhcp__cap_stop; rm -f "$RUN_DIR/dhcp-fix.pcap"{,.end}
  else
    sleep 1; dhcp__cap_stop; date +%s > "$RUN_DIR/dhcp-fix.pcap.end"
    warn "$ifc is up again but has no address after 30 s"
  fi
  return 0
}

dhcp__configd_pid() { pgrep -x configd 2>/dev/null | head -1; }
dhcp__configd_new() { local p; p=$(dhcp__configd_pid); [[ -n $p && $p != "$1" ]]; }
dhcp__has_ipv4() { local a; a=$(dhcp__ifaddr "$1"); a=${a%% *}; [[ -n $a && $a != 169.254.* ]]; }

# Restart configd, which runs macOS's DHCP client (IPConfiguration) and the
# whole network configuration: launchd starts it again at once and it
# rebuilds every interface's addresses, routes and DNS from scratch.
dhcp_fix_restart_configd() {
  local ifc old got; ifc=$(dhcp__iface)
  old=$(dhcp__configd_pid)
  info "  configd is the part of macOS that runs the DHCP client and sets up addresses, routes and DNS."
  info "  Restarting it rebuilds all of that from scratch; the network blinks for a few seconds, apps keep running."
  confirm "Restart configd (macOS's network configuration service; the network blinks for a few seconds)?" || return 1
  need_sudo "restart configd" || return 1
  change "restart configd (SIGTERM; launchd starts it again at once)" sudo killall -TERM configd || return 1
  (( NETFIX_DRYRUN )) && return 0
  if wait_until 15 dhcp__configd_new "$old"; then
    note "configd is back (pid ${old:-?} → $(dhcp__configd_pid))"
  else
    warn "configd hasn't come back with a new process yet (launchd normally restarts it within a second)"
  fi
  info "  ${_D}… waiting for $ifc to get its address back (up to 30 s)${_N}"
  if wait_until 30 dhcp__has_ipv4 "$ifc"; then
    got=$(dhcp__ifaddr "$ifc"); ok "configd restarted; $ifc has ${got%% *}"
  else
    warn "configd restarted but $ifc has no address after 30 s"
  fi
  return 0
}

# Prefer 10-link's toggle (bounded, retries, never leaves Wi-Fi off). The
# fallback is bounded too, retries "on" once, and once Wi-Fi has been turned
# off it always returns 0 so netfix re-checks (and sees LINK_WIFI_OFF if the
# "on" never took).
dhcp_fix_toggle_wifi() {
  local ifc rc; ifc=$(dhcp__iface)
  dhcp__is_wifi "$ifc" || return 1
  if declare -F link_fix_wifi_toggle >/dev/null; then
    link_fix_wifi_toggle; rc=$?
    (( rc == 0 && ! NETFIX_DRYRUN )) && dhcp__bound "$ifc" && ok "Wi-Fi rejoined and got an address"
    return "$rc"
  fi
  change "turn Wi-Fi off" bg_timeout 10 networksetup -setairportpower "$ifc" off || return 1
  (( NETFIX_DRYRUN )) && { change "turn Wi-Fi back on" bg_timeout 10 networksetup -setairportpower "$ifc" on; return 0; }
  sleep 3
  if ! change "turn Wi-Fi back on" bg_timeout 10 networksetup -setairportpower "$ifc" on; then
    sleep 2
    if ! change "turn Wi-Fi back on (second try)" bg_timeout 10 networksetup -setairportpower "$ifc" on; then
      bad "Wi-Fi may still be OFF: turn it on from the menu bar (or run 'networksetup -setairportpower $ifc on')"
      return 0
    fi
  fi
  if wait_until 30 dhcp__bound "$ifc"; then ok "Wi-Fi rejoined and got an address"
  else warn "Wi-Fi is back on but has no address yet"; fi
  return 0
}

# dhcp__reply_facts IF — make sure the dhcp_offer_* facts hold the router's
# newest answer (Offer or ACK: on 10 Dec 2026 there were only ACKs, to
# INIT-REBOOT requests) to this Mac: the check's facts, else a capture made
# this run (a fix's, or the check's listen), else the recorder's ring (last
# 30 min, this boot). Returns 1 if there is none.
dhcp__reply_facts() {
  local ifc=$1 mac f k srv
  dhcp__is_ip "$(fact dhcp_offer_ip)" && return 0
  mac=$(dhcp__mac "$ifc")
  for f in "$RUN_DIR/dhcp-fix.pcap" "$RUN_DIR/dhcp-used.pcap" "$RUN_DIR/dhcp-live.pcap"; do
    [[ -s $f ]] || continue
    if dhcp__pc_load "$f" "$mac" "$(cat "$f.end" 2>/dev/null)" "" "$(fact gateway)" && dhcp__is_ip "${DHCP_PC[offer_ip]-}"; then
      dhcp__pc_facts; note "using the router's answer captured during this run"; return 0
    fi
  done
  if ! dhcp__is_ip "${DHCP_HX[offer_ip]-}"; then
    srv=$(fact dhcp_server); [[ -n $srv ]] || srv=${DHCP_S[server]:-$(fact gateway)}
    dhcp__history "$ifc" "$mac" "$srv"
  fi
  dhcp__is_ip "${DHCP_HX[offer_ip]-}" || return 1
  for k in offer_ip offer_mask offer_router offer_dns; do
    [[ -n ${DHCP_HX[$k]-} ]] && fact_set "dhcp_$k" "${DHCP_HX[$k]}"
  done
  [[ -n ${DHCP_HX[server_mac]-} ]] && fact_set dhcp_server_mac "${DHCP_HX[server_mac]}"
  note "using the router's last answer from netfix's background recorder"
  return 0
}

# Stopgap: use exactly what the router last answered this Mac, statically.
# For MAC_* this also moves the address from the DHCP client to a manual
# configuration, a different path through configd.
dhcp_fix_static_from_offer() {
  local ifc svc ip mk rt dns ns f dir
  ifc=$(dhcp__iface); svc=$(dhcp__service "$ifc")
  # MAC_*: only when the Mac has lost its address. While it holds one, a static
  # copy of it changes nothing, and it would outlive the lease (the router may
  # later hand that address to another device).
  if [[ ${VERDICT-} == MAC_* ]] && dhcp__has_ipv4 "$ifc"; then
    note "the Mac still holds an address on $ifc: a static copy of it wouldn't change anything"; return 1
  fi
  dhcp__reply_facts "$ifc" || { note "no answer from the router to this Mac was captured (live or by the recorder): nothing to copy"; return 1; }
  ip=$(fact dhcp_offer_ip); mk=$(fact dhcp_offer_mask); rt=$(fact dhcp_offer_router); dns=$(fact dhcp_offer_dns)
  if [[ -z $svc ]] || ! dhcp__is_ip "$ip" || ! dhcp__is_ip "$mk" || ! dhcp__is_ip "$rt"; then
    note "no captured answer to copy (need the router's IP, mask and router)"; return 1
  fi
  [[ -n $dns ]] || dns=$rt
  if [[ $(fact dhcp_offer_disagree) == 1 ]]; then
    tell "More than one DHCP server answered this Mac with different settings ($(fact dhcp_offers)), so netfix won't guess a static IP. Unplug any extra router, extender or travel router on this network, then run netfix again."
    return 3
  fi
  # An existing record only blocks this if that static IP is still in place
  # (a stale one, with the service back on DHCP, just gets replaced).
  if [[ -f $(dhcp__static_file) && $(dhcp__ns_info "$svc") == manual* ]]; then
    note "a netfix static IP is already set"; return 1
  fi
  info "  The router's last answer to this Mac gave it $ip / $mk, router $rt, DNS $dns."
  info "  Stopgap: set exactly that by hand on $svc, so the Mac stops depending on its DHCP client."
  confirm "Set a TEMPORARY static IP on $svc ($ip, router $rt, DNS $dns)?" || return 1
  need_sudo "set a temporary static IP" || return 1
  read -r ns _ <<<"$(dhcp__ns_info "$svc")"
  f=$(dhcp__static_file); dir=$(dhcp__state_dir)
  local rec
  rec=$(printf '%s\n' "saved_at=$(date +%s)" "iface=$ifc" "svc=$svc" \
    "prev_info=$(dhcp__ns_info "$svc")" "prev_dns=$(dhcp__ns_dns "$svc")" \
    "static_ip=$ip" "static_mask=$mk" "static_router=$rt" "static_dns=$dns" \
    "router_mac=$(fact dhcp_server_mac)" "ssid=$(fact ssid)" "prev_method=$ns")
  if (( NETFIX_DRYRUN )); then
    printf '  %s[dry-run]%s save current settings to %s:\n      %s\n' "$_D" "$_N" "$f" "${rec//$'\n'/$'\n      '}"
  elif ! { mkdir -p "$dir" && printf '%s\n' "$rec" > "$f"; }; then
    bad "couldn't save current settings to $f"; return 1
  fi
  # shellcheck disable=SC2086  # dns is a space-separated server list
  if ! change "set $svc to static $ip/$mk router $rt" sudo networksetup -setmanual "$svc" "$ip" "$mk" "$rt"; then
    (( NETFIX_DRYRUN )) || rm -f "$f"; return 1
  fi
  # shellcheck disable=SC2086
  change "set $svc's DNS servers to $dns" sudo networksetup -setdnsservers "$svc" $dns
  (( NETFIX_DRYRUN )) && return 0
  # Let configd apply it before the driver re-checks (else the re-check races it).
  wait_until 10 dhcp__has_ipv4 "$ifc" || warn "$ifc doesn't show $ip yet"
  tell "A TEMPORARY static IP ($ip) is set on $svc to get around this Mac ignoring the router. Undo it with 'netfix --restore-dhcp' (back to automatic DHCP) within a day: the router may give $ip to another device. If DHCP fails again after that, run netfix again."
  tell "If you take the laptop to another network (hotspot, campus), run 'netfix --restore-dhcp' first."
  # Not left in place unless it helps: the driver undoes it if the re-check
  # right after this still fails at the address/router layer it was meant to
  # fix. A later-layer fault (DNS, AdGuard, HTTP) keeps it: it did its job.
  undo_if_still_broken dhcp__static_undo 'DHCP_*|MAC_*|ROUTE_*'
  return 0
}

# Undo a static IP that didn't help (driver: the re-check after it failed).
dhcp__static_undo() {
  warn "the temporary static IP didn't bring the network back; undoing it"
  if dhcp__restore; then
    if [[ -f $RUN_DIR/todo ]]; then   # its "undo it later" instructions are moot now
      grep -v -F -e 'A TEMPORARY static IP (' -e "run 'netfix --restore-dhcp' first" "$RUN_DIR/todo" > "$RUN_DIR/todo.tmp"
      mv -f "$RUN_DIR/todo.tmp" "$RUN_DIR/todo"
    fi
    ok "netfix's temporary static IP is undone (back to how it was)"
  else
    bad "netfix couldn't undo its temporary static IP"
    tell "netfix's temporary static IP is still set and didn't help: run 'netfix --restore-dhcp'."
  fi
  return 0
}

dhcp_fix_tell_reboot() {
  case ${VERDICT-} in
    DHCP_REPLIES_DROPPED|MAC_INBOUND_DROPPED|MAC_PROBES_NOT_SENT)
      tell "This Mac is losing the network's answers inside itself (the router and the internet provider are fine, so don't power-cycle them). Everything netfix can do without a restart has failed: see the steps above. Only as a last resort, save your work and restart the Mac; first keep this run's report (the evidence is in it), and after the restart run 'netfix --postmortem' so the cause gets recorded." ;;
    *)
      tell "This Mac's DHCP client is stuck (it's not the router) and the fixes above didn't free it. Only as a last resort, save your work and restart the Mac; then run 'netfix --postmortem' so the cause gets recorded." ;;
  esac
  return 3
}

# dhcp__hotspot IF — this network is an iPhone/iPad Personal Hotspot (they
# hand out 172.20.10.x with router 172.20.10.1). 30-route's `hotspot` fact
# isn't set yet when DHCP fails (no address, no route), so look for it here:
# the SSID (may be redacted), the last lease's router/server, any 172.20.10.x
# in the configd log, or the DHCP server seen on the wire.
dhcp__hotspot() {
  local s pk
  [[ $(fact hotspot) == 1 ]] && return 0
  s=$(fact ssid); s=${s,,}
  [[ $s == *iphone* || $s == *ipad* || $s == *hotspot* ]] && return 0
  (( ${DHCP_LG[hotspot]:-0} )) && return 0
  for s in "$(fact dhcp_server)" "$(fact gateway)" "${DHCP_S[router]-}" "${DHCP_S[server]-}"; do
    [[ $s == 172.20.10.* ]] && return 0
  done
  pk=$(bg_timeout 5 ipconfig getpacket "${1:-$(dhcp__iface)}" 2>/dev/null)
  [[ $pk =~ (router|server_identifier|yiaddr)[^0-9]*172\.20\.10\. ]]
}

dhcp_fix_tell_router() {
  local gw; gw=$(fact dhcp_server); [[ -n $gw ]] || gw=$(fact gateway)
  if dhcp__hotspot "$(dhcp__iface)"; then
    tell "Your iPhone hotspot isn't handing out addresses: on the iPhone turn Personal Hotspot off and on (or toggle Airplane mode), then rejoin it from the Mac."
  else
    tell "The router${gw:+ ($gw)} isn't answering DHCP. Reboot it: unplug its power for 10 seconds, plug it back in, wait 2–3 minutes, then run netfix again."
    tell "Phones and other devices already on the Wi-Fi keep their old addresses for hours, so them working does NOT mean the router is fine."
  fi
  return 3
}

dhcp_fix_tell_nak() {
  tell "The router keeps refusing this Mac's address request. Turn Wi-Fi off and on; if that doesn't help, reboot the router (unplug 10 s)."
  return 3
}

dhcp_fix_tell_conflict() {
  tell "Another device is using the same IP address as this Mac. Reboot the router (it re-hands addresses), or find the device with a hard-coded IP and set it to automatic."
  return 3
}

# Manual configuration that doesn't fit: back to DHCP.
dhcp_fix_manual_to_dhcp() {
  local ifc svc ip mk rt rec f
  ifc=$(dhcp__iface); svc=$(dhcp__service "$ifc"); [[ -n $svc ]] || return 1
  if [[ -f $(dhcp__static_file) ]]; then dhcp__restore; return $(( $? == 0 ? 0 : 1 )); fi
  read -r _ ip mk rt <<<"$(dhcp__ns_info "$svc")"
  confirm "Switch $svc from its manual IP ($ip, router $rt) back to automatic (DHCP)?" || return 1
  need_sudo "switch $svc to DHCP" || return 1
  f="$(dhcp__state_dir)/manual-ip.before-netfix"
  rec="$(date '+%F %T') $svc manual: ip=$ip mask=$mk router=$rt dns=$(dhcp__ns_dns "$svc")"
  if (( NETFIX_DRYRUN )); then
    printf '  %s[dry-run]%s note old settings in %s: %s\n' "$_D" "$_N" "$f" "$rec"
  else
    mkdir -p "$(dhcp__state_dir)"; printf '%s\n' "$rec" >> "$f"
    info "  your old manual settings are noted in $f"
  fi
  change "switch $svc to automatic (DHCP)" sudo networksetup -setdhcp "$svc" || return 1
  (( NETFIX_DRYRUN )) && return 0
  if wait_until 20 dhcp__bound "$ifc"; then ok "$svc got an address by DHCP"; else warn "$svc is on DHCP but has no address yet"; fi
  return 0
}

# ─── --restore-dhcp ──────────────────────────────────────────────────────────
dhcp__restore() {
  local svc ifc pm pip pmk prt pdns f
  f=$(dhcp__static_file)
  if ! dhcp__read_saved; then
    info "No temporary static IP from netfix is set — nothing to restore."
    return 0
  fi
  svc=${DHCP_SV[svc]:-Wi-Fi}; ifc=${DHCP_SV[iface]:-en0}
  read -r pm pip pmk prt <<<"${DHCP_SV[prev_info]:-dhcp - - -}"
  pdns=${DHCP_SV[prev_dns]:-Empty}
  if ! can_change; then
    local what dw
    case $pm in
      manual) what="its old manual IP ($pip, router $prt)" ;;
      manualdhcp) what="manual-with-DHCP-router ($pip)" ;;
      *) what="automatic (DHCP)" ;;
    esac
    case $pdns in
      unknown) dw="leave DNS as is" ;;
      Empty) dw="put DNS back to the network's own" ;;
      *) dw="put DNS back to $pdns" ;;
    esac
    info "--check: would restore $svc from netfix's temporary static IP (${DHCP_SV[static_ip]:-?}) to $what, $dw, and remove $f. Run 'netfix --restore-dhcp' without --check to do it."
    return 0
  fi
  info "Restoring $svc to how it was before netfix's static IP (${DHCP_SV[static_ip]:-?}):"
  need_sudo "restore $svc's network settings" || return 1
  case $pm in
    manual)
      change "put $svc's old manual IP back ($pip, router $prt)" sudo networksetup -setmanual "$svc" "$pip" "$pmk" "$prt" || return 1 ;;
    manualdhcp)
      change "put $svc back to manual-with-DHCP-router ($pip)" sudo networksetup -setmanualwithdhcprouter "$svc" "$pip" || return 1 ;;
    *)
      change "switch $svc back to automatic (DHCP)" sudo networksetup -setdhcp "$svc" || return 1 ;;
  esac
  if [[ $pdns == unknown ]]; then
    warn "netfix couldn't read $svc's DNS servers before it set ${DHCP_SV[static_dns]:-them}, so it leaves DNS alone"
    tell "Check $svc's DNS servers (System Settings › Wi-Fi › Details › DNS): netfix set ${DHCP_SV[static_dns]:-the router} there; remove it unless you want it."
  else
    # shellcheck disable=SC2086  # pdns is a space-separated list or "Empty"
    change "restore $svc's DNS servers ($pdns)" sudo networksetup -setdnsservers "$svc" $pdns || return 1
  fi
  if (( NETFIX_DRYRUN )); then
    printf '  %s[dry-run]%s remove %s\n' "$_D" "$_N" "$f"; return 0
  fi
  rm -f "$f"
  # From here on the settings HAVE changed: always return 0 so netfix re-checks.
  if [[ $pm == manual ]]; then ok "$svc restored"; return 0; fi
  if wait_until 20 dhcp__bound "$ifc"; then
    local a; a=$(dhcp__ifaddr "$ifc"); ok "$svc is back on DHCP with ${a%% *}"
  else
    warn "$svc is back on DHCP but has no address yet — if it stays that way, run 'netfix'"
  fi
  return 0
}
dhcp_cmd_restore() { dhcp__restore; }

# ─── --pcap FILE ─────────────────────────────────────────────────────────────
dhcp_cmd_pcap() {
  local file='' mac='' c dur
  while (( $# )); do
    case $1 in
      --mac) mac=${2-}; shift ;;
      -*) echo "netfix --pcap: unknown option $1" >&2; return 2 ;;
      *) file=$1 ;;
    esac
    shift
  done
  [[ -n $file ]] || { echo "usage: netfix --pcap FILE [--mac CLIENT-MAC]" >&2; return 2; }
  [[ -r $file ]] || { echo "netfix --pcap: can't read $file" >&2; return 2; }
  if ! dhcp__pc_load "$file" "$mac" "" "$(dhcp__mac "$(dhcp__iface)")"; then
    echo "netfix --pcap: $file isn't a packet capture tcpdump can read (pcap/pcapng from Wireshark or tcpdump)" >&2
    return 2
  fi
  c=${DHCP_PC[class]}
  if [[ $c == DHCP_NONE ]]; then
    info "${_B}$(basename "$file")${_N}: no DHCP traffic${mac:+ for $mac} in this capture."
    return 0
  fi
  dur=''
  [[ -n ${DHCP_PC[first]-} ]] && dur="$(dhcp__hms "${DHCP_PC[first]}")–$(dhcp__hms "${DHCP_PC[last]}"), $(dhcp__dur $(( ${DHCP_PC[last]%.*} - ${DHCP_PC[first]%.*} )))"
  info "${_B}DHCP in $(basename "$file")${_N} (client ${DHCP_PC[mac]}${dur:+, $dur})"
  if [[ -z $mac ]] && (( ${DHCP_PC[clients]:-0} > 1 )); then
    info "  ${DHCP_PC[clients]} devices did DHCP in this capture; showing ${DHCP_PC[mac]} (pick another with --mac MAC)"
  fi
  info "  $(dhcp__pc_line)"
  (( ${DHCP_PC[offer_disagree]:-0} )) && info "  several DHCP servers answered with different settings: ${DHCP_PC[offers]}"
  [[ -n ${DHCP_PC[offer_ip]-} ]] && info "  offer: $(dhcp__offer_desc)"
  (( ${DHCP_PC[ignored]:-0} )) && info "  the Mac didn't act on ${DHCP_PC[ignored]} of those answers (${DHCP_PC[ignored_offer]:-0} offer(s), ${DHCP_PC[ignored_ack]:-0} ACK(s))"
  (( ${DHCP_PC[others]:-0} )) && info "  ${DHCP_PC[others]} other device(s) were asking too (their answers usually aren't visible from this Mac)"
  if [[ $c == DHCP_OK ]]; then ok "$(dhcp__why "$c")  [$c]"; return 0; fi
  bad "$(dhcp__why "$c")  [$c]"
  return 1
}

# ─── evidence ────────────────────────────────────────────────────────────────
dhcp_evidence() {
  local ifc svc; ifc=$(dhcp__iface); svc=$(dhcp__service "$ifc")
  echo "### ipconfig getsummary $ifc"; bg_timeout 5 ipconfig getsummary "$ifc" 2>&1
  echo; echo "### ipconfig getpacket $ifc"; bg_timeout 5 ipconfig getpacket "$ifc" 2>&1
  echo; echo "### networksetup -getinfo $svc"; bg_timeout 5 networksetup -getinfo "$svc" 2>&1
  echo "DNS servers: $(dhcp__ns_dns "$svc")"
  if [[ -f $(dhcp__static_file) ]]; then echo; echo "### netfix static IP record"; cat "$(dhcp__static_file)"; fi
  local p
  for p in "$RUN_DIR/dhcp-used.pcap" "$RUN_DIR/dhcp-live.pcap" "$RUN_DIR/dhcp-fix.pcap"; do
    [[ -s $p ]] || continue
    echo; echo "### DHCP capture $(basename "$p")"
    bg_timeout 10 tcpdump -r "$p" -n -e 'udp port 67 or udp port 68' 2>&1 | head -60
    # Judge the exchange up to when the capture stopped, not its last packet
    # (an Offer left unanswered until the end was ignored, not "unclear").
    dhcp_pcap_classify "$p" "$(dhcp__mac "$ifc")" "$(cat "$p.end" 2>/dev/null)"
  done
  if [[ -s $RUN_DIR/dhcp-ring.txt ]]; then
    echo; echo "### DHCP in the recorder's ring, last 30 min (this Mac's MAC and its DHCP server only)"
    cat "$RUN_DIR/dhcp-ring.txt"
  fi
  echo; echo "### configd DHCP log, last 30 min"
  log_since 1800 "$(dhcp__log_pred "$ifc")" | tail -300
}

# dhcp__stack_dump IF MINUTES — the Mac-side state that decides whether a
# DHCP answer (or any answer) reaches its program. No sudo. Used before the
# first fix (the fixes destroy it) and live in the report.
dhcp__stack_dump() {
  local ifc=$1 min=$2
  echo "### ifconfig -v $ifc   (eflags: look for AUTOCONFIGURING)"
  bg_timeout 5 ifconfig -v "$ifc" 2>&1
  echo; echo "### UDP port 68 sockets (netstat -anv -p udp: Recv-Q > 0 = answers waiting unread; pid = who holds it)"
  bg_timeout 10 netstat -anv -p udp 2>&1 | awk 'NR <= 2 || $4 ~ /[.:]68$/'
  echo "(configd holds UDP 68 only while a DHCP exchange is running)"
  echo; echo "### sysctl net.cfil   (content filters: active_count, sock_attached_count)"
  bg_timeout 5 sysctl net.cfil 2>&1
  echo; echo "### scutil --nwi"
  bg_timeout 5 scutil --nwi 2>&1
  echo; echo "### ipconfig getsummary $ifc"
  bg_timeout 5 ipconfig getsummary "$ifc" 2>&1
  echo; echo "### IPConfiguration log (info + debug), last $min min, newest 400 lines"
  bg_timeout 30 log show --last "${min}m" --info --debug --style compact \
    --predicate 'subsystem == "com.apple.IPConfiguration"' 2>&1 \
    | grep -vE '^(Timestamp|Filtering the log)' | tail -400
}

DHCP_SNAP_CODES=" DHCP_REPLIES_DROPPED DHCP_CLIENT_SILENT DHCP_NO_ADDRESS MAC_INBOUND_DROPPED MAC_PROBES_NOT_SENT "
# Pre-fix hook (driver): snapshot before the first rung changes anything. The
# IPConfiguration debug log is gone within minutes; the sockets on port 68
# and the interface flags are gone after the first renew.
dhcp_prefix_snapshot() {
  [[ $DHCP_SNAP_CODES == *" ${1-} "* ]] || return 0
  { echo "taken $(date '+%Y-%m-%d %H:%M:%S') for ${1}, before any fix"; echo
    dhcp__stack_dump "$(dhcp__iface)" 10; } > "$RUN_DIR/prefix-snapshot.txt" 2>&1
}

dhcp_ev_stack() {
  local ifc; ifc=$(dhcp__iface)
  if [[ -s $RUN_DIR/prefix-snapshot.txt ]]; then
    echo "##### BEFORE the first fix"
    cat "$RUN_DIR/prefix-snapshot.txt"
    echo; echo "##### NOW (after the fixes)"
    dhcp__stack_dump "$ifc" 3
  else
    dhcp__stack_dump "$ifc" 10
  fi
}

# ─── registration ────────────────────────────────────────────────────────────
register_check 200 dhcp dhcp_check "IPv4 address and DHCP lease"

register_fix DHCP_REPLIES_DROPPED 10 dhcp_fix_renew          "renew the DHCP lease (watching the exchange)"
register_fix DHCP_REPLIES_DROPPED 15 dhcp_fix_release_renew  "release and renew the DHCP lease"
register_fix DHCP_REPLIES_DROPPED 16 dhcp_fix_rearm          "restart the DHCP client from scratch (asks first)"
register_fix DHCP_REPLIES_DROPPED 20 dhcp_fix_toggle_wifi    "turn Wi-Fi off and on"
register_fix DHCP_REPLIES_DROPPED 22 dhcp_fix_bounce_iface   "take the network interface down and up (asks; admin)"
register_fix DHCP_REPLIES_DROPPED 45 dhcp_fix_restart_configd "restart configd, macOS's network configuration service (asks; admin)"
register_fix DHCP_REPLIES_DROPPED 60 dhcp_fix_static_from_offer "temporary static IP copied from the router's last answer (asks first)"
register_fix DHCP_REPLIES_DROPPED 90 dhcp_fix_tell_reboot    "last resort: tell you to restart the Mac"

# Incoming packets lost inside the Mac (30-route / 40-internet): the same
# Mac-side family as DHCP_REPLIES_DROPPED, so the same no-reboot ladder;
# 60-intercept adds AdGuard (18), Cisco (35) and the network extensions (50).
for _c in MAC_INBOUND_DROPPED MAC_PROBES_NOT_SENT; do
  register_fix "$_c" 16 dhcp_fix_rearm            "restart the DHCP client from scratch (asks first)"
  register_fix "$_c" 22 dhcp_fix_bounce_iface     "take the network interface down and up (asks; admin)"
  register_fix "$_c" 45 dhcp_fix_restart_configd  "restart configd, macOS's network configuration service (asks; admin)"
  register_fix "$_c" 60 dhcp_fix_static_from_offer "temporary static IP copied from the router's last answer (asks first)"
  register_fix "$_c" 90 dhcp_fix_tell_reboot      "last resort: tell you to restart the Mac"
done
unset _c

register_fix DHCP_CLIENT_SILENT 10 dhcp_fix_renew           "renew the DHCP lease (watching the exchange)"
register_fix DHCP_CLIENT_SILENT 15 dhcp_fix_release_renew    "release and renew the DHCP lease"
register_fix DHCP_CLIENT_SILENT 20 dhcp_fix_toggle_wifi      "turn Wi-Fi off and on"
register_fix DHCP_CLIENT_SILENT 45 dhcp_fix_restart_configd  "restart configd, macOS's network configuration service (asks; admin)"
register_fix DHCP_CLIENT_SILENT 90 dhcp_fix_tell_reboot      "last resort: tell you to restart the Mac"

register_fix DHCP_NO_OFFER 10 dhcp_fix_renew                 "renew the DHCP lease (watching the exchange)"
register_fix DHCP_NO_OFFER 20 dhcp_fix_toggle_wifi           "turn Wi-Fi off and on"
register_fix DHCP_NO_OFFER 40 dhcp_fix_tell_router           "tell you how to reboot the router / hotspot"

register_fix DHCP_NAK 10 dhcp_fix_renew                      "renew the DHCP lease"
register_fix DHCP_NAK 15 dhcp_fix_release_renew              "release and renew the DHCP lease"
register_fix DHCP_NAK 20 dhcp_fix_toggle_wifi                "turn Wi-Fi off and on"
register_fix DHCP_NAK 40 dhcp_fix_tell_nak                   "tell you what to try on the router"

register_fix DHCP_IP_CONFLICT 15 dhcp_fix_release_renew      "release and renew the DHCP lease"
register_fix DHCP_IP_CONFLICT 20 dhcp_fix_toggle_wifi        "turn Wi-Fi off and on"
register_fix DHCP_IP_CONFLICT 40 dhcp_fix_tell_conflict      "tell you how to clear the address conflict"

register_fix DHCP_MANUAL_MISCONFIG 10 dhcp_fix_manual_to_dhcp "switch the network service back to automatic (DHCP) (asks first)"

register_fix DHCP_NO_ADDRESS 10 dhcp_fix_renew               "renew the DHCP lease (watching the exchange)"
register_fix DHCP_NO_ADDRESS 15 dhcp_fix_release_renew       "release and renew the DHCP lease"
register_fix DHCP_NO_ADDRESS 20 dhcp_fix_toggle_wifi         "turn Wi-Fi off and on"
register_fix DHCP_NO_ADDRESS 90 dhcp_fix_tell_reboot         "last resort: tell you to restart the Mac"

register_evidence 200 dhcp_evidence "IPv4 / DHCP (lease, configd log, captures)"
register_evidence 205 dhcp_ev_stack "Mac-side receive path (interface flags, UDP 68 sockets, content filters, IPConfiguration log; before the first fix and now)"
register_pre_fix dhcp_prefix_snapshot

register_command pcap dhcp_cmd_pcap "FILE [--mac MAC]  read a saved capture's DHCP exchange and say who's at fault"
register_command restore-dhcp dhcp_cmd_restore "undo a temporary static IP set by netfix (back to DHCP)"
