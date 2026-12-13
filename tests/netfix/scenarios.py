"""Scenarios: the healthy Mac (real output captured from a real Mac on
2026-12-08, home Wi-Fi, AdGuard + Cisco filter + Tailscale installed) and one
fault per verdict code, each an override of HEALTHY.

A rule is {"match": regex over the argv, "out"|"out_file", "rc", "err", ...};
see shim.py. Rules listed in an override are tried before HEALTHY's.
"""
import os

from nft import FIXTURES, Scenario

H = "healthy/"
I3 = "incident3/"


def R(match="", out="", rc=0, file=None, err="", **kw):
    r = {"match": match, "out": out, "rc": rc}
    if file:
        r["out_file"] = file
        del r["out"]
    if err:
        r["err"] = err
    r.update(kw)
    return r


# ─── canned outputs ──────────────────────────────────────────────────────────
def ping_ok(host="1.1.1.1", n=10, avg=15.2, loss=0):
    rx = n - round(n * loss / 100.0)
    lines = ["PING %s (%s): 56 data bytes" % (host, host)]
    lines += ["64 bytes from %s: icmp_seq=%d ttl=54 time=%.3f ms" % (host, i, avg) for i in range(rx)]
    lines += ["", "--- %s ping statistics ---" % host,
              "%d packets transmitted, %d packets received, %.1f%% packet loss" % (n, rx, loss)]
    if rx:
        lines.append("round-trip min/avg/max/stddev = %.3f/%.3f/%.3f/1.000 ms" % (avg - 2, avg, avg + 2))
    return "\n".join(lines) + "\n"


def ping_dead(host="1.1.1.1", n=10):
    return ("PING %s (%s): 56 data bytes\nRequest timeout for icmp_seq 0\n\n--- %s ping statistics ---\n"
            "%d packets transmitted, 0 packets received, 100.0%% packet loss\n" % (host, host, host, n))


def dig_answer(ip="23.62.133.47", server="10.20.2.1", name="www.apple.com", status="NOERROR"):
    ans = ("\n;; ANSWER SECTION:\n%s.\t\t4\tIN\tA\t%s\n" % (name, ip)) if status == "NOERROR" else "\n"
    return (";; Got answer:\n;; ->>HEADER<<- opcode: QUERY, status: %s, id: 17376\n"
            ";; flags: qr rd ra; QUERY: 1, ANSWER: %d, AUTHORITY: 0, ADDITIONAL: 0\n\n"
            ";; QUESTION SECTION:\n;%s.\t\t\tIN\tA\n%s\n;; Query time: 5 msec\n"
            ";; SERVER: %s#53(%s)\n;; WHEN: Tue Dec 08 08:52:35 PST 2026\n;; MSG SIZE  rcvd: 161\n\n"
            % (status, 1 if status == "NOERROR" else 0, name, ans, server, server))


DIG_TIMEOUT = ";; connection timed out; no servers could be reached\n"

# A live `tcpdump -l -n -q -tt` that attached (it says so on stderr).
TCPDUMP_LISTENING = ("tcpdump: verbose output suppressed, use -v[v]... for full protocol decode\n"
                     "listening on en0, link-type EN10MB (Ethernet), snapshot length 524288 bytes\n")
# 40-internet's capture during its probes (its filter starts "(icmp and").
INET_CAP = r"-tt -i en0 \(icmp and"
# 30-route's capture: the router, plus only requests of netfix's own size.
GW_CAP = r"-tt -i en0 .*src host 10\.20\.2\.1 or \(icmp and dst host 10\.20\.2\.1 and ip\[2:2\] == \d+\)"
# …when the router is silent: it attaches, sees only our request, and stays
# up until netfix stops it (then macOS tcpdump prints an empty line).
GW_CAP_SILENT = R(GW_CAP, "{{E+0}}.100000 IP 10.20.3.37 > 10.20.2.1: ICMP echo request, id 4242, seq 0, length 349\n",
                  err=TCPDUMP_LISTENING, live=8)


def probe_wire(out=True, replies=False, stray=False, syn=True):
    """What 40-internet's probe capture saw: echo requests to the ping targets
    and DNS questions leaving the Mac (out), echo replies coming back in time
    (replies). stray: replies that prove nothing — too late for ping's 4 s,
    to another address, with an id no captured request had, and a DNS answer
    after dig's 2 s."""
    lines = []
    for i, t in enumerate(("1.1.1.1", "8.8.8.8", "9.9.9.9")):
        if out:
            lines.append("{{E+0}}.%06d IP 10.20.3.37 > %s: ICMP echo request, id 77%d, seq 0, length 64" % (100000 + i, t, i))
        if replies:
            lines.append("{{E+0}}.%06d IP %s > 10.20.3.37: ICMP echo reply, id 77%d, seq 0, length 64" % (120000 + i, t, i))
        if stray:
            lines.append("{{E+0}}.%06d IP %s > 10.20.3.99: ICMP echo reply, id 77%d, seq 0, length 64" % (130000 + i, t, i))
            lines.append("{{E+0}}.%06d IP %s > 10.20.3.37: ICMP echo reply, id 99%d, seq 0, length 64" % (140000 + i, t, i))
            lines.append("{{E+4}}.%06d IP %s > 10.20.3.37: ICMP echo reply, id 77%d, seq 0, length 64" % (500000 + i, t, i))
    if out and syn:   # the web/TCP probes' SYNs (syn=False: they never left)
        for i, t in enumerate(("1.1.1.1", "1.0.0.1", "8.8.8.8")):
            lines.append("{{E+0}}.%06d IP 10.20.3.37.5012%d > %s.%d: tcp 0" % (300000 + i, i, t, 80 if i < 2 else 443))
    if stray:
        lines.append("{{E+2}}.%06d IP 1.1.1.1.53 > 10.20.3.37.53000: UDP, length 100" % 600000)
    if out:
        for i, t in enumerate(("1.1.1.1", "8.8.8.8")):
            lines.append("{{E+0}}.%06d IP 10.20.3.37.5300%d > %s.53: UDP, length 32" % (200000 + i, i, t))
    return "".join(l + "\n" for l in lines)

ROUTE_GET = """   route to: {dest}
destination: {dest}
       mask: default
    gateway: {gw}
  interface: {iface}
      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING,GLOBAL>
 recvpipe  sendpipe  ssthresh  rtt,msec    rttvar  hopcount      mtu     expire
       0         0         0         0         0         0      {mtu}         0
"""
ROUTE_NOT_IN_TABLE = "route: writing to routing socket: not in table\n"


def route_get(dest="default", gw="10.20.2.1", iface="en0", mtu=1500):
    return ROUTE_GET.format(dest=dest, gw=gw, iface=iface, mtu=mtu)


PROXY_OFF = "Enabled: No\nServer: \nPort: 0\nAuthenticated Proxy Enabled: 0\n"
CURL_CAPTIVE_OK = "healthy/curl_captive_i.txt"
TAILSCALE_JSON = '{"Version":"1.104.7","BackendState":"Running","Self":{"TailscaleIPs":["100.101.102.103"]},"ExitNodeStatus":null}\n'

# configd's DHCP lines on a healthy Mac (last lease 1 h ago).
DHCP_LOG_OK = """Timestamp               Ty Process[PID:TID]
{{T-3600}} Df configd[345:11a0] [com.apple.IPConfiguration:Server] DHCP en0: status = 'network changed'
{{T-3600}} Df configd[345:11a0] [com.apple.IPConfiguration:Server] DHCP en0: INIT
{{T-3600}} Df configd[345:11a0] [com.apple.IPConfiguration:Server] DHCP en0: INIT waiting at 0 for 1.451773
{{T-3599}} Df configd[345:11a0] [com.apple.IPConfiguration:Server] DHCP en0: INIT gathering began at 0.0377071
{{T-3598}} Df configd[345:11b4] [com.apple.IPConfiguration:Server] DHCP en0: BOUND
"""
LOG_EMPTY = "Timestamp               Ty Process[PID:TID]\n"

NE_INV = ("VPN\tCisco Secure Client - Socket Filter\tcom.cisco.anyconnect.macos.acsock\t1\t2\n"
          "DNSProxy\tCisco Secure Client - Socket Filter\tcom.cisco.anyconnect.macos.acsock\t1\t\n"
          "ContentFilter\tcom.apple.preferences.application-firewall\tcom.apple.ALF.ApplicationFirewall\t0\t\n"
          "VPN\tTailscale\tio.tailscale.ipn.macsys\t1\t1\n"
          "ContentFilter\tCisco Secure Client - Socket Filter\tcom.cisco.anyconnect.macos.acsock\t1\t\n"
          "VPN\tAdGuard\tcom.adguard.mac.adguard\t1\t2\n")
NE_INV_NO_CISCO = "\n".join(l for l in NE_INV.splitlines() if "cisco" not in l) + "\n"
_NESM = ("{{T-%d}} Df nesessionmanager[382:6dbe6] [com.apple.networkextension:] NESMTransparentProxySession"
         "[Primary Tunnel:AdGuard:00000000-0000-4000-8000-000000000004:(null)]: status changed to %s\n")
NESM_CONNECTED = LOG_EMPTY + _NESM % (3001, "reasserting") + _NESM % (3000, "connected")
NESM_DISCONNECTED = LOG_EMPTY + _NESM % (600, "disconnected")
AG_FLOWS = LOG_EMPTY + "".join(
    "{{T-%d}} Df com.adguard.mac.adguard.network-extension[10246:914b6] [com.apple.networkextension:] (2507194086): "
    "New flow: NEFlow type = stream, app = com.readdle.SparkDesktop-setapp.helper, name = www.googleapis.com, "
    "10.20.3.37:0 <-> 172.217.116.4:443, filter_id = D89B5B5D, interface = en0\n" % t for t in (40, 20, 5))

# ─── the healthy Mac ─────────────────────────────────────────────────────────
_NE = [(14017, "108D08A6-0000-4000-8000-000000000001", "com.adguard.mac.adguard.network-extension"),
       (15102, "2C41A7E0-0000-4000-8000-000000000002", "com.cisco.anyconnect.macos.acsockext"),
       (16230, "5E9B3D11-0000-4000-8000-000000000003", "io.tailscale.ipn.macsys.network-extension")]
