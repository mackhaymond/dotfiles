#!/usr/bin/python3
"""Derive the synthetic DHCP captures in fixtures/dhcp/ from the real one.

    /usr/bin/python3 make_fixtures.py      # rewrites fixtures/dhcp/*.pcap

Source: fixtures/wtf_12-8-26.pcapng (a real Wi-Fi capture of the 8 Dec 2026
outage: router 10.20.2.1 / 02:00:5e:00:00:fe offers 10.20.3.37 to the Mac
02:00:5e:00:00:01, which keeps Discovering). Real packets are copied and only
the DHCP message type (option 53) is changed, so tcpdump decodes them exactly
as it decodes live traffic. UDP checksums are zeroed (= "not computed").

  ok.pcap        Discover, Offer, Request, ACK          → DHCP_OK
  no_offer.pcap  five Discovers, nothing back           → DHCP_NO_OFFER
  nak.pcap       Request, NAK from the router           → DHCP_NAK
  conflict.pcap  Discover, Offer, Request, ACK, Decline → DHCP_IP_CONFLICT
  silent.pcap    router Offers only, no client packet   → DHCP_CLIENT_SILENT
  empty.pcap     no packets at all                      → DHCP_NONE
  ack_ignored.pcap   ACKed, then back to Discover 5 s later → DHCP_REPLIES_DROPPED
  late_rediscover.pcap  ACKed; a new exchange 2 min later   → DHCP_OK (the
                 first lease was used, then lost for another reason)
"""
import os
import struct
import subprocess
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(HERE, "fixtures", "wtf_12-8-26.pcapng")
OUT = os.path.join(HERE, "fixtures", "dhcp")
TYPES = {"Discover": 1, "Offer": 2, "Request": 3, "Decline": 4, "ACK": 5, "NAK": 6}


def read_pcapng(path):
    """Enhanced Packet Blocks of a little-endian pcapng (µs timestamps) as a
    classic-pcap (endian, header, records) triple, Ethernet link type."""
    with open(path, "rb") as fh:
        data = fh.read()
    recs, off = [], 0
    while off + 12 <= len(data):
        btype, blen = struct.unpack("<II", data[off:off + 8])
        if btype == 6:
            _ifid, th, tl, caplen, _orig = struct.unpack("<IIIII", data[off + 8:off + 28])
            t = (th << 32) | tl
            recs.append([t // 1000000, t % 1000000, bytearray(data[off + 28:off + 28 + caplen])])
        off += blen
    header = struct.pack("<IHHiIII", 0xA1B2C3D4, 2, 4, 0, 0, 65535, 1)
    return "<", header, recs


def read_pcap(path):
    with open(path, "rb") as fh:
        data = fh.read()
    if data[:4] == b"\x0a\x0d\x0d\x0a":
        return read_pcapng(path)
    magic = struct.unpack("<I", data[:4])[0]
    endian = "<" if magic in (0xA1B2C3D4, 0xA1B23C4D) else ">"
    header = data[:24]
    recs, off = [], 24
    while off + 16 <= len(data):
        ts, tu, incl, orig = struct.unpack(endian + "IIII", data[off:off + 16])
        recs.append([ts, tu, bytearray(data[off + 16:off + 16 + incl])])
        off += 16 + incl
    return endian, header, recs


def write_pcap(path, endian, header, recs):
    with open(path, "wb") as fh:
        fh.write(header)
        for ts, tu, pkt in recs:
            fh.write(struct.pack(endian + "IIII", ts, tu, len(pkt), len(pkt)))
            fh.write(bytes(pkt))


def dhcp_type_offset(pkt):
    """Byte offset of option 53's value in an Ethernet/IPv4/UDP/BOOTP frame."""
    ihl = (pkt[14] & 0x0F) * 4
    bootp = 14 + ihl + 8
    i = bootp + 240
    while i < len(pkt):
        code = pkt[i]
        if code == 0:
            i += 1
            continue
        if code == 255:
            break
        ln = pkt[i + 1]
        if code == 53:
            return i + 2
        i += 2 + ln
    return None


def msg_type(pkt):
    o = dhcp_type_offset(pkt)
    return pkt[o] if o else None


BASE = [0, 0]   # (sec, usec) every synthetic packet is timed from


def retype(rec, t, dt=0.0):
    _ts, _tu, pkt = rec
    ts, tu = BASE
    pkt = bytearray(pkt)
    pkt[dhcp_type_offset(pkt)] = TYPES[t]
    ihl = (pkt[14] & 0x0F) * 4
    pkt[14 + ihl + 6:14 + ihl + 8] = b"\x00\x00"   # UDP checksum: none
    us = tu + int(dt * 1e6)
    return [ts + us // 1000000, us % 1000000, pkt]


def main():
    os.makedirs(OUT, exist_ok=True)
    tmp = tempfile.mkdtemp(prefix="nft-mkfx-")
    flat = os.path.join(tmp, "dhcp.pcap")
    subprocess.run(["/usr/sbin/tcpdump", "-r", SRC, "-w", flat, "udp port 67 or udp port 68"],
                   check=True, capture_output=True)
    endian, header, recs = read_pcap(flat)
    disc = [r for r in recs if msg_type(r[2]) == 1]
    offer = [r for r in recs if msg_type(r[2]) == 2]
    assert disc and offer, "expected Discovers and Offers in the source capture"
    d0, o0 = disc[0], offer[0]
    BASE[:] = d0[:2]
    sets = {
        "ok": [retype(d0, "Discover"), retype(o0, "Offer", 0.03), retype(d0, "Request", 1.0), retype(o0, "ACK", 1.05)],
        "no_offer": [retype(d, "Discover", 2.0 * i) for i, d in enumerate(disc[:5])],
        "nak": [retype(d0, "Request"), retype(o0, "NAK", 0.05)],
        "conflict": [retype(d0, "Discover"), retype(o0, "Offer", 0.03), retype(d0, "Request", 1.0),
                     retype(o0, "ACK", 1.05), retype(d0, "Decline", 2.0)],
        "silent": [retype(o, "Offer", 2.0 * i) for i, o in enumerate(offer[:3])],
        "empty": [],
        "ack_ignored": [retype(d0, "Discover"), retype(o0, "Offer", 0.03), retype(d0, "Request", 1.0),
                        retype(o0, "ACK", 1.05), retype(d0, "Discover", 6.0)],
        "late_rediscover": [retype(d0, "Discover"), retype(o0, "Offer", 0.03), retype(d0, "Request", 1.0),
                            retype(o0, "ACK", 1.05), retype(d0, "Discover", 121.0), retype(o0, "Offer", 121.03),
                            retype(d0, "Request", 122.0), retype(o0, "ACK", 122.05)],
    }
    for name, rs in sets.items():
        rs.sort(key=lambda r: (r[0], r[1]))
        write_pcap(os.path.join(OUT, name + ".pcap"), endian, header, rs)
        print("wrote", name, len(rs), "packets")


if __name__ == "__main__":
    main()
