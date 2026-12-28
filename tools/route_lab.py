"""Offline test fixture. Does not touch the installed service or Windows networking.
All listeners, forwarded sockets and control ports are bound to loopback.
The mock nodes have a closed destination list. No general-purpose forwarding.
"""
import contextlib
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import select
import socket
import socketserver
import struct
import subprocess
import sys
import tempfile
import threading
import time

PC, A, B, SITE = "127.0.0.1", "127.0.0.2", "127.0.0.3", "127.0.0.4"
SINGLE = "127.0.0.6"
B_NAME = "exit.invalid"
ALT = "::1" if os.environ.get("ZZZVPN_TEST_IPV6")=="1" else "127.0.0.5"
DESTS = {"site.invalid", "192.0.2.7", "2001:db8::7"}
events = []
fault = ""
ports = {}


def read(sock, n):
    data = b""
    while len(data) < n:
        chunk = sock.recv(n - len(data))
        if not chunk:
            raise EOFError
        data += chunk
    return data


def addr(host, port):
    try:
        packed = b"\1" + socket.inet_pton(socket.AF_INET, host)
    except OSError:
        try:
            packed = b"\4" + socket.inet_pton(socket.AF_INET6, host)
        except OSError:
            packed = b"\3" + bytes([len(host)]) + host.encode("ascii")
    return packed + struct.pack(">H", port)


def unpack(take):
    kind = take(1)[0]
    if kind == 3:
        host = take(take(1)[0]).decode("ascii")
    elif kind == 1:
        host = socket.inet_ntop(socket.AF_INET, take(4))
    elif kind == 4:
        host = socket.inet_ntop(socket.AF_INET6, take(16))
    else:
        raise ValueError
    return host, struct.unpack(">H", take(2))[0]


def bridge(left, right):
    # Both sockets are internal to this fixture.
    while True:
        ready, _, _ = select.select([left, right], [], [], 5)
        if not ready:
            return
        for src in ready:
            chunk = src.recv(8192)
            if not chunk:
                return
            (right if src is left else left).sendall(chunk)


class Stub(socketserver.BaseRequestHandler):
    def handle(self):
        try:
            self.serve()
        except (OSError, EOFError, ValueError):
            return

    def serve(self):
        who = self.server.server_address[0]
        if who == ALT:
            events.append("A:alternate")
            who=A
        s = self.request
        s.settimeout(4)
        peer = self.client_address[0]
        if who == SITE:
            if peer not in {B, SINGLE}:
                events.append("origin:wrong-source")
                return
            if s.recv(1024).startswith(b"GET /"):
                events.append("origin:B" if peer == B else "origin:single")
                s.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nfrom-B")
            return
        if who == B and peer != A:
            events.append("B:denied")
            return
        if fault == who:
            events.append("A:down" if who == A else "B:down")
            return
        version, length = read(s, 2)
        if version != 5 or 0 not in read(s, length):
            return
        s.sendall(b"\5\0")
        _, command, _ = read(s, 3)
        host, port = unpack(lambda n: read(s, n))
        if command == 3:
            return self.udp(who)
        if command != 1:
            return
        if who == A and host in {B, B_NAME} and port == ports[B]:
            events.append("A:name" if host == B_NAME else "A:ip")
            dest = B
        elif who in {B, SINGLE} and host in DESTS and port == 80:
            events.append("B:via-A" if who == B else "single:direct")
            dest = SITE
        else:
            events.append("forbidden-destination")
            return
        with socket.create_connection((dest, ports[dest]), timeout=3, source_address=(who, 0)) as next_hop:
            s.sendall(b"\5\0\0" + addr(who, 0))
            bridge(s, next_hop)

    def udp(self, who):
        import io
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as u:
            u.bind((who, 0))
            u.settimeout(3)
            self.request.sendall(b"\5\0\0" + addr(*u.getsockname()))
            if who == B:
                ports["relay"] = u.getsockname()[1]
            while True:
                data, peer = u.recvfrom(8192)
                if data[:3] != b"\0\0\0":
                    return
                buf = io.BytesIO(data[3:])
                dest, port = unpack(buf.read)
                payload = buf.read()
                if who == B:
                    if peer[0] != A or dest not in DESTS or port != 12345:
                        events.append("udp:denied")
                        return
                    events.append("udp:B-via-A")
                    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as upstream:
                        upstream.bind((B, 0))
                        upstream.settimeout(2)
                        upstream.sendto(payload, (SITE, ports["udp"]))
                        reply = upstream.recv(8192)
                else:
                    if dest not in {B,B_NAME} or port != ports.get("relay"):
                        events.append("udp:bad-dest")
                        return
                    events.append("udp:A")
                    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as upstream:
                        upstream.bind((A, 0))
                        upstream.settimeout(2)
                        upstream.sendto(payload, (B,port))
                        reply=upstream.recv(8192)
                u.sendto(b"\0\0\0" + addr(dest, port) + reply, peer)