_NE_BIN = "/Library/SystemExtensions/%s/%s.systemextension/Contents/MacOS/%s"
# `pgrep -lf` for the providers. The first two lines are decoys that merely
# name a provider's path (a pager, a log stream): never a provider.
NE_PROCS = ("777 /usr/bin/less %s\n" % (_NE_BIN % (_NE[0][1], _NE[0][2], _NE[0][2]))
            + "778 /usr/bin/log stream --predicate process == \"%s\" %s\n" % (_NE[2][2], _NE_BIN % (_NE[2][1], _NE[2][2], _NE[2][2]))
            + "".join("%d %s\n" % (p, _NE_BIN % (u, b, b)) for p, u, b in _NE))
# `launchctl print system`, trimmed to its services list: the providers' jobs
# carry their versions in the label.
NE_LABELS = {"com.adguard.mac.adguard.network-extension": "2.20.5.2645",
             "com.cisco.anyconnect.macos.acsockext": "5.1.8.115.5.1.8.115",
             "io.tailscale.ipn.macsys.network-extension": "1.104.7.101.104.7"}
# The first line is an older AdGuard job, loaded but idle ("-" for a pid): the
# running one must win.
LAUNCHCTL_SYSTEM = ("system = {\n\ttype = system\n\tservices = {\n"
                    + "\t\t         -      - \tNetworkExtension.com.adguard.mac.adguard.network-extension.2.20.3.2633\n"
                    + "".join("\t\t%10d      - \tNetworkExtension.%s.%s\n" % (p, b, NE_LABELS[b]) for p, _u, b in _NE)
                    + "\t\t       345      - \tcom.apple.configd\n\t}\n}\n")
HEALTHY = Scenario("healthy", doc="home Wi-Fi, everything works (real captures)", env={
    "DNS_HOSTS_FILE": "{FIXTURES}/healthy/hosts",
    "DNS_RESOLVER_DIR": "{HOME}/no-resolver-dir",
    "NETFIX_ADGUARD_APP": "{HOME}/Applications/Adguard.app",
    "NETFIX_TAILSCALE_CLI": "{SHIMS}/Tailscale",
    "NETFIX_NE_PLIST": "{HOME}/no-ne.plist",
    "NETFIX_PF_CONF": "{FIXTURES}/healthy/pf.conf",          # Apple's stock /etc/pf.conf + Cisco's anchors
}, files={"Applications/Adguard.app/Contents/Info.plist": ""}, rules={
    "ifconfig": [
        R(r"^en0$", file=H + "ifconfig_en0.txt"),
        R(r"^-v en0$", file=H + "ifconfig_en0.txt"),
        R(r"^-l", file=H + "ifconfig_l.txt"),
        R(r"^(-a)?$", file=H + "ifconfig.txt"),
        R(r"^utun\d+$", "utun0: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1380\n"
                        "\tinet6 fe80::a:0:0:1c%utun0 prefixlen 64 scopeid 0x10 \n\tnd6 options=201<PERFORMNUD,DAD>\n"),
        R(r"^lo0$", "lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384\n\tinet 127.0.0.1 netmask 0xff000000\n"),
        R(r"^(\S+)$", rc=1, err="ifconfig: interface does not exist\n"),
    ],
    "ipconfig": [
        R(r"^getifaddr en0$", "10.20.3.37\n"),
        R(r"^getifaddr ", rc=1),
        R(r"^getoption en0 router$", "10.20.2.1\n"),
        R(r"^getoption en0 subnet_mask$", "255.255.254.0\n"),
        R(r"^getoption en0 domain_name_server$", "10.20.2.1\n"),
        R(r"^getoption en0 server_identifier$", "10.20.2.1\n"),
        R(r"^getoption en0 lease_time$", "0x3840\n"),
        R(r"^getoption en0 domain_name$", "localdomain\n"),
        R(r"^getoption ", rc=1),
        R(r"^getpacket en0$", file=H + "ipconfig_getpacket.txt"),
        R(r"^getpacket ", rc=1),
        R(r"^getsummary en0$", file=H + "ipconfig_getsummary.txt"),
        R(r"^getv6packet", rc=1, err="ipconfig_get_v6_packet(en0) failed: not found\n"),
        R(r"^ifcount$", "1\n"),
    ],
    "networksetup": [
        R(r"^-listallhardwareports", file=H + "ns_hwports.txt"),
        R(r"^-listnetworkserviceorder", file=H + "ns_order.txt"),
        R(r"^-listallnetworkservices", file=H + "ns_services.txt"),
        R(r"^-getairportpower", file=H + "ns_power.txt"),
        R(r"^-getairportnetwork", file=H + "ns_network.txt"),
        R(r"^-getinfo Wi-Fi", file=H + "ns_info.txt"),
        R(r"^-getdnsservers", file=H + "ns_dns.txt"),
        R(r"^-getsearchdomains", file=H + "ns_search.txt"),
        R(r"^-get(web|secureweb|socksfirewall|ftp|gopher|streaming)proxy", PROXY_OFF),
        R(r"^-getautoproxyurl", file=H + "ns_autoproxy.txt"),
        R(r"^-get(web|secureweb|socksfirewall)proxy ", "Enabled: No\nServer: \nPort: 0\nAuthenticated Proxy Enabled: 0\n"),
        R(r"^-getproxyautodiscovery", file=H + "ns_proxyauto.txt"),
        R(r"^-getproxybypassdomains", "*.local\n169.254/16\n"),
        R(r"^-getMTU", file=H + "ns_mtu.txt"),
        R(r"^-listpreferredwirelessnetworks", "Preferred networks on en0:\n\tExampleNet\n\tCampus WiFi\n\teduroam\n\tPhone Hotspot\n"),
        R(r"^-getnetworkserviceenabled", "Enabled\n"),
        R(r"^-getmacaddress", "Ethernet Address: 02:00:5e:00:01:4e (Device: en0)\n"),
        R(r"^-getcurrentlocation", "Automatic\n"),
        R(r"^-getv6additionalroutes|^-getadditionalroutes", "There are no additional routes.\n"),
    ],
    "route": [
        R(r"get (-inet6 |-inet6$)", rc=1, err=ROUTE_NOT_IN_TABLE),
        R(r"get default$", file=H + "route_default.txt"),
        R(r"get (\d+\.){3}\d+$", route_get("1.1.1.1")),
        R(r"get ", route_get()),
    ],
    "netstat": [
        R(r"-rn?\s*-f inet6|-f inet6 -rn?", file=H + "netstat_rn6.txt"),
        R(r"-rn?\s*-f inet|-f inet -rn?", file=H + "netstat_rn4.txt"),
        R(r"^-rn$|^-nr$", file=H + "netstat_rn.txt"),
        R(r"-s", file=H + "netstat_s_udp.txt"),
        R(r"", "Active Internet connections\nProto Recv-Q Send-Q  Local Address          Foreign Address        (state)\n"),
    ],
    "arp": [
        R(r"10\.20\.2\.1$", "? (10.20.2.1) at 02:00:5e:00:00:fe on en0 ifscope [ethernet]\n"),
        R(r"-a", file=H + "arp_an.txt"),
        R(r"-n (\S+)$", "? (x) -- no entry\n", rc=1),
    ],
    "ndp": [R(r"", file=H + "ndp_an.txt")],
    "ping": [
        R(r"-D -s 14\d\d|-s 14\d\d -D", ping_ok(n=1)),
        R(r"", ping_ok()),
    ],
    "ping6": [R(r"", rc=1, err="ping6: UDP connect: No route to host\n")],
    "dig": [
        R(r"\+short.*captive\.apple\.com|captive\.apple\.com.*\+short", "17.253.83.251\n"),
        R(r"\+short.*time\.apple\.com|time\.apple\.com.*\+short", "17.253.83.251\n"),
        R(r"\+short", "www-apple-com.v.aaplimg.com.\ne6858.dsce9.akamaiedge.net.\n23.199.1.26\n"),
        R(r"@(1\.1\.1\.1|8\.8\.8\.8|9\.9\.9\.9|1\.0\.0\.1|94\.140\.14\.14\d)", dig_answer("23.199.1.26", "1.1.1.1")),
        R(r"@10\.20\.2\.1", dig_answer("23.62.133.47", "10.20.2.1")),
        R(r"", dig_answer("23.62.133.47", "10.20.2.1")),
    ],
    "dscacheutil": [R(r"-q host", "name: www.apple.com\nip_address: 23.62.133.47\n\n")],
    "curl": [
        R(r"captive\.apple\.com", file=CURL_CAPTIVE_OK),
        R(r"-sSI .*http://1\.1\.1\.1/|-I .*http://1\.1\.1\.1/", file=H + "curl_I_1111.txt"),
        R(r"%\{http_code\} %\{redirect_url\}.*http://1\.(1\.1\.1|0\.0\.1)/", "301 https://1.1.1.1/"),
        R(r"-sv -k", "", err="*  subject: CN=www.apple.com\n*  issuer: C=US; O=Apple Inc.; CN=Apple Public EV Server RSA CA 2 - G1\n"),
        R(r"%\{http_code\} %\{time_namelookup\}.*captive\.apple\.com", "200 0.012 0.025 0.000 0.090 17.253.83.251",
          write_args={"-o": "<HTML><HEAD><TITLE>Success</TITLE></HEAD><BODY>Success</BODY></HTML>\n",
                      "-D": "HTTP/1.1 200 OK\r\nDate: {{U+0:%a, %d %b %Y %H:%M:%S GMT}}\r\nContent-Type: text/html\r\n\r\n"}),
        R(r"%\{http_code\} %\{time_namelookup\}", "200 0.012 0.025 0.061 0.140 23.62.133.47"),
        R(r"-I", file=H + "curl_I_apple.txt"),
        R(r"%\{http_code\}", "200"),
        R(r"", "<html>ok</html>\n"),
    ],
    "nc": [R(r"-z", "Connection to 1.1.1.1 port 443 [tcp/https] succeeded!\n")],
    "sntp": [R(r"", file=H + "sntp.txt")],
    "traceroute": [R(r"", file=H + "traceroute.txt")],
    "scutil": [
        R(r"^--dns", file=H + "scutil_dns.txt"),
        R(r"^--proxy", file=H + "scutil_proxy.txt"),
        R(r"^--nc list", file=H + "scutil_nc.txt"),
        R(r"^--nc status Tailscale", "Connected\n"),
        R(r"^--nc status", "Disconnected\n"),
        R(r"^--nwi", file=H + "scutil_nwi.txt"),
        R(r"^--get ComputerName", "Test Mac\n"),
        R(r"^--get", "test-mac\n"),
    ],
    "log": [
        R(r"DHCP en0", DHCP_LOG_OK),
        R(r"nesessionmanager", NESM_CONNECTED),
        R(r"New flow: NEFlow", AG_FLOWS),
        R(r"", LOG_EMPTY),
    ],
    "pgrep": [
        # every running network-extension provider (ic_fix_ne_reset)
        R(r"^-lf /Library/SystemExtensions/", NE_PROCS),
        R(r"-l.*(?i:network-extension)","14017 /Library/SystemExtensions/108D08A6/com.adguard.mac.adguard.network-extension.systemextension/Contents/MacOS/com.adguard.mac.adguard.network-extension\n"),
        R(r"(?i:network-extension)", "14017\n"),
        R(r"-l.*(?i:adguard)", "12136 /Applications/Adguard.app/Contents/MacOS/Adguard\n"),
        R(r"(?i:adguard)", "12136\n"),
        R(r"-l.*mDNSResponder", "463 /usr/sbin/mDNSResponder\n"),
        R(r"mDNSResponder", "463\n"),
        R(r"airportd", "512\n"),
        R(r"-l.*configd", "345 /usr/libexec/configd\n"),
        R(r"configd", "345\n"),
        R(r"", rc=1),
    ],
    "systemextensionsctl": [R(r"^list", file=H + "sysext.txt")],
    "sw_vers": [R(r"-productVersion", "26.6.2\n"), R(r"-buildVersion", "25G83\n"), R(r"", file=H + "sw_vers.txt")],
    "system_profiler": [
        R(r"-json.*SPAirPortDataType|SPAirPortDataType.*-json", file=H + "system_profiler_air_json.txt"),
        R(r"SPAirPortDataType", file=H + "system_profiler_air.txt"),
    ],
    "pmset": [R(r"^-g$", file=H + "pmset_g.txt"), R(r"^-g log", "\n"), R(r"^-g", "\n")],
    "socketfilterfw": [
        R(r"--getglobalstate", file=H + "socketfilterfw.txt"),
        R(r"--getblockall", file=H + "socketfilterfw_block.txt"),
        R(r"--getstealthmode", "Firewall stealth mode is off\n"),
    ],
    "vpn": [R(r"state", file=H + "vpn_state.txt")],
    "Tailscale": [R(r"status --json", TAILSCALE_JSON), R(r"status", "100.101.102.103  test-mac  user@  macOS  -\n")],
    "tailscale": [R(r"status --json", TAILSCALE_JSON), R(r"status", "Tailscale is stopped.\n", rc=1)],
    "tcpdump": [R(r"^-r ", pass_=True), R(r"", "")],
    "python3": [
        # 60-intercept's NetworkExtension inventory (real output, this Mac)
        R(r"NEConfiguration", NE_INV),
        # 50-dns's getaddrinfo probe: python3 -I -c SCRIPT LIMIT NAME…
        R(r"getaddrinfo", per_arg={"from": 4, "out": "{arg}\tok\t16\t23.62.133.47\n"}),
        R(r"", **{"pass": True}),
    ],
    "last": [R(r"reboot", "reboot time                                Tue Dec  8 08:20\n\nwtmp begins Mon Dec  1 09:00\n")],
    "defaults": [R(r"^read com\.adguard", "1\n"), R(r"^read", rc=1, err="The domain/default pair does not exist\n")],
    "sysctl": [R(r"kern\.boottime", "{ sec = 1796746800, usec = 0 } Tue Dec  8 08:20:00 2026\n"), R(r"", rc=1)],
    "uptime": [R(r"", " 9:04  up 44 mins, 3 users, load averages: 2.10 2.40 2.55\n")],
    "pfctl": [R(r"", "No ALTQ support in kernel\nALTQ related functions disabled\n")],
    # State-changing tools: succeed silently (and are logged).
    "killall": [R(r"")], "pkill": [R(r"")], "open": [R(r"")],
    "osascript": [R(r"CoreWLAN", "on\x1f1\x1f-61\x1f-100\x1f173\x1f149\x1f2\x1f1\x1f\x1f\x1f4\n"), R(r"")],
    "launchctl": [R(r"^print system$", LAUNCHCTL_SYSTEM), R(r"")],
})
# "pass" can't be a Python keyword argument name; fix up the tcpdump -r rule.
for _r in HEALTHY.rules["tcpdump"]:
    if "pass_" in _r:
        _r["pass"] = _r.pop("pass_")


