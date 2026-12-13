# shellcheck shell=bash
# netfix/30-route.sh — routing layer: default route, gateway (router), VPN
# tunnels that swallow the default route, network service order, IPv6
# (informational) and path-MTU black holes.
#
# Checks   300 default route   310 subnet   320 router alive   330 VPN tunnel
#          340 service order   350 IPv6     430 MTU (needs internet, after 40-*)
# Verdicts ROUTE_NO_DEFAULT ROUTE_SUBNET_MISMATCH ROUTE_GATEWAY_DOWN
#          ROUTE_VPN_HIJACK ROUTE_WRONG_SERVICE_ORDER ROUTE_MTU_BLACKHOLE
#          MAC_INBOUND_DROPPED (the router's echo reply was on the wire, ping
#          never got it: the Mac loses incoming packets)
# Facts    default_iface gateway gateway_mac hotspot ipv6_global ipv6_default
#          vpn_default tailscale_exit cisco_vpn inbound_dropped
# Commands --restore-service-order  --restore-mtu
#
# `route` is called by bare name: the driver puts /sbin first on PATH (Mack's
# ~/.local/bin/route is an unrelated tmux tool).

# App-bundled CLIs that are not on PATH (overridable for tests).
: "${NETFIX_TAILSCALE:=/Applications/Tailscale.app/Contents/MacOS/Tailscale}"
: "${NETFIX_CISCO_VPN:=/opt/cisco/secureclient/bin/vpn}"

route__state_dir() { printf '%s' "${STATE_DIR:-${NETFIX_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/netfix}}"; }
ROUTE_ORDER_FILE_NAME=route-service-order.saved
ROUTE_MTU_FILE_NAME=route-mtu.saved

# ─── small helpers ───────────────────────────────────────────────────────────
route__ip2int() {
  local a b c d
  IFS=. read -r a b c d <<<"$1"
  [[ $a =~ ^[0-9]+$ && $b =~ ^[0-9]+$ && $c =~ ^[0-9]+$ && $d =~ ^[0-9]+$ ]] || return 1
  printf '%d' $(( (a << 24) | (b << 16) | (c << 8) | d ))
}
route__mask2int() {   # dotted (255.255.254.0) or hex (0xfffffe00)
  local m=$1
  if [[ $m == 0x* ]]; then printf '%d' "$(( m ))"; else route__ip2int "$m"; fi
}
route__is_ipv4() { [[ $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; }
route__is_linklocal() { [[ $1 == 169.254.* ]]; }

# route__get DEST FIELD — a field (gateway|interface|mtu) of `route -n get DEST`.
route__get() {
  local out
  out=$(bg_timeout 3 route -n get "$1" 2>/dev/null) || return 1
  case $2 in
    mtu) awk 'f {print $7; exit} /recvpipe/ {f=1}' <<<"$out" ;;
    *)   awk -v k="$2:" '$1 == k {print $2; exit}' <<<"$out" ;;
  esac
}

route__ifaddr() { bg_timeout 2 ipconfig getifaddr "$1" 2>/dev/null; }
route__ifmask() {
  local m
  m=$(bg_timeout 2 ipconfig getoption "$1" subnet_mask 2>/dev/null)
  [[ -n $m ]] || m=$(bg_timeout 2 ifconfig "$1" 2>/dev/null | awk '$1 == "inet" && $2 !~ /^169\.254\./ {print $4; exit}')
  printf '%s' "$m"
}
route__ifrouter() {   # the router DHCP/manual config gave this interface
  local r
  r=$(bg_timeout 2 ipconfig getoption "$1" router 2>/dev/null)
  [[ -n $r ]] || r=$(bg_timeout 3 netstat -rn -f inet 2>/dev/null \
    | awk -v d="$1" '$1 == "default" && $4 == d && $2 ~ /^[0-9.]+$/ {print $2; exit}')
  printf '%s' "$r"
}
route__ifmtu() { bg_timeout 2 ifconfig "$1" 2>/dev/null | awk '{for (i = 1; i < NF; i++) if ($i == "mtu") {print $(i + 1); exit}}'; }

# The physical interface netfix is judging (Wi-Fi unless 10-link said otherwise).
route__phys_iface() {
  local d
  d=$(fact iface); [[ -n $d ]] || d=$(fact wifi_dev)
  [[ -n $d ]] || d=$(bg_timeout 3 networksetup -listallhardwareports 2>/dev/null \
    | awk '/^Hardware Port: Wi-Fi/ {w=1; next} w && /^Device:/ {print $2; exit}')
  printf '%s' "${d:-en0}"
}

# Tunnel-style interfaces (same set 40-internet uses).
route__is_tunnel() { [[ ${1-} =~ ^(utun|ipsec|ppp|gif|stf|tun|tap) ]]; }

# arp entry for IP: prints the MAC, returns 1 if missing/incomplete.
route__arp_mac() {
  local mac
  mac=$(bg_timeout 2 arp -n "$1" 2>/dev/null | awk '$3 == "at" {print $4; exit}')
  [[ -n $mac && $mac != "(incomplete)" ]] || return 1
  printf '%s' "$mac"
}

# route__echo_dropped CAPFILE ROUTER MYIP MAXDELAY — did the router answer one
# of OUR echo requests in time for ping to see it? CAPFILE holds `tcpdump -tt
# -n -q` lines; the capture filter only lets in requests of netfix's own size
# (see route__router_alive), so a captured request is ours. A reply counts
# only when it matches such a request (MYIP > ROUTER, same id/seq; reply
# ROUTER > MYIP) and came back within MAXDELAY s of it. Any other reply (a late
# one to the first ping, another program's ping) proves nothing here. Prints
# the reply's delay in ms.
route__echo_dropped() {
  awk -v gw="$2" -v me="$3" -v max="$4" '
    function key(   k) { k = ""; if (match($0, /id [0-9]+, seq [0-9]+/)) k = substr($0, RSTART, RLENGTH); return k }
    me == "" { exit }
    $2 == "IP" && $3 == me && $5 == gw ":" && / ICMP echo request, / { k = key(); if (k != "") Q[k] = $1 + 0; next }
    $2 == "IP" && $3 == gw && $5 == me ":" && / ICMP echo reply, / {
      k = key(); if (!(k in Q)) next
      d = $1 - Q[k]
      if (d >= 0 && d < max + 0) { printf "%d", d * 1000 + 0.5; found = 1; exit }
    }
    END { exit !found }' "$1" 2>/dev/null
}

