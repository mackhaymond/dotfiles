# shellcheck shell=bash
# netfix/60-intercept.sh — everything on this Mac that sits between apps and
# the network: AdGuard's transparent proxy + DNS proxy, Cisco Secure Client
# (VPN, socket filter, DNS proxy), Tailscale, system proxies / PAC, the
# Application Firewall, pf, iCloud Private Relay, and any other network
# filter extension.
#
# Checks 600–660 run after DNS (500s) and before the end-to-end HTTPS test
# (700). Their core probe is a plain TCP connection to an IP (no DNS): when it
# fails while ICMP to the same internet works, something INSIDE this Mac is
# eating connections. A no-sudo tcpdump then says whether the connection ever
# left the Mac (SYN on the wire) — the decisive split between "a filter here
# swallowed it" and "the network ignored it".
#
# Tools that are not on PATH can be overridden for tests:
#   NETFIX_CISCO_VPN_CLI (or NETFIX_CISCO_VPN)  NETFIX_TAILSCALE_CLI (or
#   NETFIX_TAILSCALE)  NETFIX_SOCKETFILTERFW  NETFIX_ADGUARD_APP
#   NETFIX_ADGUARD_LOGDIR  NETFIX_NE_PLIST  NETFIX_ADGUARD_PROVIDERS
#   NETFIX_NSP_PLIST  NETFIX_PF_CONF
# (vpn and socketfilterfw are also found on PATH first, so a PATH shim works.)
# Every probe curl uses common.sh's NF_CURL (immune to the user's proxy/CA
# env and ~/.curlrc); only the system-proxy reachability test goes through
# the proxy, on purpose. Live pf rules are read only when the driver says
# sudo is already unlocked (NETFIX_SUDO_CACHED=1); a check never runs sudo.

IC_AG_BUNDLE=com.adguard.mac.adguard
IC_AG_APP_RE='Adguard\.app/Contents/MacOS/Adguard$'
IC_AG_EXT=com.adguard.mac.adguard.network-extension
IC_AG_APP=${NETFIX_ADGUARD_APP:-/Applications/Adguard.app}
IC_AG_LOGDIR=${NETFIX_ADGUARD_LOGDIR:-$HOME/Library/Group Containers/TC3Q7MAJXF.com.adguard.mac/Library/Logs/com.adguard.mac.adguard}
IC_NE_PLIST=${NETFIX_NE_PLIST:-/Library/Preferences/com.apple.networkextension.plist}
IC_STATE_DIR=${NETFIX_STATE_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}/netfix}
IC_AG_OFF_MARK=$IC_STATE_DIR/adguard-off
IC_CISCO_AGENT=com.cisco.secureclient.vpn.service.agent
IC_CISCO_EXT=com.cisco.anyconnect.macos.acsockext
# Plain-HTTP targets reachable by IP (no DNS involved). 301/200 = path works.
IC_PROBE_IPS=(1.1.1.1 1.0.0.1)
# AdGuard's DNS upstream is whatever DnsProxyActiveServerId points at in the
# app's own provider list (13 = Cloudflare DoH on this Mac, not AdGuard DNS).
IC_AG_PROVIDERS=${NETFIX_ADGUARD_PROVIDERS:-$IC_AG_APP/Contents/Resources/dns-providers/providers.json}
IC_DOH_QUERY=AAABAAABAAAAAAAAA3d3dwdleGFtcGxlA2NvbQAAAQAB   # RFC 8484 www.example.com A
IC_NSP_PLIST=${NETFIX_NSP_PLIST:-$HOME/Library/Preferences/com.apple.networkserviceproxy.plist}
IC_PF_CONF=${NETFIX_PF_CONF:-/etc/pf.conf}
# Team IDs / bundle prefixes of the network extensions we know about.
IC_KNOWN_TEAMS='W5364U7YZB|DE8Y96K9QP|TC3Q7MAJXF'
IC_KNOWN_APPS='^(com\.apple\.|com\.cisco\.|io\.tailscale\.|com\.adguard\.)'

# Decodes the NetworkExtension configuration store (an NSKeyedArchiver plist,
# world-readable) into: kind<TAB>name<TAB>app<TAB>enabled<TAB>tunneltype.
# kind = VPN|AppVPN|ContentFilter|DNSProxy|DNSSettings|URLFilter|Relay;
# tunneltype 1 = packet tunnel, 2 = app proxy.
# shellcheck disable=SC2016  # Python source; "$objects" is a plist key, not a shell variable
IC_NE_PY='
import plistlib, sys
try:
    d = plistlib.load(open(sys.argv[1], "rb"))
except Exception:
    sys.exit(0)
o = d.get("$objects", [])
R = lambda x: o[x.data] if isinstance(x, plistlib.UID) else x
def cn(ob):
    c = R(ob.get("$class")) if isinstance(ob, dict) else None
    return c.get("$classname", "") if isinstance(c, dict) else ""
for ob in o:
    if cn(ob) != "NEConfiguration":
        continue
    for k in ("VPN", "AppVPN", "AlwaysOnVPN", "ContentFilter", "DNSProxy", "DNSSettings", "URLFilter", "Relay"):
        s = R(ob.get(k))
        if not isinstance(s, dict):
            continue
        tt = R(s.get("TunnelType", ""))
        # "-" for a missing value: bash read with IFS=tab merges empty fields.
        clean = lambda v: "-" if v in (None, "$null", "") else str(v)
        name = clean(R(ob.get("Name")))
        print("\t".join(str(x) for x in (k, k if name == "-" else name, clean(R(ob.get("Application"))),
                                         int(bool(R(s.get("Enabled")))), clean(tt))))
'

# AdGuard's provider list + server id → type<TAB>upstream URL (first one).
IC_PROV_PY='
import json, sys
try:
    d = json.load(open(sys.argv[1])); want = int(sys.argv[2])
except Exception:
    sys.exit(0)
for p in d.get("providers", []):
    for s in p.get("servers", []):
        if s.get("id") == want and s.get("upstreams"):
            print(s.get("type", ""), s["upstreams"][0], sep="\t"); sys.exit(0)
'

# Private Relay status from networkserviceproxy prefs →
# service_status<TAB>current_network_status<TAB>current_network_name.
# Status 1 for the current network = relay in use there (heuristic: read
# from macOS 26 prefs, not documented by Apple).
# shellcheck disable=SC2016  # Python source; "$objects"/"$null" are plist keys
IC_NSP_PY='
import plistlib, sys
try:
    p = plistlib.load(open(sys.argv[1], "rb"))
    o = plistlib.loads(p["NSPServiceStatusManagerInfo"])["$objects"]
except Exception:
    print("unknown\t\t"); sys.exit(0)
R = lambda x: o[x.data] if isinstance(x, plistlib.UID) else x
svc, cur = "", ("", "")
for x in o:
    if not isinstance(x, dict):
        continue
    if "PrivacyProxyServiceStatus" in x:
        svc = R(x["PrivacyProxyServiceStatus"])
    if "PrivacyProxyNetworkStatusTimeNetworkStartTime" in x and R(x.get("PrivacyProxyNetworkStatusTimeNetworkEndTime")) == "$null":
        st = R(x.get("PrivacyProxyNetworkStatusTimeNetworkStatus"))
        if isinstance(st, dict):
            cur = (R(st.get("PrivacyProxyNetworkStatus")), R(st.get("PrivacyProxyNetworkName")))
print(svc, cur[0], cur[1], sep="\t")
'

# Tailscale `status --json` → backend<TAB>exit_in_use(0|1)<TAB>exit_online(0|1|)<TAB>exit_name
IC_TS_PY='
import json, sys
try:
    d = json.load(sys.stdin)
except Exception:
    print("unknown\t0\t\t"); sys.exit(0)
ex = d.get("ExitNodeStatus") or {}
name = ""
for p in (d.get("Peer") or {}).values():
    if p.get("ExitNode"):
        name = p.get("DNSName", "").split(".")[0] or p.get("HostName", "")
online = ex.get("Online")
print("\t".join([d.get("BackendState", "unknown"), "1" if ex else "0",
                 "" if online is None else str(int(bool(online))), name]))
'

# ─── small helpers ───────────────────────────────────────────────────────────
_ic_now()       { date '+%Y-%m-%d %H:%M:%S'; }
_ic_ag_pids()   { pgrep -f "$IC_AG_APP_RE" 2>/dev/null; }
_ic_ag_installed() { [[ -d $IC_AG_APP ]] || _ic_ag_pids >/dev/null; }
_ic_ag_ext_pid() { pgrep -f "$IC_AG_EXT\.systemextension" 2>/dev/null | head -1; }

# Overrides: NETFIX_CISCO_VPN_CLI / NETFIX_TAILSCALE_CLI, or 30-route's names
# NETFIX_CISCO_VPN / NETFIX_TAILSCALE. 30-route fills its names with the real
# install paths when unset, so only a value other than that default counts as
# an override (else a PATH shim for `vpn` would never be found).
_ic_cisco_cli() {
  local o=${NETFIX_CISCO_VPN_CLI:-}
  [[ -z $o && -n ${NETFIX_CISCO_VPN-} && $NETFIX_CISCO_VPN != /opt/cisco/secureclient/bin/vpn ]] && o=$NETFIX_CISCO_VPN
  if [[ -n $o ]]; then printf '%s' "$o"; return; fi
  command -v vpn 2>/dev/null && return
  [[ -x /opt/cisco/secureclient/bin/vpn ]] && printf '%s' /opt/cisco/secureclient/bin/vpn
}
# The macsys Tailscale CLI. Not looked up on PATH on purpose: Homebrew's
# `tailscale` talks to a different daemon (and on a case-insensitive disk a
# PATH lookup of "Tailscale" finds it).
_ic_ts_cli() {
  local o=${NETFIX_TAILSCALE_CLI:-${NETFIX_TAILSCALE:-}}
  if [[ -n $o ]]; then printf '%s' "$o"; return; fi
  [[ -x /Applications/Tailscale.app/Contents/MacOS/Tailscale ]] \
    && printf '%s' /Applications/Tailscale.app/Contents/MacOS/Tailscale
}
_ic_sfw() {
  if [[ -n ${NETFIX_SOCKETFILTERFW-} ]]; then printf '%s' "$NETFIX_SOCKETFILTERFW"; return; fi
  command -v socketfilterfw 2>/dev/null && return
  printf '%s' /usr/libexec/ApplicationFirewall/socketfilterfw
}

# Default route's interface (fact from 30-route if it ran).
_ic_default_iface() {
  local d; d=$(fact default_iface)
  [[ -n $d ]] || d=$(bg_timeout 5 netstat -rn -f inet 2>/dev/null | awk '$1 == "default" { print $4; exit }')
  printf '%s' "$d"
}

# NE configuration inventory, memoised per diagnose.
_ic_ne_inventory() {
  local inv
  if [[ -f $RUN_DIR/facts/ic_ne_inv ]]; then fact ic_ne_inv; return; fi
  inv=$(bg_timeout 5 python3 -I -c "$IC_NE_PY" "$IC_NE_PLIST" 2>/dev/null)
  fact_set ic_ne_inv "$inv"
  printf '%s' "$inv"
}