# ─── building blocks for faults ──────────────────────────────────────────────
def summary(method="DHCP", state="INIT", addr=None, mask=None, router=None, ll=None):
    """`ipconfig getsummary en0` in the same shape as the real one."""
    a = ""
    if addr:
        a = "      Addresses : <array> {\n        0 : %s\n      }\n" % addr
    m = "      SubnetMasks : <array> {\n        0 : %s\n      }\n" % mask if mask else ""
    r = "      Router : %s\n" % router if router else ""
    dhcp = "      DHCP : <dictionary> {\n        State : %s\n      }\n" % state if method == "DHCP" else ""
    llb = ""
    if ll:
        llb = ("    1 : <dictionary> {\n      Addresses : <array> {\n        0 : %s\n      }\n"
               "      ConfigMethod : LinkLocal\n      IsPublished : TRUE\n      ServiceID : LINKLOCAL-en0\n"
               "      SubnetMasks : <array> {\n        0 : 255.255.0.0\n      }\n    }\n" % ll)
    return ("<dictionary> {\n  BSSID : <redacted>\n  ConnectionID : 1\n  IPv4 : <array> {\n"
            "    0 : <dictionary> {\n%s      ConfigMethod : %s\n%s      IsPublished : TRUE\n%s"
            "      ServiceID : 00000000-0000-4000-8000-000000000002\n%s    }\n%s  }\n"
            "  IPv6 : <array> {\n    0 : <dictionary> {\n      ConfigMethod : Automatic\n    }\n  }\n"
            "  InterfaceType : WiFi\n  LinkStatusActive : TRUE\n  NetworkID : 1\n  SSID : <redacted>\n"
            "  Security : WPA2_PSK\n}\n" % (a, method, dhcp, r, m, llb))


def ifconfig_en0(inet="inet 10.20.3.37 netmask 0xfffffe00 broadcast 10.20.3.255", inet6=""):
    return ("en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500\n"
            "\toptions=6460<TSO4,TSO6,CHANNEL_IO,PARTIAL_CSUM,ZEROINVERT_CSUM>\n"
            "\tether 02:00:5e:00:00:01\n"
            "\tinet6 fe80::a:0:0:1d%en0 prefixlen 64 secured scopeid 0xe \n" + inet6 +
            ("\t%s\n" % inet if inet else "") +
            "\tnd6 options=201<PERFORMNUD,DAD>\n\tmedia: autoselect\n\tstatus: active\n")


LL = "169.254.13.155"
NO_ROUTE = [R(r"get ", rc=1, err=ROUTE_NOT_IN_TABLE)]
NETSTAT_NO_DEFAULT = ("Routing tables\n\nInternet:\nDestination        Gateway            Flags               Netif Expire\n"
                      "127                127.0.0.1          UCS                   lo0       \n"
                      "169.254            link#14            UCS                   en0      !\n")
# configd retrying right now (INIT waiting lines in the last seconds)
DHCP_LOG_TRYING = LOG_EMPTY + "".join(
    "{{T-%d}} Df configd[337:79d4de9] [com.apple.IPConfiguration:Server] DHCP en0: INIT waiting at %d for 2.0\n" % (t, 30 - t)
    for t in (28, 20, 12, 6, 3, 1))
# configd quiet for minutes (last attempt 4 min ago)
DHCP_LOG_QUIET = LOG_EMPTY + (
    "{{T-250}} Df configd[337:79d4de9] [com.apple.IPConfiguration:Server] DHCP en0: INIT\n"
    "{{T-249}} Df configd[337:79d4de9] [com.apple.IPConfiguration:Server] DHCP en0: INIT waiting at 0 for 1.4\n"
    "{{T-240}} Df configd[337:79d4de9] [com.apple.IPConfiguration:Server] DHCP en0: status = 'no server'\n")

# The Mac has only a self-assigned address and DHCP is failing; what the wire
# shows is up to the scenario (tcpdump replays one capture).
NOADDR = HEALTHY.override("dhcp-noaddr-base", rules={
    "ifconfig": [R(r"^en0$", ifconfig_en0("inet %s netmask 0xffff0000 broadcast 169.254.255.255" % LL))],
    "ipconfig": [
        R(r"^getsummary en0$", summary(state="INIT", ll=LL)),
        R(r"^getifaddr en0$", LL + "\n"),
        R(r"^getoption en0 ", rc=1), R(r"^getpacket en0$", rc=1),
    ],
    "networksetup": [R(r"^-getinfo Wi-Fi", "DHCP Configuration\nIP address: %s\nSubnet mask: 255.255.0.0\n"
                                           "Router: none\nClient ID: \nIPv6: Automatic\nIPv6 IP address: none\n"
                                           "IPv6 Router: none\nWi-Fi ID: 02:00:5e:00:01:4e\n" % LL)],
    "route": NO_ROUTE,
    "netstat": [R(r"-rn?\s*-f inet$|-f inet -rn?$|^-rn$|^-nr$", NETSTAT_NO_DEFAULT)],
    "arp": [R(r"10\.20\.2\.1$", "? (10.20.2.1) at (incomplete) on en0 ifscope [ethernet]\n", rc=1)],
    "log": [R(r"DHCP en0", DHCP_LOG_TRYING)],
    "tcpdump": [R(r"(^| )-i ", replay="dhcp/empty.pcap")],
})


