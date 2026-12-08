# shellcheck shell=bash
# netfix/10-link.sh — layer 1: the Wi-Fi radio and the physical adapter.
#
# Finds the adapter that carries (or should carry) the internet, then checks:
#   100 wifi     Wi-Fi hardware present, radio on, joined a network, password
#                accepted, macOS's Wi-Fi service (airportd) not stuck
#   110 adapter  a dead / wrong wired or USB adapter isn't holding the
#                default route while Wi-Fi is fine
#   120 signal   the Wi-Fi signal is usable
# Facts: wifi_dev wifi_svc iface iface_kind mac wifi_power wifi_link ssid rssi
#        noise channel, plus iface_port wifi_band wifi_txrate wifi_security
#        ssid_hidden(0|1) wrong_iface.
#
# Signal/channel/rate come from CoreWLAN through osascript's JavaScript bridge
# (~60 ms, no sudo). macOS 26 hides the network NAME (SSID/BSSID) from tools
# without Location permission; everything else still works, so the name is
# reported as hidden rather than guessed. `networksetup -getairportnetwork`
# also lies on macOS 26 ("not associated" while joined) and is never used for
# association; the interface's "status: active" is.

LINK_US=$'\037'                       # field separator for parsed tool output
: "${LINK_RSSI_FAIL:=-82}" "${LINK_SNR_FAIL:=10}"   # below this nothing works
: "${LINK_RSSI_WARN:=-72}" "${LINK_SNR_WARN:=20}"   # below this it's flaky
: "${LINK_REJOIN_MAX:=4}"             # saved networks the rejoin fix tries
: "${LINK_ASSOC_GRACE:=10}"           # s to let an in-flight auto-join finish
: "${LINK_SET_TIMEOUT:=10}"           # s before a power/join command counts as hung

declare -gA LINK_PORT=() LINK_ST=() LINK_IP=() LINK_UP=() LINK_MAC=() LINK_SVC=()
declare -ga LINK_ORDER=()
LINK_WDEV='' LINK_D='' LINK_DGW=''
LINK_POWER='' LINK_ASSOC=0 LINK_WEDGE=''

# CoreWLAN snapshot of one interface → US-separated fields, or NOIF.
# shellcheck disable=SC2016  # JavaScript source: $ is the ObjC bridge, not shell
LINK_JXA='ObjC.import("CoreWLAN");
function run(argv) {
  var i = $.CWWiFiClient.sharedWiFiClient.interfaceWithName(argv[0]);
  if (!i || i.isNil()) return "NOIF";
  var s = function (o) { return (!o || o.isNil()) ? "" : ObjC.unwrap(o); };
  var c = i.wlanChannel, h = c && !c.isNil();
  return [i.powerOn ? "on" : "off", i.interfaceMode, i.rssiValue, i.noiseMeasurement,
    i.transmitRate, h ? c.channelNumber : "", h ? c.channelBand : "", h ? c.channelWidth : "",
    s(i.ssid), s(i.bssid), i.security].join("\u001f");
}'

# Unified-log lines about joining Wi-Fi (airportd's corewifi "AUTO-JOIN: Join
# SUCCEEDED|FAILED (duration=…, error=…)", its "Auto-join association failed
# due to incorrect password" / "802.1X authentication failed for …", manual
# joins "END REQ [ASSOC] … err=N", power changes) and the 802.1X client.
LINK_LOG_JOIN='(process == "airportd" AND (eventMessage CONTAINS "Join FAILED" OR eventMessage CONTAINS "Join SUCCEEDED" OR eventMessage CONTAINS "Joining network" OR eventMessage CONTAINS "Updated associated network" OR eventMessage CONTAINS "incorrect password" OR eventMessage CONTAINS "802.1X authentication" OR eventMessage CONTAINS "END REQ [ASSOC]" OR eventMessage CONTAINS "END REQ [SET POWER]")) OR (process == "eapolclient" AND NOT eventMessage CONTAINS "XPC Connection Error") OR (process == "WiFiAgent" AND eventMessage CONTAINS[c] "password")'
# Which of those mean "the network rejected the password / login". Matched
# case-insensitively, so keep it narrow: WiFiAgent's routine "CWEAPOLClient
# eapolClientControlState]: failed to retrieve 8021X state" must NOT match
# (LINK_AUTH_NOISE drops it first). For "Join FAILED" only the error=(…) part
# counts, since the line also lists the network's auth types (psk/eap).
LINK_AUTH_RE='incorrect password|invalid password|wrong password|802\.1X authentication fail|authentication fail|auth(entication)? (timeout|timed out|reject)| eapolclient\[[^]]*\].*(fail|reject|denied)|Join FAILED.*error=\([^)]*(passw|auth|802\.1X|EAP|handshake|PMK|supplicant|-3924|-3925|-3912)'
LINK_AUTH_NOISE='failed to retrieve 8021X state|XPC Connection Error'
# A successful join (auto-join, a manual join from the menu, which logs only
# "END REQ [ASSOC] … err=0", or airportd recording the new network) resets the
# window: failures before it are history.
LINK_JOIN_OK_RE='Join SUCCEEDED|END REQ \[ASSOC\].* err=0 |Updated associated network'

# ─── discovery ───────────────────────────────────────────────────────────────
link__port() { [[ -n ${1-} ]] && printf '%s' "${LINK_PORT[$1]-}"; return 0; }
link__st()   { [[ -n ${1-} ]] && printf '%s' "${LINK_ST[$1]-}"; return 0; }
link__ip()   { [[ -n ${1-} ]] && printf '%s' "${LINK_IP[$1]-}"; return 0; }
link__known_dev() { [[ -n ${1-} && -n ${LINK_PORT[$1]+x} ]]; }

