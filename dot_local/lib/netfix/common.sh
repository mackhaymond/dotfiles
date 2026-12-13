# shellcheck shell=bash disable=SC2034
# netfix/common.sh — the contract every netfix module builds on.
# Sourced by ~/.local/bin/netfix before the numbered modules; never executed.
#
# ─── How netfix works ────────────────────────────────────────────────────────
# Modules (NN-name.sh, loaded in filename order) REGISTER three kinds of things:
#
#   register_check ORDER NAME FUNC "one-line description"
#       FUNC probes one layer of the network stack. It prints ok/bad/warn lines
#       and returns:
#         0  layer healthy (warnings allowed)
#         1  layer broken  — MUST call `verdict CODE "plain-English why"` first
#         2  not applicable / skipped (e.g. no Wi-Fi hardware)
#       diagnose() runs checks in ORDER and STOPS at the first that returns 1:
#       a higher layer can't be judged while a lower one is down.
#       Checks must be bounded: wrap anything that can hang in `bg_timeout`.
#       Checks NEVER change system state.
#
#   register_fix CODE PRIORITY FUNC "one-line description"
#       FUNC tries to repair verdict CODE (lower PRIORITY runs first; use
#       10 = cheap/safe … 90 = drastic). It returns:
#         0  it changed something   → netfix re-diagnoses right away
#         1  not applicable here     → next fix in the ladder
#         3  needs the user          → it printed exact instructions (`tell`)
#       Every state change goes through `change` (so --dry-run works), and
#       anything beyond "restart a network component" (static IP, editing DNS
#       servers, disconnecting a VPN, killing a daemon) must ask `confirm`.
#       Use CODE "ANY" for a generic fix that --force runs.
#
#   register_evidence ORDER FUNC "title"
#       FUNC prints raw diagnostic text for the saved report (ifconfig, logs…).
#       Runs only when a report is written; may be slow-ish (≤10 s total each).
#
#   register_pre_fix FUNC
#       FUNC CODE runs once, in fix mode, right before the first fix of the
#       run: it snapshots state that the fixes will destroy (sockets, logs
#       that age out) into $RUN_DIR for its evidence section. Read-only.
#
# When a run ends healthy after fixes, the driver appends
# "DATE<TAB>FIRST_CODE<TAB>CODE<TAB>FUNC<TAB>DESC" (the code it started from,
# the code the fix that worked ran under, and that fix) to
# $STATE_DIR/healed.log; --postmortem lists it.
#
# Shared facts: checks publish what they learn with `fact_set KEY VALUE` and
# read others' with `fact KEY` (empty if unknown). Well-known keys:
#   wifi_dev wifi_svc iface iface_kind(wifi|ethernet|usb|other) mac
#   wifi_power(on|off) wifi_link(active|inactive) ssid rssi noise channel
#   ipv4 ipv4_mask ipv4_kind(dhcp|manual|linklocal|none) dhcp_state
#   dhcp_offer_ip dhcp_offer_mask dhcp_offer_router dhcp_offer_dns dhcp_server
#   gateway gateway_mac default_iface hotspot(0|1)
#   inbound_dropped(1: a reply was on the wire but the program never got it)
#   ipv6_global ipv6_default(0|1)
#   inet_icmp(0|1) inet_raw_dns(0|1) inet_http(0|1) inet_tcp(0|1) inet_ipv6(0|1)
#   captive(0|1) captive_url inet_loss_side(local|internet|none)
#   clock_offset (seconds, TRUE time − Mac clock: positive = Mac is behind)
#   inet_ntp_ip
#   inet_dns53 (something answered :53 but not a real NOERROR+A)
#   inet_router_page (HTTP answered by the gateway's own page, not internet)
#   raw_dns_ip  (an A record for www.apple.com obtained via 1.1.1.1/8.8.8.8)
#   sys_dns(0|1) adguard(running|stopped|absent) adguard_ne(connected|…)
#   vpn_default(0|1) tailscale_exit cisco_vpn(connected|disconnected|absent)
#
# ─── Verdict codes (module that owns the check → codes it may raise) ─────────
#   10-link     LINK_NO_WIFI_HW LINK_WIFI_OFF LINK_NOT_ASSOCIATED LINK_AUTH_FAILED
#               LINK_WIFI_STACK_WEDGED LINK_WEAK_SIGNAL LINK_WRONG_INTERFACE
#   20-dhcp     DHCP_CLIENT_SILENT DHCP_NO_OFFER DHCP_REPLIES_DROPPED DHCP_NAK
#               DHCP_IP_CONFLICT DHCP_MANUAL_MISCONFIG DHCP_NO_ADDRESS
#   30-route    ROUTE_NO_DEFAULT ROUTE_GATEWAY_DOWN ROUTE_VPN_HIJACK
#               ROUTE_WRONG_SERVICE_ORDER ROUTE_MTU_BLACKHOLE ROUTE_SUBNET_MISMATCH
#               MAC_INBOUND_DROPPED (replies reach the Wi-Fi, programs never get them)
#   40-internet NET_CAPTIVE_PORTAL NET_NO_INTERNET NET_CLOCK_SKEW NET_PACKET_LOSS
#               MAC_PROBES_NOT_SENT (the Mac's probes never left it)
#               (40-internet also raises MAC_INBOUND_DROPPED)
#   50-dns      DNS_ALL_BLOCKED DNS_LOCAL_PATH DNS_BAD_SERVERS DNS_HOSTS_OVERRIDE
#               DNS_RESOLVER_FILE DNS_SLOW
#   60-intercept PROXY_ADGUARD_WEDGED PROXY_ADGUARD_UPSTREAM PROXY_CISCO_VPN
#               PROXY_TAILSCALE_EXIT PROXY_SYSTEM_PROXY PROXY_PF_BLOCK
#               PROXY_FIREWALL_BLOCKALL PROXY_PRIVATE_RELAY PROXY_UNKNOWN_FILTER
#   70-http     HTTP_APP_PATH HTTP_TLS HTTP_IPV6_PATH HTTP_ENV_PROXY HTTP_SLOW
# Any module may register a FIX for any code (e.g. 60-intercept registers
# "restart AdGuard" for DHCP_REPLIES_DROPPED, DNS_LOCAL_PATH and HTTP_APP_PATH,
# because AdGuard sits in all of those paths).
#
# ─── Rules for module code ───────────────────────────────────────────────────
# * bash 5; `set -uo pipefail` is on (no -e). Quote everything. No global names
#   without a module prefix except the registered functions (name them
#   <module>_<thing>, e.g. dhcp_check_lease, dns_fix_flush).
# * Call external tools by bare name (ipconfig, ping, dig, curl, tcpdump…) so the
#   test harness can shim them via PATH. Never hard-code /usr/sbin/... paths.
# * Never `kill -9`. Never toggle Wi-Fi / restart AdGuard / sudo inside a check.
# * sudo only via `need_sudo "why"` then `change sudo …`; it pops Touch ID.
# * User-facing text is plain English for Mack: what is broken and why, not jargon.