# _ic_ne_status NAME → "<state> <YYYY-MM-DD HH:MM:SS>" of the latest
# nesessionmanager "status changed to" for that configuration (12 h window).
_ic_ne_status() {
  log_since 43200 "process == \"nesessionmanager\" AND eventMessage CONTAINS \":$1:\" AND eventMessage CONTAINS \"]: status changed to\"" \
    | awk '/status changed to/ {
        s = $0; sub(/.*status changed to /, "", s); split(s, w, /[ ,]/); st = w[1]
        ts = $1 " " substr($2, 1, 8)
        why = ""; if (index(s, "last stop reason ")) { why = s; sub(/.*last stop reason /, "", why); gsub(/ /, "_", why) }
      } END { if (st != "") print st, ts, why }'
}

# Seconds since "YYYY-MM-DD HH:MM:SS" (BSD date).
_ic_age() { local t; t=$(date -j -f '%Y-%m-%d %H:%M:%S' "$1" +%s 2>/dev/null) || { echo 0; return; }; echo $(( $(date +%s) - t )); }

# _ic_tcp — can an app open a TCP connection to an internet IP (no DNS)?
# Memoised in fact ic_tcp (ok|fail).
_ic_tcp() {
  local v ip code
  v=$(fact ic_tcp)
  if [[ -n $v ]]; then [[ $v == ok ]]; return; fi
  for ip in "${IC_PROBE_IPS[@]}"; do
    code=$(bg_timeout 6 "${NF_CURL[@]}" -s -o /dev/null -m 4 --connect-timeout 3 -w '%{http_code}' "http://$ip/cdn-cgi/trace" 2>/dev/null)
    if [[ $code == [23]?? ]]; then fact_set ic_tcp ok; fact_set ic_tcp_ip "$ip"; return 0; fi
  done
  fact_set ic_tcp fail
  return 1
}

# _ic_inet_up — is the internet reachable by something other than TCP?
# ICMP OR raw DNS to 1.1.1.1/8.8.8.8 (40-internet's facts if it ran; else our
# own ping, then our own dig), so a network that blocks ping can't hide a wedge.
_ic_inet_up() {
  local v; v=$(fact ic_inet)
  if [[ -z $v ]]; then
    if [[ $(fact inet_icmp) == 1 || $(fact inet_raw_dns) == 1 ]]; then v=1
    elif [[ $(fact inet_icmp) == 0 && $(fact inet_raw_dns) == 0 ]]; then v=0
    elif bg_timeout 4 ping -c 1 -t 2 "${IC_PROBE_IPS[0]}" >/dev/null 2>&1; then v=1
    elif bg_timeout 5 dig @1.1.1.1 example.com A +short +time=2 +tries=1 2>/dev/null | grep -qE '^[0-9]+\.'; then v=1
    else v=0; fi
    fact_set ic_inet "$v"
  fi
  [[ $v == 1 ]]
}

# TCP to the internet is dead while ping or raw DNS to it works: the
# fingerprint of a filter/proxy inside this Mac swallowing connections.
_ic_tcp_only_broken() { ! _ic_tcp && _ic_inet_up; }

# _ic_wire — after a failed TCP probe, does our SYN ever leave this Mac?
# Prints out|none|unknown (memoised in fact ic_wire). tcpdump needs no sudo
# here (access_bpf group); if it can't start, the answer is "unknown" and no
# verdict may rest on it. Also records the time just before the test
# connection (fact ic_wire_t0) so flow logs can be tied to it.
_ic_wire() {
  local v ifc cap pid killer
  v=$(fact ic_wire)
  if [[ -n $v ]]; then printf '%s' "$v"; return; fi
  ifc=$(_ic_default_iface)
  cap=$RUN_DIR/ic_syn
  v=unknown
  if [[ -n $ifc ]]; then
    : > "$cap"
    tcpdump -i "$ifc" -n -l -c 1 \
      "tcp[tcpflags] & tcp-syn != 0 and tcp[tcpflags] & tcp-ack == 0 and dst host ${IC_PROBE_IPS[0]} and dst port 80" \
      > "$cap" 2>/dev/null &
    pid=$!
    # Hard cap (common.sh's bg_timeout pattern): whatever happens below,
    # tcpdump is gone after 8 s. The killer's sleep is a waited-on child so
    # killing the killer reaps it too.
    (
      s=''
      trap 'kill "$s" 2>/dev/null; exit 0' TERM
      sleep 8 & s=$!; wait "$s"
      kill -TERM "$pid" 2>/dev/null
      sleep 1 & s=$!; wait "$s"
      kill -KILL "$pid" 2>/dev/null   # nf:own-child (our tcpdump, not an app)
    ) >/dev/null 2>&1 &
    killer=$!
    sleep 0.8
    if kill -0 "$pid" 2>/dev/null || [[ -s $cap ]]; then
      fact_set ic_wire_t0 "$(_ic_now)"
      bg_timeout 5 "${NF_CURL[@]}" -s -o /dev/null -m 3 "http://${IC_PROBE_IPS[0]}/cdn-cgi/trace" >/dev/null 2>&1
      sleep 0.5
      if [[ -s $cap ]]; then v=out; else v=none; fi
    fi
    kill -TERM "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
    kill -TERM "$killer" 2>/dev/null; wait "$killer" 2>/dev/null
  fi
  fact_set ic_wire "$v"
  printf '%s' "$v"
}

# AdGuard "New flow" lines for OUR wire-test connection (logged since the
# timestamp taken just before it).
_ic_ag_probe_hits() {
  local t0; t0=$(fact ic_wire_t0)
  [[ -n $t0 ]] || { echo 0; return; }
  bg_timeout 10 log show --start "$t0" --style compact --predicate \
    "process == \"com.adguard.mac.adguard.network-extension\" AND eventMessage CONTAINS \"<-> ${IC_PROBE_IPS[0]}:80\"" \
    2>/dev/null | grep -c 'New flow'
}

# How many connections AdGuard's extension took in the last N seconds.
_ic_ag_flows() {
  log_since "$1" 'process == "com.adguard.mac.adguard.network-extension" AND eventMessage CONTAINS "New flow: NEFlow"' \
    | grep -c 'New flow'
}

_ic_ag_dns_proxy_on() {
  local v; v=$(bg_timeout 5 defaults read "$IC_AG_BUNDLE" DnsProxyEnabled 2>/dev/null)
  [[ ${v:-1} == 1 ]]
}

# AdGuard's active DNS upstream → "type<TAB>url" (empty if custom/unknown).
_ic_ag_upstream() {
  local id; id=$(bg_timeout 5 defaults read "$IC_AG_BUNDLE" DnsProxyActiveServerId 2>/dev/null)
  [[ $id =~ ^[0-9]+$ ]] || return 0
  fact_set ic_ag_upstream_id "$id"
  bg_timeout 5 python3 -I -c "$IC_PROV_PY" "$IC_AG_PROVIDERS" "$id" 2>/dev/null
}

# _ic_upstream_addrs HOST FAMILY → its addresses, looked up with raw DNS to
# 1.1.1.1 / 8.8.8.8 (dig to an explicit server bypasses AdGuard, so this
# doesn't depend on the upstream being probed). An IP literal is returned as is.
_ic_upstream_addrs() {
  local host=$1 fam=$2 rr=A s out
  if [[ $host =~ ^[0-9.]+$ ]]; then [[ $fam == 4 ]] && echo "$host"; return 0; fi
  if [[ $host == *:* ]]; then [[ $fam == 6 ]] && echo "$host"; return 0; fi
  [[ $fam == 6 ]] && rr=AAAA
  for s in 1.1.1.1 8.8.8.8; do
    out=$(bg_timeout 5 dig @"$s" "$host" "$rr" +short +time=2 +tries=1 2>/dev/null | grep -E '^[0-9a-fA-F:.]+$' | head -2)
    [[ -n $out ]] && { printf '%s\n' "$out"; return 0; }
  done
  return 0
}

# _ic_upstream_ok TYPE URL FAMILY → 0 if the upstream answers over IPv4/IPv6.
# DoH: a real query (wire format GET). DoT: TCP 853 reachable. Other types
# (DoQ, plain): can't probe cheaply → 2.
_ic_upstream_ok() {
  local type=$1 url=$2 fam=$3 host rest a code
  host=${url#*://}; host=${host%%/*}; rest=${url#*://"$host"}
  host=${host#[}; host=${host%]}
  case $type in
    doh)
      while read -r a; do
        [[ -n $a ]] || continue
        local ra=$a; [[ $a == *:* ]] && ra="[$a]"
        code=$(bg_timeout 5 "${NF_CURL[@]}" -s -o /dev/null -m 4 --connect-timeout 3 -w '%{http_code}' \
          -H 'accept: application/dns-message' --resolve "$host:443:$ra" \
          "https://$host${rest:-/dns-query}?dns=$IC_DOH_QUERY" 2>/dev/null)
        [[ $code == 200 ]] && return 0
      done < <(_ic_upstream_addrs "$host" "$fam")
      return 1 ;;
    dot)
      host=${host%%:*}
      while read -r a; do
        [[ -n $a ]] || continue
        bg_timeout 5 nc -z -G 3 "$a" 853 >/dev/null 2>&1 && return 0
      done < <(_ic_upstream_addrs "$host" "$fam")
      return 1 ;;
  esac
  return 2
}

# The physical interface (Wi-Fi/Ethernet), never a VPN utun.
_ic_phys_iface() {
  local i
  for i in "$(fact iface)" "$(fact wifi_dev)" "$(_ic_default_iface)" \
           "$(bg_timeout 5 route -n get 1.1.1.1 2>/dev/null | awk '/interface:/ { print $2 }')"; do
    [[ -n $i && $i != utun* && $i != ipsec* && $i != ppp* && $i != lo* ]] && { printf '%s' "$i"; return; }
  done
  printf '%s' en0
}

# Does this Mac have a usable (non-link-local) IPv4 address on its physical
# interface? (Facts from 20-dhcp first; a VPN's utun address doesn't count.)
_ic_has_ipv4() {
  local k ip; k=$(fact ipv4_kind); ip=$(fact ipv4)
  case $k in linklocal|none) return 1 ;; dhcp|manual) return 0 ;; esac
  [[ -n $ip && $ip != 169.254.* ]] && return 0
  ip=$(bg_timeout 5 ipconfig getifaddr "$(_ic_phys_iface)" 2>/dev/null)
  [[ -n $ip && $ip != 169.254.* ]]
}

# The "netfix turned AdGuard off" mark. It is stale (and removed) once
# AdGuard runs again — started by hand or at login — or after a reboot.
_ic_mark_valid() {
  [[ -f $IC_AG_OFF_MARK ]] || return 1
  local boot mt
  boot=$(bg_timeout 5 sysctl -n kern.boottime 2>/dev/null | awk -F'[ ,]+' '{ for (i = 1; i < NF; i++) if ($i == "sec") { print $(i + 2); exit } }')
  mt=$(stat -f %m "$IC_AG_OFF_MARK" 2>/dev/null)
  if [[ -n $(_ic_ag_pids) ]] || { [[ -n $boot && -n $mt ]] && (( mt < boot )); }; then
    rm -f "$IC_AG_OFF_MARK"
    return 1
  fi
  return 0
}

