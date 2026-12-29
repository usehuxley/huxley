#!/usr/bin/env python3
"""Stand-in LAN services for the discovery lab (scripts/discovery-lab.sh).

One process per lab host, answering what the agent's service probes ask
(ADR-158 slice 6):

- mDNS on 224.0.0.251:5353: the service-type meta-query lists _ipp._tcp;
  _ipp._tcp has one printer instance with SRV, TXT and A records.
- SSDP on 239.255.255.250:1900: an M-SEARCH gets one answer pointing at a
  device description served over HTTP on port 8008.
- NetBIOS node status on UDP 137: a computer name, a workgroup and a MAC.

Usage: discovery-lab-services.py <ip> <name> <friendly name>
"""

import http.server
import socket
import struct
import sys
import threading

IP, NAME, FRIENDLY = sys.argv[1], sys.argv[2], sys.argv[3]
HOST = NAME.lower() + ".local"
INSTANCE = f"{FRIENDLY} Printer._ipp._tcp.local"


def name(text):
    out = b""
    for label in text.rstrip(".").split("."):
        raw = label.encode()
        out += bytes([len(raw)]) + raw
    return out + b"\0"


def read_name(buf, at):
    labels = []
    while True:
        n = buf[at]
        if n == 0:
            return ".".join(labels), at + 1
        if n & 0xC0 == 0xC0:
            ptr = ((n & 0x3F) << 8) | buf[at + 1]
            rest, _ = read_name(buf, ptr)
            labels.append(rest)
            return ".".join(labels), at + 2
        labels.append(buf[at + 1 : at + 1 + n].decode(errors="replace"))
        at += 1 + n


def record(owner, rtype, rdata, flush):
    cls = 0x8001 if flush else 0x0001
    return name(owner) + struct.pack(">HHIH", rtype, cls, 120, len(rdata)) + rdata


def mdns_records(question):
    srv = record(INSTANCE, 33, struct.pack(">HHH", 0, 0, 631) + name(HOST), True)
    txt_strings = [b"ty=" + FRIENDLY.encode() + b" 9000", b"rp=ipp/print"]
    txt = record(INSTANCE, 16, b"".join(bytes([len(s)]) + s for s in txt_strings), True)
    a = record(HOST, 1, socket.inet_aton(IP), True)
    q = question.lower().rstrip(".")
    if q == "_services._dns-sd._udp.local":
        return [record(question, 12, name("_ipp._tcp.local"), False)], []
    if q == "_ipp._tcp.local":
        return [record("_ipp._tcp.local", 12, name(INSTANCE), False)], [srv, txt, a]
    if q == INSTANCE.lower():
        return [srv, txt], [a]
    if q == HOST:
        return [a], []
    return [], []


def mdns():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("", 5353))
    group = socket.inet_aton("224.0.0.251") + socket.inet_aton(IP)
    s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, group)
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton(IP))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_LOOP, 0)
    while True:
        buf, src = s.recvfrom(9000)
        if len(buf) < 12 or buf[2] & 0x80:
            continue  # a response, not a query
        qd = struct.unpack(">H", buf[4:6])[0]
        at = 12
        answers, extra = [], []
        for _ in range(qd):
            q, at = read_name(buf, at)
            at += 4
            a, x = mdns_records(q)
            answers += a
            extra += x
        if not answers:
            continue
        head = struct.pack(">HHHHHH", 0, 0x8400, 0, len(answers), 0, len(extra))
        packet = head + b"".join(answers) + b"".join(extra)
        dest = ("224.0.0.251", 5353) if src[1] == 5353 else src
        s.sendto(packet, dest)


DESCRIPTION = f"""<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>{FRIENDLY}</friendlyName>
    <manufacturer>Lab Electronics</manufacturer>
    <modelName>LabTV 9000</modelName>
  </device>
</root>""".encode()


class Description(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/xml")
        self.send_header("Content-Length", str(len(DESCRIPTION)))
        self.end_headers()
        self.wfile.write(DESCRIPTION)

    def log_message(self, *args):
        pass


def ssdp():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("", 1900))
    group = socket.inet_aton("239.255.255.250") + socket.inet_aton(IP)
    s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, group)
    answer = (
        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nEXT:\r\n"
        f"LOCATION: http://{IP}:8008/description.xml\r\n"
        "SERVER: Linux/6.0 UPnP/1.0 LabTV/1.0\r\nST: upnp:rootdevice\r\n"
        f"USN: uuid:lab-{NAME}::upnp:rootdevice\r\n\r\n"
    ).encode()
    while True:
        buf, src = s.recvfrom(9000)
        if buf.startswith(b"M-SEARCH"):
            s.sendto(answer, src)


def nbstat():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(("", 137))
    while True:
        buf, src = s.recvfrom(1024)
        if len(buf) < 50 or buf[2] & 0x80 or buf[-4:-2] != b"\x00\x21":
            continue
        names = b""
        for nb, suffix, flags in [(NAME, 0x00, 0x0400), ("LABGROUP", 0x00, 0x8400), (NAME, 0x20, 0x0400)]:
            names += nb.encode().ljust(15) + bytes([suffix]) + struct.pack(">H", flags)
        rdata = bytes([3]) + names + bytes.fromhex("02005e10200a") + bytes(40)
        packet = (
            buf[:2]
            + struct.pack(">HHHHH", 0x8400, 0, 1, 0, 0)
            + buf[12:46]
            + struct.pack(">HHIH", 0x21, 1, 0, len(rdata))
            + rdata
        )
        s.sendto(packet, src)


for target in (mdns, ssdp, nbstat):
    threading.Thread(target=target, daemon=True).start()
http.server.HTTPServer((IP, 8008), Description).serve_forever()