# Port name → wifi|ethernet|usb|other (contract's iface_kind).
link__kind() {
  case $1 in
    Wi-Fi|AirPort) echo wifi ;;
    iPhone*|iPad*) echo usb ;;                 # USB tethering to a phone/tablet
    *RNDIS*|*Gadget*|"Paper Pro"|*reMarkable*|*Bluetooth*) echo other ;;
    "Thunderbolt Bridge"|Thunderbolt\ [0-9]*) echo other ;;
    *Ethernet*|*LAN*|*USB*) echo ethernet ;;
    *) echo other ;;
  esac
}
# Adapter has link and a real (non-self-assigned) IPv4 address.
link__usable() {
  local ip; ip=$(link__ip "$1")
  [[ $(link__st "$1") != inactive && -n $ip && $ip != 169.254.* ]]
}
# link__peer DEV — the adapter links to a device (tablet, another Mac,
# Bluetooth), never to the internet: never picked as "the" adapter, and a
# default route on one is wrong. Apple-silicon USB-C ports show up as
# "Ethernet Adapter (enN)"; they get link plus a 169.254 address whenever
# another Apple device is plugged in, so they count as peer links unless they
# got a real address from a real network.
link__peer() {
  local port; port=$(link__port "$1")
  case $port in
    *RNDIS*|*Gadget*|"Paper Pro"|*reMarkable*|*Bluetooth*|"Thunderbolt Bridge"|Thunderbolt\ [0-9]*) return 0 ;;
    "Ethernet Adapter ("*) link__usable "$1" && return 1; return 0 ;;
  esac
  return 1
}

# link__scan — one pass over the hardware: ports, link state, IPv4, MACs,
# service names/order, and the default route's interface + gateway.
link__scan() {
  LINK_PORT=() LINK_ST=() LINK_IP=() LINK_UP=() LINK_MAC=() LINK_SVC=() LINK_ORDER=()
  LINK_WDEV='' LINK_D='' LINK_DGW=''
  local dev port mac st ip up svc
  while IFS=$LINK_US read -r dev port mac; do
    [[ -n $dev ]] || continue
    LINK_PORT[$dev]=$port
    [[ -z $LINK_WDEV && ( $port == Wi-Fi || $port == AirPort ) ]] && LINK_WDEV=$dev
  done < <(bg_timeout 5 networksetup -listallhardwareports 2>/dev/null | awk '
    /^Hardware Port: /    { p = substr($0, 16); d = ""; next }
    /^Device: /           { d = substr($0, 9); next }
    /^Ethernet Address: / { if (d != "" && p != "") print d "\037" p "\037" substr($0, 19); p = ""; d = "" }')
  while IFS=$LINK_US read -r dev st ip up mac; do
    [[ -n $dev ]] || continue
    LINK_ST[$dev]=$st LINK_IP[$dev]=$ip LINK_UP[$dev]=$up LINK_MAC[$dev]=$mac
  done < <(bg_timeout 3 ifconfig 2>/dev/null | awk '
    function flush() { if (d != "") print d "\037" st "\037" ip "\037" up "\037" mac }
    /^[a-zA-Z0-9]+: flags=/ { flush(); d = $1; sub(/:$/, "", d); st = "none"; ip = ""; mac = ""
                              up = ($2 ~ /<UP[,>]/) ? 1 : 0; next }
    $1 == "status:" { st = $2 }
    $1 == "inet" && ip == "" && $2 !~ /^127\./ { ip = $2 }
    $1 == "ether" { mac = $2 }
    END { flush() }')
  while IFS=$LINK_US read -r svc dev; do
    [[ -n $dev ]] || continue
    LINK_SVC[$dev]=$svc
    link__known_dev "$dev" && LINK_ORDER+=("$dev")
  done < <(bg_timeout 5 networksetup -listnetworkserviceorder 2>/dev/null | awk '
    /^\(([0-9]+|\*)\) / { s = $0; sub(/^\([0-9*]+\) \*?/, "", s); next }
    /Device: [^)]+\)/   { d = $0; sub(/.*Device: /, "", d); sub(/\).*/, "", d)
                          if (d != "" && s != "") print s "\037" d; s = "" }')
  for dev in "${!LINK_PORT[@]}"; do      # ports without a service go last
    [[ " ${LINK_ORDER[*]} " == *" $dev "* ]] || LINK_ORDER+=("$dev")
  done
  read -r LINK_D LINK_DGW < <(bg_timeout 3 route -n get default 2>/dev/null |
    awk '$1 == "interface:" { i = $2 } $1 == "gateway:" { g = $2 } END { print i, g }')
  return 0
}

# link__pick — the interface under test: the default route's adapter if it is
# a real, linked adapter with a real address; else joined Wi-Fi; else a wired
# adapter with a real address; else Wi-Fi (a wired port with link but only a
# self-assigned address must not hide "Wi-Fi is off"); else, with no Wi-Fi
# hardware, a wired port with link; else whatever exists.
link__pick() {
  local d=$LINK_D dev
  if link__known_dev "$d" && [[ $d != "$LINK_WDEV" ]] && ! link__peer "$d" && link__usable "$d"; then
    echo "$d"; return
  fi
  if [[ -n $LINK_WDEV && $(link__st "$LINK_WDEV") == active ]]; then echo "$LINK_WDEV"; return; fi
  for dev in "${LINK_ORDER[@]}"; do
    [[ $dev != "$LINK_WDEV" ]] && ! link__peer "$dev" && link__usable "$dev" && { echo "$dev"; return; }
  done
  [[ -n $LINK_WDEV ]] && { echo "$LINK_WDEV"; return; }
  for dev in "${LINK_ORDER[@]}"; do
    ! link__peer "$dev" && [[ $(link__st "$dev") == active ]] && { echo "$dev"; return; }
  done
  for dev in "${LINK_ORDER[@]}"; do
    link__peer "$dev" || { echo "$dev"; return; }
  done
}

link__security_name() {
  case $1 in
    0) echo open ;; 1) echo WEP ;; 2) echo "WPA Personal" ;; 3) echo "WPA/WPA2 Personal" ;;
    4) echo "WPA2 Personal" ;; 5) echo Personal ;; 6) echo "Dynamic WEP" ;;
    7) echo "WPA Enterprise" ;; 8) echo "WPA/WPA2 Enterprise" ;; 9) echo "WPA2 Enterprise" ;;
    10) echo Enterprise ;; 11) echo "WPA3 Personal" ;; 12) echo "WPA3 Enterprise" ;;
    13) echo "WPA2/WPA3 Personal" ;; 14) echo "OWE" ;; 15) echo "OWE transition" ;;
    *) echo "" ;;
  esac
}