# route_why_inbound EVIDENCE — the MAC_INBOUND_DROPPED explanation (40-internet
# uses it too).
route_why_inbound() {
  printf '%s' "Incoming packets are being lost inside this Mac: $1. The packets reach this Mac's network interface, but the programs that asked for them never get them. The router and the internet provider are fine; the fault is inside this Mac — a network filter/extension (AdGuard, Cisco Secure Client's socket filter) or the macOS network stack itself (seen after sleep). Other devices working proves nothing here. The 8 and 10 Dec 2026 outages looked like this; netfix now works through it without a reboot (DHCP client, interface, configd, network extensions)."
}

# route__router_alive IP DEV — is the router answering RIGHT NOW?
# A cached ARP entry can be ~20 min old, so it proves nothing by itself.
# Prints how it answered; returns 0 alive, 1 silent, 2 can't tell (no BPF).
# Alive but its echo reply to our ping was on the wire and ping still got
# nothing: also writes the reply's delay (ms) to $RUN_DIR/route-inbound-drop
# (route_check_gateway turns that into MAC_INBOUND_DROPPED).
route__router_alive() {
  local ip=$1 dev=$2 mac filter cap p1 p2 rc1 me ms seen psize capok
  if bg_timeout 3 ping -c1 -t1 -b "$dev" "$ip" >/dev/null 2>&1; then
    printf 'ping'; return 0
  fi
  # Ping got nothing (some routers drop it). Listen for ANY fresh frame from the
  # router (ARP reply, or IP from its address or MAC), plus our own echo
  # requests to it, while poking it. tcpdump needs no sudo (access_bpf group).
  # This ping carries an odd payload size of its own (the capture filter only
  # lets in requests of exactly that size), so a request in the capture is
  # this ping's, never the first ping's or another program's. It waits 2 s
  # for its answer; a reply on the wire within 1.8 s of its request was
  # there in good time for ping to get it.
  mac=$(route__arp_mac "$ip")
  psize=$(( 100 + $$ % 400 ))
  filter="src host $ip or (icmp and dst host $ip and ip[2:2] == $(( psize + 28 )))"
  [[ -n $mac ]] && filter+=" or ether src $mac"
  cap="$RUN_DIR/route-gw-cap.$$"
  nf_cap_start "$cap" "$cap.err" 6 -l -n -q -tt -i "$dev" "$filter"; capok=$?
  bg_timeout 3 ping -c1 -t2 -s "$psize" -b "$dev" "$ip" >/dev/null 2>&1 & p1=$!
  bg_timeout 3 "${NF_CURL[@]}" -s -o /dev/null --connect-timeout 1 -m 2 "http://$ip/" >/dev/null 2>&1 & p2=$!
  wait "$p1" 2>/dev/null; rc1=$?
  wait "$p2" 2>/dev/null
  sleep 0.2
  nf_cap_stop
  (( rc1 == 0 )) && { rm -f "$cap" "$cap.err"*; printf 'ping, on the second try'; return 0; }
  me=$(fact ipv4); [[ -n $me ]] || me=$(route__ifaddr "$dev")
  if ms=$(route__echo_dropped "$cap" "$ip" "$me" 1.8); then
    printf '%s' "$ms" > "$RUN_DIR/route-inbound-drop"
    rm -f "$cap" "$cap.err"*; printf 'its reply to ping reached the Mac'; return 0
  fi
  # Anything from the router is "fresh traffic" (a late or unmatched echo
  # reply too); our own requests are not. Count packet lines only: macOS
  # tcpdump prints an empty line when it is stopped (SIGTERM).
  seen=$(grep -v ' ICMP echo request, ' "$cap" 2>/dev/null | grep -c '^[0-9]')
  if (( ${seen:-0} > 0 )); then
    rm -f "$cap" "$cap.err"*; printf 'fresh traffic'; return 0
  fi
  if grep -qiE 'permission|no such device|not permitted|not found|bpf' "$cap.err" 2>/dev/null \
     || ! command -v tcpdump >/dev/null 2>&1; then
    rm -f "$cap" "$cap.err"*; return 2
  fi
  (( capok == 0 )) || _log "     router capture on $dev was slow to start; a reply may have been missed"
  rm -f "$cap" "$cap.err"*
  return 1
}

# route__tcp_ok [IFACE] — can a TCP (HTTPS) connection be opened to 1.1.1.1 /
# 8.8.8.8, optionally bound to IFACE? Any HTTP status means TCP works.
route__tcp_ok() {
  local bind=() t code
  [[ -n ${1-} ]] && bind=(--interface "$1")
  for t in 1.1.1.1 8.8.8.8; do
    code=$(bg_timeout 5 "${NF_CURL[@]}" -s -o /dev/null --connect-timeout 2 -m 4 \
      "${bind[@]+"${bind[@]}"}" -w '%{http_code}' "https://$t/" 2>/dev/null)
    [[ -n $code && $code != 000 ]] && return 0
  done
  return 1
}

# ping1 [-b IF] HOST [extra ping args…] — one echo, 2 s budget.
route__ping() {
  local bind=()
  if [[ $1 == -b ]]; then bind=(-b "$2"); shift 2; fi
  local host=$1; shift
  bg_timeout 4 ping -c1 -t2 "${bind[@]+"${bind[@]}"}" "$@" "$host" 2>&1
}

# Service order: lines "N<TAB>enabled(1|0)<TAB>name<TAB>device".
route__services() {
  bg_timeout 4 networksetup -listnetworkserviceorder 2>/dev/null | awk '
    /^\([0-9*]+\) / {
      en = ($0 ~ /^\(\*\)/) ? 0 : 1
      name = $0; sub(/^\([0-9*]+\) /, "", name); n++; next }
    /^\(Hardware Port:/ && name != "" {
      dev = $0; sub(/.*Device: ?/, "", dev); sub(/\).*$/, "", dev)
      printf "%d\t%d\t%s\t%s\n", n, en, name, dev; name = "" }'
}
route__svc_of_dev() { route__services | awk -F'\t' -v d="$1" '$4 == d {print $3; exit}'; }

# Dead services ranked above the service for DEV: lines "name<TAB>dev<TAB>why".
route__dead_above() {
  local dev=$1 en name sdev ip
  while IFS=$'\t' read -r _ en name sdev; do
    [[ $sdev == "$dev" ]] && break
    [[ $en == 1 && -n $sdev ]] || continue
    route__is_tunnel "$sdev" && continue
    bg_timeout 2 ifconfig "$sdev" >/dev/null 2>&1 || continue
    ip=$(bg_timeout 2 ifconfig "$sdev" 2>/dev/null | awk '$1 == "inet" {print $2; exit}')
    if route__is_linklocal "$ip"; then
      printf '%s\t%s\t%s\n' "$name" "$sdev" "self-assigned $ip (no router answered it)"
    fi
  done < <(route__services)
}