_ic_cisco_state() {
  local cli st; cli=$(_ic_cisco_cli)
  [[ -n $cli ]] || { echo absent; return; }
  st=$(bg_timeout 8 "$cli" -s state 2>/dev/null | awk -F'state: ' '/>> state:/ { s = $2 } END { print s }')
  st=${st%%[[:space:]]*}
  [[ -n $st ]] || st=unknown
  printf '%s' "${st,,}"
}

# Tailscale facts: backend, exit_in_use, exit_online, exit_name, tunnel (scutil).
_ic_ts_info() {
  local cli out; cli=$(_ic_ts_cli)
  if [[ -n $cli ]]; then
    out=$(bg_timeout 5 "$cli" status --json 2>/dev/null | bg_timeout 5 python3 -I -c "$IC_TS_PY" 2>/dev/null)
  fi
  [[ -n ${out-} ]] || out=$'unknown\t0\t\t'
  printf '%s' "$out"
}

_ic_ts_tunnel() {   # Connected|Disconnected|Connecting|… or empty if no Tailscale config
  bg_timeout 5 scutil --nc list 2>/dev/null | awk '/"Tailscale"/ { if (match($0, /\([A-Za-z]+\)/)) print substr($0, RSTART + 1, RLENGTH - 2); exit }'
}

# Is the default route going through a Tailscale utun (an exit node)?
_ic_default_via_tailscale() {
  local ifc; ifc=$(_ic_default_iface)
  [[ $ifc == utun* ]] || return 1
  bg_timeout 5 ifconfig "$ifc" 2>/dev/null | awk '$1 == "inet" && $2 ~ /^100\./ { f = 1 } END { exit !f }'
}

# Map an interface (en0) to its network service name ("Wi-Fi"); empty when
# the interface has no service of its own (a VPN's utun, etc.).
_ic_service_for_iface() {
  local want=$1 svc
  [[ -n $want ]] || return 0
  if [[ $want == "$(fact wifi_dev)" && -n $(fact wifi_svc) ]]; then fact wifi_svc; return; fi
  svc=$(bg_timeout 8 networksetup -listnetworkserviceorder 2>/dev/null | awk -v dev="$want" '
    /^\([0-9*]+\) / { sub(/^\([0-9*]+\) /, ""); name = $0 }
    /Device: / { d = $0; sub(/.*Device: /, "", d); sub(/\).*/, "", d); if (d == dev) { print name; exit } }')
  printf '%s' "$svc"
}

# Unknown (not Apple/Cisco/Tailscale/AdGuard) enabled network filters, one per line.
_ic_unknown_filters() {
  local k n a e t
  while IFS=$'\t' read -r k n a e t; do
    [[ -n $k && $e == 1 ]] || continue
    [[ $a == - ]] && a=''
    [[ -n $a && $a =~ $IC_KNOWN_APPS ]] && continue
    if [[ -n $a ]]; then printf '%s (%s, %s)\n' "$n" "$a" "$k"; else printf '%s (%s)\n' "$n" "$k"; fi
  done <<<"$(_ic_ne_inventory)"
  bg_timeout 8 systemextensionsctl list 2>/dev/null | awk -F'\t' -v known="$IC_KNOWN_TEAMS" '
    /^--- com.apple.system_extension.network_extension/ { ne = 1; next }
    /^--- / { ne = 0 }
    ne && /\[activated enabled\]/ && $3 !~ "^(" known ")$" { b = $4; sub(/ \(.*/, "", b); print $5 " (" b ", system extension)" }'
}

# ─── check 600: firewall + pf ────────────────────────────────────────────────
ic_check_firewall() {
  local sfw ba gs rules
  section "Firewall"
  sfw=$(_ic_sfw)
  ba=$(bg_timeout 4 "$sfw" --getblockall 2>/dev/null)
  gs=$(bg_timeout 4 "$sfw" --getglobalstate 2>/dev/null)
  if [[ $gs == *"State = 0"* || $gs == *disabled* ]]; then
    ok "macOS firewall is off"
    fact_set ic_blockall 0
  elif [[ $ba == *enabled* || $ba == *ENABLED* ]]; then
    warn "macOS firewall is set to \"Block all incoming connections\" (blocks AirDrop, screen sharing, local servers — not normal browsing)"
    fact_set ic_blockall 1
  else
    ok "macOS firewall is on, incoming connections allowed per app"
    fact_set ic_blockall 0
  fi

  # pf: live rules are only readable as root. A check never runs sudo on its
  # own: only when the driver says sudo is already unlocked
  # (NETFIX_SUDO_CACHED=1); otherwise look at /etc/pf.conf (660 uses it).
  if [[ ${NETFIX_SUDO_CACHED:-0} == 1 ]]; then
    if bg_timeout 4 sudo -n pfctl -s info 2>/dev/null | grep -q 'Status: Enabled'; then
      rules=$(bg_timeout 4 sudo -n pfctl -a '*' -sr 2>/dev/null | grep -E '^block' | grep -v 'com\.apple')
      if [[ -n $rules ]]; then
        if _ic_tcp_only_broken; then
          bad "pf (the packet filter) has blocking rules and connections out are failing"
          note "$(head -5 <<<"$rules")"
          fact_set ic_pf_rules "$rules"
          verdict PROXY_PF_BLOCK "the packet filter (pf) on this Mac has rules blocking traffic; connections to the internet fail while the internet answers ping/DNS — not the router or Wi-Fi"
          return 1
        fi
        warn "pf has blocking rules, but connections still work"
        note "$(head -5 <<<"$rules")"
      else
        ok "pf is on with only Apple's rules"
      fi
    else
      ok "pf (packet filter) is off"
    fi
  else
    local extra; extra=$(grep -vE '^[[:space:]]*(#|$)' "$IC_PF_CONF" 2>/dev/null | grep -vE 'com\.apple|cisco\.anyconnect|^set limit')
    if [[ -n $extra ]]; then
      warn "/etc/pf.conf has non-Apple rules (can't read live pf rules without admin rights)"
      note "$extra"
      grep -qE '^[[:space:]]*block' <<<"$extra" && fact_set ic_pf_conf_block "$(grep -E '^[[:space:]]*block' <<<"$extra")"
    else
      note "pf.conf has only Apple's and Cisco's anchors (live rules need admin rights to read)"
    fi
  fi
  return 0
}

# ─── check 610: system proxies / PAC ─────────────────────────────────────────
ic_check_sysproxy() {
  local px kinds='' broken='' en host port k url pac code
  section "System proxy"
  px=$(bg_timeout 4 scutil --proxy 2>/dev/null)
  _ic_px() { awk -v k="$1" '$1 == k { print $3; exit }' <<<"$px"; }
  for k in HTTP HTTPS SOCKS; do
    en=$(_ic_px "${k}Enable")
    [[ $en == 1 ]] || continue
    host=$(_ic_px "${k}Proxy"); port=$(_ic_px "${k}Port")
    kinds+="$k proxy $host:$port; "
    if [[ -z $host ]] || ! bg_timeout 4 nc -z -G 3 "$host" "${port:-80}" >/dev/null 2>&1; then
      broken+="$k proxy $host:${port:-?} doesn't answer; "
    fi
  done
  if [[ $(_ic_px ProxyAutoConfigEnable) == 1 ]]; then
    url=$(_ic_px ProxyAutoConfigURLString)
    kinds+="auto-config (PAC) $url; "
    case $url in
      file://*) pac=${url#file://}; [[ -r $pac ]] || broken+="PAC file $pac is missing; " ;;
      http*://*)
        code=$(bg_timeout 6 "${NF_CURL[@]}" -s -o /dev/null -m 5 -w '%{http_code}' "$url" 2>/dev/null)
        [[ $code == 2?? ]] || broken+="PAC file $url can't be fetched (HTTP ${code:-none}); " ;;
      *) broken+="PAC URL is empty or odd ($url); " ;;
    esac
  fi
  [[ $(_ic_px ProxyAutoDiscoveryEnable) == 1 ]] && note "proxy auto-discovery (WPAD) is on"
  unset -f _ic_px
  fact_set sys_proxy "${kinds%; }"
  if [[ -z $kinds ]]; then
    ok "no system proxy is set"
    return 0
  fi
  if [[ -n $broken ]]; then
    bad "system proxy set: ${broken%; }"
    fact_set ic_proxy_broken "${broken%; }"
    verdict PROXY_SYSTEM_PROXY "a system proxy is configured (${kinds%; }) but ${broken%; } — Safari, Mail and most apps send everything through it, so they fail while the network itself is fine"
    return 1
  fi
  warn "system proxy in use and reachable: ${kinds%; }"
  return 0
}

