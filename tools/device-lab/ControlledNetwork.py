"""Independent test client and closed-purpose endpoint for an isolated lab.

No defaults that contact a host. Never reads a ZZZvpn profile, logs proxies or
follows redirects. The server records only a test ID and configured egress label.
"""
import argparse
import datetime
import http.client
import http.server
import ipaddress
import json
import re
import secrets
import socket
import socketserver
import ssl
import sys
import threading
import urllib.parse
import urllib.request

TOKEN = re.compile(r"[0-9a-f]{24}")
HOST = re.compile(r"(?=.{1,230}$)([a-zA-Z0-9][a-zA-Z0-9-]{0,62}\.)+[A-Za-z]{2,63}")
PREFIX = b"zzzvpn-lab-v1:"
PATH = "/zzzvpn-lab/"
TIMEOUT = 8

def record(**values):
    print(json.dumps({"utc": datetime.datetime.now(datetime.timezone.utc).isoformat(), **values}), flush=True)

def public_result(ident, peer, labels):
    address = ipaddress.ip_address(peer)
    if getattr(address, "ipv4_mapped", None):
        address = address.ipv4_mapped
    return {"id": ident, "version": address.version, "egress": labels.get(address, "other")}

def serve(args):
    addr = ipaddress.ip_address(args.bind)
    if addr.is_unspecified or addr.is_multicast:
        raise ValueError("Select exactly one test interface.")
    labels = {}
    for pair in args.egress:
        name, raw = pair.split("=", 1)
        if name not in ("A", "B", "BASE", "SINGLE", "B2", "A2"):
            raise ValueError("Use only anonymous egress labels.")
        labels[ipaddress.ip_address(raw)] = name
    family = socket.AF_INET6 if addr.version == 6 else socket.AF_INET

    class Request(http.server.BaseHTTPRequestHandler):
        def log_message(self, *unused):
            pass

        def do_GET(self):
            ident = self.path.removeprefix(PATH)
            if not self.path.startswith(PATH) or not TOKEN.fullmatch(ident):
                self.send_error(404)
                return
            item = public_result(ident, self.client_address[0], labels)
            record(protocol="https", **item)
            data = json.dumps(item).encode("ascii")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

    class Datagram(socketserver.BaseRequestHandler):
        def handle(self):
            data, channel = self.request
            if len(data) != len(PREFIX)+24 or not data.startswith(PREFIX):
                return
            ident = data[len(PREFIX):].decode("ascii", "replace")
            if TOKEN.fullmatch(ident):
                record(protocol="udp", **public_result(ident, self.client_address[0], labels))
                channel.sendto(ident.encode("ascii"), self.client_address)

    class Https(http.server.ThreadingHTTPServer):
        address_family = family

    class Udp(socketserver.UDPServer):
        address_family = family

    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(args.cert, args.key)
    endpoint = (args.bind, args.port)
    with Https(endpoint, Request) as web, Udp(endpoint, Datagram) as udp:
        web.socket = tls.wrap_socket(web.socket, server_side=True)
        worker = threading.Thread(target=udp.serve_forever, daemon=True)
        worker.start()
        try:
            web.serve_forever()
        finally:
            udp.shutdown()
            worker.join()

def read_result(response, ident):
    if response.status != 200:
        raise ValueError("Unexpected response")
    data = json.loads(response.read(513))
    if (data.get("id") != ident or data.get("version") not in (4, 6)
        or data.get("egress") not in ("A", "A2", "B", "B2", "SINGLE", "BASE", "other")):
        raise ValueError("Unrecognised response")
    return dict(version=data["version"], egress=data["egress"])

def proxy_check(args, tls, ident):
    # Explicitly exercise only a loopback proxy published by the lab in
    # Windows. Never contact an unrelated proxy or silently fall back.
    read = getattr(urllib.request, "getproxies_registry", None)
    if read is None:
        raise ValueError("Windows proxy reader required")
    proxies = read()
    raw = proxies.get("https", "") or proxies.get("http", "")
    proxy = urllib.parse.urlsplit(raw)
    if (proxy.hostname != "127.0.0.1" or not proxy.port or proxy.username or proxy.password
            or proxy.scheme != "http"):
        raise ValueError("Local HTTP CONNECT proxy not confirmed")
    client = http.client.HTTPSConnection(proxy.hostname, proxy.port, timeout=TIMEOUT, context=tls)
    try:
        client.set_tunnel(args.host, args.port)
        client.request("GET", PATH + ident)
        return read_result(client.getresponse(), ident)
    finally:
        client.close()