# link__wifi_state DEV — power, association, wedge signs, CoreWLAN details.
# Sets LINK_POWER(on|off|'') LINK_ASSOC(0|1) LINK_WEDGE(reason|'') and facts.
link__wifi_state() {
  local w=$1 out rc cw cwpower='' rssi='' noise='' tx='' ch='' band='' width='' ssid='' sec=''
  LINK_POWER='' LINK_ASSOC=0 LINK_WEDGE=''
  out=$(bg_timeout 5 networksetup -getairportpower "$w" 2>&1); rc=$?
  case $out in *": On"*) LINK_POWER=on ;; *": Off"*) LINK_POWER=off ;; esac
  if (( rc == 124 )); then
    LINK_WEDGE="the Wi-Fi controls didn't answer within 5 seconds"
  elif [[ -z $LINK_POWER ]]; then
    LINK_WEDGE="macOS couldn't read whether Wi-Fi is on (${out//$'\n'/ })"
  fi
  if [[ -z ${LINK_ST[$w]+x} ]]; then
    LINK_WEDGE="macOS lists Wi-Fi hardware ($w) but that network interface doesn't exist"
  elif [[ $LINK_POWER == on && ${LINK_UP[$w]-1} == 0 ]]; then
    LINK_WEDGE="its network interface ($w) is down"
  fi
  [[ $(link__st "$w") == active ]] && LINK_ASSOC=1
  # airportd is launched on demand (the power query above wakes it), so a
  # missing process alone is not a wedge; it only colours the other signs.
  if ! pgrep -x airportd >/dev/null 2>&1; then
    note "macOS's Wi-Fi service (airportd) isn't running right now"
    [[ -n $LINK_WEDGE ]] && LINK_WEDGE+=", and its service (airportd) isn't running"
  fi
  cw=$(bg_timeout 4 osascript -l JavaScript -e "$LINK_JXA" "$w" 2>/dev/null); rc=$?
  if (( rc == 0 )) && [[ $cw == NOIF ]]; then
    if [[ $LINK_POWER == on && -z $LINK_WEDGE ]]; then
      LINK_WEDGE="the Wi-Fi framework can't find interface $w"
    fi
  elif (( rc == 0 )) && [[ -n $cw ]]; then
    IFS=$LINK_US read -r cwpower _ rssi noise tx ch band width ssid _ sec <<<"$cw"
    if [[ $LINK_POWER == on && $cwpower == off && -z $LINK_WEDGE ]]; then
      LINK_WEDGE="macOS disagrees with itself: Wi-Fi power reads on, the Wi-Fi framework says off"
    fi
    [[ -z $LINK_POWER && -n $cwpower && -z $LINK_WEDGE ]] && LINK_POWER=$cwpower
  else
    note "Wi-Fi details unavailable (CoreWLAN query failed, status $rc)"
  fi
  (( LINK_ASSOC )) || { rssi='' noise='' tx='' ch='' band='' width=''; }
  [[ $rssi == 0 ]] && rssi=''
  [[ $noise == 0 ]] && noise=''
  [[ $tx == 0 ]] && tx=''
  case $band in 1) band="2.4 GHz" ;; 2) band="5 GHz" ;; 3) band="6 GHz" ;; *) band='' ;; esac
  case $width in 1) width=20 ;; 2) width=40 ;; 3) width=80 ;; 4) width=160 ;; 5) width=320 ;; *) width='' ;; esac
  local hidden=0
  if (( LINK_ASSOC )) && [[ -z $ssid ]]; then
    ssid=$(bg_timeout 3 ipconfig getsummary "$w" 2>/dev/null | awk -F' : ' '$1 == "  SSID" { print $2; exit }')
    [[ $ssid == "<redacted>" || -z $ssid ]] && { ssid=''; hidden=1; }
  fi
  (( LINK_ASSOC )) || ssid=''
  fact_set wifi_power "$LINK_POWER"
  fact_set wifi_link "$( (( LINK_ASSOC )) && echo active || echo inactive)"
  fact_set ssid "$ssid"; fact_set ssid_hidden "$hidden"
  fact_set rssi "$rssi"; fact_set noise "$noise"; fact_set channel "$ch"
  fact_set wifi_band "$band"; fact_set wifi_width "$width"; fact_set wifi_txrate "$tx"
  fact_set wifi_security "$( (( LINK_ASSOC )) && link__security_name "$sec")"
  return 0
}

link__net_desc() {   # the network's quoted name, or "a network (…hides its name…)"
  local s; s=$(fact ssid)
  if [[ -n $s ]]; then printf '"%s"' "$s"
  elif [[ $(fact ssid_hidden) == 1 ]]; then printf 'a network (macOS hides its name from netfix)'
  else printf 'a network'; fi
}