def noaddr(name, pcap, log=None, doc=""):
    rules = {"tcpdump": [R(r"(^| )-i ", replay=pcap)]}
    if log is not None:
        rules["log"] = [R(r"DHCP en0", log)]
    return NOADDR.override(name, rules=rules, doc=doc)


DIG_DEAD = R(r"", DIG_TIMEOUT, rc=9)
PY_LOOKUP_TIMEOUT = R(r"getaddrinfo", per_arg={"from": 4, "out": "{arg}\ttimeout\t6000\t-\n"})
CURL_HTTP_FAIL = R(r"%\{http_code\} %\{time_namelookup\}", "000 0.012 0.000 0.000 6.002 ",
                   rc=28, err="curl: (28) Connection timed out after 6002 milliseconds\n")
IPV6_EN0 = "\tinet6 2600:1012:b0a2:1c5e:1cd2:6f3e:5ab1:9c01 prefixlen 64 autoconf secured \n"
NETSTAT6_EN0 = ("Routing tables\n\nInternet6:\nDestination                             Gateway                                 Flags               Netif Expire\n"
                "default                                 fe80::%en0                              UGcg                  en0       \n")

# ─── one scenario per verdict code ───────────────────────────────────────────
# code: expected first verdict; why: regexes the "Broken:" line must match;
# yes_only: dry-run lines that must appear with --yes and NOT without (confirm).
FAULTS = []


def fault(code, scen, why=(), yes_only=(), **kw):
    FAULTS.append(dict(code=code, scen=scen, why=list(why), yes_only=list(yes_only), **kw))


# 20-dhcp — incident 3 is the DHCP_REPLIES_DROPPED one (real capture, real log).
INCIDENT3 = NOADDR.override("incident3-replies-dropped", doc="8 Dec 2026: router offers, Mac ignores, 169.254", rules={
    "log": [R(r"DHCP en0", file=I3 + "configd_live.log")],
    "tcpdump": [R(r"(^| )-i ", replay="wtf_12-8-26.pcapng")],
})
fault("DHCP_REPLIES_DROPPED", INCIDENT3,
      why=[r"(?i)router IS answering", r"10\.20\.3\.37", r"(?i)NOT the router"],
      yes_only=[r"networksetup -setmanual Wi-Fi 10\.20\.3\.37 255\.255\.254\.0 10\.20\.2\.1"])
# Incident 3 with "admin rights": the shim's sudo never runs anything, but a
# rule may answer for it, so `sudo networksetup …` (and `sudo -n true`)
# "succeed" while every other sudo call is refused. Used for a real (not dry)
# run where the static IP gets set, the re-check still fails, and it is undone.
INCIDENT3_STATIC_FAKE_SUDO = INCIDENT3.override("incident3-static-fake-sudo", rules={
    "sudo": [R(r"^-n true$"), R(r"^networksetup -(setmanual|setdnsservers|setdhcp) ")]})
fault("DHCP_NO_OFFER", noaddr("dhcp-no-offer", "dhcp/no_offer.pcap"), why=[r"(?i)nothing came back", r"(?i)router"])
fault("DHCP_NAK", noaddr("dhcp-nak", "dhcp/nak.pcap"), why=[r"(?i)refused", r"NAK"])
fault("DHCP_IP_CONFLICT", noaddr("dhcp-conflict", "dhcp/conflict.pcap"), why=[r"(?i)already using"])
fault("DHCP_CLIENT_SILENT", noaddr("dhcp-client-silent", "dhcp/empty.pcap", DHCP_LOG_TRYING),
      why=[r"(?i)isn't putting any requests", r"(?i)not the router"])
fault("DHCP_NO_ADDRESS", noaddr("dhcp-no-address", "dhcp/empty.pcap", DHCP_LOG_QUIET),
      why=[r"(?i)no usable IPv4 address"])
fault("DHCP_MANUAL_MISCONFIG", HEALTHY.override("dhcp-manual-no-router", rules={
    "ipconfig": [R(r"^getsummary en0$", summary(method="Manual", state=None, addr="10.0.0.50", mask="255.255.255.0")),
                 R(r"^getoption en0 router$", rc=1), R(r"^getpacket en0$", rc=1)],
    "ifconfig": [R(r"^en0$", ifconfig_en0("inet 10.0.0.50 netmask 0xffffff00 broadcast 10.0.0.255"))],
    "networksetup": [R(r"^-getinfo Wi-Fi", "Manual Configuration\nIP address: 10.0.0.50\nSubnet mask: 255.255.255.0\n"
                                           "Router: none\nIPv6: Automatic\nWi-Fi ID: 02:00:5e:00:01:4e\n")],
}), why=[r"(?i)manual IP", r"10\.0\.0\.50"], yes_only=[r"networksetup -setdhcp Wi-Fi"])

# 30-route
fault("ROUTE_NO_DEFAULT", HEALTHY.override("route-no-default", rules={"route": NO_ROUTE}),
      why=[r"(?i)no default route", r"10\.20\.2\.1"])
EN8_LL = "en8: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500\n\tether 02:00:5e:00:01:4f\n\tinet 169.254.50.2 netmask 0xffff0000 broadcast 169.254.255.255\n\tstatus: active\n"
fault("ROUTE_WRONG_SERVICE_ORDER", HEALTHY.override("route-dead-service-first", rules={
    "route": [R(r"get (default|1\.1\.1\.1)$", route_get(gw="169.254.50.1", iface="en8"))],
    "ifconfig": [R(r"^en8$", EN8_LL)],
    "ipconfig": [R(r"^getifaddr en8$", "169.254.50.2\n")],
}), why=[r"RNDIS/Ethernet Gadget", r"(?i)service order"])
fault("ROUTE_SUBNET_MISMATCH", HEALTHY.override("route-subnet-mismatch", rules={
    "route": [R(r"get (default|1\.1\.1\.1)$", route_get(gw="10.0.0.1"))],
}), why=[r"10\.0\.0\.1", r"(?i)outside"])
fault("ROUTE_GATEWAY_DOWN", HEALTHY.override("route-gateway-down", rules={
    "arp": [R(r"10\.20\.2\.1$", "? (10.20.2.1) at (incomplete) on en0 ifscope [ethernet]\n", rc=1)],
    "ping": [R(r"10\.20\.2\.1$", ping_dead("10.20.2.1", 1), rc=2)],
    "tcpdump": [GW_CAP_SILENT],
}), why=[r"10\.20\.2\.1", r"(?i)no ARP reply"])
# The router went silent with its ARP entry still cached: the capture (which
# then also listens for its MAC) sees only netfix's own request.
fault("ROUTE_GATEWAY_DOWN", HEALTHY.override("route-gateway-silent-cached", rules={
    "ping": [R(r"10\.20\.2\.1$", ping_dead("10.20.2.1", 1), rc=2)],
    "tcpdump": [GW_CAP_SILENT],
}), id="ROUTE_GATEWAY_DOWN_silent_cached",
      why=[r"10\.20\.2\.1", r"(?i)isn't answering right now", r"(?i)seen recently"])
fault("ROUTE_VPN_HIJACK", HEALTHY.override("route-tailscale-exit-dead", rules={
    "route": [R(r"get (default|1\.1\.1\.1)$", route_get(gw="100.100.100.100", iface="utun4"))],
    "ifconfig": [R(r"^utun4$", "utun4: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1280\n\tinet 100.101.102.103 --> 100.101.102.103 netmask 0xffffffff\n")],
    "Tailscale": [R(r"status --json", '{"BackendState":"Running","Self":{"TailscaleIPs":["100.101.102.103"]},'
                                      '"ExitNodeStatus":{"ID":"n1","Online":false,"TailscaleIPs":["100.88.1.2/32"]}}\n')],
    "ping": [R(r"-b en0", ping_ok(n=1)), R(r"(1\.1\.1\.1|8\.8\.8\.8|9\.9\.9\.9)$", ping_dead(n=1), rc=2)],
    "curl": [R(r"--interface en0 .*https://(1\.1\.1\.1|8\.8\.8\.8)/$", "301"),
             R(r"https://(1\.1\.1\.1|8\.8\.8\.8)/$", "000", rc=28)],
}), why=[r"Tailscale", r"utun4"], yes_only=[r"scutil --nc stop Tailscale|set --exit-node="])
fault("ROUTE_MTU_BLACKHOLE", HEALTHY.override("route-mtu-blackhole", rules={
    "ping": [R(r"-D -s (1[3-4]\d\d)\b", ping_dead(n=1), rc=2), R(r"-D -s", ping_ok(n=1))],
}), why=[r"(?i)big packets", r"\d{3,4} bytes"], yes_only=[r"networksetup -setMTU en0"])