# ─── 300 default route ───────────────────────────────────────────────────────
route_check_default() {
  local phys ip egress gw w_router dead name sdev why
  # First route check of each diagnose round: drop the per-round Tailscale cache
  # so a round after an exit-node fix sees fresh state.
  rm -f "$RUN_DIR/route-ts.json"
  phys=$(route__phys_iface)
  ip=$(fact ipv4); [[ -n $ip ]] || ip=$(route__ifaddr "$phys")
  egress=$(route__get 1.1.1.1 interface)
  gw=$(route__get default gateway)

  if [[ -z $egress ]]; then
    if [[ -z $ip ]] || route__is_linklocal "$ip"; then
      # No usable IPv4 at all: the DHCP layer's job (or an IPv6-only network).
      warn "no IPv4 address on $phys, so no IPv4 route out (the DHCP check covers this)"
      fact_set default_iface ''
      return 2
    fi
    w_router=$(route__ifrouter "$phys")
    dead=$(route__dead_above "$phys")
    local also=''
    if [[ -n $dead ]]; then
      IFS=$'\t' read -r name sdev why <<<"${dead%%$'\n'*}"
      also=" (Also: the dead \"$name\" service, $sdev, ranks above $phys in the service order; netfix offers to fix that if renewing doesn't help.)"
      warn "\"$name\" ($sdev, $why) ranks above $phys in the service order"
    fi
    bad "$phys has address $ip but there is no default route — nothing knows where to send internet traffic"
    if [[ -z $w_router ]]; then
      verdict ROUTE_NO_DEFAULT "this Mac has address $ip on $phys but no router (gateway) was configured, so there is no route to the internet. Usually a DHCP lease that came back without a router, or a manual IP with the Router field empty.$also"
    else
      verdict ROUTE_NO_DEFAULT "this Mac has address $ip on $phys and knows the router is $w_router, but no default route was installed, so internet traffic has nowhere to go. The router itself may be fine.$also"
    fi
    return 1
  fi

  fact_set default_iface "$egress"
  if route__is_tunnel "$egress"; then
    fact_set vpn_default 1
    gw=$(route__ifrouter "$phys")
    warn "internet traffic goes into VPN tunnel $egress, not straight out $phys (checked below)"
  else
    fact_set vpn_default 0
    route__is_ipv4 "$gw" || gw=$(route__ifrouter "$egress")
    # A different physical interface owns the default route: is it a dead one?
    if [[ $egress != "$phys" ]]; then
      local eip; eip=$(route__ifaddr "$egress")
      w_router=$(route__ifrouter "$phys")
      name=$(route__svc_of_dev "$egress")
      if [[ -n $ip ]] && ! route__is_linklocal "$ip" && [[ -n $w_router ]] \
         && { [[ -z $eip ]] || route__is_linklocal "$eip" \
              || { route__is_ipv4 "$gw" && { route__router_alive "$gw" "$egress" >/dev/null; (( $? == 1 )); }; }; }; then
        bad "the default route uses ${name:-$egress} ($egress, ${eip:-no address}), which is dead; $phys works ($ip)"
        verdict ROUTE_WRONG_SERVICE_ORDER "macOS sends internet traffic out \"${name:-$egress}\" ($egress), which is dead (${eip:-no address}), instead of the working $phys ($ip): that service ranks higher in the network service order. Not a router problem."
        return 1
      fi
      note "default route is on $egress (${name:-another service}), not $phys — fine, it has $eip"
    fi
  fi
  fact_set gateway "$gw"
  if [[ $gw == 172.20.10.1 ]]; then fact_set hotspot 1; else fact_set hotspot 0; fi
  if route__is_tunnel "$egress"; then
    ok "default route: into VPN tunnel $egress; the local router is ${gw:-unknown}"
  else
    ok "default route: out $egress via ${gw:-a point-to-point link}$([[ $gw == 172.20.10.1 ]] && printf ' (iPhone hotspot)')"
  fi
  return 0
}

# ─── 310 router is on our subnet ─────────────────────────────────────────────
route_check_subnet() {
  local gw dev ip mask ipi gwi mi
  gw=$(fact gateway); dev=$(fact default_iface)
  route__is_tunnel "$dev" && dev=$(route__phys_iface)
  route__is_ipv4 "$gw" && [[ -n $dev ]] || return 2
  ip=$(route__ifaddr "$dev")
  # 20-dhcp's facts describe `fact iface`; another interface needs its own mask.
  if [[ $dev == "$(fact iface)" ]]; then
    [[ -n $ip ]] || ip=$(fact ipv4)
    mask=$(fact ipv4_mask)
  fi
  [[ -n ${mask-} ]] || mask=$(route__ifmask "$dev")
  [[ -n $ip && -n $mask ]] || return 2
  ipi=$(route__ip2int "$ip") && gwi=$(route__ip2int "$gw") && mi=$(route__mask2int "$mask") || return 2
  if (( (ipi & mi) != (gwi & mi) )); then
    bad "router $gw is not on this Mac's network ($ip, mask $mask)"
    verdict ROUTE_SUBNET_MISMATCH "the router address ($gw) is outside this Mac's own network ($ip with mask $mask), so the Mac can't reach it directly. Usually a manual IP/router typed wrong, or a stale address from a different network."
    return 1
  fi
  note "router $gw is inside $ip/$mask"
  return 0
}