# ─── check 620: AdGuard ──────────────────────────────────────────────────────
ic_check_adguard() {
  local pids st ts age ne flows wire hits why ipv4=0
  section "AdGuard"
  if ! _ic_ag_installed; then
    ok "AdGuard is not installed"
    fact_set adguard absent; fact_set adguard_ne absent
    return 0
  fi
  pids=$(_ic_ag_pids)
  if [[ -n $pids ]]; then fact_set adguard running; else fact_set adguard stopped; fi

  local d t stop
  read -r st d t stop < <(_ic_ne_status AdGuard)
  ts=${d:+$d $t}
  ne=${st:-unknown}
  [[ -n ${stop-} ]] && fact_set ic_ag_stop_reason "${stop//_/ }"
  # The app gone but the session still "connected" means the extension is
  # running on its own; nesessionmanager normally tears it down on quit.
  fact_set adguard_ne "$ne"
  age=0; [[ -n ${ts-} ]] && age=$(_ic_age "$ts")

  if [[ -z $pids ]]; then
    if _ic_mark_valid; then
      warn "AdGuard is off (turned off by netfix $(cat "$IC_AG_OFF_MARK" 2>/dev/null)); turn it back on with: netfix --adguard-on"
    else
      warn "AdGuard is installed but not running (no ad blocking); start it with: netfix --adguard-on"
    fi
    if [[ $ne == connected || $ne == reasserting ]] && [[ -n $(_ic_ag_ext_pid) ]] && _ic_tcp_only_broken; then
      wire=$(_ic_wire)
      if [[ $wire == none ]]; then
        bad "AdGuard's network extension still claims connections with the app gone, and nothing leaves this Mac"
        verdict PROXY_ADGUARD_WEDGED "AdGuard's network extension is still diverting every connection although the AdGuard app is not running, and none leave this Mac — the Wi-Fi, router and internet are fine (they answer ping/DNS)"
        return 1
      fi
      _ic_wire_inconclusive "$wire"
    fi
    return 0
  fi
  _ic_mark_valid >/dev/null   # running again: drop a stale "netfix turned it off" mark

  case $ne in
    connected)    ok "AdGuard is running and its traffic filter is connected (since ${ts#* })" ;;
    reasserting)  warn "AdGuard's traffic filter is re-connecting (reasserting) since ${ts#* } (${age}s)" ;;
    disconnected|invalid)
      warn "AdGuard is running but its protection is off (filter $ne since ${ts#* }${stop:+, reason: ${stop//_/ }}) — it is not in the network path"
      return 0 ;;
    unknown)      note "AdGuard's filter state isn't in the last 12 h of logs; assuming it's on" ;;
    *)            warn "AdGuard's traffic filter is '$ne' since ${ts#* } (${age}s)" ;;
  esac

  if _ic_tcp; then
    ok "a test connection to ${IC_PROBE_IPS[0]} through AdGuard works"
  elif ! _ic_inet_up; then
    note "TCP, ping and raw DNS to the internet all fail — that's below AdGuard (internet/route), not AdGuard"
    return 0
  else
    bad "a test connection to ${IC_PROBE_IPS[0]} fails while ping/raw DNS to the internet work; watching whether it leaves this Mac…"
    wire=$(_ic_wire)
    case $wire in
      out)
        ok "but the test connection did leave this Mac — AdGuard passed it on; the network didn't answer"
        return 0 ;;
      none) bad "the test connection never left this Mac (nothing on the wire)" ;;
      *)    _ic_wire_inconclusive "$wire"; return 0 ;;
    esac
    hits=$(_ic_ag_probe_hits)
    if (( hits > 0 )); then
      bad "AdGuard took the test connection (logged it) but never opened it to the internet"
      why="AdGuard's proxy is wedged: it accepts every app connection but never opens it to the internet (it logged our test connection, nothing left the Mac). Wi-Fi, the router and the internet are fine — they answer ping/DNS"
    else
      why="AdGuard's proxy is wedged: app connections disappear into it and none leave this Mac, while the internet answers ping/DNS. Wi-Fi, the router and the internet are fine"
    fi
    [[ $ne == reasserting ]] && (( age > 30 )) && why+="; its filter has been stuck re-connecting for ${age}s"
    verdict PROXY_ADGUARD_WEDGED "$why"
    return 1
  fi

  flows=$(_ic_ag_flows 90)
  fact_set ic_ag_flows "$flows"
  if (( flows > 0 )); then
    ok "AdGuard is handling connections ($flows new in the last 90 s)"
  else
    warn "AdGuard logged no new connections in 90 s (it may not be in the path)"
  fi

  # DNS: AdGuard answers every system lookup from its own upstream (read
  # from its prefs). 50-dns already passed when we get here, so a probe miss
  # is normally only a warning. (When lookups fail, 50-dns stops diagnosis
  # with DNS_LOCAL_PATH / DNS_ALL_BLOCKED first; ic_fix_upstream_diagnose on
  # those ladders runs this same probe. The verdict below stays for callers
  # that publish sys_dns=0 without a verdict of their own.)
  if _ic_ag_dns_proxy_on; then
    local up type url host v4=1 v6=1 r sysdns hint=''
    up=$(_ic_ag_upstream)
    IFS=$'\t' read -r type url <<<"$up"
    sysdns=$(fact sys_dns)
    if [[ -z $url ]]; then
      note "AdGuard uses a custom DNS upstream (server id $(fact ic_ag_upstream_id)); not probed"
      return 0
    fi
    host=${url#*://}; host=${host%%/*}
    fact_set ic_ag_upstream "$url"
    _ic_has_ipv4 && ipv4=1
    if (( ipv4 )); then _ic_upstream_ok "$type" "$url" 4; v4=$?; fi
    if (( v4 == 2 )); then note "AdGuard's DNS upstream is $url ($type) — can't probe that kind cheaply"; return 0; fi
    if (( v4 != 0 )); then _ic_upstream_ok "$type" "$url" 6; v6=$?; fi
    if (( ipv4 && v4 == 0 )); then
      ok "AdGuard's DNS upstream ($host, $type) answers"
      return 0
    fi
    r=''
    if (( v6 == 0 )); then
      if (( ipv4 )); then warn "AdGuard's DNS upstream ($host) answers only over IPv6"; return 0; fi
      r="this network gives no IPv4 address and AdGuard's DNS upstream ($host) answers only over IPv6"
      hint=" — AdGuard isn't reaching it; a fresh AdGuard start usually picks IPv6 up"
    elif (( ! ipv4 )); then
      r="this network gives no IPv4 address and AdGuard's DNS upstream ($host) is unreachable over IPv6"
    else
      r="AdGuard's DNS upstream ($host, $type) is unreachable from this network — the network may block encrypted DNS"
    fi
    if [[ $sysdns == 0 ]]; then
      bad "AdGuard's DNS upstream isn't answering and the Mac's name lookups fail"
      verdict PROXY_ADGUARD_UPSTREAM "$r, so every name lookup on this Mac (all of which go through AdGuard) fails, although connections by address work$hint"
      return 1
    fi
    warn "${r^}, but the Mac's name lookups still work (AdGuard may be using a fallback)"
  fi
  return 0
}

# A TCP failure we can't pin on a filter because tcpdump couldn't watch the
# wire: say so and leave the verdict to the HTTPS check (700).
_ic_wire_inconclusive() {
  [[ -n $(fact ic_wire_warned) ]] && return 0
  fact_set ic_wire_warned 1
  note "wire test result: ${1:-unknown}"
  warn "couldn't watch the wire (tcpdump couldn't capture), so netfix can't tell whether a filter on this Mac swallowed the connection — leaving it to the HTTPS check"
}

# ─── check 630: Cisco Secure Client ──────────────────────────────────────────
ic_check_cisco() {
  local st filt=0 dnsp=0 wire
  section "Cisco Secure Client"
  st=$(_ic_cisco_state)
  if [[ $st == absent ]]; then
    ok "Cisco Secure Client is not installed"
    fact_set cisco_vpn absent
    return 0
  fi
  grep -qE $'^ContentFilter\tCisco[^\t]*\t[^\t]*\t1' <<<"$(_ic_ne_inventory)" && filt=1
  grep -qE $'^DNSProxy\tCisco[^\t]*\t[^\t]*\t1' <<<"$(_ic_ne_inventory)" && dnsp=1
  fact_set ic_cisco_filter "$filt"
  case $st in
    connected)               fact_set cisco_vpn connected; ok "UCLA VPN is connected" ;;
    disconnected)            fact_set cisco_vpn disconnected; ok "UCLA VPN is not connected" ;;
    reconnecting|connecting) fact_set cisco_vpn "$st"; warn "UCLA VPN is $st" ;;
    *)                       fact_set cisco_vpn "$st"; note "UCLA VPN state: $st (the vpn tool didn't answer cleanly)" ;;
  esac
  (( filt )) && note "Cisco's socket filter is loaded (it sees every connection, VPN or not)"
  (( dnsp )) && note "Cisco's DNS proxy is enabled"

  if _ic_tcp_only_broken; then
    case $st in
      connected|reconnecting|connecting)
        # All traffic is going into the VPN tunnel; it not coming back is
        # the VPN's fault whatever the wire shows.
        bad "connections fail while the UCLA VPN is $st"
        verdict PROXY_CISCO_VPN "the UCLA VPN (Cisco Secure Client) is $st but nothing gets through it — connections fail while the internet answers ping/DNS; disconnecting the VPN restores normal internet"
        return 1 ;;
    esac
    if (( filt )); then
      wire=$(_ic_wire)
      if [[ $wire == none ]]; then
        bad "connections never leave this Mac, and Cisco's socket filter is the filter left in the path"
        verdict PROXY_CISCO_VPN "connections are swallowed inside this Mac (nothing leaves it, the internet answers ping/DNS), the VPN is off, and Cisco Secure Client's socket filter — loaded even with the VPN off — is the remaining filter in the path"
        return 1
      fi
      [[ $wire == out ]] || _ic_wire_inconclusive "$wire"
    fi
  fi
  return 0
}

# ─── check 640: Tailscale ────────────────────────────────────────────────────
ic_check_tailscale() {
  local tun info backend exit_in exit_on exit_name via=0 dns
  section "Tailscale"
  tun=$(_ic_ts_tunnel)
  if [[ -z $tun && -z $(_ic_ts_cli) ]]; then
    ok "Tailscale is not installed"
    fact_set tailscale_exit ''
    return 0
  fi
  info=$(_ic_ts_info)
  IFS=$'\t' read -r backend exit_in exit_on exit_name <<<"$info"
  _ic_default_via_tailscale && via=1
  [[ $(_ic_default_iface) == utun* ]] && fact_set vpn_default 1
  ok "Tailscale tunnel: ${tun:-none}; Tailscale itself: ${backend:-unknown}"

  if [[ $exit_in == 1 || $via == 1 ]]; then
    fact_set tailscale_exit "${exit_name:-unknown}"
    if ! _ic_tcp; then
      bad "all traffic goes through Tailscale exit node '${exit_name:-?}', and it isn't passing traffic${exit_on:+ (Tailscale says online: $exit_on)}"
      verdict PROXY_TAILSCALE_EXIT "all internet traffic is routed through the Tailscale exit node '${exit_name:-?}', which isn't reachable or isn't forwarding — the Wi-Fi and router are fine; stop using the exit node"
      return 1
    fi
    if [[ $exit_on == 0 ]]; then
      warn "Tailscale says exit node '${exit_name:-?}' is offline, but traffic through it works (stale status)"
    else
      warn "all traffic goes through Tailscale exit node '${exit_name:-?}' (working)"
    fi
  else
    fact_set tailscale_exit ''
    ok "no Tailscale exit node in use"
  fi

  dns=$(bg_timeout 5 scutil --dns 2>/dev/null | grep -c 'nameserver\[[0-9]*\] : 100\.100\.100\.100')
  if (( dns > 0 )); then
    if [[ $backend == Running ]]; then
      note "Tailscale MagicDNS (100.100.100.100) is one of the Mac's resolvers"
    else
      warn "Tailscale's DNS server (100.100.100.100) is still set although Tailscale is '$backend' — lookups sent there will fail"
    fi
  fi
  return 0
}

# ─── check 650: iCloud Private Relay ─────────────────────────────────────────
ic_check_relay() {
  local lines n mins conns last age svc netst netname
  section "iCloud Private Relay"
  # Connection failures to the relay itself ("failed resolver" lines are the
  # DNS layer's business; "No network route" just means offline).
  lines=$(log_since 600 '(process == "networkserviceproxy" OR process == "mDNSResponder") AND (eventMessage CONTAINS "mask.icloud.com" OR eventMessage CONTAINS "mask-h2.icloud.com" OR eventMessage CONTAINS "mask-api.icloud.com") AND (eventMessage CONTAINS[c] "fail" OR eventMessage CONTAINS[c] "timed out" OR eventMessage CONTAINS[c] "refused" OR eventMessage CONTAINS[c] "unreachable") AND NOT eventMessage CONTAINS "No network route" AND NOT eventMessage CONTAINS "failed resolver"')
  n=0; [[ -n $lines ]] && n=$(grep -c . <<<"$lines")
  if (( n == 0 )); then
    ok "no Private Relay errors in the last 10 min"
    return 0
  fi
  # A burst is not a pattern: count distinct minutes and connection ids.
  mins=$(awk '{ print substr($2, 1, 5) }' <<<"$lines" | sort -u | grep -c .)
  conns=$(grep -oE '\[C[0-9]+(\.[0-9]+)*' <<<"$lines" | sort -u | grep -c .)
  last=$(tail -1 <<<"$lines" | awk '{ print $1 " " substr($2, 1, 8) }')
  age=$(_ic_age "$last")
  fact_set ic_relay_errors "$n"
  IFS=$'\t' read -r svc netst netname < <(bg_timeout 5 python3 -I -c "$IC_NSP_PY" "$IC_NSP_PLIST" 2>/dev/null)
  if (( n >= 5 && mins >= 3 && age < 180 )) && [[ $netst == 1 ]]; then
    bad "Private Relay connections keep failing ($n errors over $mins different minutes, $conns connections; latest ${age}s ago) and it is on for '${netname:-this network}'"
    note "$(tail -3 <<<"$lines" | cut -c1-200)"
    verdict PROXY_PRIVATE_RELAY "iCloud Private Relay is on for this network but can't reach Apple's relay servers, so Safari and other relayed traffic stall while other apps work — turn Private Relay off for this network"
    return 1
  fi
  # One minute's burst is routine; only errors spread over time merit a warning.
  if (( mins >= 2 )); then
    warn "some Private Relay errors ($n over $mins minute(s), latest ${age}s ago; relay status for '${netname:-this network}': ${netst:-unknown}) — not enough to blame it"
  else
    ok "Private Relay: a brief blip ($n error(s) within one minute) — normal"
  fi
  return 0
}