class Datagram(socketserver.BaseRequestHandler):
    def handle(self):
        data, sock = self.request
        if self.client_address[0] == B:
            events.append("udp:origin-B")
            sock.sendto(b"ack-" + data, self.client_address)


def negotiate(port, command, host, target):
    s = socket.create_connection((PC, port), timeout=3)
    try:
        s.sendall(b"\5\1\0")
        if read(s, 2) != b"\5\0":
            raise ValueError
        s.sendall(bytes([5,command,0]) + addr(host,target))
        if read(s,3) != b"\5\0\0":
            raise ValueError
        return s,unpack(lambda n:read(s,n))
    except BaseException:
        s.close()
        raise


def check_tcp(mixed, host):
    try:
        s, _ = negotiate(mixed,1,host,80)
        with s:
            s.sendall(b"GET / HTTP/1.1\r\nHost: site.invalid\r\nConnection: close\r\n\r\n")
            return b"from-B" in s.recv(8192)
    except (EOFError, OSError, ValueError):
        return False


def check_udp(mixed,host):
    s,relay=negotiate(mixed,3,PC,0)
    with s, socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as u:
        u.bind((PC,0))
        u.settimeout(3)
        if relay[0] not in {PC,"0.0.0.0"}:
            raise RuntimeError("not a loopback relay")
        u.sendto(b"\0\0\0"+addr(host,12345)+b"echo",(PC,relay[1]))
        return u.recv(8192).endswith(b"ack-echo")


@contextlib.contextmanager
def engine(exe, template, exit_host, entry=A):
    cfg = json.loads(json.dumps(template))
    assert not cfg["tun"]["enable"] and not cfg["allow-lan"]
    cfg["secret"] = secrets.token_hex(24)
    with socket.socket() as x, socket.socket() as y:
        x.bind((PC,0))
        y.bind((PC,0))
        mixed=x.getsockname()[1]
        cfg["mixed-port"]=mixed
        cfg["external-controller"]=f"{PC}:{y.getsockname()[1]}"
    # No external resolvers on this stand. B's name exists only in A's mapping.
    cfg["dns"]["nameserver"]=["rcode://name_error"]
    cfg["dns"]["proxy-server-nameserver"]=["rcode://name_error"]
    cfg["dns"]["nameserver-policy"]={}
    for node in cfg["proxies"]:
        is_a=node["name"]=="vpn-entry"
        dest = SINGLE if exit_host == SINGLE else B
        node["port"] = ports[entry if is_a else dest]
        node["server"]=entry if is_a else exit_host
    with tempfile.TemporaryDirectory() as work:
        with subprocess.Popen([exe,"-d",work,"-f","-"],cwd=work,stdin=subprocess.PIPE,
                              stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,
                              creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0)) as p:
            try:
                p.stdin.write(json.dumps(cfg).encode())
                p.stdin.close()
                for _ in range(75):
                    if p.poll() is not None:
                        raise RuntimeError("core startup failed")
                    try:
                        with socket.create_connection((PC,mixed),timeout=.1):
                            break
                    except OSError:
                        time.sleep(.05)
                else:
                    raise RuntimeError("no loopback proxy")
                yield mixed,cfg
            finally:
                p.terminate()
                p.wait(timeout=5)


class LoopV6(socketserver.ThreadingTCPServer):
    address_family=socket.AF_INET6