# ─── 320 router answers (ARP) ────────────────────────────────────────────────
route_check_gateway() {
  local gw dev mac how rc where
  gw=$(fact gateway); dev=$(fact default_iface)
  route__is_tunnel "$dev" && dev=$(route__phys_iface)
  route__is_ipv4 "$gw" || return 2
  rm -f "$RUN_DIR/route-inbound-drop"
  how=$(route__router_alive "$gw" "$dev"); rc=$?
  mac=$(route__arp_mac "$gw")
  [[ -n $mac ]] && fact_set gateway_mac "$mac"
  if (( rc == 0 )) && [[ -s $RUN_DIR/route-inbound-drop ]]; then
    local ms; ms=$(cat "$RUN_DIR/route-inbound-drop"); rm -f "$RUN_DIR/route-inbound-drop"
    fact_set inbound_dropped 1
    ok "router $gw is up: its answer to netfix's ping arrived on $dev within ${ms} ms${mac:+ (MAC $mac)}"
    bad "but ping never got that answer: incoming packets reach $dev, yet programs on this Mac never receive them"
    verdict MAC_INBOUND_DROPPED "$(route_why_inbound "the router ($gw) answered netfix's ping within ${ms} ms — the answer is right there in the packet capture on $dev — but ping itself never received it")"
    return 1
  fi
  if (( rc == 0 )); then
    ok "router $gw answers right now (${how}${mac:+, MAC $mac})"
    return 0
  fi
  if (( rc == 2 )); then
    if [[ -n $mac ]]; then
      warn "router $gw ignores ping and netfix can't listen for it (tcpdump unavailable); it was on the network recently ($mac)"
      return 0
    fi
    bad "router $gw does not answer ping and the Mac has no ARP entry for it"
  elif [[ -n $mac ]]; then
    bad "router $gw was seen recently ($mac, cached) but isn't answering now — no ping reply and not a single packet from it"
  else
    bad "router $gw does not answer ARP on $dev (it is not responding on the local network)"
  fi
  where='Wi-Fi'; [[ $(fact hotspot) == 1 ]] && where='the iPhone hotspot'
  verdict ROUTE_GATEWAY_DOWN "this Mac is on $where with an address, but the router ($gw) isn't answering right now — no ping reply, no ARP reply, no packets at all${mac:+ (it was seen recently, so it went silent)}. The router (or the mesh/extender between you) is down or hung; if other devices on the same network work, rejoining Wi-Fi on this Mac usually clears it."
  return 1
}

# ─── 330 VPN tunnel owns the default route ───────────────────────────────────
# Tailscale's bundled CLI, squeezed to one line; cached per run. Fails when the
# CLI is missing or doesn't answer with JSON.
route__ts_json() {
  local c="$RUN_DIR/route-ts.json"
  if [[ ! -e $c ]]; then
    if [[ -x $NETFIX_TAILSCALE ]] || command -v "$NETFIX_TAILSCALE" >/dev/null 2>&1; then
      bg_timeout 4 "$NETFIX_TAILSCALE" status --json 2>/dev/null | tr -d ' \n\t' > "$c"
    else
      : > "$c"
    fi
  fi
  grep -q '"BackendState"' "$c" 2>/dev/null || return 1
  cat "$c"
}
route__ts_backend() { route__ts_json | grep -o '"BackendState":"[^"]*' | sed 's/.*:"//'; }
route__ts_nc_connected() { bg_timeout 4 scutil --nc list 2>/dev/null | grep -q '(Connected).*"Tailscale"'; }
# route__ts_exit — 0 + prints exit-node IP if Tailscale routes via an exit node;
# 1 no exit node; 2 can't tell (CLI silent, or it disagrees with macOS).
route__ts_exit() {
  local j be
  j=$(route__ts_json) || return 2
  be=$(route__ts_backend)
  if [[ $be != Running ]] && route__ts_nc_connected; then return 2; fi
  j=$(grep -o '"ExitNodeStatus":{[^}]*' <<<"$j") || return 1
  grep -o '"TailscaleIPs":\["[^"]*' <<<"$j" | sed 's/.*\["//; s#/.*##' | grep . || printf 'on'
  return 0
}
# Is TUN Tailscale's own tunnel? (its 100.64/10 address is one of Tailscale's
# IPs, or it carries Tailscale's fd7a:115c:a1e0:: IPv6 prefix)
route__is_ts_tun() {
  local out tip
  out=$(bg_timeout 2 ifconfig "$1" 2>/dev/null)
  grep -q 'inet6 fd7a:115c:a1e0:' <<<"$out" && return 0
  tip=$(awk '$1 == "inet" {print $2; exit}' <<<"$out")
  [[ $tip =~ ^100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\. ]] || return 1
  route__ts_json | grep -q "\"$tip\"" && return 0
  # CLI silent: a CGNAT address while macOS shows Tailscale connected.
  ! route__ts_json >/dev/null && route__ts_nc_connected
}
route__cisco_state() {
  [[ -x $NETFIX_CISCO_VPN ]] || command -v "$NETFIX_CISCO_VPN" >/dev/null 2>&1 || { printf 'absent'; return; }
  local s
  s=$(bg_timeout 6 "$NETFIX_CISCO_VPN" -s state 2>/dev/null | awk -F': ' '/state:/ {s=$2} END {print s}')
  case ${s,,} in connected*) printf 'connected' ;; '') printf 'unknown' ;; *) printf 'disconnected' ;; esac
}
# route__vpn_owner TUN — "tailscale-exit|tailscale|cisco|nc:<name>|unknown"
route__vpn_owner() {
  local tun=$1 name
  if route__is_ts_tun "$tun"; then
    if route__ts_exit >/dev/null; then printf 'tailscale-exit'; else printf 'tailscale'; fi
    return
  fi
  if [[ $(route__cisco_state) == connected ]]; then printf 'cisco'; return; fi
  name=$(bg_timeout 4 scutil --nc list 2>/dev/null | awk -F'"' '/\(Connected\)/ && !/Tailscale/ {print $2; exit}')
  if [[ -n $name ]]; then printf 'nc:%s' "$name"; else printf 'unknown'; fi
}
route__vpn_label() {
  case $1 in
    tailscale-exit) printf 'Tailscale (exit node %s)' "${2:-on}" ;;
    tailscale) printf 'Tailscale' ;;
    cisco) printf 'Cisco Secure Client (UCLA VPN, full tunnel)' ;;
    nc:*) printf 'the VPN "%s"' "${1#nc:}" ;;
    *) printf 'an unidentified VPN' ;;
  esac
}