# ─── check 660: other filters + final attribution ────────────────────────────
ic_check_filters() {
  local unknown wire
  section "Other network filters"
  unknown=$(_ic_unknown_filters | sort -u)
  if [[ -n $unknown ]]; then
    warn "other network filters/VPNs are active: $(paste -sd ';' - <<<"$unknown" | sed 's/;/; /g')"
    fact_set ic_unknown_filters "$unknown"
  else
    ok "no network filters besides AdGuard, Cisco and Tailscale"
  fi
  # Nobody above claimed a TCP failure: say what we can.
  if _ic_tcp_only_broken; then
    wire=$(_ic_wire)
    case $wire in
      out)
        warn "test connections leave this Mac but get no answer — the network is blocking them, not a filter on this Mac"
        return 0 ;;
      none) ;;
      *) _ic_wire_inconclusive "$wire"; return 0 ;;
    esac
    # wire=none: positive evidence that something on this Mac ate the SYN.
    if [[ -n $unknown ]]; then
      bad "connections are swallowed inside this Mac; an unrecognised network filter is active"
      verdict PROXY_UNKNOWN_FILTER "connections to the internet die inside this Mac (the internet answers ping/DNS, nothing leaves on the wire) and an unrecognised network filter is active: $(head -1 <<<"$unknown")"
      return 1
    fi
    if [[ -n $(fact ic_pf_conf_block) ]]; then
      bad "connections are swallowed inside this Mac and /etc/pf.conf has blocking rules"
      fact_set ic_pf_rules "$(fact ic_pf_conf_block)"
      verdict PROXY_PF_BLOCK "connections to the internet die inside this Mac (nothing leaves on the wire) and /etc/pf.conf loads blocking rules — not the router or Wi-Fi"
      return 1
    fi
    if [[ $(fact ic_blockall) == 1 ]]; then
      bad "connections fail and the firewall's \"Block all incoming connections\" is on"
      verdict PROXY_FIREWALL_BLOCKALL "connections to the internet die inside this Mac while the internet answers ping/DNS, and the macOS firewall is set to block all incoming connections (which also blocks replies some apps need) — nothing else on this Mac explains it"
      return 1
    fi
    bad "connections are swallowed inside this Mac, but no known filter explains it"
    verdict PROXY_UNKNOWN_FILTER "connections to the internet die inside this Mac (the internet answers ping/DNS, nothing leaves on the wire) yet no filter or proxy explains it — likely a stuck network extension or a macOS network bug"
    return 1
  fi
  return 0
}

register_check 600 firewall   ic_check_firewall  "macOS firewall block-all and pf rules"
register_check 610 sysproxy   ic_check_sysproxy  "system HTTP/HTTPS/SOCKS proxy or PAC file set but unreachable"
register_check 620 adguard    ic_check_adguard   "AdGuard proxy passes connections; its DNS upstream answers"
register_check 630 cisco      ic_check_cisco     "Cisco Secure Client VPN / socket filter isn't swallowing traffic"
register_check 640 tailscale  ic_check_tailscale "Tailscale exit node / DNS"
register_check 650 relay      ic_check_relay     "iCloud Private Relay isn't failing"
register_check 660 filters    ic_check_filters   "no other network filter is swallowing connections"

# ═════════════════════════════════ fixes ═════════════════════════════════════

# AdGuard's filter session counts as connected when nesessionmanager logged
# a fresh "connected" since T0, or (no fresh line) its latest status is
# connected while the app runs.
_ic_ag_is_connected_since() {
  bg_timeout 10 log show --start "$1" --style compact --predicate \
    'process == "nesessionmanager" AND eventMessage CONTAINS ":AdGuard:" AND eventMessage CONTAINS "]: status changed to connected"' \
    2>/dev/null | grep -q 'status changed to connected' && return 0
  [[ -n $(_ic_ag_pids) ]] && [[ $(_ic_ne_status AdGuard | awk '{ print $1 }') == connected ]]
}

# Wait (wall clock, at most SECS) for AdGuard's filter to be connected.
_ic_ag_wait_connected() {
  local t0=$1 end=$(( SECONDS + ${2:-60} ))
  while (( SECONDS < end )); do
    _ic_ag_is_connected_since "$t0" && return 0
    sleep 3
  done
  return 1
}

# Is AdGuard's filter session (and its configuration) on? Used to skip the
# restart when protection is deliberately off: nothing to restart then.
_ic_ag_session_on() {
  local ne; ne=$(fact adguard_ne)
  [[ -n $ne ]] || ne=$(_ic_ne_status AdGuard | awk '{ print $1 }')
  grep -qE $'^VPN\tAdGuard\t[^\t]*\t0' <<<"$(_ic_ne_inventory)" && return 1   # config disabled
  case ${ne:-unknown} in connected|reasserting|connecting|unknown) return 0 ;; esac
  return 1
}

# SIGTERM the AdGuard app (never -9) and wait up to 30 s for it to go.
# 0 = gone (or dry-run), 1 = still running after 30 s.
_ic_ag_quit() {
  local pids p end
  pids=$(_ic_ag_pids)
  [[ -n $pids ]] || return 0
  for p in $pids; do change "quit AdGuard (SIGTERM)" kill -TERM "$p"; done
  (( NETFIX_DRYRUN )) && return 0
  end=$(( SECONDS + 30 ))
  while (( SECONDS < end )); do _ic_ag_pids >/dev/null || return 0; sleep 0.5; done
  return 1
}

# Flush DNS only when the driver found admin rights already unlocked
# (NETFIX_SUDO_CACHED=1): never prompts, and skipped otherwise.
_ic_flush_dns_if_authorised() {
  [[ ${NETFIX_SUDO_CACHED:-0} == 1 ]] || return 0
  change "flush the DNS cache" sudo -n dscacheutil -flushcache || return 0
  change "restart the DNS resolver cache" sudo -n killall -HUP mDNSResponder
  return 0
}

# Start AdGuard and make sure it is running. 0 = running (or dry-run).
# On failure it says so loudly, because AdGuard would otherwise stay off.
_ic_ag_start() {
  local end
  change "start AdGuard (in the background)" open -g -b "$IC_AG_BUNDLE"
  (( NETFIX_DRYRUN )) && return 0
  end=$(( SECONDS + 15 ))
  while (( SECONDS < end )); do [[ -n $(_ic_ag_pids) ]] && return 0; sleep 1; done
  bad "AdGuard did NOT start again — there is no ad blocking right now"
  tell "AdGuard is NOT running. Start it: open /Applications/Adguard.app (or run: netfix --adguard-on)."
  return 1
}

_ic_mark_off() { mkdir -p "$IC_STATE_DIR" && _ic_now > "$IC_AG_OFF_MARK"; }

# Core restart: quit (SIGTERM, ≤30 s) → flush DNS if already authorised →
# start → wait ≤60 s for the filter. Once SIGTERM has gone out, every path
# tries to start AdGuard again. 0 = restarted, 3 = needs Mack.
_ic_ag_restart() {
  local t0; t0=$(_ic_now)
  info "  restarting AdGuard…"
  if ! _ic_ag_quit; then
    bad "AdGuard didn't finish quitting within 30 s (it is still running)"
    tell "AdGuard didn't quit. Quit it from its menu (AdGuard → Quit AdGuard), then run: netfix --adguard-on"
    return 3
  fi
  _ic_flush_dns_if_authorised
  _ic_ag_start || return 3
  (( NETFIX_DRYRUN )) && { note "dry-run: would wait up to 60 s for AdGuard's filter to reconnect"; return 0; }
  rm -f "$IC_AG_OFF_MARK"
  # AdGuard re-enables protection ~30-40 s after launch (it updates filters first).
  info "  waiting for AdGuard to turn protection back on (up to 60 s)…"
  if _ic_ag_wait_connected "$t0" 60; then
    ok "AdGuard protection is back on"
  else
    warn "AdGuard is running, but its protection hasn't reconnected yet — check its window"
  fi
  # Quick re-probe only when there is an address to probe from; renewing
  # DHCP etc. is the lower modules' job, and the driver re-diagnoses anyway.
  rm -f "$RUN_DIR/facts/ic_tcp" "$RUN_DIR/facts/ic_wire" "$RUN_DIR/facts/ic_wire_t0"
  if _ic_has_ipv4; then
    if _ic_tcp; then ok "connections go through again"; else bad "connections still fail"; fi
  fi
  return 0
}

# fix: restart AdGuard (cheap, safe — v1's fix, ported). Skipped when
# AdGuard's filter is off (nothing of AdGuard's is in the path then).
ic_fix_adguard_restart() {
  _ic_ag_installed || return 1
  if [[ -z $(_ic_ag_pids) ]]; then
    # Not running: only relevant if its extension is still claiming flows
    # (and Mack didn't turn it off on purpose).
    _ic_mark_valid && return 1
    [[ -n $(_ic_ag_ext_pid) ]] || return 1
  fi
  _ic_ag_session_on || { note "AdGuard's filter is off — not in the path, nothing to restart"; return 1; }
  _ic_ag_restart
}

# fix: turn AdGuard off for now (confirm). Tests whether AdGuard is the cause.
ic_fix_adguard_off() {
  _ic_ag_installed || return 1
  [[ -n $(_ic_ag_pids) ]] || return 1
  if ! confirm "Turn AdGuard off for now (quits it; ad blocking stops until you turn it back on)?"; then
    tell "To test whether AdGuard is the cause: run 'netfix --adguard-off', check the internet, then 'netfix --adguard-on'."
    return 3
  fi
  if ! _ic_ag_quit; then
    bad "AdGuard didn't finish quitting within 30 s (it is still running)"
    tell "Quit AdGuard from its menu (AdGuard → Quit AdGuard); turn it back on later with: netfix --adguard-on"
    return 3
  fi
  # AdGuard has already quit; a failed mark only means the next run won't
  # know netfix did it, so it is not a reason to report "not applicable".
  change "remember that netfix turned AdGuard off" _ic_mark_off \
    || { (( NETFIX_DRYRUN )) || note "couldn't record that netfix turned AdGuard off"; }
  _ic_flush_dns_if_authorised
  (( NETFIX_DRYRUN )) || tell "AdGuard is OFF (no ad blocking). Turn it back on with: netfix --adguard-on (or open AdGuard from Applications). It also starts again at your next login."
  return 0
}