# ─── checks ──────────────────────────────────────────────────────────────────
link_check_wifi() {
  link__scan
  local w=$LINK_WDEV ifc port='' kind='' dev
  ifc=$(link__pick)
  [[ -n $w ]] && { fact_set wifi_dev "$w"; fact_set wifi_svc "${LINK_SVC[$w]:-Wi-Fi}"; }
  local p_list=''
  for dev in "${LINK_ORDER[@]}"; do
    p_list+="${p_list:+, }$dev=${LINK_PORT[$dev]} ($(link__st "$dev"))"
  done
  fact_set link_ports "${p_list:-none}"
  fact_set link_default_dev "$LINK_D"
  if [[ -n $ifc ]]; then
    port=$(link__port "$ifc"); kind=$(link__kind "$port")
    fact_set iface "$ifc"; fact_set iface_kind "$kind"; fact_set iface_port "$port"
    fact_set mac "${LINK_MAC[$ifc]-}"
  elif [[ -n $LINK_D ]]; then
    # nothing usable to test (e.g. only peer ports): still record the default
    # route's device so the report carries what is known
    port=$(link__port "$LINK_D")
    fact_set iface "$LINK_D"; fact_set iface_port "$port"
    fact_set iface_kind "$(link__kind "$port")"; fact_set mac "${LINK_MAC[$LINK_D]-}"
    port=''
  fi
  for dev in "${LINK_ORDER[@]}"; do
    note "adapter $dev: ${LINK_PORT[$dev]} — link $(link__st "$dev")${LINK_IP[$dev]:+, ${LINK_IP[$dev]}}"
  done
  note "default route: ${LINK_D:-none}${LINK_DGW:+ via $LINK_DGW}"

  if [[ -z $w ]]; then
    if [[ -n $ifc ]] && link__usable "$ifc"; then
      warn "no Wi-Fi hardware showed up; using $port ($ifc) instead"
      return 0
    fi
    bad "no Wi-Fi hardware found, and no cable or USB network is connected"
    verdict LINK_NO_WIFI_HW "macOS can't see this Mac's Wi-Fi hardware at all (it isn't in the list of network ports), and no cable or USB network is connected. The Wi-Fi chip or its driver didn't load: that's inside this Mac, not the router or the network."
    return 1
  fi

  link__wifi_state "$w"
  local band ch; band=$(fact wifi_band); ch=$(fact channel)

  if [[ $ifc != "$w" ]] && ! link__usable "$ifc"; then
    # a wired port with link but no real address can't carry the internet:
    # judge Wi-Fi instead, so "Wi-Fi is off" isn't hidden behind it
    note "$port ($ifc) has link but no usable address; checking Wi-Fi instead"
    ifc=$w port=$(link__port "$w") kind=wifi
    fact_set iface "$ifc"; fact_set iface_kind "$kind"; fact_set iface_port "$port"
    fact_set mac "${LINK_MAC[$ifc]-}"
  fi
  if [[ $ifc != "$w" ]]; then          # a wired/USB adapter carries the internet
    ok "internet goes out through $port ($ifc, $kind)"
    case $LINK_POWER in
      off) note "Wi-Fi is off (fine while $port works)" ;;
      on)  if (( LINK_ASSOC )); then note "Wi-Fi is also joined to $(link__net_desc)"
           else note "Wi-Fi is on but not joined"; fi ;;
    esac
    [[ -n $LINK_WEDGE ]] && warn "Wi-Fi looks stuck ($LINK_WEDGE); not needed right now"
    return 0
  fi

  if [[ $LINK_POWER == off ]]; then
    bad "Wi-Fi is turned off"
    verdict LINK_WIFI_OFF "Wi-Fi is turned off and no cable or USB network is connected, so this Mac has no way to reach anything."
    return 1
  fi
  if (( LINK_ASSOC )); then
    ok "Wi-Fi ($w) is on and joined $(link__net_desc)${band:+ on $band}${ch:+ (channel $ch)}"
    [[ -n $LINK_WEDGE ]] && warn "though $LINK_WEDGE (working anyway)"
    return 0
  fi
  if [[ -n $LINK_WEDGE ]]; then
    bad "Wi-Fi is stuck: $LINK_WEDGE"
    verdict LINK_WIFI_STACK_WEDGED "Wi-Fi is switched on but macOS's Wi-Fi system is stuck: $LINK_WEDGE. This is inside this Mac, not the router or the network."
    return 1
  fi

  # Radio on, not joined. After wake macOS auto-joins on its own (up to ~7 s);
  # give that a moment before calling it broken.
  if (( ! ${LINK_GRACE_DONE:-0} && LINK_ASSOC_GRACE > 0 )); then
    note "Wi-Fi isn't joined yet; giving it up to ${LINK_ASSOC_GRACE} s to finish joining on its own"
    if wait_until "$LINK_ASSOC_GRACE" link__assoc "$w"; then
      LINK_GRACE_DONE=1 link_check_wifi
      return
    fi
  fi
  fact_set link_joining 0

  # Did a network reject the password / login?
  local logs since auth last joining
  logs=$(log_since 600 "$LINK_LOG_JOIN")
  since=$(LINK_OK=$LINK_JOIN_OK_RE awk '$0 ~ ENVIRON["LINK_OK"] { buf = ""; next } { buf = buf $0 "\n" } END { printf "%s", buf }' <<<"$logs")
  auth=$(grep -vE "$LINK_AUTH_NOISE" <<<"$since" | grep -iE "$LINK_AUTH_RE" | tail -1)
  last=$(grep -E 'Join FAILED|END REQ \[ASSOC\]' <<<"$since" | grep -v ' err=0 ' | tail -1)
  joining=$(link__join_in_progress "$since")
  if [[ -n $auth ]]; then
    if grep -qiE '802\.1X|EAP|enterprise|eapolclient' <<<"$auth"; then fact_set link_auth_kind 8021x; else fact_set link_auth_kind psk; fi
    bad "Wi-Fi is on, but the network rejected this Mac's password or login"
    note "log: $(cut -c1-300 <<<"$auth")"
    verdict LINK_AUTH_FAILED "Wi-Fi is on and a network is in range, but it refused this Mac's saved password or login (the 802.1X/WPA step failed in the last 10 minutes). The router is answering; the credentials are what's wrong."
    return 1
  fi
  if [[ -n $joining ]]; then
    # macOS is mid-join: say so; the toggle fix waits for it instead of
    # interrupting it.
    fact_set link_joining 1
    bad "Wi-Fi is on and still joining a network (started ${joining} s ago)"
    verdict LINK_NOT_ASSOCIATED "Wi-Fi is on and macOS has been trying to join a network for ${joining} s without finishing. Nothing above Wi-Fi can work until it joins one."
    return 1
  fi
  bad "Wi-Fi is on but not joined to any network"
  [[ -n $last ]] && note "last join attempt: $(cut -c1-300 <<<"$last")"
  verdict LINK_NOT_ASSOCIATED "Wi-Fi is on but isn't connected to any network${last:+ (the last join attempt failed)}. Nothing above Wi-Fi can work until it joins one."
  return 1
}

# link__join_in_progress LOGLINES — seconds since airportd's last "Joining
# network" if it is under 15 s old and no result (SUCCEEDED/FAILED) followed;
# empty otherwise.
link__join_in_progress() {
  local line ts t_start now
  line=$(awk '/Joining network/ { l = $0; next } /Join (SUCCEEDED|FAILED)/ { l = "" } END { print l }' <<<"$1")
  [[ -n $line ]] || return 0
  ts=$(awk '{ print $1 " " substr($2, 1, 8) }' <<<"$line")
  t_start=$(date -j -f '%Y-%m-%d %H:%M:%S' "$ts" +%s 2>/dev/null) || return 0
  now=$(date +%s)
  (( now - t_start >= 0 && now - t_start < 15 )) && printf '%d' $(( now - t_start ))
  return 0
}