route_check_vpn() {
  local tun phys owner exitn label t via=0 direct=0 tsrc
  tun=$(fact default_iface)
  # Only ask the VPN clients when a tunnel holds the route (their CLIs are slow).
  route__is_tunnel "$tun" || { note "no VPN tunnel holds the default route"; return 2; }
  fact_set cisco_vpn "$(route__cisco_state)"
  exitn=$(route__ts_exit); tsrc=$?
  (( tsrc == 0 )) && fact_set tailscale_exit "$exitn"
  phys=$(route__phys_iface)
  owner=$(route__vpn_owner "$tun")
  label=$(route__vpn_label "$owner" "$exitn")
  if [[ $owner == tailscale* ]] && (( tsrc == 2 )); then
    warn "Tailscale's own CLI and macOS disagree (or the CLI is silent), so netfix can't tell whether an exit node is on"
  fi
  for t in 1.1.1.1 8.8.8.8; do
    route__ping "$t" >/dev/null && { via=1; break; }
  done
  if (( via )); then
    ok "internet works through the VPN tunnel $tun ($label)"
    return 0
  fi
  # Ping can be blocked inside a tunnel: TCP is the tie-breaker.
  if route__tcp_ok; then
    warn "the tunnel $tun ($label) drops ping, but HTTPS connections get through — fine"
    return 0
  fi
  for t in 1.1.1.1 8.8.8.8; do
    route__ping -b "$phys" "$t" >/dev/null && { direct=1; break; }
  done
  (( direct )) || { route__tcp_ok "$phys" && direct=1; }
  if (( direct )); then
    bad "nothing gets through $tun ($label) — not ping, not HTTPS — but $phys reaches the internet directly"
    verdict ROUTE_VPN_HIJACK "all internet traffic is sent into $label on $tun and dies there, while $phys reaches the internet fine on its own. The Wi-Fi and router are fine; the VPN is the problem."
    return 1
  fi
  warn "neither the tunnel $tun ($label) nor $phys reaches the internet (judged by the internet check)"
  return 0
}

# ─── 340 service order (informational unless it broke the route, see 300) ────
route_check_service_order() {
  local dev dead name sdev why first
  dev=$(fact default_iface); { [[ -z $dev ]] || route__is_tunnel "$dev"; } && dev=$(route__phys_iface)
  first=$(route__services | awk -F'\t' '$2 == 1 && $4 != "" {print $3 " (" $4 ")"; exit}')
  dead=$(route__dead_above "$dev")
  if [[ -z $dead ]]; then
    note "service order: first enabled is $first; nothing dead ranks above $dev"
    return 0
  fi
  while IFS=$'\t' read -r name sdev why; do
    [[ -n $name ]] && warn "\"$name\" ($sdev) ranks above $dev in the service order and is dead ($why); harmless right now"
  done <<<"$dead"
  return 0
}

# ─── 350 IPv6 (never fails the layer) ────────────────────────────────────────
route_check_ipv6() {
  local dev g6 def t up=0
  dev=$(fact default_iface); { [[ -z $dev ]] || route__is_tunnel "$dev"; } && dev=$(route__phys_iface)
  g6=$(bg_timeout 2 ifconfig "$dev" 2>/dev/null \
    | awk '$1 == "inet6" && $2 ~ /^[23][0-9a-f]*:/ && !/deprecated/ {print $2; exit}')
  def=$(bg_timeout 3 netstat -rn -f inet6 2>/dev/null | awk -v d="$dev" '$1 == "default" && $4 == d {print $2; exit}')
  fact_set ipv6_global "$g6"
  if [[ -n $def ]]; then fact_set ipv6_default 1; else fact_set ipv6_default 0; fi
  if [[ -z $g6 && -z $def ]]; then
    note "no IPv6 on $dev (normal on many networks; everything uses IPv4)"
    return 0
  fi
  if [[ -z $def ]]; then
    note "IPv6 address $g6 but no IPv6 route out; apps use IPv4"
    return 0
  fi
  if [[ -z $g6 ]]; then
    warn "an IPv6 route exists on $dev but no global IPv6 address; apps should fall back to IPv4"
    return 0
  fi
  for t in 2606:4700:4700::1111 2001:4860:4860::8888; do
    bg_timeout 3 ping6 -c1 "$t" >/dev/null 2>&1 && { up=1; break; }
  done
  if (( up )); then
    ok "IPv6 works too ($g6)"
  else
    warn "IPv6 is set up ($g6, route via $def) but doesn't reach the internet — apps that try IPv6 first can stall for seconds before falling back to IPv4"
  fi
  return 0
}

# ─── 430 path MTU (after the internet check) ─────────────────────────────────
# route__df_ok HOST SIZE — DF ping of SIZE payload bytes; 0 ok, 1 silent loss,
# 2 "frag needed" came back (MTU printed on stdout).
route__df_ok() {
  local out m
  out=$(route__ping "$1" -D -s "$2")
  if grep -q ' bytes from .*icmp_seq' <<<"$out" && ! grep -qi 'frag needed' <<<"$out"; then return 0; fi
  if grep -qi 'frag needed' <<<"$out"; then
    m=$(grep -oiE 'mtu[ =]*[0-9]+' <<<"$out" | grep -oE '[0-9]+' | head -1)
    printf '%s' "${m:-?}"; return 2
  fi
  return 1
}

route_check_mtu() {
  local dev ifmtu top host r m lo hi mid
  [[ $(fact inet_icmp) == 0 ]] && { note "MTU test skipped: internet doesn't answer ping"; return 2; }
  dev=$(fact default_iface); [[ -n $dev ]] || dev=$(route__get 1.1.1.1 interface)
  [[ -n $dev ]] || return 2
  ifmtu=$(route__ifmtu "$dev"); [[ $ifmtu =~ ^[0-9]+$ ]] || ifmtu=1500
  top=$(( ifmtu - 28 )); (( top > 1472 )) && top=1472
  host=1.1.1.1
  route__ping "$host" >/dev/null || route__ping "$host" >/dev/null \
    || { note "MTU test skipped: $host doesn't answer small pings"; return 2; }
  m=$(route__df_ok "$host" "$top"); r=$?
  (( r == 1 )) && { m=$(route__df_ok "$host" "$top"); r=$?; }
  if (( r == 1 )); then   # second opinion before blaming the path
    m=$(route__df_ok 8.8.8.8 "$top"); r=$?
    (( r == 0 )) && host=8.8.8.8
  fi
  case $r in
    0) ok "full-size packets get through ($((top + 28)) bytes on $dev)"; return 0 ;;
    2) warn "the path is smaller than $dev's MTU ($m bytes) but says so, so apps adapt — not a problem"; return 0 ;;
  esac
  # ICMP says big packets vanish. TCP decides: routers often clamp TCP's segment
  # size (MSS), which makes a real download work anyway.
  local tcp; tcp=$(route__tcp_sizes); tcp=${tcp:-0 0}
  case $tcp in
    "1 1") warn "big pings ($((top + 28)) bytes) vanish, but a 100 KB HTTPS download works — the network clamps TCP, so apps are fine"
           return 0 ;;
    "0 "*) warn "big pings ($((top + 28)) bytes) vanish and even a small HTTPS request failed, so this test can't judge the path size"
           return 0 ;;
  esac
  lo=56 hi=$top
  while (( hi - lo > 8 )); do
    mid=$(( (lo + hi) / 2 ))
    if route__df_ok "$host" "$mid" >/dev/null; then lo=$mid; else hi=$mid; fi
  done
  fact_set route_mtu_ok "$(( lo + 28 ))"
  fact_set route_mtu_dev "$dev"
  bad "small packets get through but full-size ones ($((top + 28)) bytes) vanish silently (ping and a 100 KB download both stall); the largest that works is about $((lo + 28))"
  local where='somewhere past the router'
  route__is_tunnel "$dev" && where="inside the VPN tunnel $dev"
  verdict ROUTE_MTU_BLACKHOLE "big packets are silently dropped $where (largest that gets through ≈ $((lo + 28)) bytes vs $((top + 28)) the Mac sends), so pages and downloads hang while ping and small requests work. Usually the router/ISP link or a VPN, not this Mac's Wi-Fi."
  return 1
}

