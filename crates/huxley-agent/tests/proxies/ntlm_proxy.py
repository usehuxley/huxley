# A CONNECT proxy that wants NTLM, checked by pyspnego's acceptor: an
# independent implementation to test the agent's NTLMv2 against (sc-300).
# Interop testing only, not a proxy. Run it (from the repository root):
#
#   docker run --rm --network host -e NTLM_USER_FILE=/w/ntlm_users \
#     -v "$PWD/crates/huxley-agent/tests/proxies:/w:ro" python:3.13-slim \
#     sh -c "pip install -q pyspnego && python -I /w/ntlm_proxy.py 18931"
#   HUXLEY_TEST_NTLM_PROXY=127.0.0.1:18931 cargo test -p huxley-agent --lib proxy_auth
import base64, socket, sys, threading, spnego
port = int(sys.argv[1])
def handle(c):
    f = c.makefile("rb")
    ctx = spnego.server(protocol="ntlm")
    while True:
        lines = []
        while True:
            l = f.readline()
            if not l: return
            if l in (b"\r\n", b"\n"): break
            lines.append(l.decode().strip())
        auth = [l.split(":",1)[1].strip() for l in lines[1:] if l.lower().startswith("proxy-authorization:")]
        if not auth or not auth[0].startswith("NTLM "):
            c.sendall(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n"); continue
        tok = base64.b64decode(auth[0][5:])
        try:
            out = ctx.step(tok)
        except Exception as e:
            print("REFUSED", repr(e), flush=True)
            c.sendall(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: NTLM\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"); return
        if out:
            c.sendall(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: NTLM " + base64.b64encode(out) + b"\r\nContent-Length: 0\r\n\r\n"); continue
        print("AUTHENTICATED", ctx.client_principal, flush=True)
        c.sendall(b"HTTP/1.1 200 Connection Established\r\n\r\n"); c.close(); return
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", port)); s.listen()
print("LISTENING", flush=True)
while True:
    c, _ = s.accept(); threading.Thread(target=handle, args=(c,), daemon=True).start()