# fix: restart AdGuard's network extension (confirm + admin). The extension
# is a launchd job (NetworkExtension.com.adguard…); `launchctl kickstart -k`
# is launchd's own SIGTERM-and-relaunch, so it is preferred over pkill; the
# pkill -TERM fallback relies on launchd/nesessionmanager relaunching it on
# demand when AdGuard reconnects. AdGuard is started again on every path.
ic_fix_adguard_ext_restart() {
  local label t0 quit_ok=1
  _ic_ag_installed || return 1
  [[ -n $(_ic_ag_ext_pid) ]] || return 1
  confirm "Restart AdGuard's network extension (needs your admin password / Touch ID)?" || {
    tell "If AdGuard stays wedged: quit AdGuard, then reboot (its network extension only restarts with admin rights or a reboot)."
    return 3
  }
  need_sudo "restart AdGuard's network extension" || {
    tell "If AdGuard stays wedged: quit AdGuard, then reboot (its network extension only restarts with admin rights or a reboot)."
    return 3
  }
  t0=$(_ic_now)
  _ic_ag_quit || quit_ok=0
  label=$(bg_timeout 10 launchctl print system 2>/dev/null | awk -v ext="NetworkExtension.$IC_AG_EXT." 'index($NF, ext) == 1 { print $NF; exit }')
  if [[ -n $label ]]; then
    change "restart AdGuard's network extension (launchd $label)" sudo launchctl kickstart -k "system/$label" \
      || change "stop AdGuard's network extension (SIGTERM; launchd starts it again)" sudo pkill -TERM -f "$IC_AG_EXT"
  else
    change "stop AdGuard's network extension (SIGTERM; launchd starts it again)" sudo pkill -TERM -f "$IC_AG_EXT"
  fi
  (( NETFIX_DRYRUN )) || sleep 2
  if (( ! quit_ok )) && [[ -n $(_ic_ag_pids) ]]; then
    warn "AdGuard's app didn't quit first; it is still running and will reconnect to the restarted extension"
  else
    _ic_ag_start || return 3
  fi
  (( NETFIX_DRYRUN )) && return 0
  rm -f "$IC_AG_OFF_MARK"
  info "  waiting for AdGuard to reconnect (up to 60 s)…"
  if _ic_ag_wait_connected "$t0" 60; then ok "AdGuard protection is back on"
  else warn "AdGuard's protection hasn't reconnected yet"; fi
  return 0
}