# 40-internet
INET_DEAD = [R(r"(1\.1\.1\.1|8\.8\.8\.8|9\.9\.9\.9)$", ping_dead(), rc=2)]
fault("NET_NO_INTERNET", HEALTHY.override("internet-down", rules={
    "ping": INET_DEAD,
    "dig": [R(r"@(1\.1\.1\.1|8\.8\.8\.8)", DIG_TIMEOUT, rc=9)],
    "curl": [R(r"http://1\.(1\.1\.1|0\.0\.1)/|captive\.apple\.com", "000 ", rc=28,
               err="curl: (28) Connection timed out after 3001 milliseconds\n")],
    "nc": [R(r"", rc=1)],
    "traceroute": [R(r"", " 1  10.20.2.1  3.1 ms\n 2  *\n 3  *\n")],
    # the probes demonstrably left the Mac, and nothing came back
    "tcpdump": [R(INET_CAP, probe_wire(), err=TCPDUMP_LISTENING)],
}), why=[r"(?i)router.*answers", r"(?i)nothing past it", r"(?i)requests leave this Mac .*not one answer come back"])
fault("NET_CAPTIVE_PORTAL", HEALTHY.override("captive-portal", rules={
    "curl": [R(r"-i .*captive\.apple\.com", "HTTP/1.1 302 Found\r\nLocation: https://portal.example.net/login?x=1\r\nContent-Length: 0\r\n\r\n")],
}), why=[r"(?i)sign-in", r"portal\.example\.net"], yes_only=[])
fault("NET_PACKET_LOSS", HEALTHY.override("internet-loss", rules={
    "ping": [R(r"-c 10 .*(1\.1\.1\.1|8\.8\.8\.8|9\.9\.9\.9)$", ping_ok(n=10, avg=80, loss=50))],
}), why=[r"50% of pings", r"(?i)not this Mac"])
fault("NET_CLOCK_SKEW", HEALTHY.override("clock-skew", rules={
    "sntp": [R(r"", "+7200.123456 +/- 0.010000 time.apple.com 17.253.83.251\n")],
}), why=[r"2 h", r"(?i)behind"], yes_only=[r"sntp -sS"], no_confirm=[r"sntp -sS"])

# 50-dns
fault("DNS_LOCAL_PATH", HEALTHY.override("dns-local-path", rules={"python3": [PY_LOOKUP_TIMEOUT]}),
      why=[r"(?i)direct DNS to 1\.1\.1\.1 works", r"(?i)something on this Mac"])
fault("DNS_BAD_SERVERS", HEALTHY.override("dns-bad-servers", rules={
    "python3": [PY_LOOKUP_TIMEOUT],
    "dig": [R(r"@10\.20\.2\.1", DIG_TIMEOUT, rc=9)],
}), why=[r"10\.20\.2\.1", r"(?i)public DNS .*works"])
fault("DNS_ALL_BLOCKED", HEALTHY.override("dns-all-blocked", rules={
    "python3": [PY_LOOKUP_TIMEOUT], "dig": [DIG_DEAD], "dscacheutil": [R(r"", "")],
}), why=[r"(?i)no DNS works at all"])
fault("DNS_HOSTS_OVERRIDE", HEALTHY.override("dns-hosts-pin", env={"DNS_HOSTS_FILE": "{HOME}/hosts"}, files={
    "hosts": "127.0.0.1\tlocalhost\n255.255.255.255\tbroadcasthost\n::1 localhost\n0.0.0.0 www.google.com\n",
}), why=[r"/etc/hosts", r"www\.google\.com"])
fault("DNS_RESOLVER_FILE", HEALTHY.override("dns-resolver-file", env={"DNS_RESOLVER_DIR": "{HOME}/resolver"}, files={
    "resolver/com": "nameserver 10.9.9.9\n",
}, rules={"dig": [R(r"@10\.9\.9\.9", DIG_TIMEOUT, rc=9)], "python3": [PY_LOOKUP_TIMEOUT]}), why=[r"10\.9\.9\.9", r"(?i)\*\.com"])
fault("DNS_SLOW", HEALTHY.override("dns-slow", rules={
    "python3": [R(r"getaddrinfo", per_arg={"from": 4, "out": "{arg}\tok\t4500\t23.62.133.47\n"})],
}), why=[r"4500 ms", r"(?i)this Mac"])

# 70-http
fault("HTTP_APP_PATH", HEALTHY.override("http-app-path", rules={"curl": [CURL_HTTP_FAIL]}),
      why=[r"(?i)web connections don't get through", r"AdGuard"])
fault("HTTP_TLS", HEALTHY.override("http-tls-adguard-cert", rules={"curl": [
    R(r"-sv -k", "", err="*  subject: CN=www.apple.com\n*  issuer: C=US; O=AdGuard; CN=AdGuard Personal CA\n"),
    R(r"%\{http_code\} %\{time_namelookup\}.*https://", "000 0.012 0.025 0.000 0.060 23.62.133.47", rc=60,
      err="curl: (60) SSL certificate problem: unable to get local issuer certificate\n"),
]}), why=[r"AdGuard", r"(?i)certificate"])
fault("HTTP_IPV6_PATH", HEALTHY.override("http-ipv6-broken", rules={
    "ifconfig": [R(r"^en0$", ifconfig_en0(inet6=IPV6_EN0))],
    "netstat": [R(r"-rn?\s*-f inet6|-f inet6 -rn?", NETSTAT6_EN0)],
    "ping6": [R(r"", ping_ok("2606:4700:4700::1111", n=3))],
    "curl": [R(r"%\{http_code\} %\{time_namelookup\}.* -6 ", "000 0.010 0.000 0.000 5.001 ", rc=28,
               err="curl: (28) Connection timed out after 5001 milliseconds\n")],
}), why=[r"IPv6", r"(?i)loads? over IPv4|forced onto IPv4"], yes_only=[r"networksetup -setv6off"])
fault("HTTP_ENV_PROXY", HEALTHY.override("http-env-proxy", env={"https_proxy": "http://127.0.0.1:9"}, rules={
    "curl": [R(r" -x ", "000 0.000 0.000 0.000 0.001 ", rc=7,
               err="curl: (7) Failed to connect to 127.0.0.1 port 9 after 0 ms: Couldn't connect to server\n")],
}), why=[r"https_proxy", r"(?i)terminal tools"])
fault("HTTP_SLOW", HEALTHY.override("http-slow", rules={
    "curl": [R(r"%\{http_code\} %\{time_namelookup\}", "200 0.012 0.025 0.061 11.500 23.62.133.47")],
}), why=[r"11\.50 s"])

# 60-intercept
TCP_DEAD = R(r"%\{http_code\}.*http://1\.(1\.1\.1|0\.0\.1)/cdn-cgi/trace", "000", rc=28)
SYN_NONE = R(r"-l -c 1", "", sleep=3)          # tcpdump sees no SYN leave the Mac
SYN_OUT = R(r"-l -c 1", "{{T+0}} IP 10.20.3.37.50123 > 1.1.1.1.80: Flags [S], seq 1, win 65535, length 0\n")
AG_QUIT = {"pgrep": [R(r"(?i)adguard", rc=1)], "log": [R(r"nesessionmanager", NESM_DISCONNECTED)]}


def _merge(*dicts):
    out = {}
    for d in dicts:
        for k, v in d.items():
            out[k] = out.get(k, []) + list(v)
    return out


fault("PROXY_ADGUARD_WEDGED", HEALTHY.override("adguard-wedged", rules={
    "curl": [TCP_DEAD], "tcpdump": [SYN_NONE],
    "log": [R(r"<-> 1\.1\.1\.1:80", LOG_EMPTY + "{{T-2}} Df com.adguard.mac.adguard.network-extension[10246:914b6] "
              "[com.apple.networkextension:] (1): New flow: NEFlow type = stream, app = curl, 10.20.3.37:0 <-> 1.1.1.1:80, interface = en0\n")],
}), why=[r"(?i)AdGuard's proxy is wedged", r"(?i)answers? ping/DNS"], yes_only=[])
# AdGuard's DoH upstream dead and the Mac's lookups failing: 50-dns stops first
# with DNS_LOCAL_PATH, whose ladder diagnoses the upstream (60-intercept,
# prio 25). PROXY_ADGUARD_UPSTREAM itself is only raised in theory (620 stays
# a warning while lookups work), see THEORY_ONLY.
fault("DNS_LOCAL_PATH", HEALTHY.override("adguard-upstream", rules={
    "curl": [R(r"application/dns-message", "000", rc=28)],
    "python3": [PY_LOOKUP_TIMEOUT],
}), why=[r"(?i)something on this Mac", r"AdGuard"], id="DNS_LOCAL_PATH_adguard_upstream",
      ladder_has=["ic_fix_upstream_diagnose"])
THEORY_ONLY = ["PROXY_ADGUARD_UPSTREAM"]
fault("PROXY_CISCO_VPN", HEALTHY.override("cisco-vpn-swallows", rules=_merge(AG_QUIT, {
    "curl": [TCP_DEAD], "tcpdump": [SYN_NONE],
    "vpn": [R(r"state", "  >> state: Connected\n  >> notice: Connected to vpn.example.edu.\n")],
})), why=[r"(?i)VPN \(Cisco Secure Client\)", r"(?i)connected"], yes_only=[r"(?i)vpn disconnect|disconnect"])
fault("PROXY_TAILSCALE_EXIT", HEALTHY.override("tailscale-exit-offline", rules={
    "Tailscale": [R(r"status --json", '{"BackendState":"Running","Self":{"TailscaleIPs":["100.101.102.103"]},'
                                      '"ExitNodeStatus":{"ID":"n1","Online":false,"TailscaleIPs":["100.88.1.2/32"]},'
                                      '"Peer":{"k1":{"DNSName":"homebox.tail1234.ts.net.","HostName":"homebox","ExitNode":true}}}\n')],
    "curl": [TCP_DEAD], "tcpdump": [SYN_OUT],
}), why=[r"homebox", r"(?i)exit node"], yes_only=[r"set --exit-node="])
fault("PROXY_SYSTEM_PROXY", HEALTHY.override("system-proxy-dead", rules={
    "scutil": [R(r"^--proxy", "<dictionary> {\n  ExceptionsList : <array> {\n    0 : *.local\n  }\n  HTTPEnable : 1\n"
                               "  HTTPPort : 3128\n  HTTPProxy : 10.0.0.9\n  HTTPSEnable : 0\n}\n")],
    "nc": [R(r"10\.0\.0\.9", rc=1)],
    "networksetup": [R(r"^-getwebproxy Wi-Fi$", "Enabled: Yes\nServer: 10.0.0.9\nPort: 3128\nAuthenticated Proxy Enabled: 0\n")],
}), why=[r"10\.0\.0\.9:3128", r"(?i)proxy"], yes_only=[r"networksetup -setwebproxystate"])
fault("PROXY_PF_BLOCK", HEALTHY.override("pf-blocks", env={"NETFIX_SUDO_CACHED": "1"}, rules={
    "sudo": [R(r"^-n true$"), R(r"^-n pfctl -s info", "Status: Enabled for 0 days 00:10:00           Debug: Urgent\n"),
             R(r"^-n pfctl -a \* -sr", "block drop out quick proto tcp all\n")],
    "curl": [TCP_DEAD], "tcpdump": [SYN_NONE],
}), why=[r"(?i)packet filter"], yes_only=[r"pfctl -d"])
# Same block, found without admin rights: /etc/pf.conf loads it (check 660).
fault("PROXY_PF_BLOCK", HEALTHY.override("pf-conf-blocks", env={"NETFIX_PF_CONF": "{HOME}/pf.conf"},
    files={"pf.conf": open(os.path.join(FIXTURES, H + "pf.conf")).read() + "block drop out quick proto tcp to any port 80\n"},
    rules=_merge(AG_QUIT, {
        "python3": [R(r"NEConfiguration", NE_INV_NO_CISCO)],
        "curl": [TCP_DEAD], "tcpdump": [SYN_NONE],
    })), why=[r"(?i)pf\.conf", r"(?i)blocking rules"], yes_only=[], id="PROXY_PF_BLOCK_conf")
