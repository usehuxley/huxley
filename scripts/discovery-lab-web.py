#!/usr/bin/env python3
"""A stand-in web server for the discovery lab (scripts/discovery-lab.sh):
pages with titles and redirects, over plain HTTP or TLS (sc-409).

Usage: discovery-lab-web.py <ip> <port> <cert.pem|plain> <server> <route>...

A route is PATH=TITLE (a page titled TITLE) or PATH>LOCATION (a 302 to
LOCATION, with a page titled "Lab Moved"). The certificate file holds the
key too; the scanner takes any certificate. `tls1.0:<cert.pem>` offers TLS
1.0 only, as old devices do (sc-421).
"""

import http.server
import warnings
import ssl
import sys

warnings.filterwarnings("ignore", category=DeprecationWarning)  # TLS 1.0, on purpose

IP, PORT, CERT, SERVER = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]
ROUTES = {}
for route in sys.argv[5:]:
    if ">" in route:
        path, location = route.split(">", 1)
        ROUTES[path] = (302, location, "Lab Moved")
    else:
        path, title = route.split("=", 1)
        ROUTES[path] = (200, None, title)


class Handler(http.server.BaseHTTPRequestHandler):
    server_version = SERVER
    sys_version = ""

    def do_GET(self):
        status, location, title = ROUTES.get(self.path, (404, None, "Not Found"))
        body = f"<html><head><title>{title}</title></head></html>".encode()
        self.send_response(status)
        if location:
            self.send_header("Location", location)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


httpd = http.server.ThreadingHTTPServer((IP, PORT), Handler)
if CERT != "plain":
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    if CERT.startswith("tls1.0:"):
        CERT = CERT.removeprefix("tls1.0:")
        context.minimum_version = ssl.TLSVersion.TLSv1
        context.maximum_version = ssl.TLSVersion.TLSv1
        context.set_ciphers("DEFAULT:@SECLEVEL=0")
    context.load_cert_chain(CERT)
    httpd.socket = context.wrap_socket(httpd.socket, server_side=True)
httpd.serve_forever()