# route__tcp_sizes — "SMALL BIG": 1/0 for a tiny HTTPS request and a ~100 KB
# HTTPS download (over the normal path, so AdGuard's proxy included).
: "${NETFIX_ROUTE_SMALL_URL:=https://1.1.1.1/cdn-cgi/trace}"
: "${NETFIX_ROUTE_BIG_URL:=https://speed.cloudflare.com/__down?bytes=100000}"
route__tcp_sizes() {
  local small=0 big=0 n
  n=$(bg_timeout 6 "${NF_CURL[@]}" -s -o /dev/null --connect-timeout 2 -m 5 -w '%{http_code}' "$NETFIX_ROUTE_SMALL_URL" 2>/dev/null)
  [[ -n $n && $n != 000 ]] && small=1
  n=$(bg_timeout 9 "${NF_CURL[@]}" -s -o /dev/null --connect-timeout 2 -m 8 -w '%{size_download}' "$NETFIX_ROUTE_BIG_URL" 2>/dev/null)
  [[ $n =~ ^[0-9]+$ ]] && (( n >= 100000 )) && big=1
  printf '%s %s' "$small" "$big"
}

# ─── fixes ───────────────────────────────────────────────────────────────────
route__wifi_dev() {
  local d; d=$(fact wifi_dev)
  [[ -n $d ]] || d=$(bg_timeout 3 networksetup -listallhardwareports 2>/dev/null \
    | awk '/^Hardware Port: Wi-Fi/ {w=1; next} w && /^Device:/ {print $2; exit}')
  printf '%s' "$d"
}
route__wait_default() { (( NETFIX_DRYRUN )) && return 0; wait_until "$1" route__get default gateway >/dev/null 2>&1; }

route_fix_renew() {
  local dev kind
  dev=$(route__phys_iface)
  kind=$(fact ipv4_kind)
  [[ -n $kind ]] || { bg_timeout 2 ipconfig getpacket "$dev" >/dev/null 2>&1 && kind=dhcp; }
  [[ $kind == dhcp ]] || { note "$dev isn't using DHCP; renewing won't help"; return 1; }
  need_sudo "renew the DHCP lease on $dev" || return 1
  change "ask the router for a fresh lease (and router address) on $dev" sudo ipconfig set "$dev" DHCP || return 1
  route__wait_default 15 || warn "still no default route after renewing"
  return 0
}

route_fix_wifi_cycle() {
  local w; w=$(route__wifi_dev)
  [[ -n $w && $(route__phys_iface) == "$w" ]] || { note "not on Wi-Fi; nothing to rejoin"; return 1; }
  change "turn Wi-Fi off" networksetup -setairportpower "$w" off || return 1
  (( NETFIX_DRYRUN )) || sleep 2
  # From here on Wi-Fi is off: never return without it back on (or telling him).
  local try
  for try in 1 2; do
    if change "turn Wi-Fi back on (rejoins the network)" networksetup -setairportpower "$w" on \
       && route__wifi_is_on "$w"; then
      route__wait_default 25 || warn "Wi-Fi is back but there's no default route yet"
      return 0
    fi
    (( try == 1 )) && { warn "Wi-Fi didn't come back on; trying again"; sleep 2; }
  done
  tell "netfix turned Wi-Fi off and couldn't turn it back on: click the Wi-Fi icon in the menu bar and switch Wi-Fi on."
  return 3
}
route__wifi_is_on() {
  (( NETFIX_DRYRUN )) && return 0
  local _i
  for _i in 1 2 3; do
    bg_timeout 3 networksetup -getairportpower "$1" 2>/dev/null | grep -qi ': on' && return 0
    sleep 1
  done
  return 1
}

route_fix_manual_router() {
  local dev svc kind
  dev=$(route__phys_iface); svc=$(route__svc_of_dev "$dev")
  kind=$(fact ipv4_kind)
  tell "Open System Settings → Network → ${svc:-$dev} → Details → TCP/IP. If 'Configure IPv4' is Manually, make sure Router is filled in and on the same network as the IP address and Subnet Mask (or switch it to 'Using DHCP')."
  [[ $kind == manual ]] || tell "If it already says 'Using DHCP', the router handed out a bad lease: restart the router (unplug 30 s)."
  return 3
}

route_fix_router_steps() {
  local gw; gw=$(fact gateway)
  if [[ $(fact hotspot) == 1 ]]; then
    tell "iPhone hotspot isn't answering: on the iPhone, turn Personal Hotspot off and on (Settings → Personal Hotspot), keep the phone unlocked, then rejoin it from the Mac's Wi-Fi menu."
  else
    tell "Check another device on the same Wi-Fi. If it's also offline, unplug the router${gw:+ ($gw)} (and any mesh/extender) for 30 seconds, plug it back in and wait 2 minutes."
    tell "If other devices work and this Mac still can't reach the router, forget and rejoin the Wi-Fi network on the Mac (or run netfix again; a reboot also clears it)."
  fi
  return 3
}