link_check_iface() {
  local d=$LINK_D w=$LINK_WDEV port why='' wifi_ok=0 wgw probed=0
  link__known_dev "$d" && [[ $d != "$w" ]] || return 2      # Wi-Fi, VPN tunnel or no route: n/a
  port=$(link__port "$d")
  [[ -n $w && $(link__st "$w") == active ]] && link__usable "$w" && wifi_ok=1
  if link__peer "$d"; then
    why="is a link to a device, not to the internet"
  elif [[ $(link__st "$d") == inactive ]]; then
    why="has no link (cable unplugged or adapter dead)"
  elif ! link__usable "$d"; then
    why="has no working IP address"
  elif (( wifi_ok )) && [[ $LINK_DGW =~ ^[0-9.]+$ ]]; then
    probed=1
    link__gw_alive "$d" "$LINK_DGW" || why="can't reach its own router ($LINK_DGW)"
  fi
  if [[ -z $why ]]; then
    if (( probed )); then ok "$port ($d) is connected and its router answers"
    else ok "$port ($d) is connected"; fi
    return 0
  fi
  if (( ! wifi_ok )); then
    warn "internet traffic goes to $port ($d), which $why; Wi-Fi isn't connected either"
    return 0
  fi
  wgw=$(bg_timeout 2 ipconfig getoption "$w" router 2>/dev/null)
  if [[ -n $wgw ]] && ! bg_timeout 4 ping -b "$w" -c 2 -i 0.3 -t 3 -q "$wgw" >/dev/null 2>&1; then
    warn "internet traffic goes to $port ($d), which $why; Wi-Fi's router doesn't answer either"
    return 0
  fi
  bad "this Mac sends internet traffic to $port ($d), which $why"
  fact_set wrong_iface "$d"
  verdict LINK_WRONG_INTERFACE "This Mac is sending its internet traffic out through $port ($d), which $why, while Wi-Fi is connected and its router answers. macOS picked the wrong adapter; Wi-Fi and the router are fine."
  return 1
}

# link__gw_alive DEV GW — is GW reachable over DEV? ICMP first; routers that
# drop pings still show up as a live ARP entry (the ping just refreshed it)
# or accept a TCP connection on a common router port.
link__gw_alive() {
  local d=$1 gw=$2 p
  bg_timeout 4 ping -c 2 -i 0.3 -t 3 -q "$gw" >/dev/null 2>&1 && return 0
  bg_timeout 3 arp -anl 2>/dev/null |
    awk -v ip="$gw" -v d="$d" '$1 == ip && $2 ~ /:/ && $3 != "expired" && $5 == d { f = 1 } END { exit !f }' &&
    { note "router $gw ignores pings but is present on $d (ARP)"; return 0; }
  for p in 53 80 443; do
    bg_timeout 4 nc -z -G 2 -b "$d" "$gw" "$p" >/dev/null 2>&1 &&
      { note "router $gw ignores pings but accepts TCP port $p on $d"; return 0; }
  done
  return 1
}

link_check_signal() {
  local w=$LINK_WDEV rssi noise snr='' tx band ch desc q got
  [[ -n $w && $(fact iface) == "$w" && $(fact wifi_link) == active ]] || return 2
  rssi=$(fact rssi) noise=$(fact noise) tx=$(fact wifi_txrate) band=$(fact wifi_band) ch=$(fact channel)
  if [[ -z $rssi ]]; then note "Wi-Fi signal strength not available"; return 0; fi
  [[ -n $noise ]] && snr=$(( rssi - noise ))
  desc="${rssi} dBm${snr:+, ${snr} dB above noise}${band:+, $band}${tx:+, $tx Mbps}"
  if (( rssi < LINK_RSSI_FAIL )) || { [[ -n $snr ]] && (( snr < LINK_SNR_FAIL )); }; then
    local gw; gw=$(bg_timeout 2 ipconfig getoption "$w" router 2>/dev/null)
    got=0
    [[ -n $gw ]] && got=$(bg_timeout 5 ping -b "$w" -c 4 -i 0.25 -t 4 -q "$gw" 2>/dev/null |
      awk '/packets received/ { print $4; exit }')
    if (( ${got:-0} >= 2 )); then
      warn "Wi-Fi signal is very weak ($desc), but the router still answers"
      return 0
    fi
    bad "Wi-Fi signal is too weak to work ($desc)"
    verdict LINK_WEAK_SIGNAL "The Wi-Fi signal is too weak for anything to get through ($desc; the router ${gw:+at $gw }doesn't answer over it). That points at distance or interference, not a broken router or network: this Mac is too far away or something is drowning the signal out."
    return 1
  fi
  if (( rssi < LINK_RSSI_WARN )) || { [[ -n $snr ]] && (( snr < LINK_SNR_WARN )); }; then
    warn "Wi-Fi signal is weak ($desc): expect slowness or drop-outs"
  else
    if (( rssi >= -60 )); then q=strong; else q=good; fi
    ok "Wi-Fi signal is $q ($desc)"
  fi
  [[ -n $tx ]] && (( tx < 20 )) && warn "Wi-Fi link speed is very low ($tx Mbps)"
  note "channel ${ch:-?}${band:+ ($band)}, width $(fact wifi_width) MHz, security $(fact wifi_security)"
  return 0
}

register_check 100 wifi    link_check_wifi   "Wi-Fi hardware, power, joined network, password, airportd"
register_check 110 adapter link_check_iface  "the adapter holding the internet route isn't a dead/wrong one"
register_check 120 signal  link_check_signal "Wi-Fi signal strength and noise"

# ─── fixes ───────────────────────────────────────────────────────────────────
link__wdev() {   # Wi-Fi device for fixes/commands (prints it; fails if none)
  local w; w=$(fact wifi_dev)
  [[ -n $w ]] || { link__scan; w=$LINK_WDEV; }
  [[ -n $w ]] && printf '%s' "$w"
}
link__assoc()  { [[ $(bg_timeout 3 ifconfig "$1" 2>/dev/null) == *"status: active"* ]]; }
link__has_ip() { local ip; ip=$(bg_timeout 3 ipconfig getifaddr "$1" 2>/dev/null); [[ -n $ip && $ip != 169.254.* ]]; }
link__airportd_up() { bg_timeout 3 networksetup -getairportpower "$1" >/dev/null 2>&1; pgrep -x airportd >/dev/null 2>&1; }