NETFIX_VERSION=2

# Set by the main script before sourcing (defaults here for standalone tests).
: "${NETFIX_MODE:=check}"        # check | fix | force
: "${NETFIX_DRYRUN:=0}"          # 1 = print state changes instead of running them
: "${NETFIX_ASSUME:=}"           # yes | no = answer every confirm() (tests, --yes)
: "${VERBOSE:=0}"
: "${RUN_DIR:=$(mktemp -d "${TMPDIR:-/tmp}/netfix.XXXXXX")}"
mkdir -p "$RUN_DIR/facts"

# ─── output ──────────────────────────────────────────────────────────────────
if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
  _G=$'\033[32m' _R=$'\033[31m' _Y=$'\033[33m' _D=$'\033[2m' _B=$'\033[1m' _N=$'\033[0m'
else
  _G='' _R='' _Y='' _D='' _B='' _N=''
fi
_log() { printf '%s\n' "$*" >> "$RUN_DIR/transcript"; }
section() { printf '%s%s%s\n' "$_B" "$*" "$_N"; _log "== $*"; }
ok()   { printf '  %s✓%s %s\n' "$_G" "$_N" "$*"; _log "OK   $*"; }
bad()  { printf '  %s✗%s %s\n' "$_R" "$_N" "$*"; _log "FAIL $*"; }
warn() { printf '  %s!%s %s\n' "$_Y" "$_N" "$*"; _log "WARN $*"; printf '%s\n' "$*" >> "$RUN_DIR/warnings" 2>/dev/null; return 0; }
note() { (( VERBOSE )) && printf '    %s%s%s\n' "$_D" "$*" "$_N"; _log "     $*"; return 0; }
info() { printf '%s\n' "$*"; _log "$*"; }
# tell: instructions for Mack (fix returned 3). Collected and repeated at the end.
tell() { printf '  %s→%s %s\n' "$_Y" "$_N" "$*"; _log "TODO $*"; printf '%s\n' "$*" >> "$RUN_DIR/todo"; }