# _ic_ne_active — bundle ids of the activated, enabled network extensions.
_ic_ne_active() {
  bg_timeout 10 systemextensionsctl list 2>/dev/null | awk -F'\t' '
    /^--- / { ne = index($0, "network_extension") > 0; next }
    ne && /\[activated enabled\]/ { split($4, b, " "); if (b[1] != "") print b[1] }'
}
# _ic_ne_procs — "PID BUNDLE" for each running network-extension provider:
# a process whose argv0 is the provider binary itself,
# /Library/SystemExtensions/<UUID>/<BUNDLE>.systemextension/Contents/MacOS/…
# (not `less`, `codesign` or `log stream` with that path as an argument).
_ic_ne_procs() {
  local act; act=$(_ic_ne_active | tr '\n' ' ')   # BSD awk -v rejects newlines
  [[ -n ${act// /} ]] || return 0
  pgrep -lf '/Library/SystemExtensions/.*\.systemextension/' 2>/dev/null | awk -v act="$act" '
    BEGIN { n = split(act, a, " "); for (i = 1; i <= n; i++) ok[a[i]] = 1 }
    $1 ~ /^[0-9]+$/ && $2 ~ /^\/Library\/SystemExtensions\/[^\/]+\/[^\/]+\.systemextension\/Contents\/MacOS\// {
      b = $2; sub(/^\/Library\/SystemExtensions\/[^\/]+\//, "", b); sub(/\.systemextension\/.*/, "", b)
      if ((b in ok) && !(b in seen)) { seen[b] = 1; print $1, b }
    }'
}
_ic_ne_pid_of() { _ic_ne_procs | awk -v b="$1" '$2 == b { print $1; exit }'; }
_ic_ne_all_back() {   # "BUNDLE:OLDPID …" — each one runs again with a new pid
  local e p
  for e in "$@"; do p=$(_ic_ne_pid_of "${e%%:*}"); [[ -n $p && $p != "${e##*:}" ]] || return 1; done
}
# _ic_ne_labels — "BUNDLE LABEL" for each active network extension that has a
# launchd job; the label carries the version
# (NetworkExtension.<bundle>.<version>…), so it is looked up, never built.
_ic_ne_labels() {
  local act; act=$(_ic_ne_active | tr '\n' ' ')
  [[ -n ${act// /} ]] || return 0
  # A running job (numeric pid in the first column) beats a loaded-but-idle
  # one, e.g. an older version's job left behind by an update.
  bg_timeout 10 launchctl print system 2>/dev/null | awk -v act="$act" '
    BEGIN { n = split(act, a, " ") }
    {
      for (i = 1; i <= n; i++) {
        if (index($NF, "NetworkExtension." a[i] ".") != 1) continue
        run = ($1 ~ /^[0-9]+$/)
        if (!(a[i] in lab) || (run && !isrun[a[i]])) { lab[a[i]] = $NF; isrun[a[i]] = run }
      }
    }
    END { for (i = 1; i <= n; i++) if (a[i] in lab) print a[i], lab[a[i]] }'
}
IC_NE_WAIT=${NETFIX_NE_WAIT:-20}

# fix: reset the network extensions (MAC_*, DHCP_REPLIES_DROPPED). Restart
# each running provider (AdGuard's filter, Cisco's socket filter, Tailscale's
# tunnel…) through launchd: `launchctl kickstart -k`, which the providers
# obey (live test, 10 Dec 2026: SIGTERM by pid was ignored by all three, and
# kickstart gave every one a new process within 15 s). The kernel drops the
# flow-divert and content-filter state it held for the old process. The apps
# themselves are left alone. Proof is a NEW pid for every one of them.
ic_fix_ne_reset() {
  local labels b l t0 e p kicked=0 jobs=() names=() olds=() missing=() back=()
  labels=$(_ic_ne_labels)
  while read -r b l; do
    [[ -n $l && -n $(_ic_ne_pid_of "$b") ]] || continue
    jobs+=("$b $l"); names+=("$b")
  done <<<"$labels"
  (( ${#jobs[@]} )) || { note "no running network extension with a launchd job"; return 1; }
  info "  Running network extensions: ${names[*]}"
  info "  Restarting them through launchd gives each a fresh process and drops the filter state the kernel keeps"
  info "  for every connection. Connections through them reset; a VPN (Tailscale, Cisco) reconnects by itself."
  confirm "Restart the network extensions (${#jobs[@]}: ${names[*]}; admin)?" || return 1
  need_sudo "restart the network extensions" || return 1
  # Their pids now, after the prompts (answering them can take a while).
  for e in "${jobs[@]}"; do olds+=("${e%% *}:$(_ic_ne_pid_of "${e%% *}")"); done
  t0=$(_ic_now)
  for e in "${jobs[@]}"; do
    change "restart ${e%% *} (launchd ${e#* })" sudo launchctl kickstart -k "system/${e#* }" && kicked=$(( kicked + 1 ))
  done
  (( NETFIX_DRYRUN )) && return 0
  if (( ! kicked )); then bad "launchd refused to restart the network extensions"; return 1; fi
  info "  ${_D}… waiting for each to run as a new process (up to $IC_NE_WAIT s)${_N}"
  wait_until "$IC_NE_WAIT" _ic_ne_all_back "${olds[@]}"
  for e in "${olds[@]}"; do
    p=$(_ic_ne_pid_of "${e%%:*}")
    if [[ -n $p && $p != "${e##*:}" ]]; then back+=("${e%%:*}"); else missing+=("${e%%:*}${p:+ (still pid $p)}"); fi
  done
  if (( ${#missing[@]} )); then
    bad "not restarted after $IC_NE_WAIT s: ${missing[*]}${back[*]:+ (restarted: ${back[*]})}"
    tell "These network extensions did not restart: ${missing[*]}. Quit and reopen their apps (AdGuard, Tailscale, Cisco Secure Client), then run netfix again."
    return 3
  fi
  ok "every network extension runs as a new process: ${back[*]}"
  # AdGuard's app has to reconnect its filter to the new extension.
  if [[ " ${back[*]} " == *" $IC_AG_EXT "* && -n $(_ic_ag_pids) ]]; then
    if _ic_ag_wait_connected "$t0" 60; then ok "AdGuard protection is back on"
    else warn "AdGuard's protection hasn't reconnected yet"; fi
  fi
  return 0
}

# fix: Cisco — disconnect the VPN (confirm).
ic_fix_cisco_disconnect() {
  local cli st; cli=$(_ic_cisco_cli)
  [[ -n $cli ]] || return 1
  st=$(fact cisco_vpn); [[ -n $st ]] || st=$(_ic_cisco_state)
  [[ $st == connected || $st == reconnecting || $st == connecting ]] || return 1
  confirm "Disconnect the UCLA VPN (Cisco Secure Client)?" || {
    tell "Disconnect the UCLA VPN: Cisco Secure Client menu-bar icon → Disconnect."
    return 3
  }
  change "disconnect the UCLA VPN" bg_timeout 25 "$cli" disconnect || return 1
  (( NETFIX_DRYRUN )) || tell "UCLA VPN disconnected. Reconnect later from the Cisco Secure Client menu-bar icon → Connect."
  return 0
}

# fix: Cisco — restart its VPN agent and socket-filter extension (confirm +
# admin). Both are launchd jobs, so `launchctl kickstart -k` is the supported
# restart; nothing is uninstalled.
_ic_cisco_kickstart() {
  local what=$1 label
  if [[ $what == filter ]]; then
    label=$(bg_timeout 10 launchctl print system 2>/dev/null | awk -v ext="NetworkExtension.$IC_CISCO_EXT." 'index($NF, ext) == 1 { print $NF; exit }')
    [[ -n $label ]] || return 1
    change "restart Cisco's socket filter (launchd $label)" sudo launchctl kickstart -k "system/$label"
  else
    change "restart Cisco's VPN agent" sudo launchctl kickstart -k "system/$IC_CISCO_AGENT"
  fi
}

ic_fix_cisco_restart() {
  [[ -n $(_ic_cisco_cli) ]] || return 1
  confirm "Restart Cisco Secure Client's VPN agent and socket filter (needs admin / Touch ID)?" || {
    tell "Quit Cisco Secure Client (menu-bar icon → Quit), or turn its filter off in System Settings → Network → Filters, then run netfix again."
    return 3
  }
  need_sudo "restart Cisco Secure Client" || {
    tell "Quit Cisco Secure Client (menu-bar icon → Quit), or turn its filter off in System Settings → Network → Filters, then run netfix again."
    return 3
  }
  local did=0
  _ic_cisco_kickstart agent && did=1
  if _ic_cisco_kickstart filter; then did=1; else note "Cisco's socket filter job not found or didn't restart"; fi
  if (( ! did )); then
    bad "couldn't restart Cisco Secure Client's agent or its filter"
    tell "Quit Cisco Secure Client (menu-bar icon → Quit), or turn its filter off in System Settings → Network → Filters, then run netfix again."
    return 3
  fi
  return 0
}

# fix: AdGuard's fixes didn't help, and Cisco's socket filter also sees every
# connection — restart the filter (confirm + admin; launchd brings it back).
ic_fix_cisco_filter_restart() {
  grep -qE $'^ContentFilter\tCisco[^\t]*\t[^\t]*\t1' <<<"$(_ic_ne_inventory)" || return 1
  if confirm "AdGuard's fixes didn't help. Cisco's socket filter also sees every connection — restart it (needs admin / Touch ID)?" \
     && need_sudo "restart Cisco's socket filter"; then
    _ic_cisco_kickstart filter && return 0
  fi
  tell "Cisco Secure Client's socket filter is the other suspect: System Settings → Network → Filters → turn off \"Cisco Secure Client - Socket Filter\", run netfix, then turn it back on."
  return 3
}

ic_fix_cisco_tell() {
  [[ -n $(_ic_cisco_cli) ]] || return 1
  tell "Cisco Secure Client is still suspect: in System Settings → Network → Filters, turn off \"Cisco Secure Client - Socket Filter\", run netfix, then turn it back on. If that fixes it, report it to UCLA IT."
  return 3
}

# fix: Cisco socket filter as a suspect for DHCP replies that never arrive
# (incident 3). Restarting the filter is reversible (launchd restarts it and
# its config is untouched); otherwise explain how to test.
ic_fix_cisco_dhcp_suspect() {
  [[ $(fact ic_cisco_filter) == 1 ]] || grep -qE $'^ContentFilter\tCisco[^\t]*\t[^\t]*\t1' <<<"$(_ic_ne_inventory)" || return 1
  if confirm "Cisco's socket filter may be swallowing the router's DHCP replies. Restart it (needs admin / Touch ID)?" \
     && need_sudo "restart Cisco's socket filter"; then
    _ic_cisco_kickstart filter && return 0
  fi
  tell "Suspect: Cisco Secure Client's socket filter eating DHCP replies (the router answers, this Mac never sees it). Test: System Settings → Network → Filters → turn off \"Cisco Secure Client - Socket Filter\", then Wi-Fi → Details → TCP/IP → Renew DHCP Lease. If you now get a 192.168.x / 172.20.10.x address, the filter was the cause; turn it back on afterwards."
  return 3
}

# fix: Cisco socket filter as a suspect for incoming packets that reach the
# Wi-Fi but never reach the program (MAC_INBOUND_DROPPED, 10 Dec 2026) or
# probes that never leave (MAC_PROBES_NOT_SENT). Same restart as above.
ic_fix_cisco_inbound_suspect() {
  [[ $(fact ic_cisco_filter) == 1 ]] || grep -qE $'^ContentFilter\tCisco[^\t]*\t[^\t]*\t1' <<<"$(_ic_ne_inventory)" || return 1
  if confirm "Cisco's socket filter sees every packet this Mac sends and receives and may be swallowing them. Restart it (needs admin / Touch ID)?" \
     && need_sudo "restart Cisco's socket filter"; then
    _ic_cisco_kickstart filter && return 0
  fi
  tell "Suspect: Cisco Secure Client's socket filter swallowing this Mac's network traffic. Test: System Settings → Network → Filters → turn off \"Cisco Secure Client - Socket Filter\", then run netfix again. If that fixes it, the filter was the cause; turn it back on afterwards."
  return 3
}

# fix: Tailscale — stop using the exit node (confirm).
ic_fix_tailscale_exit() {
  local cli name; cli=$(_ic_ts_cli)
  name=$(fact tailscale_exit)
  if [[ -z $name ]]; then
    _ic_default_via_tailscale || [[ $(cut -f2 <<<"$(_ic_ts_info)") == 1 ]] || return 1
    name=$(cut -f4 <<<"$(_ic_ts_info)")
  fi
  [[ -n $cli ]] || return 1
  confirm "Stop routing all traffic through Tailscale exit node '${name:-?}'?" || {
    tell "Tailscale menu-bar icon → Exit Node → None."
    return 3
  }
  change "stop using the Tailscale exit node" bg_timeout 10 "$cli" set --exit-node= || return 1
  (( NETFIX_DRYRUN )) || tell "Tailscale exit node cleared. To use it again: Tailscale menu → Exit Node → ${name:-<node>} (or: $cli set --exit-node=${name:-<node>})."
  return 0
}

# fix: Tailscale — stop the tunnel entirely (confirm).
ic_fix_tailscale_stop() {
  local tun; tun=$(_ic_ts_tunnel)
  [[ $tun == Connected || $tun == Connecting || $tun == Reasserting ]] || return 1
  confirm "Turn the Tailscale VPN off?" || { tell "Tailscale menu-bar icon → Disconnect."; return 3; }
  change "stop the Tailscale tunnel" bg_timeout 10 scutil --nc stop Tailscale || return 1
  (( NETFIX_DRYRUN )) || tell "Tailscale is off. Turn it back on from its menu-bar icon (or: scutil --nc start Tailscale)."
  return 0
}

# fix: turn the system proxy off on the active service (confirm + admin).
ic_fix_sysproxy_off() {
  local ifc svc k get set label
  local -a on=()
  ifc=$(_ic_default_iface)
  svc=$(_ic_service_for_iface "$ifc")
  if [[ -z $svc ]]; then
    tell "The proxy isn't set on a network service netfix can edit (the default route is on ${ifc:-no interface}, likely a VPN). It comes from the VPN or a configuration profile: disconnect the VPN, or check System Settings → General → Device Management."
    return 3
  fi
  # This service's own settings (scutil --proxy is the merged global view).
  for k in web:setwebproxystate secureweb:setsecurewebproxystate socksfirewall:setsocksfirewallproxystate autoproxyurl:setautoproxystate; do
    get=${k%%:*}
    if [[ $get == autoproxyurl ]]; then
      bg_timeout 5 networksetup -getautoproxyurl "$svc" 2>/dev/null | grep -qE '^Enabled: *Yes' && on+=("$k")
    else
      bg_timeout 5 networksetup "-get${get}proxy" "$svc" 2>/dev/null | grep -qE '^Enabled: *Yes' && on+=("$k")
    fi
  done
  if (( ${#on[@]} == 0 )); then
    tell "No proxy is set on '$svc' itself — it comes from a VPN or a configuration profile: disconnect the VPN, or check System Settings → General → Device Management."
    return 3
  fi
  confirm "Turn off the proxy settings on '$svc'?" || {
    tell "System Settings → Network → $svc → Details → Proxies: turn the proxies off (or fix the proxy address)."
    return 3
  }
  need_sudo "change proxy settings" || {
    tell "System Settings → Network → $svc → Details → Proxies: turn the proxies off (or fix the proxy address)."
    return 3
  }
  for k in "${on[@]}"; do
    get=${k%%:*}; set=${k#*:}
    case $get in web) label=HTTP ;; secureweb) label=HTTPS ;; socksfirewall) label=SOCKS ;; *) label='auto-config (PAC)' ;; esac
    change "turn off the $label proxy on $svc" sudo networksetup "-$set" "$svc" off || return 1
  done
  (( NETFIX_DRYRUN )) || tell "Proxy turned off on '$svc'. To set it again: System Settings → Network → $svc → Details → Proxies."
  return 0
}

# fix: firewall block-all off (confirm + admin).
ic_fix_blockall_off() {
  [[ $(fact ic_blockall) == 1 ]] || return 1
  confirm "Turn off the firewall's \"Block all incoming connections\"?" || {
    tell "System Settings → Network → Firewall → Options: turn off \"Block all incoming connections\"."
    return 3
  }
  need_sudo "change the firewall" || {
    tell "System Settings → Network → Firewall → Options: turn off \"Block all incoming connections\"."
    return 3
  }
  change "turn off firewall block-all" sudo "$(_ic_sfw)" --setblockall off || return 1
  (( NETFIX_DRYRUN )) || tell "Firewall block-all is off. To turn it back on: System Settings → Network → Firewall → Options."
  return 0
}

# fix: pf — disable the packet filter (confirm + admin; reversible).
ic_fix_pf_disable() {
  [[ -n $(fact ic_pf_rules) ]] || return 1
  confirm "Disable the pf packet filter (it has blocking rules)?" || {
    tell "Something loaded pf rules that block traffic; run 'sudo pfctl -a \"*\" -sr' to see them and 'sudo pfctl -d' to turn pf off."
    return 3
  }
  need_sudo "disable pf" || {
    tell "Run 'sudo pfctl -a \"*\" -sr' in Terminal to see the blocking rules and 'sudo pfctl -d' to turn pf off."
    return 3
  }
  change "disable pf" sudo pfctl -d || return 1
  (( NETFIX_DRYRUN )) || tell "pf is disabled until the next reboot (turn it back on with: sudo pfctl -e)."
  return 0
}

ic_fix_relay_tell() {
  tell "Turn iCloud Private Relay off for this network: System Settings → Wi-Fi → Details (next to the network) → turn off \"Limit IP address tracking\" / iCloud Private Relay. Turn it back on once you're on another network."
  return 3
}

ic_fix_unknown_filter_tell() {
  local u; u=$(fact ic_unknown_filters)
  if [[ -n $u ]]; then
    tell "An unrecognised network filter is active ($(paste -sd ';' - <<<"$u")). Turn it off in System Settings → Network → Filters (or quit its app), then run netfix again."
  else
    tell "Connections die inside this Mac with no filter to blame — reboot the Mac, then run 'netfix --postmortem'."
  fi
  return 3
}

# fix (diagnostic, read-only): on DNS_LOCAL_PATH / DNS_ALL_BLOCKED, is the
# cause AdGuard's encrypted DNS upstream being blocked by this network? Probe
# the upstream; if it is unreachable while plain DNS to 1.1.1.1 answers,
# restarting AdGuard won't help, so say what will. 3 = told, 1 = not this.
ic_fix_upstream_diagnose() {
  local up type url host v4=1 v6=1
  [[ -n $(_ic_ag_pids) ]] || return 1
  _ic_ag_dns_proxy_on || return 1
  up=$(_ic_ag_upstream)
  IFS=$'\t' read -r type url <<<"$up"
  [[ -n $url ]] || return 1
  host=${url#*://}; host=${host%%/*}
  if _ic_has_ipv4; then _ic_upstream_ok "$type" "$url" 4; v4=$?; fi
  (( v4 == 2 )) && return 1
  (( v4 == 0 )) && return 1
  _ic_upstream_ok "$type" "$url" 6; v6=$?
  (( v6 == 0 || v6 == 2 )) && return 1
  bg_timeout 5 dig @1.1.1.1 example.com A +short +time=2 +tries=1 2>/dev/null | grep -qE '^[0-9]+\.' || return 1
  bad "AdGuard's DNS upstream ($host, $type) is unreachable, while plain DNS to 1.1.1.1 works"
  tell "This network blocks AdGuard's encrypted DNS server ($host), and every name lookup on this Mac goes through it — that is why names fail while the internet is up. Restarting AdGuard won't help. Either: open AdGuard → Settings → DNS and pick a different DNS server (a plain, unencrypted one works on networks like this), or turn off AdGuard's DNS protection there; or turn AdGuard off for now with 'netfix --adguard-off' and back on later with 'netfix --adguard-on'."
  return 3
}

# Ladder registrations.
register_fix PROXY_ADGUARD_WEDGED   20 ic_fix_adguard_restart     "restart AdGuard"
register_fix PROXY_ADGUARD_WEDGED   60 ic_fix_adguard_off         "turn AdGuard off for now (asks first)"
register_fix PROXY_ADGUARD_WEDGED   65 ic_fix_cisco_filter_restart "restart Cisco's socket filter, the other filter in the path (asks; admin)"
register_fix PROXY_ADGUARD_WEDGED   70 ic_fix_adguard_ext_restart "restart AdGuard's network extension (asks; admin)"
register_fix PROXY_ADGUARD_UPSTREAM 20 ic_fix_adguard_restart     "restart AdGuard"
register_fix PROXY_ADGUARD_UPSTREAM 60 ic_fix_adguard_off         "turn AdGuard off for now (asks first)"
# 18: after 20-dhcp's renew (10) and release+renew (15), before the Wi-Fi
# toggle (20). On 2026-12-08 the DHCP renewal that never got replies began 1 s
# after AdGuard's first filter reassert in a long quiet stretch.
register_fix DHCP_REPLIES_DROPPED   18 ic_fix_adguard_restart     "restart AdGuard (its filter reconnecting preceded the lost DHCP replies)"
# 35: before 20-dhcp's static-IP workaround (40).
register_fix DHCP_REPLIES_DROPPED   35 ic_fix_cisco_dhcp_suspect  "Cisco socket filter: restart it or test without it (asks; admin)"
register_fix MAC_INBOUND_DROPPED    18 ic_fix_adguard_restart     "restart AdGuard (its filter sits between the network and every program)"
register_fix MAC_INBOUND_DROPPED    35 ic_fix_cisco_inbound_suspect "Cisco socket filter: restart it or test without it (asks; admin)"
register_fix MAC_PROBES_NOT_SENT    18 ic_fix_adguard_restart     "restart AdGuard (its filter sits between the network and every program)"
register_fix MAC_PROBES_NOT_SENT    35 ic_fix_cisco_inbound_suspect "Cisco socket filter: restart it or test without it (asks; admin)"
register_fix DHCP_REPLIES_DROPPED   50 ic_fix_ne_reset            "restart every network extension (AdGuard, Cisco, Tailscale…) (asks; admin)"
register_fix MAC_INBOUND_DROPPED    50 ic_fix_ne_reset            "restart every network extension (AdGuard, Cisco, Tailscale…) (asks; admin)"
register_fix MAC_PROBES_NOT_SENT    50 ic_fix_ne_reset            "restart every network extension (AdGuard, Cisco, Tailscale…) (asks; admin)"
register_fix DHCP_CLIENT_SILENT     18 ic_fix_adguard_restart    "restart AdGuard (its filter sits between the DHCP client and the network)"
register_fix DHCP_CLIENT_SILENT     35 ic_fix_cisco_dhcp_suspect  "Cisco socket filter: restart it or test without it (asks; admin)"
# 25: after 50-dns's flush (10), before the AdGuard restart (30).
register_fix DNS_LOCAL_PATH         25 ic_fix_upstream_diagnose   "check whether this network blocks AdGuard's encrypted DNS upstream"
register_fix DNS_ALL_BLOCKED        40 ic_fix_upstream_diagnose   "check whether this network blocks AdGuard's encrypted DNS upstream"
register_fix DNS_LOCAL_PATH         30 ic_fix_adguard_restart    "restart AdGuard (it answers every DNS lookup)"
register_fix DNS_LOCAL_PATH         60 ic_fix_adguard_off         "turn AdGuard off for now (asks first)"
register_fix DNS_BAD_SERVERS        40 ic_fix_cisco_disconnect    "disconnect the UCLA VPN, whose DNS servers are in use (asks first)"
register_fix HTTP_APP_PATH          20 ic_fix_adguard_restart     "restart AdGuard"
register_fix HTTP_APP_PATH          60 ic_fix_adguard_off         "turn AdGuard off for now (asks first)"
register_fix HTTP_APP_PATH          65 ic_fix_cisco_filter_restart "restart Cisco's socket filter, the other filter in the path (asks; admin)"
register_fix ANY                    20 ic_fix_adguard_restart     "restart AdGuard"
register_fix PROXY_CISCO_VPN        30 ic_fix_cisco_disconnect    "disconnect the UCLA VPN (asks first)"
register_fix PROXY_CISCO_VPN        50 ic_fix_cisco_restart       "restart Cisco Secure Client's agent + socket filter (asks; admin)"
register_fix PROXY_CISCO_VPN        80 ic_fix_cisco_tell          "how to test without Cisco's socket filter"
register_fix NET_NO_INTERNET        55 ic_fix_tailscale_exit      "stop using the Tailscale exit node (asks first)"
register_fix NET_NO_INTERNET        55 ic_fix_cisco_disconnect    "disconnect the UCLA VPN (asks first)"
register_fix PROXY_TAILSCALE_EXIT   20 ic_fix_tailscale_exit      "stop using the Tailscale exit node (asks first)"
register_fix PROXY_TAILSCALE_EXIT   40 ic_fix_tailscale_stop      "turn the Tailscale VPN off (asks first)"
register_fix PROXY_SYSTEM_PROXY     30 ic_fix_sysproxy_off        "turn the system proxy off (asks; admin)"
register_fix PROXY_FIREWALL_BLOCKALL 30 ic_fix_blockall_off       "turn off firewall block-all (asks; admin)"
register_fix PROXY_PF_BLOCK         30 ic_fix_pf_disable          "disable pf (asks; admin)"
register_fix PROXY_PRIVATE_RELAY    20 ic_fix_relay_tell          "how to turn Private Relay off for this network"
register_fix PROXY_UNKNOWN_FILTER   20 ic_fix_unknown_filter_tell "how to turn the unknown filter off"

# ═════════════════════════════════ commands ══════════════════════════════════

ic_cmd_adguard_on() {
  local t0
  _ic_ag_installed || { bad "AdGuard is not installed"; return 1; }
  if [[ -n $(_ic_ag_pids) ]]; then
    ok "AdGuard is already running"
    [[ -f $IC_AG_OFF_MARK ]] && change "forget the 'AdGuard off' note" rm -f "$IC_AG_OFF_MARK"
    return 0
  fi
  if ! can_change; then info "--check: would start AdGuard and wait for its protection"; return 0; fi
  t0=$(_ic_now)
  _ic_ag_start || return 1
  [[ -f $IC_AG_OFF_MARK ]] && change "forget the 'AdGuard off' note" rm -f "$IC_AG_OFF_MARK"
  (( NETFIX_DRYRUN )) && return 0
  info "  waiting for AdGuard to turn protection on (up to 60 s)…"
  if _ic_ag_wait_connected "$t0" 60; then ok "AdGuard protection is on"; return 0; fi
  warn "AdGuard started, but its protection hasn't connected yet — check its window"
  return 1
}

ic_cmd_adguard_off() {
  _ic_ag_installed || { bad "AdGuard is not installed"; return 1; }
  if [[ -z $(_ic_ag_pids) ]]; then ok "AdGuard is already off"; return 0; fi
  if ! can_change; then info "--check: would quit AdGuard and leave it off until --adguard-on"; return 0; fi
  _ic_ag_quit || { bad "AdGuard didn't finish quitting within 30 s — quit it from its menu"; return 1; }
  change "remember that netfix turned AdGuard off" _ic_mark_off
  ok "AdGuard is off (no ad blocking). Turn it back on with: netfix --adguard-on"
  return 0
}

ic_cmd_adguard_restart() {
  _ic_ag_installed || { bad "AdGuard is not installed"; return 1; }
  if ! can_change; then info "--check: would quit AdGuard, start it again and wait for its protection"; return 0; fi
  _ic_ag_restart; local rc=$?
  (( rc == 0 )) && return 0
  return 1
}

register_command adguard-on      ic_cmd_adguard_on      "start AdGuard (undo --adguard-off) and wait for protection"
register_command adguard-off     ic_cmd_adguard_off     "quit AdGuard and leave it off (no ad blocking) until --adguard-on"
register_command adguard-restart ic_cmd_adguard_restart "quit and restart AdGuard, then wait for its filter to reconnect"

# ═════════════════════════════════ evidence ══════════════════════════════════

ic_ev_adguard_log() {
  local f out=''
  for f in "$IC_AG_LOGDIR/Adguard-group.1.log" "$IC_AG_LOGDIR/Adguard-group.log"; do
    [[ -f $f ]] && out+=$(tail -c 200000 "$f" | LC_ALL=C tr -d '\000')$'\n'
  done
  printf '%s' "$out" | tail -80
  printf 'LastError pref: %s\n' "$(defaults read "$IC_AG_BUNDLE" LastError 2>/dev/null)"
}

ic_ev_ne_status() {
  log_since 3600 'process == "nesessionmanager" AND eventMessage CONTAINS "]: status changed to"' | cut -c1-260
}

ic_ev_ag_flows() {
  log_since 600 'process == "com.adguard.mac.adguard.network-extension" AND eventMessage CONTAINS "New flow: NEFlow"' \
    | awk '/New flow/ { c[substr($2, 1, 5)]++ } END { for (m in c) print m, c[m] " new connections" }' | sort
}

ic_ev_extensions() {
  systemextensionsctl list 2>&1
  echo; echo "NetworkExtension configurations (kind, name, app, enabled, tunnel type):"
  bg_timeout 5 python3 -I -c "$IC_NE_PY" "$IC_NE_PLIST" 2>&1
}

ic_ev_scutil() {
  echo "scutil --nc list:"; scutil --nc list 2>&1
  echo; echo "scutil --proxy:"; scutil --proxy 2>&1
  echo; echo "resolvers:"; scutil --dns 2>&1 | grep -E 'resolver #|nameserver|domain|if_index' | head -40
}

ic_ev_cisco() {
  local cli; cli=$(_ic_cisco_cli)
  [[ -n $cli ]] || { echo "Cisco Secure Client not installed"; return 0; }
  bg_timeout 8 "$cli" -s state 2>&1 | tail -8
  pgrep -fl 'acsockext|vpnagentd|AnyConnect' 2>/dev/null | cut -c1-160
}

ic_ev_tailscale() {
  local cli; cli=$(_ic_ts_cli)
  echo "tunnel: $(_ic_ts_tunnel)"
  [[ -n $cli ]] && bg_timeout 5 "$cli" status 2>&1 | head -30
  netstat -rn -f inet 2>/dev/null | awk '$1 == "default" || $1 == "0/1" || $1 == "128.0/1"'
}

register_evidence 600 ic_ev_adguard_log "AdGuard log (last 80 lines)"
register_evidence 601 ic_ev_ne_status   "Network-extension session status changes (last 60 min)"
register_evidence 602 ic_ev_ag_flows    "AdGuard new connections per minute (last 10 min)"
register_evidence 603 ic_ev_extensions  "System extensions and network-extension configurations"
register_evidence 604 ic_ev_scutil      "VPN services, proxies, resolvers (scutil)"
register_evidence 605 ic_ev_cisco       "Cisco Secure Client state"
register_evidence 606 ic_ev_tailscale   "Tailscale status and default routes"