# link__wait_join DEV SECS — after a change, wait for Wi-Fi to join and say so.
link__wait_join() {
  (( NETFIX_DRYRUN )) && return 0
  if wait_until "$2" link__assoc "$1"; then ok "Wi-Fi joined a network"
  else warn "Wi-Fi didn't join a network within $2 s"; fi
  return 0
}

link__power_on_now() {   # DEV — does macOS say Wi-Fi power is on?
  [[ $(bg_timeout 5 networksetup -getairportpower "$1" 2>/dev/null) == *": On"* ]]
}

# link__set_power DEV on|off WHAT — bounded power change. 0 ok, 124 hung, else failed.
link__set_power() {
  local rc
  change "$3" bg_timeout "$LINK_SET_TIMEOUT" networksetup -setairportpower "$1" "$2"; rc=$?
  (( rc == 124 )) && warn "the Wi-Fi controls didn't answer within ${LINK_SET_TIMEOUT} s"
  return "$rc"
}

# link__power_back_on DEV — turn Wi-Fi on and make sure it took (one retry).
link__power_back_on() {
  link__set_power "$1" on "turn Wi-Fi back on" && { (( NETFIX_DRYRUN )) || link__power_on_now "$1"; } && return 0
  sleep 1
  link__set_power "$1" on "turn Wi-Fi back on (retry)" && { (( NETFIX_DRYRUN )) || link__power_on_now "$1"; }
}

# If netfix is interrupted (Ctrl-C) while Wi-Fi is off, turn it back on.
# Armed only inside the netfix process for the seconds Wi-Fi is off.
LINK_RESTORE_DEV=''
link__trap_restore() {
  trap - INT TERM
  [[ -n $LINK_RESTORE_DEV ]] &&
    bg_timeout "$LINK_SET_TIMEOUT" networksetup -setairportpower "$LINK_RESTORE_DEV" on >/dev/null 2>&1
  printf '\n  netfix interrupted: turned Wi-Fi back on\n' >&2
  exit 130
}

# link__cycle DEV — Wi-Fi off, pause, on. 1 = the "off" didn't happen (nothing
# changed; a hung control returns here so the ladder moves on to restarting
# airportd). Once "off" worked, returns 0 even if "on" failed: state changed,
# and re-diagnosis then finds LINK_WIFI_OFF and turns it on.
link__cycle() {
  local w=$1
  link__set_power "$w" off "turn Wi-Fi off" || return 1
  if (( ! NETFIX_DRYRUN )); then
    LINK_RESTORE_DEV=$w; trap link__trap_restore INT TERM
    sleep 2
  fi
  link__power_back_on "$w" || warn "Wi-Fi is still OFF; netfix will try to turn it on next"
  (( NETFIX_DRYRUN )) || { trap - INT TERM; LINK_RESTORE_DEV=''; }
  return 0
}

link_fix_power_on() {
  local w; w=$(link__wdev) || return 1
  link__set_power "$w" on "turn Wi-Fi on" || return 1
  link__wait_join "$w" 20
  return 0
}

# Name matches /wifi_toggle/ on purpose: 40-internet skips its own rejoin rung
# when a link fix like this one exists.
link_fix_wifi_toggle() {
  local w; w=$(link__wdev) || return 1
  # macOS is in the middle of joining: wait for it rather than interrupt it
  if [[ $(fact link_joining) == 1 ]] && (( ! NETFIX_DRYRUN )); then
    info "  ${_D}… macOS is still joining a network; waiting up to 15 s before toggling Wi-Fi${_N}"
    if wait_until 15 link__assoc "$w"; then ok "Wi-Fi finished joining on its own"; return 0; fi
  fi
  link__cycle "$w" || return 1
  # still off: re-diagnose now (→ LINK_WIFI_OFF) instead of waiting for a join
  (( NETFIX_DRYRUN )) || link__power_on_now "$w" || return 0
  link__wait_join "$w" 20
  return 0
}

link__join() {   # DEV SSID — networksetup's own output goes to a file
  bg_timeout 15 networksetup -setairportnetwork "$1" "$2" > "$RUN_DIR/link_join.out" 2>&1
}
link__is_hotspot() { [[ ${1,,} == *iphone* || ${1,,} == *ipad* || ${1,,} == *hotspot* ]]; }