route_fix_vpn_stop() {
  local tun owner exitn label
  tun=$(route__get 1.1.1.1 interface)   # live, not the cached fact
  route__is_tunnel "$tun" || { note "no VPN tunnel holds the default route any more"; return 1; }
  owner=$(route__vpn_owner "$tun"); exitn=$(route__ts_exit)
  label=$(route__vpn_label "$owner" "$exitn")
  # (owner tailscale* is only ever reported when $tun is Tailscale's own utun,
  # so `scutil --nc stop Tailscale` is never offered for someone else's tunnel.)
  case $owner in
    tailscale-exit)
      confirm "Stop using the Tailscale exit node ${exitn} (Tailscale itself stays connected)?" \
        || { tell "In the Tailscale menu choose Exit Node → None."; return 3; }
      change "stop routing through the Tailscale exit node" "$NETFIX_TAILSCALE" set --exit-node= || return 1 ;;
    tailscale)
      confirm "Disconnect Tailscale (it is carrying all internet traffic)?" \
        || { tell "In the Tailscale menu choose Disconnect, or set Exit Node → None."; return 3; }
      change "disconnect Tailscale" scutil --nc stop Tailscale || return 1 ;;
    cisco)
      confirm "Disconnect the Cisco Secure Client VPN (UCLA)?" \
        || { tell "Open Cisco Secure Client and click Disconnect."; return 3; }
      change "disconnect the Cisco VPN" "$NETFIX_CISCO_VPN" disconnect || return 1 ;;
    nc:*)
      confirm "Disconnect ${label}?" || { tell "Disconnect ${label} in System Settings → VPN."; return 3; }
      change "disconnect ${label}" scutil --nc stop "${owner#nc:}" || return 1 ;;
    *)
      tell "Something unidentified owns the tunnel $tun: check System Settings → VPN and any VPN apps in the menu bar, and disconnect it."
      return 3 ;;
  esac
  (( NETFIX_DRYRUN )) || sleep 3
  return 0
}

# Record the current order (and anything we disable) so it can be restored.
route__save_order() {
  local f dir tmp; dir=$(route__state_dir); f="$dir/$ROUTE_ORDER_FILE_NAME"
  mkdir -p "$dir" || return 1
  if [[ -s $f ]]; then
    # Keep the original record across a run's several fixes, but not forever:
    # a record over a day old belongs to an earlier episode.
    [[ -n $(find "$f" -mtime +0 2>/dev/null) ]] || return 0
    note "replacing a saved service order from $(date -r "$f" '+%b %-d %H:%M') (older than a day)"
  fi
  tmp="$f.tmp.$$"
  route__services | awk -F'\t' '$3 != "" {print "order\t" $3}' > "$tmp"
  if [[ ! -s $tmp ]]; then
    rm -f "$tmp"; warn "couldn't read the current service order, so not changing it"; return 1
  fi
  mv -f "$tmp" "$f"
}
route__note_disabled() {
  local f; f="$(route__state_dir)/$ROUTE_ORDER_FILE_NAME"
  printf 'disabled\t%s\n' "$1" >> "$f"
}

route_fix_service_order() {
  local phys svc dead name sdev why names=()
  phys=$(route__phys_iface); svc=$(route__svc_of_dev "$phys")
  [[ -n $svc ]] || return 1
  dead=$(route__dead_above "$phys")
  # Also count the service owning a dead default route (raised by check 300).
  local egress; egress=$(route__get 1.1.1.1 interface)
  [[ -n $dead ]] || { [[ -n $egress && $egress != "$phys" ]] && ! route__is_tunnel "$egress"; } || return 1
  IFS=$'\t' read -r name sdev why <<<"${dead%%$'\n'*}"
  confirm "Move \"$svc\" to the top of the network service order${name:+ (above the dead \"$name\")}? (undo: netfix --restore-service-order)" \
    || { tell "System Settings → Network → ⋯ (bottom) → Set Service Order → drag \"$svc\" to the top."; return 3; }
  mapfile -t names < <(route__services | awk -F'\t' -v s="$svc" '$3 != s {print $3}')
  need_sudo "change the network service order" || return 1
  change "save the current service order for --restore-service-order" route__save_order || return 1
  change "put \"$svc\" first in the service order" sudo networksetup -ordernetworkservices "$svc" "${names[@]}" || return 1
  route__wait_default 10 || true
  return 0
}

route_fix_disable_dead() {
  local phys dead name sdev why
  phys=$(route__phys_iface)
  dead=$(route__dead_above "$phys")
  [[ -n $dead ]] || return 1
  IFS=$'\t' read -r name sdev why <<<"${dead%%$'\n'*}"
  confirm "Turn off the dead \"$name\" service ($sdev, $why)? (undo: netfix --restore-service-order)" \
    || { tell "System Settings → Network → \"$name\" → ⋯ → Make Service Inactive."; return 3; }
  need_sudo "disable the \"$name\" network service" || return 1
  change "save the current service order for --restore-service-order" route__save_order || return 1
  change "remember that netfix disabled \"$name\"" route__note_disabled "$name" || return 1
  change "turn off the \"$name\" service" sudo networksetup -setnetworkserviceenabled "$name" off || return 1
  route__wait_default 10 || true
  return 0
}

route_cmd_restore_service_order() {
  local f order=() off=() k v have
  f="$(route__state_dir)/$ROUTE_ORDER_FILE_NAME"
  [[ -s $f ]] || { info "netfix: no saved service order to restore ($f)"; return 1; }
  have=$(route__services | cut -f3)
  while IFS=$'\t' read -r k v; do
    grep -qxF -- "$v" <<<"$have" || continue
    case $k in order) order+=("$v") ;; disabled) off+=("$v") ;; esac
  done < "$f"
  # Services added since the save keep their place at the end.
  while IFS= read -r v; do
    [[ -n $v ]] || continue
    printf '%s\n' "${order[@]}" | grep -qxF -- "$v" || order+=("$v")
  done <<<"$have"
  if ! can_change; then
    info "--check: would ${off[*]+turn back on: ${off[*]}; then }restore the service order: ${order[*]}"
    return 0
  fi
  need_sudo "restore the network service order" || return 1
  for v in "${off[@]+"${off[@]}"}"; do
    change "turn \"$v\" back on" sudo networksetup -setnetworkserviceenabled "$v" on || return 1
  done
  change "restore the saved service order" sudo networksetup -ordernetworkservices "${order[@]}" || return 1
  change "forget the saved order" rm -f "$f" || return 1
  ok "service order restored"
  return 0
}

route__save_mtu() {
  local dir f; dir=$(route__state_dir); f="$dir/$ROUTE_MTU_FILE_NAME"
  mkdir -p "$dir"
  [[ -s $f ]] || printf '%s\t%s\n' "$1" "$2" > "$f"
}