# ─── facts ───────────────────────────────────────────────────────────────────
fact_set() { printf '%s' "${2-}" > "$RUN_DIR/facts/$1"; }
fact()     { [[ -f "$RUN_DIR/facts/$1" ]] && cat "$RUN_DIR/facts/$1"; return 0; }
fact_clear_all() { rm -f "$RUN_DIR/facts/"*; }

# ─── verdict ─────────────────────────────────────────────────────────────────
VERDICT='' VERDICT_WHY=''
verdict() { VERDICT=$1; VERDICT_WHY=${2-}; _log "VERDICT $1 — ${2-}"; }

# ─── registries ──────────────────────────────────────────────────────────────
# Stored as sortable lines: "ORDER<TAB>NAME<TAB>FUNC<TAB>DESC".
_CHECKS=() _FIXES=() _EVIDENCE=()
register_check()    { _CHECKS+=("$(printf '%04d\t%s\t%s\t%s' "$1" "$2" "$3" "${4-}")"); }
register_fix()      { _FIXES+=("$(printf '%s\t%04d\t%s\t%s' "$1" "$2" "$3" "${4-}")"); }
register_evidence() { _EVIDENCE+=("$(printf '%04d\t%s\t%s' "$1" "$2" "${3-}")"); }
_PRE_FIX=()
register_pre_fix()  { _PRE_FIX+=("$1"); }
# register_command NAME FUNC "usage line" — adds `netfix --NAME [ARGS…]`.
# FUNC gets the remaining args and its return value is netfix's exit status.
_COMMANDS=()
register_command()  { _COMMANDS+=("$(printf '%s\t%s\t%s' "$1" "$2" "${3-}")"); }

# ─── helpers ─────────────────────────────────────────────────────────────────
# bg_timeout SECS CMD…  — run CMD with a hard time limit. stdout/stderr pass
# through (so $(bg_timeout 3 dig …) works). Returns CMD's status, 124 on timeout.
# NF_CURL: curl that ignores the user's environment (proxy vars, CA overrides,
# ~/.curlrc). An array, not a function, so under bg_timeout curl stays a
# direct child and gets killed. Use "${NF_CURL[@]}" for every probe that is
# not deliberately testing the user's proxy settings.
NF_CURL=(env -u SSL_CERT_FILE -u SSL_CERT_DIR -u CURL_CA_BUNDLE -u CURL_SSL_BACKEND
         -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u all_proxy
         curl -q --noproxy '*')

bg_timeout() {
  local secs=$1; shift
  "$@" &
  local pid=$!
  # The killer must not hold our stdout, or $(bg_timeout …) waits for its sleep.
  local mark="$RUN_DIR/.timeout.$pid"
  # Its sleeps run as waited-on children so killing the killer reaps them
  # too (no orphaned `sleep N` left behind after a fast command).
  (
    s=''
    trap 'kill "$s" 2>/dev/null; exit 0' TERM
    sleep "$secs" & s=$!; wait "$s"
    : > "$mark"; kill -TERM "$pid" 2>/dev/null
    sleep 1 & s=$!; wait "$s"
    kill -KILL "$pid" 2>/dev/null
  ) >/dev/null 2>&1 &
  local killer=$!
  wait "$pid" 2>/dev/null; local rc=$?
  kill "$killer" 2>/dev/null; wait "$killer" 2>/dev/null
  if [[ -e $mark ]]; then rm -f "$mark"; rc=124; fi
  return "$rc"
}