fault("PROXY_FIREWALL_BLOCKALL", HEALTHY.override("firewall-blockall", rules=_merge(AG_QUIT, {
    "socketfilterfw": [R(r"--getglobalstate", "Firewall is enabled. (State = 1)\n"),
                       R(r"--getblockall", "Firewall has block all state set to enabled.\n")],
    "python3": [R(r"NEConfiguration", NE_INV_NO_CISCO)],
    "curl": [TCP_DEAD], "tcpdump": [SYN_NONE],
})), why=[r"(?i)block all"], yes_only=[r"socketfilterfw --setblockall off"])
fault("PROXY_UNKNOWN_FILTER", HEALTHY.override("unknown-filter", rules=_merge(AG_QUIT, {
    "python3": [R(r"NEConfiguration", NE_INV_NO_CISCO + "ContentFilter\tLittle Snitch\tat.obdev.littlesnitch\t1\t\n")],
    "curl": [TCP_DEAD], "tcpdump": [SYN_NONE],
})), why=[r"Little Snitch"])
fault("PROXY_PRIVATE_RELAY", HEALTHY.override("private-relay-failing", rules={
    "python3": [R(r"NSPServiceStatusManagerInfo", "1\t1\tExampleNet\n")],
    "log": [R(r"mask\.icloud\.com", LOG_EMPTY + "".join(
        "{{T-%d}} Df networkserviceproxy[512:1a2b] [com.apple.networkserviceproxy:] Proxy connection to "
        "mask.icloud.com failed: timed out\n" % t for t in (500, 300, 200, 100, 40, 10)))],
}), why=[r"(?i)Private Relay"])

# ─── 10-link ─────────────────────────────────────────────────────────────────
import os as _os
import re as _re

with open(_os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "fixtures", H + "ifconfig.txt")) as _fh:
    IFCONFIG_ALL = _fh.read()


def ifconfig_all(en0=None, extra=""):
    """The real `ifconfig` (all interfaces) with en0's block replaced."""
    text = IFCONFIG_ALL
    if en0 is not None:
        text = _re.sub(r"(?ms)^en0: flags=.*?(?=^\S)", lambda m: en0, text)
    return text + extra


def en0_rules(block):
    return [R(r"^en0$", block), R(r"^(-a)?$", ifconfig_all(block))]


JXA = "\x1f".join  # osascript -l JavaScript CoreWLAN snapshot, US-separated
JXA_OK = JXA(["on", "1", "-61", "-100", "173", "149", "2", "1", "", "", "4"]) + "\n"
EN0_UNJOINED = ("en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500\n"
                "\toptions=6460<TSO4,TSO6,CHANNEL_IO,PARTIAL_CSUM,ZEROINVERT_CSUM>\n\tether 02:00:5e:00:00:01\n"
                "\tnd6 options=201<PERFORMNUD,DAD>\n\tmedia: autoselect (<unknown type>)\n\tstatus: inactive\n")
UNJOINED = {
    "ifconfig": en0_rules(EN0_UNJOINED),
    "osascript": [R(r"CoreWLAN", JXA(["on", "1", "0", "0", "0", "", "", "", "", "", "0"]) + "\n")],
    "ipconfig": [R(r"^getifaddr en0$", rc=1), R(r"^getsummary en0$", "<dictionary> {\n  InterfaceType : WiFi\n  LinkStatusActive : FALSE\n}\n"),
                 R(r"^getoption en0 ", rc=1), R(r"^getpacket en0$", rc=1)],
    "route": NO_ROUTE,
    "log": [R(r"airportd", LOG_EMPTY)],
}
WIFI_OFF = HEALTHY.override("wifi-off", rules=_merge(UNJOINED, {
    "networksetup": [R(r"^-getairportpower", "Wi-Fi Power (en0): Off\n")],
    "osascript": [R(r"CoreWLAN", JXA(["off", "1", "0", "0", "0", "", "", "", "", "", "0"]) + "\n")],
}))
fault("LINK_WIFI_OFF", WIFI_OFF, why=[r"(?i)Wi-Fi is turned off"], yes_only=[r"networksetup -setairportpower en0 on"], no_confirm=[r"networksetup -setairportpower en0 on"])
fault("LINK_NOT_ASSOCIATED", HEALTHY.override("wifi-not-joined", rules=UNJOINED),
      why=[r"(?i)isn't connected to any network"], yes_only=[r"(?i)airportd"])
fault("LINK_AUTH_FAILED", HEALTHY.override("wifi-bad-password", rules=_merge({
    "log": [R(r"airportd", LOG_EMPTY + "{{T-60}} Df airportd[512:1a2b] [com.apple.wifi:] Auto-join association failed due to incorrect password for network <redacted>\n"
                                       "{{T-59}} Df airportd[512:1a2b] [com.apple.wifi:] AUTO-JOIN: Join FAILED (duration=1.2s, error=-3924)\n")],
}, UNJOINED)), why=[r"(?i)password"])
fault("LINK_WIFI_STACK_WEDGED", HEALTHY.override("wifi-airportd-dead", rules=_merge({
    "pgrep": [R(r"airportd", rc=1)],
    "networksetup": [R(r"^-getairportpower", "Error: unable to communicate with the Wi-Fi service.\n", rc=1)],
}, UNJOINED)), why=[r"airportd"], yes_only=[r"(?i)airportd"])
_HW_NO_WIFI = "\n".join(b for b in open(_os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "fixtures", H + "ns_hwports.txt")).read().split("\n\n") if "Wi-Fi" not in b) + "\n"
fault("LINK_NO_WIFI_HW", HEALTHY.override("no-wifi-hardware", rules=_merge({
    "networksetup": [R(r"^-listallhardwareports", _HW_NO_WIFI), R(r"^-getairportpower", "en0 is not a Wi-Fi interface.\n** Error: Error obtaining wireless information.\n", rc=4)],
    "osascript": [R(r"CoreWLAN", "NOIF\n")],
    "ipconfig": [R(r"^getsummary en\d+$", rc=1)],
}, UNJOINED, {"networksetup": [R(r"^-getinfo $", "** Error: The parameters were not valid.\n", rc=4)]})), why=[r"(?i)Wi-Fi hardware"],
      facts=False)  # 10-link sets no fact when no adapter qualifies (its "Ethernet Adapter (enN)" ports count as peers)
EN11_DEAD = ("en11: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500\n\tether 02:00:5e:00:01:50\n"
             "\tinet 169.254.77.3 netmask 0xffff0000 broadcast 169.254.255.255\n\tmedia: autoselect (none)\n\tstatus: inactive\n")
_HW_PLUS_EN11 = open(_os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "fixtures", H + "ns_hwports.txt")).read().rstrip("\n") + \
    "\n\nHardware Port: USB 10/100/1G/2.5G LAN\nDevice: en11\nEthernet Address: 02:00:5e:00:01:50\n\nVLAN Configurations\n===================\n"
fault("LINK_WRONG_INTERFACE", HEALTHY.override("wrong-adapter", rules={
    "networksetup": [R(r"^-listallhardwareports", _HW_PLUS_EN11)],
    "ifconfig": [R(r"^(-a)?$", ifconfig_all(extra=EN11_DEAD)), R(r"^en11$", EN11_DEAD)],
    "route": [R(r"get (default|1\.1\.1\.1)$", route_get(gw="169.254.77.1", iface="en11"))],
    "ipconfig": [R(r"^getifaddr en11$", "169.254.77.3\n")],
}), why=[r"USB 10/100/1G/2\.5G LAN", r"en11"], yes_only=[r"networksetup -setnetworkserviceenabled"])
fault("LINK_WEAK_SIGNAL", HEALTHY.override("weak-signal", rules={
    "osascript": [R(r"CoreWLAN", JXA(["on", "1", "-88", "-95", "6", "149", "2", "1", "", "", "4"]) + "\n")],
    "ping": [R(r"-b en0 -c 4", "PING 10.20.2.1 (10.20.2.1): 56 data bytes\n\n--- 10.20.2.1 ping statistics ---\n"
                               "4 packets transmitted, 0 packets received, 100.0% packet loss\n", rc=2)],
}), why=[r"-88 dBm", r"(?i)too weak"])


# ─── 10 Dec 2026: the Mac loses what reaches its Wi-Fi ───────────────────────
MAC_SIDE_LADDER = ["dhcp_fix_rearm", "ic_fix_adguard_restart", "dhcp_fix_bounce_iface", "ic_fix_cisco_inbound_suspect",
                   "dhcp_fix_restart_configd", "ic_fix_ne_reset", "dhcp_fix_static_from_offer", "dhcp_fix_tell_reboot"]
# The no-reboot rungs, each asking first (absent when confirm() says no).
NO_REBOOT_YES = [r"sudo ipconfig set en0 NONE", r"sudo ifconfig en0 down", r"sudo ifconfig en0 up",
                 r"sudo killall -TERM configd"] + [
    r"sudo launchctl kickstart -k system/NetworkExtension\.%s\.%s$" % (_re.escape(b), _re.escape(v)) for b, v in NE_LABELS.items()]