route_fix_mtu() {
  local dev ok_mtu cur via
  ok_mtu=$(fact route_mtu_ok); [[ $ok_mtu =~ ^[0-9]+$ ]] || return 1
  via=$(fact route_mtu_dev); [[ -n $via ]] || via=$(fact default_iface)
  if route__is_tunnel "$via"; then
    # Shrinking Wi-Fi's MTU doesn't fix a tunnel that eats its own big packets.
    local owner; owner=$(route__vpn_label "$(route__vpn_owner "$via")" "$(route__ts_exit)")
    tell "Big packets die inside the VPN tunnel $via ($owner), not on Wi-Fi. Disconnect or reconnect that VPN (for Tailscale: Exit Node → None); netfix won't change Wi-Fi's MTU for it."
    return 3
  fi
  dev=$via; [[ -n $dev ]] || dev=$(route__phys_iface)
  (( ok_mtu = ok_mtu - ok_mtu % 4 ))   # tidy, slightly conservative
  if (( ok_mtu < 1280 )); then
    tell "Only packets of about $ok_mtu bytes get through this network — far below normal (1500) and below what macOS can safely use. Something on the path (router, ISP or a captive network) is broken: restart the router, or use another network."
    return 3
  fi
  cur=$(route__ifmtu "$dev"); [[ $cur =~ ^[0-9]+$ ]] || cur=1500
  (( ok_mtu < cur )) || return 1
  confirm "Lower $dev's MTU from $cur to $ok_mtu so packets fit through this network? (undo: netfix --restore-mtu)" \
    || { tell "To lower it yourself: System Settings → Network → $(route__svc_of_dev "$dev") → Details → Hardware → MTU: Custom $ok_mtu."; return 3; }
  need_sudo "change $dev's MTU" || return 1
  change "save $dev's current MTU for --restore-mtu" route__save_mtu "$dev" "$cur" || return 1
  change "set $dev's MTU to $ok_mtu" sudo networksetup -setMTU "$dev" "$ok_mtu" || return 1
  (( NETFIX_DRYRUN )) || tell "$dev's MTU is now $ok_mtu because this network drops big packets. When you leave this network (or the router/ISP is fixed), run: netfix --restore-mtu"
  return 0
}

route_cmd_restore_mtu() {
  local f dev mtu
  f="$(route__state_dir)/$ROUTE_MTU_FILE_NAME"
  [[ -s $f ]] || { info "netfix: no saved MTU to restore ($f)"; return 1; }
  IFS=$'\t' read -r dev mtu < "$f"
  [[ -n $dev && $mtu =~ ^[0-9]+$ ]] || { info "netfix: $f is unreadable"; return 1; }
  if ! can_change; then
    info "--check: would set $dev's MTU back to $mtu (now $(route__ifmtu "$dev"))"
    return 0
  fi
  need_sudo "restore $dev's MTU" || return 1
  change "set $dev's MTU back to $mtu" sudo networksetup -setMTU "$dev" "$mtu" || return 1
  change "forget the saved MTU" rm -f "$f" || return 1
  ok "$dev's MTU restored to $mtu"
  return 0
}

# ─── evidence ────────────────────────────────────────────────────────────────
route_evidence() {
  echo "# route -n get default / 1.1.1.1"; bg_timeout 3 route -n get default 2>&1; bg_timeout 3 route -n get 1.1.1.1 2>&1 | sed -n '1,5p'
  echo; echo "# netstat -rn -f inet (per-neighbour ARP rows left out; see arp -an)"
  bg_timeout 5 netstat -rn -f inet 2>&1 | awk 'NF < 3 || $3 !~ /L/' | head -60
  echo; echo "# netstat -rn -f inet6"; bg_timeout 5 netstat -rn -f inet6 2>&1 | head -40
  echo; echo "# scutil --nwi"; bg_timeout 4 scutil --nwi 2>&1
  echo; echo "# networksetup -listnetworkserviceorder"; bg_timeout 4 networksetup -listnetworkserviceorder 2>&1
  echo; echo "# scutil --nc list"; bg_timeout 4 scutil --nc list 2>&1
  echo; echo "# interface MTUs"; bg_timeout 3 ifconfig 2>&1 | awk '/^[a-z]/ && / mtu / {print $1, "mtu", $NF}'
  echo; echo "# arp -an"; bg_timeout 4 arp -an 2>&1 | head -40
  echo; echo "# ndp -an"; bg_timeout 4 ndp -an 2>&1 | head -40
}

# ─── registration ────────────────────────────────────────────────────────────
register_check 300 route        route_check_default       "default route: which interface carries internet traffic"
register_check 310 subnet       route_check_subnet        "the router address is on this Mac's own network"
register_check 320 router       route_check_gateway       "the router answers right now (ping, else fresh packets)"
register_check 330 vpn-route    route_check_vpn           "a VPN tunnel holding the default route actually passes traffic"
register_check 340 svc-order    route_check_service_order "no dead network service ranks above the working one"
register_check 350 ipv6         route_check_ipv6          "IPv6 (informational)"
register_check 430 mtu          route_check_mtu           "full-size packets get through (no MTU black hole)"

register_fix ROUTE_NO_DEFAULT           20 route_fix_renew          "renew the DHCP lease (gets the router address again)"
register_fix ROUTE_NO_DEFAULT           40 route_fix_wifi_cycle     "turn Wi-Fi off and on (rejoin the network)"
register_fix ROUTE_NO_DEFAULT           60 route_fix_service_order  "if a dead service ranks above Wi-Fi: move Wi-Fi to the top (asks first; undoable)"
register_fix ROUTE_NO_DEFAULT           65 route_fix_disable_dead   "if a dead service ranks above Wi-Fi: turn it off (asks first; undoable)"
register_fix ROUTE_NO_DEFAULT           80 route_fix_manual_router  "tell you how to check the Router setting"
register_fix ROUTE_SUBNET_MISMATCH      20 route_fix_renew          "renew the DHCP lease"
register_fix ROUTE_SUBNET_MISMATCH      80 route_fix_manual_router  "tell you how to fix the manual IP/router"
register_fix ROUTE_GATEWAY_DOWN         30 route_fix_wifi_cycle     "turn Wi-Fi off and on (rejoin the network)"
register_fix ROUTE_GATEWAY_DOWN         80 route_fix_router_steps   "tell you how to restart the router / hotspot"
register_fix ROUTE_VPN_HIJACK           30 route_fix_vpn_stop       "stop the VPN / exit node that swallows traffic (asks first)"
register_fix ROUTE_WRONG_SERVICE_ORDER  30 route_fix_service_order  "move the working service to the top (asks first; undoable)"
register_fix ROUTE_WRONG_SERVICE_ORDER  50 route_fix_disable_dead   "turn off the dead service (asks first; undoable)"
register_fix ROUTE_MTU_BLACKHOLE        40 route_fix_mtu            "lower the MTU to a size that gets through (asks first; undoable)"

register_command restore-service-order route_cmd_restore_service_order "undo netfix's change to the network service order"
register_command restore-mtu           route_cmd_restore_mtu           "undo netfix's MTU change"

register_evidence 300 route_evidence "routes, service order, ARP/NDP (30-route)"