def reload_pair(cfg,entry):
    # Same authenticated loopback API used by Core::switch. Move the first hop
    # to another listener without changing the last hop.
    cfg["proxies"][0].update(server=entry,port=ports[entry])
    ctl=http.client.HTTPConnection(cfg["external-controller"],timeout=4)
    headers={"Authorization":"Bearer "+cfg["secret"],"Content-Type":"application/json"}
    ctl.request("PUT","/configs",json.dumps({"payload":json.dumps(cfg)}),headers)
    response=ctl.getresponse()
    assert response.status in (200,204),response.status
    response.read()
    ctl.request("DELETE","/connections",headers=headers)
    response=ctl.getresponse()
    assert response.status in (200,204),response.status
    response.read()
    ctl.close()


def main():
    global fault
    templates=json.load(sys.stdin)
    exe=Path(os.environ["MIHOMO"]).resolve()
    assert hashlib.sha256(exe.read_bytes()).hexdigest()==templates["hash"]
    with contextlib.ExitStack() as stack:
        for host in (SITE, B, A, "udp", ALT, SINGLE):
            server=socketserver.ThreadingUDPServer((SITE,0),Datagram) if host=="udp" else (LoopV6 if host=="::1" else socketserver.ThreadingTCPServer)((host,0),Stub)
            server.daemon_threads=True
            stack.enter_context(server)
            ports[host]=server.server_address[1]
            threading.Thread(target=server.serve_forever,daemon=True).start()
            stack.callback(server.shutdown)
        with engine(exe, templates["single"], SINGLE) as (mixed, config):
            assert check_tcp(mixed, "site.invalid"), events
            assert events == ["single:direct", "origin:single"], events
            print("Control: single-hop site accepted expected source")
        events.clear()
        with engine(exe,templates["single"],B) as (mixed,config):
            assert not check_tcp(mixed,"192.0.2.7") and "B:denied" in events
            print("Control: direct PC -> B rejected")
        for host in (B_NAME,B):
            events.clear()
            with engine(exe,templates["double"],host) as (mixed,config):
                for dest in ("site.invalid","192.0.2.7","2001:db8::7"):
                    assert check_tcp(mixed,dest),events
                assert events.count("origin:B")==events.count("B:via-A")==3,events
                assert events.count("A:name" if host==B_NAME else "A:ip")==3,events
                assert "B:denied" not in events,events
                print("TCP ordered path (three targets)",events)
                if host==B:
                    for dst in ("192.0.2.7","2001:db8::7"):
                        try:
                            assert check_udp(mixed,dst),events
                        except OSError as e:
                            raise RuntimeError(f"UDP did not complete: {events}") from e
                    assert events.count("udp:origin-B")==2,events
                    print("UDP ordered path",events[-6:])
                events.clear()
                reload_pair(config,ALT)
                time.sleep(.28)
                assert check_tcp(mixed,"site.invalid"),events
                assert "A:alternate" in events and "B:via-A" in events and "origin:B" in events,events
                print("Live reload to alternate entry verified",events)
                for node in (A,B):
                    fault=node
                    events.clear()
                    assert not check_tcp(mixed,"192.0.2.7")
                    assert ("A:down" if node == A else "B:down") in events, events
                    assert not {"origin:B", "origin:single", "B:denied", "forbidden-destination"}.intersection(events), events
                    print("TCP closed on failure:", sorted(set(events)))
                fault=""
        events.clear()
        for node in (A, B):
            fault = node
            events.clear()
            with engine(exe, templates["double"], B) as (mixed, config):
                try:
                    delivered = check_udp(mixed, "192.0.2.7")
                except (OSError, EOFError, ValueError):
                    delivered = False
                assert not delivered and ("A:down" if node == A else "B:down") in events, events
                assert not {"udp:origin-B", "udp:denied", "B:denied", "forbidden-destination"}.intersection(events), events
                print("UDP closed on failure:", sorted(set(events)))
        fault = ""
        events.clear()
        with engine(exe,templates["double"],B_NAME,ALT) as (mixed,config):
            assert check_tcp(mixed,"192.0.2.7"),events
            assert "A:alternate" in events and "A:name" in events and "origin:B" in events,events
            print("Cold restart, alternate entry and hostname-only B verified")
if __name__=="__main__":
    main()