# nf_cap_start OUT ERR MAXSECS TCPDUMP-ARGS… — a live `tcpdump` in the
# background (no sudo: Mack is in access_bpf), text to OUT, stderr to ERR. A
# watchdog stops it after MAXSECS; nf_cap_stop stops it sooner. Never
# promiscuous (-p): only this Mac's own traffic. Waits ≤2 s for tcpdump to say
# it is listening and returns 1 if it didn't (died, or attached too late to
# trust): then the capture proves nothing either way. One capture at a time
# per shell (NF_CAP_PID / NF_CAP_WD); captures never change state.
NF_CAP_PID='' NF_CAP_WD=''
nf_cap_start() {
  local out=$1 err=$2 secs=$3 i; shift 3
  rm -f "$err.ready"
  tcpdump -p "$@" >"$out" 2>"$err" &
  NF_CAP_PID=$!
  local pid=$NF_CAP_PID
  (
    s=''
    trap 'kill "$s" 2>/dev/null; exit 0' TERM
    sleep "$secs" & s=$!; wait "$s"
    kill -TERM "$pid" 2>/dev/null
  ) >/dev/null 2>&1 &
  NF_CAP_WD=$!
  for (( i = 0; i < 20; i++ )); do
    grep -q 'listening on' "$err" 2>/dev/null && break
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.1
  done
  grep -q 'listening on' "$err" 2>/dev/null || return 1
  : > "$err.ready"
}
nf_cap_stop() {
  [[ -n $NF_CAP_PID ]] || return 0
  kill -TERM "$NF_CAP_PID" 2>/dev/null; wait "$NF_CAP_PID" 2>/dev/null
  kill "$NF_CAP_WD" 2>/dev/null; wait "$NF_CAP_WD" 2>/dev/null
  NF_CAP_PID='' NF_CAP_WD=''
}
# nf_cap_ok ERR — was that capture listening before nf_cap_start returned (so
# before the probes went out)? A tcpdump that only attached later doesn't count.
nf_cap_ok() { [[ -e $1.ready ]]; }

can_change() { [[ $NETFIX_MODE != check ]]; }
is_tty()     { [[ -t 0 && -t 1 ]]; }

# confirm "question" — y/N. NETFIX_ASSUME=yes|no answers for tests / --yes.
# Non-interactive with no assumption → no.
confirm() {
  case $NETFIX_ASSUME in yes) _log "CONFIRM(auto-yes) $1"; return 0 ;; no) return 1 ;; esac
  is_tty || return 1
  local a; printf '  %s?%s %s [y/N] ' "$_Y" "$_N" "$1"; read -r a
  _log "CONFIRM $1 → ${a:-n}"
  [[ $a == [yY]* ]]
}

# need_sudo "why" — make sure sudo will work (Touch ID prompt) before a change.
need_sudo() {
  can_change || return 1          # never prompt for Touch ID in --check mode
  (( NETFIX_DRYRUN )) && return 0
  sudo -n true 2>/dev/null && return 0
  is_tty || { warn "needs admin rights ($1) — run netfix in a terminal"; return 1; }
  info "  ${_D}admin rights needed to $1 (Touch ID)…${_N}"
  sudo -v
}

# change "what it does" CMD…  — the ONLY way modules alter system state.
# In check mode it refuses; with NETFIX_DRYRUN=1 it just prints.
change() {
  local what=$1; shift
  if ! can_change; then _log "SKIP(check) $what"; return 1; fi
  if (( NETFIX_DRYRUN )); then
    printf '  %s[dry-run]%s %s: %s\n' "$_D" "$_N" "$what" "$*"; _log "DRYRUN $what: $*"; return 0
  fi
  info "  ${_D}… $what${_N}"; _log "CHANGE $what: $*"
  "$@"
}

# undo_if_still_broken FUNC [PATTERN] — called by a fix that just changed
# something it shouldn't leave in place unless it helped (a static IP): if
# the driver's re-check right after this fix still finds a fault whose code
# matches PATTERN ('|'-separated globs, e.g. 'DHCP_*|MAC_*'; empty = any),
# the driver runs FUNC. A fault past that layer (DNS_*, …) keeps the change.
undo_if_still_broken() { printf '%s\t%s\n' "$1" "${2-}" >> "$RUN_DIR/undo-if-broken"; }

# wait_until SECS CMD… — poll CMD about every second until it succeeds or SECS
# seconds of wall-clock time pass (a deadline, not a count of tries: a slow
# CMD can't stretch it), then try once more.
wait_until() {
  local end=$(( SECONDS + $1 )); shift
  while (( SECONDS < end )); do "$@" && return 0; sleep 1; done
  "$@"
}

# log_since SECONDS PREDICATE — unified log lines (compact) from the last N s.
log_since() {
  bg_timeout 20 log show --last "${1}s" --style compact --predicate "$2" 2>/dev/null \
    | grep -vE '^(Timestamp|Filtering the log)'
}
