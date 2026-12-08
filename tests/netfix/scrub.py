#!/usr/bin/python3
"""Scrub captured fixtures before they go into the (public) dotfiles repo.

    /usr/bin/python3 scrub.py FILE...                 # text files, in place
    /usr/bin/python3 scrub.py --pcap SRC DST          # DHCP packets of SRC → DST (pcapng)
    /usr/bin/python3 scrub.py --check [PATH...]       # exit 1 if a mapped real value is left

The real → fake table lives in `.scrub-map.json` next to this file. That file
is LOCAL ONLY (listed in .gitignore): it holds the real values. Seed it with
known pairs; every MAC address, IPv6 link-local / ULA address and UUID not yet
in it gets the next fake value and is added, so fixtures captured later are
scrubbed consistently with the ones already in the repo.

  {"mac":   {"<real mac>": "02:00:5e:00:00:01", ...},
   "ipv4_prefix": {"<real a.b.c.>": "10.20.2.", ...},   # same length in binary
   "text":  {"<real literal>": "<fake literal>", ...}}

Text rules: MACs in any case or padding (arp's 9:8:c9:… form keeps its style);
IPv4 under a mapped prefix, also when written as a regex (`a\\.b\\.c\\.`);
fe80::/10 and fc00::/7 interface ids and ULA global ids; UUIDs; literals.
Pcap rules: only DHCP (UDP 67/68) frames are kept; MACs (Ethernet, chaddr,
client-id), IPv4 (IP header, ciaddr/yiaddr/siaddr/giaddr, IP-valued options)
are rewritten; host name / vendor class / FQDN of other devices are blanked;
IP and UDP checksums are recomputed.
"""
import ipaddress
import json
import os
import re
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
MAP = os.path.join(HERE, ".scrub-map.json")
KEEP_MACS = {"ff:ff:ff:ff:ff:ff", "00:00:00:00:00:00"}


def load():
    m = {"mac": {}, "ipv4_prefix": {}, "text": {}, "v6": {}, "uuid": {}}
    if os.path.exists(MAP):
        with open(MAP) as fh:
            m.update(json.load(fh))
    return m


def save(m):
    with open(MAP, "w") as fh:
        json.dump(m, fh, indent=1, sort_keys=True)


def canon_mac(s):
    return ":".join("%02x" % int(p, 16) for p in s.split(":"))


def fake_mac(m, real):
    real = canon_mac(real)
    if real in KEEP_MACS or real.startswith("02:00:5e:"):
        return real
    if real not in m["mac"]:
        used = set(m["mac"].values())
        n = 0x100
        while "02:00:5e:00:%02x:%02x" % (n >> 8, n & 0xFF) in used:
            n += 1
        m["mac"][real] = "02:00:5e:00:%02x:%02x" % (n >> 8, n & 0xFF)
    return m["mac"][real]


def ipv4_fake(m, ip):
    for real, fake in m["ipv4_prefix"].items():
        if ip.startswith(real):
            return fake + ip[len(real):]
    return ip


def v6_fake(m, text):
    try:
        a = ipaddress.IPv6Address(text)
    except ValueError:
        return text
    n = int(a)
    hi, lo = n >> 64, n & ((1 << 64) - 1)
    if (hi >> 54) == 0x3FA:            # fe80::/10
        pass
    elif (hi >> 57) == 0x7E:           # fc00::/7 (ULA): fake the 40-bit global id
        gid = (hi >> 16) & ((1 << 40) - 1)
        k = "gid:%x" % gid
        if k not in m["v6"]:
            m["v6"][k] = sum(1 for x in m["v6"] if x.startswith("gid:")) + 1
        hi = (0xFD << 56) | (m["v6"][k] << 16) | (hi & 0xFFFF)
    else:
        return text
    if lo:
        k = "iid:%x" % lo
        if k not in m["v6"]:
            m["v6"][k] = sum(1 for x in m["v6"] if x.startswith("iid:")) + 1
        lo = (0xA << 48) | m["v6"][k]
    return str(ipaddress.IPv6Address((hi << 64) | lo))


MAC_RE = re.compile(r"(?<![0-9A-Fa-f:])((?:[0-9A-Fa-f]{1,2}:){5}[0-9A-Fa-f]{1,2})(?![0-9A-Fa-f:])")
V6_RE = re.compile(r"(?<![0-9A-Fa-f:])((?:fe80|f[cd][0-9a-f]{2})(?::[0-9a-f]{0,4})+)(?![0-9A-Fa-f])", re.I)
UUID_RE = re.compile(r"\b[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}\b")