# 30-route: ping to the router fails, yet its echo reply is on the wire 4 ms
# after our request.
GW_ECHO_ON_WIRE = ("{{E+0}}.100000 IP 10.20.3.37 > 10.20.2.1: ICMP echo request, id 4242, seq 0, length 64\n"
                   "{{E+0}}.104000 IP 10.20.2.1 > 10.20.3.37: ICMP echo reply, id 4242, seq 0, length 64\n")
# Both pings fail (the plain one, and the sized one sent while capturing).
GW_PINGS_DEAD = [R(r"-b en0 10\.20\.2\.1$", ping_dead("10.20.2.1", 1), rc=2)]
MAC_INBOUND = HEALTHY.override("mac-inbound-dropped", rules={
    "ping": GW_PINGS_DEAD,
    "tcpdump": [R(GW_CAP, GW_ECHO_ON_WIRE, err=TCPDUMP_LISTENING)],
})
fault("MAC_INBOUND_DROPPED", MAC_INBOUND, why=[r"(?i)incoming packets are being lost inside this Mac", r"10\.20\.2\.1", r"within 4 ms",
         r"(?i)router and the internet provider are fine"], ladder_has=MAC_SIDE_LADDER, yes_only=NO_REBOOT_YES)

# Not the Mac: a router echo reply that matches no request netfix captured
# (a late answer to the first ping, another program's ping), or one that came
# after ping had stopped waiting, only proves the router is alive.
NOT_BLAMED = []
NOT_BLAMED.append(dict(id="gw-unmatched-echo", not_codes=["MAC_INBOUND_DROPPED"], healthy=True,
    want=[r"(?i)router 10\.20\.2\.1 answers right now \(fresh traffic"],
    scen=HEALTHY.override("gw-unmatched-echo", rules={
        "ping": GW_PINGS_DEAD,
        "tcpdump": [R(GW_CAP, "{{E+0}}.104000 IP 10.20.2.1 > 10.20.3.37: ICMP echo reply, id 999, seq 0, length 64\n",
                      err=TCPDUMP_LISTENING)]})))
NOT_BLAMED.append(dict(id="gw-late-echo", not_codes=["MAC_INBOUND_DROPPED"], healthy=True,
    want=[r"(?i)router 10\.20\.2\.1 answers right now \(fresh traffic"],
    scen=HEALTHY.override("gw-late-echo", rules={
        "ping": GW_PINGS_DEAD,
        "tcpdump": [R(GW_CAP, "{{E+0}}.100000 IP 10.20.3.37 > 10.20.2.1: ICMP echo request, id 4242, seq 0, length 64\n"
                              "{{E+2}}.200000 IP 10.20.2.1 > 10.20.3.37: ICMP echo reply, id 4242, seq 0, length 64\n",
                      err=TCPDUMP_LISTENING)]})))

# The internet is "down" for every probe (as in NET_NO_INTERNET)…
INET_ALL_FAIL = {
    "ping": INET_DEAD,
    "dig": [R(r"@(1\.1\.1\.1|8\.8\.8\.8)", DIG_TIMEOUT, rc=9)],
    "curl": [R(r"http://1\.(1\.1\.1|0\.0\.1)/|captive\.apple\.com", "000 ", rc=28,
               err="curl: (28) Connection timed out after 3001 milliseconds\n")],
    "nc": [R(r"", rc=1)],
    "traceroute": [R(r"", " 1  *\n 2  *\n 3  *\n")],
}
# …but the replies were on the wire: the Mac dropped them (40-internet).
fault("MAC_INBOUND_DROPPED", HEALTHY.override("mac-inbound-dropped-inet", rules=_merge({
    "tcpdump": [R(INET_CAP, probe_wire(replies=True), err=TCPDUMP_LISTENING)],
}, INET_ALL_FAIL)), why=[r"(?i)incoming packets are being lost inside this Mac", r"3 ping replies from the internet"],
      id="MAC_INBOUND_DROPPED_inet", ladder_has=MAC_SIDE_LADDER, yes_only=NO_REBOOT_YES)

# …and the probes never left: no route out, macOS has no IPv4 state (the
# 10 Dec run: `sendto: No route to host`, `scutil --nwi`: No IPv4 states found).
PING_NO_ROUTE = ("PING {h} ({h}): 56 data bytes\nping: sendto: No route to host\n\n--- {h} ping statistics ---\n"
                 "10 packets transmitted, 0 packets received, 100.0% packet loss\n")
NWI_NO_IPV4 = ("Network information\n\nIPv4 network interface information\n   No IPv4 states found\n"
               "   REACH : flags 0x00000000 (Not Reachable)\n\nIPv6 network interface information\n"
               "   No IPv6 states found\n   REACH : flags 0x00000000 (Not Reachable)\n\nNetwork interfaces: en0\n")
MAC_PROBES = HEALTHY.override("mac-probes-not-sent", rules=_merge({
    "ping": [R(r"(1\.1\.1\.1|8\.8\.8\.8|9\.9\.9\.9)$", PING_NO_ROUTE.replace("{h}", "{{ARG8}}"), rc=2)],
    "curl": [R(r"captive\.apple\.com", "", rc=6, err="curl: (6) Could not resolve host: captive.apple.com\n"),
             R(r"http://1\.(1\.1\.1|0\.0\.1)/", "000 ", rc=7, err="curl: (7) Failed to connect to 1.1.1.1 port 80\n")],
    "tcpdump": [R(INET_CAP, "", err=TCPDUMP_LISTENING)],
    "scutil": [R(r"^--nwi", NWI_NO_IPV4)],
}, INET_ALL_FAIL))
fault("MAC_PROBES_NOT_SENT", MAC_PROBES, why=[r"(?i)never left this Mac", r"(?i)not the router or the internet provider",
                         r"No IPv4 states found"], ladder_has=MAC_SIDE_LADDER, yes_only=NO_REBOOT_YES)
# The verdict flips mid-run: MAC_INBOUND_DROPPED (the router's echo reply is
# lost) until the first rung that reads launchd's job list, then the router
# answers and MAC_PROBES_NOT_SENT shows. The rungs both codes share must not
# run twice.
MAC_CODE_FLIPS = MAC_PROBES.override("mac-code-flips", rules={
    "ping": [R(r"-b en0 10\.20\.2\.1$", HEALTHY.rules["ping"][-1]["out"], if_flag="flipped")] + GW_PINGS_DEAD,
    "tcpdump": [R(GW_CAP, GW_ECHO_ON_WIRE, err=TCPDUMP_LISTENING)],
    "launchctl": [R(r"^print system$", LAUNCHCTL_SYSTEM, touch=["flipped"])],
})

# A real outage on a busy Mac: tcpdump attaches only after the probes went out
# (it says "listening" 4 s late, its capture is empty). That proves nothing:
# not MAC_PROBES_NOT_SENT, and NET_NO_INTERNET must not claim it watched.
fault("NET_NO_INTERNET", HEALTHY.override("internet-down-capture-late", rules=_merge({
    "tcpdump": [R(INET_CAP, "", err=TCPDUMP_LISTENING, sleep=4)],
}, INET_ALL_FAIL)), id="NET_NO_INTERNET_capture_late",
      why=[r"(?i)nothing past it", r"(?i)couldn't watch the wire"])
# The probes left; the only replies on the wire came after ping/dig stopped
# waiting, went to another address, or answered no captured request.
fault("NET_NO_INTERNET", HEALTHY.override("internet-down-stray-replies", rules=_merge({
    "tcpdump": [R(INET_CAP, probe_wire(stray=True), err=TCPDUMP_LISTENING)],
    "traceroute": [R(r"", " 1  10.20.2.1  3.1 ms\n 2  *\n 3  *\n")],
}, INET_ALL_FAIL)), id="NET_NO_INTERNET_stray_replies",
      why=[r"(?i)nothing past it", r"(?i)requests leave this Mac .*not one answer come back in time"])
# Pings and DNS left, but not one TCP SYN: the Mac is not cleared.
fault("NET_NO_INTERNET", HEALTHY.override("internet-down-no-syn", rules=_merge({
    "tcpdump": [R(INET_CAP, probe_wire(syn=False), err=TCPDUMP_LISTENING)],
    "traceroute": [R(r"", " 1  10.20.2.1  3.1 ms\n 2  *\n 3  *\n")],
}, INET_ALL_FAIL)), id="NET_NO_INTERNET_no_syn",
      why=[r"(?i)nothing past it", r"(?i)connection attempts never left this Mac", r"(?i)isn't cleared"])
# The probes left, then the access point dropped this Mac mid-check: en0 goes
# inactive, its address and the default route go, macOS has no IPv4. That is
# a link drop, never "this Mac isn't sending" (flag "dropped": set when the
# probe capture runs).
_EN0_DOWN = ifconfig_en0(inet="").replace("status: active", "status: inactive")
fault("LINK_NOT_ASSOCIATED", HEALTHY.override("wifi-dropped-mid-probe", rules=_merge({
    "tcpdump": [R(INET_CAP, probe_wire(), err=TCPDUMP_LISTENING, touch=["dropped"])],
    "ifconfig": [R(r"^en0$", _EN0_DOWN, if_flag="dropped"), R(r"^(-a)?$", ifconfig_all(_EN0_DOWN), if_flag="dropped")],
    "ipconfig": [R(r"^getifaddr en0$", "", rc=1, if_flag="dropped")],
    "route": [R(r"get default$", "", err=ROUTE_NOT_IN_TABLE, rc=1, if_flag="dropped")],
    "scutil": [R(r"^--nwi", NWI_NO_IPV4, if_flag="dropped")],
}, INET_ALL_FAIL)), id="LINK_NOT_ASSOCIATED_dropped_mid_probe",
      why=[r"(?i)Wi-Fi dropped its connection while netfix was checking", r"(?i)requests leave this Mac|watched \d+ of its requests leave",
           r"en0 went inactive"])