# Join saved networks in his order. Skips iPhone/iPad hotspots (they use
# cellular data) unless they are the only saved networks; then asks first.
link_fix_rejoin_known() {
  local w net out rc pw=0 all=() nets=() hot=() failed=()
  w=$(link__wdev) || return 1
  mapfile -t all < <(bg_timeout 5 networksetup -listpreferredwirelessnetworks "$w" 2>/dev/null |
    sed -n 's/^[[:space:]]\{1,\}//p')
  for net in "${all[@]}"; do
    [[ -n $net ]] || continue
    if link__is_hotspot "$net"; then hot+=("$net")
    elif (( ${#nets[@]} < LINK_REJOIN_MAX )); then nets+=("$net"); fi
  done
  if (( ! ${#nets[@]} && ${#hot[@]} )); then
    if confirm "Your only saved Wi-Fi is the hotspot '${hot[0]}', which uses cellular data. Join it?"; then
      nets=("${hot[0]}")
    else
      tell "Click the Wi-Fi icon in the menu bar and pick a network (or turn on your iPhone's hotspot and pick it)."
      return 3
    fi
  fi
  if (( ! ${#nets[@]} )); then
    tell "Click the Wi-Fi icon in the menu bar and pick a network (this Mac has no saved Wi-Fi networks)."
    return 3
  fi
  for net in "${nets[@]}"; do
    # something (macOS auto-join, an earlier attempt) joined meanwhile: keep it
    if (( ! NETFIX_DRYRUN )) && link__assoc "$w"; then ok "Wi-Fi is joined now"; return 0; fi
    # For a saved network networksetup takes the password from the keychain.
    change "join saved network '$net' (networksetup -setairportnetwork $w '$net')" link__join "$w" "$net"; rc=$?
    (( NETFIX_DRYRUN )) && continue
    if wait_until 8 link__assoc "$w"; then ok "joined saved network '$net'"; return 0; fi
    out=$(tr '\n' ' ' < "$RUN_DIR/link_join.out" 2>/dev/null)
    (( rc == 124 )) && out="no answer within 15 s"
    note "couldn't join '$net': ${out:-no answer}"
    failed+=("$net")
    [[ $out == *[Pp]assword* || $out == *-3924* || $out == *-3925* ]] && pw=1
  done
  (( NETFIX_DRYRUN )) && return 0
  local tried; tried=$(printf "'%s', " "${failed[@]}"); tried=${tried%, }
  if (( pw )); then
    tell "None of your saved Wi-Fi networks could be joined automatically (tried $tried; at least one wanted a password). Click the Wi-Fi icon in the menu bar, choose the network and type its password."
  else
    tell "None of your top saved Wi-Fi networks is in range or answering (tried $tried). Click the Wi-Fi icon in the menu bar and choose a network; if none show up, the router or hotspot is off or too far away (check whether your phone sees it)."
  fi
  return 3
}

link_fix_restart_airportd() {
  local w; w=$(link__wdev) || w=''
  confirm "Restart macOS's Wi-Fi service (airportd)? Wi-Fi drops for a few seconds; needs Touch ID." ||
    { note "skipped restarting airportd"; return 1; }
  need_sudo "restart the Wi-Fi service" || return 1
  # kickstart -k kills and relaunches in one step; if launchd refuses (SIP),
  # SIGTERM it: launchd relaunches airportd on the next Wi-Fi request.
  if ! change "restart the Wi-Fi service (airportd)" bg_timeout 15 sudo launchctl kickstart -k system/com.apple.airportd; then
    change "stop the Wi-Fi service so macOS restarts it (airportd)" bg_timeout 10 sudo killall airportd || return 1
  fi
  (( NETFIX_DRYRUN )) && return 0
  [[ -n $w ]] || return 0
  wait_until 10 link__airportd_up "$w" || warn "the Wi-Fi service hasn't come back yet"
  link__wait_join "$w" 20
  return 0
}

link_fix_disable_wrong() {
  local d svc port svc_note
  d=$(fact wrong_iface)
  [[ -n $d ]] || return 1
  link__known_dev "$d" || link__scan
  svc=${LINK_SVC[$d]-} port=$(link__port "$d")
  [[ -n $svc ]] || return 1
  confirm "Turn off the '$svc' network service so the Mac uses Wi-Fi? (undo any time: System Settings → Network → $svc)" ||
    { note "left '$svc' alone"; return 1; }
  # changing a network service can need admin rights: ask for them up front
  if ! need_sudo "turn off the '$svc' network service"; then
    tell "netfix couldn't get admin rights to turn off '$svc'. Do it by hand: System Settings → Network → $svc → ⋯ → Make Service Inactive (or unplug it)."
    return 3
  fi
  if ! change "turn off network service '$svc'" bg_timeout 15 sudo networksetup -setnetworkserviceenabled "$svc" off; then
    tell "netfix couldn't turn off the '$svc' network service. Do it by hand: System Settings → Network → $svc → ⋯ → Make Service Inactive (or unplug it)."
    return 3
  fi
  (( NETFIX_DRYRUN )) && return 0
  [[ -n $port && $port != "$svc" ]] && svc_note=" ($port)" || svc_note=''
  tell "netfix turned off the '$svc' network service$svc_note. To use it again: System Settings → Network → $svc → turn it on, or run: sudo networksetup -setnetworkserviceenabled '$svc' on"
  return 0
}

link_tell_wrong() {
  local d port; d=$(fact wrong_iface); port=$(link__port "$d")
  tell "Unplug ${port:-the adapter} (${d:-?}) or the dock/device it belongs to, or put Wi-Fi above it: System Settings → Network → ⋯ (bottom) → Set Service Order → drag Wi-Fi to the top."
  return 3
}

link_tell_auth() {
  if [[ $(fact link_auth_kind) == 8021x ]]; then
    tell "This is a sign-in (802.1X) network like eduroam or UCLA_WIFI. System Settings → Wi-Fi → ⓘ next to it → Forget This Network, then join it again and sign in with your full username (eduroam: yourUCLAlogon@ucla.edu) and current password. A recently changed or expired UCLA password is the usual cause."
  else
    tell "The Wi-Fi password was rejected. System Settings → Wi-Fi → ⓘ next to the network → Forget This Network, then choose it again from the Wi-Fi menu and type the current password (router label, or ask whoever runs the network whether it changed)."
  fi
  return 3
}

link_tell_weak() {
  local band; band=$(fact wifi_band)
  tell "Move closer to the Wi-Fi router (walls and floors cost a lot of signal), or use your iPhone's hotspot or a cable for now."
  [[ $band == "2.4 GHz" ]] && tell "This Mac is on 2.4 GHz; close to the router, a 5 GHz network (if the router has a separate one) is much faster."
  return 3
}

link_tell_wifi_on() {
  tell "Turn Wi-Fi on yourself: click the Wi-Fi icon in the menu bar (or Control Center) and switch it on. If it won't stay on, restart the Mac."
  return 3
}

link_tell_reboot() {
  tell "Restart the Mac (Apple menu → Restart): macOS's Wi-Fi system is stuck and a restart reloads it. If Wi-Fi is still missing afterwards, run Apple Diagnostics (shut down, then hold the power button until 'Loading startup options' appears, then press ⌘D) — it may be a hardware fault."
  return 3
}

register_fix LINK_WIFI_OFF          10 link_fix_power_on         "turn Wi-Fi on"
register_fix LINK_WIFI_OFF          90 link_tell_wifi_on         "turn Wi-Fi on by hand (if netfix couldn't)"
register_fix LINK_NOT_ASSOCIATED    20 link_fix_wifi_toggle      "turn Wi-Fi off and on so it rejoins a network"
register_fix LINK_NOT_ASSOCIATED    30 link_fix_rejoin_known     "join your saved Wi-Fi networks one by one"
register_fix LINK_NOT_ASSOCIATED    40 link_fix_restart_airportd "restart macOS's Wi-Fi service (airportd; asks first, Touch ID)"
register_fix LINK_AUTH_FAILED       20 link_fix_wifi_toggle      "turn Wi-Fi off and on to retry the sign-in once"
register_fix LINK_AUTH_FAILED       50 link_tell_auth            "steps to re-enter the Wi-Fi password / login"
register_fix LINK_WIFI_STACK_WEDGED 20 link_fix_wifi_toggle      "turn Wi-Fi off and on"
register_fix LINK_WIFI_STACK_WEDGED 40 link_fix_restart_airportd "restart macOS's Wi-Fi service (airportd; asks first, Touch ID)"
register_fix LINK_WIFI_STACK_WEDGED 90 link_tell_reboot          "restart the Mac"
register_fix LINK_NO_WIFI_HW        40 link_fix_restart_airportd "restart macOS's Wi-Fi service (airportd; asks first, Touch ID)"
register_fix LINK_NO_WIFI_HW        90 link_tell_reboot          "restart the Mac / run Apple Diagnostics"
register_fix LINK_WEAK_SIGNAL       20 link_fix_wifi_toggle      "turn Wi-Fi off and on so it picks the strongest access point"
register_fix LINK_WEAK_SIGNAL       50 link_tell_weak            "move closer / use 5 GHz / hotspot"
register_fix LINK_WRONG_INTERFACE   20 link_fix_disable_wrong    "turn off the dead adapter's network service (asks first)"
register_fix LINK_WRONG_INTERFACE   50 link_tell_wrong           "unplug the adapter or move Wi-Fi to the top of the service order"

# ─── command: --wifi-reset ───────────────────────────────────────────────────
link__now_us() { local t=${EPOCHREALTIME//[.,]/}; printf '%s' "$t"; }
link__since() { local d=$(( $(link__now_us) - $1 )); printf '%d.%d' $(( d / 1000000 )) $(( d / 100000 % 10 )); }

link_cmd_wifi_reset() {
  local w t0 t_join='' t_ip='' ip=''
  link__scan; w=$LINK_WDEV
  [[ -n $w ]] || { bad "no Wi-Fi hardware found"; return 1; }
  can_change || { info "--check: not changing anything"; return 1; }
  info "${_B}Power-cycling Wi-Fi ($w)…${_N}"
  if ! link__set_power "$w" off "turn Wi-Fi off"; then
    bad "couldn't turn Wi-Fi off (run 'netfix' to see why)"; return 1
  fi
  if (( NETFIX_DRYRUN )); then
    link__set_power "$w" on "turn Wi-Fi back on"
    info "(dry run: nothing timed)"; return 0
  fi
  LINK_RESTORE_DEV=$w; trap link__trap_restore INT TERM
  sleep 2
  if ! link__power_back_on "$w"; then
    trap - INT TERM; LINK_RESTORE_DEV=''
    bad "Wi-Fi is still OFF: netfix couldn't turn it back on. Turn it on from the Wi-Fi icon in the menu bar (or run: networksetup -setairportpower $w on), then run 'netfix'."
    return 1
  fi
  trap - INT TERM; LINK_RESTORE_DEV=''
  t0=$(link__now_us)
  while (( $(link__now_us) - t0 < 30000000 )); do  # 30 s of wall clock
    if [[ -z $t_join ]] && link__assoc "$w"; then t_join=$(link__since "$t0"); fi
    if [[ -n $t_join ]]; then
      ip=$(bg_timeout 2 ipconfig getifaddr "$w" 2>/dev/null)
      [[ -n $ip && $ip != 169.254.* ]] && { t_ip=$(link__since "$t0"); break; }
    fi
    sleep 0.25
  done
  if [[ -z $t_join ]]; then
    bad "Wi-Fi didn't rejoin any network within 30 s of turning back on"
    return 1
  fi
  ok "Wi-Fi rejoined a network ${t_join} s after turning back on"
  if [[ -z $t_ip ]]; then
    bad "but it got no IP address within 30 s${ip:+ (only a self-assigned $ip)} (run 'netfix' to see why)"
    return 1
  fi
  ok "got IP address $ip ${t_ip} s after turning back on"
  return 0
}
register_command wifi-reset link_cmd_wifi_reset "power-cycle Wi-Fi and time how long it takes to rejoin and get an address"

# ─── evidence ────────────────────────────────────────────────────────────────
link_ev_hardware() {
  bg_timeout 5 networksetup -listallhardwareports 2>&1 | grep -v '^$'
  echo; bg_timeout 5 networksetup -listnetworkserviceorder 2>&1 | grep -v '^$'
  echo; echo "default route:"; bg_timeout 3 route -n get default 2>&1
}
link_ev_wifi() {
  local w svc cw f=() k
  link__scan; w=$LINK_WDEV
  [[ -n $w ]] || { echo "no Wi-Fi hardware"; return 0; }
  svc=${LINK_SVC[$w]-}
  bg_timeout 5 networksetup -getairportpower "$w" 2>&1
  echo "airportd: $(pgrep -x airportd 2>/dev/null || echo 'NOT running')"
  cw=$(bg_timeout 4 osascript -l JavaScript -e "$LINK_JXA" "$w" 2>&1)
  if [[ $cw == *"$LINK_US"* ]]; then
    IFS=$LINK_US read -r -a f <<<"$cw"
    for k in power mode rssi noise txrate channel band width ssid bssid security; do
      printf 'corewlan.%s=%s\n' "$k" "${f[0]-}"; f=("${f[@]:1}")
    done
  else
    echo "corewlan: $cw"
  fi
  echo
  if [[ -n $svc ]]; then
    echo "networksetup -getinfo '$svc':"; bg_timeout 5 networksetup -getinfo "$svc" 2>&1
  else
    echo "(no network service found for $w; skipped networksetup -getinfo)"
  fi
  echo; echo "ipconfig getsummary $w (link lines):"
  bg_timeout 3 ipconfig getsummary "$w" 2>&1 |
    grep -E '^  [A-Za-z]+ : |State : |LeaseStartTime|LeaseExpirationTime|ConfigMethod'
  echo; bg_timeout 5 networksetup -listpreferredwirelessnetworks "$w" 2>&1 | head -16
}
link_ev_logs() {
  log_since 600 "$LINK_LOG_JOIN" | tail -100 | cut -c1-400
}
register_evidence 100 link_ev_hardware "Network hardware, service order, default route"
register_evidence 110 link_ev_wifi     "Wi-Fi status (CoreWLAN, getinfo, getsummary, saved networks)"
register_evidence 120 link_ev_logs     "Wi-Fi join / sign-in log (last 10 min)"