def scrub_text(m, s):
    for real, fake in sorted(m["text"].items(), key=lambda kv: -len(kv[0])):
        s = s.replace(real, fake)
    for real, fake in m["ipv4_prefix"].items():
        rx = re.escape(real).replace(r"\.", r"(\\?\.)")
        parts = fake.split(".")

        def sub(mo, parts=parts):
            dots = [g for g in mo.groups()]
            out = parts[0]
            for i, p in enumerate(parts[1:]):
                out += dots[i] + p
            return out
        s = re.sub(r"(?<![\d.])" + rx, sub, s)

    def mac_sub(mo):
        real = mo.group(1)
        fake = fake_mac(m, real)
        if all(len(p) == 2 for p in real.split(":")):
            return fake.upper() if real.isupper() else fake
        return ":".join("%x" % int(p, 16) for p in fake.split(":"))
    s = MAC_RE.sub(mac_sub, s)
    s = V6_RE.sub(lambda mo: v6_fake(m, mo.group(1)), s)

    def uuid_sub(mo):
        real = mo.group(0).upper()
        if real.startswith("00000000-0000-4000-8000-"):
            return mo.group(0)
        if real not in m["uuid"]:
            m["uuid"][real] = "00000000-0000-4000-8000-%012X" % (len(m["uuid"]) + 1)
        return m["uuid"][real]
    return UUID_RE.sub(uuid_sub, s)


# ─── pcap ─────────────────────────────────────────────────────────────────────
IP_OPTS = {3, 4, 5, 6, 7, 9, 28, 41, 42, 44, 45, 48, 49, 50, 54, 65, 69, 70, 71, 72, 73, 74, 75, 76}
BLANK_OPTS = {12, 60, 77, 81}          # host name, vendor class, user class, FQDN