# 20-dhcp: the Mac binds while netfix listens, but the recorder's ring (the
# real 10 Dec capture, scrubbed, moved to "now") shows it ignoring the
# router's ACKs and offers for the last ~20 min, and configd timed out twice.
def _ring_now(src="incident4/ring_dhcp.pcapng", end_ago=90):
    def make():
        import struct
        import time
        import make_fixtures as MF
        endian, header, recs = MF.read_pcap(os.path.join(FIXTURES, src))
        last = recs[-1][0] * 10 ** 6 + recs[-1][1]
        shift = int((time.time() - end_ago) * 1e6) - last
        out = bytearray(header)
        for ts, tu, pkt in recs:
            t = ts * 10 ** 6 + tu + shift
            out += struct.pack(endian + "IIII", t // 10 ** 6, t % 10 ** 6, len(pkt), len(pkt)) + bytes(pkt)
        return bytes(out)
    return make


_CD = "{{T-%d}} Df configd[345:1d465e8] [com.apple.IPConfiguration:Server] DHCP en0: %s\n"
DHCP_LOG_FLAPPING = LOG_EMPTY + "".join(_CD % tm for tm in [
    (760, "INIT-REBOOT (10.20.3.37) timed out"), (760, "status = 'server not responding'"), (760, "INIT"),
    (100, "INIT-REBOOT (10.20.3.37) timed out"), (100, "status = 'server not responding'"), (100, "INIT"),
    (20, "INIT waiting at 66.6597 for 8.592457")])
_EN0_LL = ifconfig_en0("inet %s netmask 0xffff0000 broadcast 169.254.255.255" % LL)
_BOUND_SUMMARY = summary(state="BOUND", addr="10.20.3.37", mask="255.255.254.0", router="10.20.2.1")
_FLAP_RULES = {
    # The live DHCP listen sees a normal exchange, and the Mac is bound
    # right after it (flags: the next getsummary + two `ifconfig en0`).
    "tcpdump": [R(r"^-V ", **{"pass": True}),
                R(r"-U -w \S*dhcp-live\.pcap", replay="dhcp/ok.pcap", touch=["b-sum", "b-if1", "b-if2"])],
    "ipconfig": [R(r"^getsummary en0$", _BOUND_SUMMARY, if_flag="b-sum", consume=True)],
    "ifconfig": [R(r"^en0$", ifconfig_en0(), if_flag="b-if1", consume=True),
                 R(r"^en0$", ifconfig_en0(), if_flag="b-if2", consume=True),
                 R(r"^(-a)?$", ifconfig_all(_EN0_LL))],
    "log": [R(r"DHCP en0", DHCP_LOG_FLAPPING)],
}
DHCP_FLAPPING = NOADDR.override("dhcp-flapping", doc="10 Dec 2026: bound while netfix listened; the ring shows ignored ACKs",
    files={".local/state/netfix/watch/ring/r-20261210-150300-en0.pcap": _ring_now()}, rules=_FLAP_RULES)
fault("DHCP_REPLIES_DROPPED", DHCP_FLAPPING, id="DHCP_REPLIES_DROPPED_flapping",
      why=[r"(?i)keeps losing it", r"(?i)router IS answering", r"(?i)ignored \d+ of its ACKs",
           r"(?i)'server not responding' 2 time"],
      yes_only=[r"networksetup -setmanual Wi-Fi 10\.20\.3\.37 255\.255\.254\.0 10\.20\.2\.1",
                r"sudo ifconfig en0 down", r"sudo killall -TERM configd", r"sudo launchctl kickstart -k system/NetworkExtension\.com\.adguard\.mac\.adguard\.network-extension\."])
# MAC_INBOUND_DROPPED with the recorder's ring holding the router's ACKs to
# this Mac: the static-IP rung has an answer to copy (an ACK, not an Offer).
fault("MAC_INBOUND_DROPPED", MAC_INBOUND.override("mac-inbound-dropped-ring",
      files={".local/state/netfix/watch/ring/r-20261210-150300-en0.pcap": _ring_now()},
      rules={"tcpdump": [R(r"^-V ", **{"pass": True})]}),
      id="MAC_INBOUND_DROPPED_ring", why=[r"(?i)incoming packets are being lost inside this Mac"],
      ladder_has=MAC_SIDE_LADDER, yes_only=NO_REBOOT_YES)
# …but the Mac still holds 10.20.3.37 by DHCP, so a static copy of it would
# change nothing and outlive the lease: the static rung must skip
# (NoReboot.test_static_skipped_while_the_mac_holds_an_address).
MAC_INBOUND_RING = FAULTS[-1]["scen"]
# MAC_INBOUND_DROPPED on a service set up by hand: re-arming the DHCP client
# would switch it to DHCP behind networksetup's back.
MAC_INBOUND_MANUAL = MAC_INBOUND.override("mac-inbound-manual", rules={
    "networksetup": [R(r"^-getinfo Wi-Fi$", "Manual Configuration\nIP address: 10.20.3.37\nSubnet mask: 255.255.254.0\n"
                                           "Router: 10.20.2.1\nIPv6: Automatic\nIPv6 IP address: none\nIPv6 Router: none\n"
                                           "Wi-Fi ID: 02:00:5e:00:01:4e\n")]})
# MAC_INBOUND_DROPPED, then the Mac loses its address between rungs (as on
# 10 Dec): the extension rung finds no provider and, as it looks, the address
# is gone ("gone"), so the static rung (same ladder pass, still MAC_*) runs.
_ADDR_GONE = {"ifconfig": [R(r"^en0$", ifconfig_en0(inet=""), if_flag="gone")],
              "pgrep": [R(r"^-lf /Library/SystemExtensions/", rc=1, touch=["gone"])]}
# …with nothing captured from the router: nothing to copy.
MAC_ADDR_LOST = MAC_INBOUND.override("mac-inbound-addr-lost", rules=_ADDR_GONE)
# …with the recorder's ring holding the router's ACKs: copy those.
MAC_ADDR_LOST_RING = MAC_INBOUND.override("mac-inbound-addr-lost-ring",
    files={".local/state/netfix/watch/ring/r-20261210-150300-en0.pcap": _ring_now()},
    rules=dict(_ADDR_GONE, tcpdump=[R(r"^-V ", **{"pass": True})]))
# Incident 3 where the static IP works: once `sudo networksetup -setmanual`
# "runs" (flag "static"), address, lease, routes and wire look healthy, but
# the router's DNS (now the Mac's DNS server) doesn't answer: DNS_BAD_SERVERS.
# The static IP did its job, so it must stay and the DNS ladder run.
INCIDENT3_STATIC_THEN_DNS = INCIDENT3.override("incident3-static-then-dns", rules=dict(
    {t: [dict(r, if_flag="static") for r in HEALTHY.rules[t]]
     for t in ("arp", "ifconfig", "ipconfig", "log", "netstat", "networksetup", "route", "tcpdump")},
    python3=[dict(PY_LOOKUP_TIMEOUT, if_flag="static")],
    dig=[R(r"@10\.20\.2\.1", DIG_TIMEOUT, rc=9, if_flag="static")],
    sudo=[R(r"^-n true$"), R(r"^networksetup -setmanual ", touch=["static"]),
          R(r"^networksetup -(setdnsservers|setdhcp) ")]))
# Same failure, no network extension running: that rung doesn't apply.
MAC_INBOUND_NO_NE = MAC_INBOUND.override("mac-inbound-no-extensions", rules={
    "pgrep": [R(r"^-lf /Library/SystemExtensions/", rc=1)]})
# LINK_WIFI_OFF that a real (not dry) "turn Wi-Fi on" heals: every tool the
# fault overrides answers like the healthy Mac once the flag "on" is set.
WIFI_OFF_HEALS = WIFI_OFF.override("wifi-off-heals", rules={
    t: [dict(r, if_flag="on") for r in HEALTHY.rules[t]] for t in ("ifconfig", "osascript", "ipconfig", "route", "log", "networksetup")})
WIFI_OFF_HEALS.rules["networksetup"].insert(0, R(r"^-setairportpower en0 on$", touch=["on"]))
# Same, but no packet recording: configd timing out twice while the router
# answers now is also just a router that rebooted. A warning, not a verdict.
NOT_BLAMED.append(dict(id="dhcp-timeouts-no-ring", not_codes=["DHCP_REPLIES_DROPPED", "MAC_INBOUND_DROPPED", "MAC_PROBES_NOT_SENT"],
    want=[r"(?i)the Mac got 10\.20\.3\.37 while netfix was listening", r"(?i)'server not responding' 2 times"],
    scen=NOADDR.override("dhcp-timeouts-no-ring", rules=_FLAP_RULES)))
# The ring's ignored answers all predate a reboot 60 s ago (the reboot that
# cured it): they say nothing about now.
NOT_BLAMED.append(dict(id="dhcp-ring-before-boot", not_codes=["DHCP_REPLIES_DROPPED"],
    want=[r"(?i)the Mac got 10\.20\.3\.37 while netfix was listening"],
    scen=DHCP_FLAPPING.override("dhcp-ring-before-boot", rules={
        "sysctl": [R(r"kern\.boottime", "{ sec = {{E-60}}, usec = 0 } Thu Dec 10 15:20:00 2026\n")]})))


# Keep `ifconfig` (all interfaces) consistent with an overridden `ifconfig en0`.
def _sync_ifconfig(scen):
    rules = scen.rules.get("ifconfig", [])
    en0 = next((r for r in rules if r.get("match") == r"^en0$" and "out" in r), None)
    if en0 and not any(r.get("match") == r"^(-a)?$" and r is not HEALTHY.rules["ifconfig"][2] for r in rules[:rules.index(en0) + 2]):
        rules.insert(0, R(r"^(-a)?$", ifconfig_all(en0["out"])))


for _f in FAULTS + NOT_BLAMED:
    if _f["scen"].rules.get("ifconfig") is not HEALTHY.rules.get("ifconfig"):
        _sync_ifconfig(_f["scen"])