def probe(args):
    if sys.platform != "win32" or not HOST.fullmatch(args.host):
        raise ValueError("Specify the controlled DNS hostname on the isolated Windows client.")
    tls = ssl.create_default_context(cafile=args.ca)
    if args.proxy:
        token = secrets.token_hex(12)
        try:
            record(id=token, protocol="proxy-connect", **proxy_check(args,tls,token))
        except (OSError,ValueError,http.client.HTTPException) as e:
            record(id=token,protocol="proxy-connect",error=type(e).__name__)
        return
    for family, version in ((socket.AF_INET, 4), (socket.AF_INET6, 6)):
        ident = secrets.token_hex(12)
        host = f"{ident}.{args.host}" if args.wildcard else args.host
        try:
            result = socket.getaddrinfo(host, args.port, family, socket.SOCK_STREAM)
            dest = result[0][4]
            record(id=ident, protocol="dns", family=version, answered=bool(result))
        except OSError as e:
            record(id=ident,protocol="dns",family=version,error=type(e).__name__)
            continue
        try:
            with socket.socket(family,socket.SOCK_STREAM) as tcp:
                tcp.settimeout(TIMEOUT)
                tcp.connect(dest)
                with tls.wrap_socket(tcp,server_hostname=host) as stream:
                    query = f"GET {PATH}{ident} HTTP/1.1\r\nHost: {host}:{args.port}\r\nConnection: close\r\n\r\n"
                    stream.sendall(query.encode("ascii"))
                    response = http.client.HTTPResponse(stream)
                    response.begin()
                    record(id=ident,protocol="raw-https",family=version,**read_result(response,ident))
        except (OSError,ValueError,http.client.HTTPException) as e:
            record(id=ident,protocol="raw-https",family=version,error=type(e).__name__)
        try:
            with socket.socket(family,socket.SOCK_DGRAM) as udp:
                udp.settimeout(TIMEOUT)
                udp.connect(dest)
                udp.send(PREFIX+ident.encode("ascii"))
                record(id=ident,protocol="udp",family=version,echo=udp.recv(64)==ident.encode("ascii"))
        except OSError as e:
            record(id=ident,protocol="udp",family=version,error=type(e).__name__)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--isolated-lab",action="store_true")
    sub = parser.add_subparsers(dest="action",required=True)
    sub.add_parser("self-test")
    server = sub.add_parser("serve")
    for option in ("bind","cert","key"):
        server.add_argument("--"+option,required=True)
    server.add_argument("--egress",action="append",required=True)
    client = sub.add_parser("probe")
    client.add_argument("--host",required=True)
    client.add_argument("--ca")
    client.add_argument("--proxy",action="store_true")
    client.add_argument("--wildcard",action="store_true")
    for command in (server,client):
        command.add_argument("--port",type=int,required=True)
    args = parser.parse_args()
    if args.action == "self-test":
        keys = {ipaddress.ip_address("192.0.2.9"):"B"}
        data = public_result("x","::ffff:192.0.2.9",keys)
        assert data == {"id":"x","version":4,"egress":"B"}
        assert public_result("y","2001:db8::1",keys)["egress"]=="other"
        assert not HOST.fullmatch("https://user@sample.invalid/")
        assert TOKEN.fullmatch("a"*24) and not TOKEN.fullmatch("a"*25)
        print("PASS offline syntax, address labels and input validation. No socket created.")
        return
    if not args.isolated_lab or not 1<=args.port<=65535:
        parser.error("Use a controlled endpoint and --isolated-lab.")
    (serve if args.action=="serve" else probe)(args)

if __name__=="__main__":
    main()