def _csum(data):
    if len(data) % 2:
        data += b"\0"
    s = sum(struct.unpack("!%dH" % (len(data) // 2), data))
    while s >> 16:
        s = (s & 0xFFFF) + (s >> 16)
    return ~s & 0xFFFF


def _ip4(m, b):
    return bytes(int(x) for x in ipv4_fake(m, ".".join(str(x) for x in b)).split("."))


def _mac(m, b):
    return bytes(int(x, 16) for x in fake_mac(m, ":".join("%02x" % x for x in b)).split(":"))


def scrub_frame(m, pkt, keep_names):
    """Ethernet/IPv4/UDP(67|68)/BOOTP frame → scrubbed copy, or None to drop."""
    pkt = bytearray(pkt)
    if len(pkt) < 42 or pkt[12:14] != b"\x08\x00" or pkt[23] != 17:
        return None
    ihl = (pkt[14] & 0x0F) * 4
    u = 14 + ihl
    sport, dport = struct.unpack("!HH", pkt[u:u + 4])
    if not {sport, dport} & {67, 68}:
        return None
    pkt[0:6], pkt[6:12] = _mac(m, pkt[0:6]), _mac(m, pkt[6:12])
    pkt[26:30], pkt[30:34] = _ip4(m, pkt[26:30]), _ip4(m, pkt[30:34])
    b = u + 8
    chaddr = canon_mac(":".join("%02x" % x for x in pkt[b + 28:b + 34]))
    for off in (12, 16, 20, 24):
        pkt[b + off:b + off + 4] = _ip4(m, pkt[b + off:b + off + 4])
    pkt[b + 28:b + 34] = _mac(m, pkt[b + 28:b + 34])
    i = b + 240
    while i + 1 < len(pkt):
        code = pkt[i]
        if code == 0:
            i += 1
            continue
        if code == 255:
            break
        ln = pkt[i + 1]
        v = i + 2
        if code in IP_OPTS:
            for k in range(v, v + ln - 3, 4):
                pkt[k:k + 4] = _ip4(m, pkt[k:k + 4])
        elif code == 61 and ln == 7 and pkt[v] == 1:
            pkt[v + 1:v + 7] = _mac(m, pkt[v + 1:v + 7])
        elif code in BLANK_OPTS and chaddr not in keep_names:
            pkt[v:v + ln] = (b"device" * 50)[:ln]
        i = v + ln
    pkt[24:26] = b"\0\0"
    pkt[24:26] = struct.pack("!H", _csum(bytes(pkt[14:14 + ihl])))
    ulen = struct.unpack("!H", pkt[u + 4:u + 6])[0]
    pkt[u + 6:u + 8] = b"\0\0"
    pseudo = bytes(pkt[26:34]) + struct.pack("!BBH", 0, 17, ulen)
    c = _csum(pseudo + bytes(pkt[u:u + ulen]))
    pkt[u + 6:u + 8] = struct.pack("!H", c or 0xFFFF)
    return bytes(pkt)


def read_frames(path):
    """(timestamp in µs, frame) of a pcapng (EPBs, µs or ns resolution) or a classic pcap."""
    with open(path, "rb") as fh:
        data = fh.read()
    out = []
    if data[:4] == b"\x0a\x0d\x0d\x0a":
        off, div = 0, 1
        while off + 12 <= len(data):
            btype, blen = struct.unpack("<II", data[off:off + 8])
            if btype == 1:                                   # IDB: look for if_tsresol
                o = off + 16
                while o + 4 <= off + blen - 4:
                    code, ln = struct.unpack("<HH", data[o:o + 4])
                    if code == 0:
                        break
                    if code == 9 and data[o + 4] == 9:
                        div = 1000
                    o += 4 + ((ln + 3) & ~3)
            elif btype == 6:
                _if, th, tl, cap, _orig = struct.unpack("<IIIII", data[off + 8:off + 28])
                out.append((((th << 32) | tl) // div, data[off + 28:off + 28 + cap]))
            off += blen
        return out
    magic = struct.unpack("<I", data[:4])[0]
    e = "<" if magic in (0xA1B2C3D4, 0xA1B23C4D) else ">"
    off = 24
    while off + 16 <= len(data):
        ts, tu, incl, _orig = struct.unpack(e + "IIII", data[off:off + 16])
        out.append((ts * 1000000 + tu, data[off + 16:off + 16 + incl]))
        off += 16 + incl
    return out


def write_pcapng(path, frames):
    def block(btype, body):
        body += b"\0" * (-len(body) % 4)
        n = len(body) + 12
        return struct.pack("<II", btype, n) + body + struct.pack("<I", n)
    with open(path, "wb") as fh:
        fh.write(block(0x0A0D0D0A, struct.pack("<IHHq", 0x1A2B3C4D, 1, 0, -1)))
        fh.write(block(1, struct.pack("<HHI", 1, 0, 65535)))
        for t, f in frames:
            fh.write(block(6, struct.pack("<IIIII", 0, t >> 32, t & 0xFFFFFFFF, len(f), len(f)) + f))


def scrub_pcap(m, src, dst, keep_names=()):
    frames = []
    for t, f in read_frames(src):
        g = scrub_frame(m, f, {canon_mac(x) for x in keep_names})
        if g is not None:
            frames.append((t, g))
    write_pcapng(dst, frames)
    return len(frames)


def check(m, paths):
    reals = [r for r in m["mac"]] + list(m["text"]) + list(m["ipv4_prefix"]) + list(m["uuid"])
    pats = [re.escape(r) for r in reals]
    pats += [re.escape(r).replace(r"\.", r"\\?\.") for r in m["ipv4_prefix"]]
    pats += [":".join("%x" % int(p, 16) for p in r.split(":")) for r in m["mac"]]   # arp's unpadded form
    bad = 0
    for p in paths:
        for root, _dirs, files in os.walk(p) if os.path.isdir(p) else [("", [], [p])]:
            for f in files:
                fp = os.path.join(root, f)
                if os.path.abspath(fp) == MAP:
                    continue
                data = open(fp, "rb").read()
                for r in m["mac"]:
                    if bytes(int(x, 16) for x in r.split(":")) in data:
                        print("%s: raw MAC bytes of a mapped address" % fp)
                        bad += 1
                text = data.decode("latin-1")
                for pat in pats:
                    if re.search(r"(?i)(?<![0-9a-f:.])" + pat, text):
                        print("%s: still contains a mapped real value" % fp)
                        bad += 1
                        break
    return bad


def main(argv):
    m = load()
    if argv[:1] == ["--pcap"]:
        n = scrub_pcap(m, argv[1], argv[2], argv[3:])
        print("wrote %s (%d DHCP frames)" % (argv[2], n))
    elif argv[:1] == ["--check"]:
        bad = check(m, argv[1:] or [HERE])
        print("clean" if not bad else "%d problem(s)" % bad)
        return 1 if bad else 0
    else:
        for p in argv:
            with open(p, encoding="utf-8", errors="surrogateescape") as fh:
                s = fh.read()
            t = scrub_text(m, s)
            if t != s:
                with open(p, "w", encoding="utf-8", errors="surrogateescape") as fh:
                    fh.write(t)
                print("scrubbed", p)
    save(m)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
