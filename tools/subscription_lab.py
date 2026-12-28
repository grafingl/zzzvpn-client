"""Local-only provider fixture for controller::subscription_test. No system trust changes."""
import base64
import collections
import datetime as dt
import ipaddress
import os
from pathlib import Path
import ssl
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID, ExtendedKeyUsageOID

IP = "127.0.0.1"
HAPP = "Happ/4.0.1 (Windows NT 10.0; Win64; x64)"
STANDARD = "clash.meta/v1.19.36"
EXPECT = {"/a": [HAPP, HAPP, STANDARD, STANDARD], "/b": [STANDARD, HAPP, HAPP, HAPP]}
GRID = "/Input/Aa+B=Z%2b/" + "Ab09" * 36 + "?user=Cc+&key=Q%2F9z=&check=7"
EXPECT[GRID] = [STANDARD]*5 + [HAPP]*6
EXPECT[GRID[:-1]] = [HAPP]
EXPECT["/retry"] = [HAPP]*3
SEEN = collections.defaultdict(list)
TOGETHER = threading.Barrier(2, timeout=9)
LOCK = threading.Lock()


def test_server(directory):
    start = dt.datetime.now(dt.timezone.utc)
    ca_name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "ZZZvpn disposable test CA")])
    ca_key = ec.generate_private_key(ec.SECP256R1())
    key = ec.generate_private_key(ec.SECP256R1())

    def certificate(name, public_key, ca):
        builder = (x509.CertificateBuilder().issuer_name(ca_name).subject_name(name)
                   .public_key(public_key).serial_number(x509.random_serial_number())
                   .not_valid_before(start - dt.timedelta(minutes=1))
                   .not_valid_after(start + dt.timedelta(hours=1))
                   .add_extension(x509.BasicConstraints(ca=ca, path_length=None), True))
        if not ca:
            builder = (builder.add_extension(x509.SubjectAlternativeName([x509.IPAddress(ipaddress.ip_address(IP))]), False)
                       .add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), False))
        return builder.sign(ca_key, hashes.SHA256()).public_bytes(serialization.Encoding.PEM)

    (directory / "ca.pem").write_bytes(certificate(ca_name, ca_key.public_key(), True))
    server_name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, IP)])
    pem = directory / "listener.pem"
    pem.write_bytes(certificate(server_name, key.public_key(), False) + key.private_bytes(
        serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(pem)
    pem.unlink()
    server = ThreadingHTTPServer((IP, 0), Provider)
    server.socket = ctx.wrap_socket(server.socket, server_side=True)
    return server


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path not in EXPECT or "Authorization" in self.headers or "Cookie" in self.headers:
            self.send_error(400)
            return
        with LOCK:
            SEEN[self.path].append(self.headers.get("User-Agent"))
            count = len(SEEN[self.path])
        if (self.path == "/retry" and count == 1) or self.path == GRID[:-1]:
            self.send_response(200)
            self.send_header("Content-Length", "4")
            self.end_headers()
            self.wfile.write(b"none")
            return
        if self.path in ["/a", "/b"] and count in (1, 4):
            TOGETHER.wait()  # A serial implementation fails instead of passing by chance.
        if self.path == "/b" and count == 2:
            self.send_error(403)
            return
        left = self.path == "/a"
        title = "Север" if left else "Орбита"
        data = ("trojan://synthetic@" + ("a" if left else "b") + ".invalid:443#Москва").encode()
        body = base64.b64encode(data) if left else data
        self.send_response(200)
        self.send_header("PrOFiLE-TITLE", "base64:" + base64.b64encode(title.encode()).decode())
        self.send_header("profile-update-INTERVAL", "2")
        if left:
            self.send_header("Subscription-USerinfo", "total = 80; download=9; upload = 3")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def main():
    scratch = Path(__file__).resolve().parents[1] / "target"
    with tempfile.TemporaryDirectory(prefix="zzzvpn-https-", dir=scratch) as root:
        path = Path(root)
        with test_server(path) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                for stage in ["reject", "import", "restore"]:
                    env = dict(os.environ, LOCALAPPDATA=root, ZZZVPN_TLS_STAGE=stage,
                               ZZZVPN_TLS_PORT=str(server.server_port))
                    env.pop("SSL_CERT_DIR", None)
                    env["SSL_CERT_FILE"] = str(path / ("no-ca.pem" if stage == "reject" else "ca.pem"))
                    subprocess.run([sys.argv[1], "--exact", "controller::subscription_test::https_profile_roundtrip",
                                    "--ignored", "--nocapture"], env=env, check=True, timeout=55)
                    if stage == "reject":
                        assert not SEEN, "untrusted certificate was accepted"
                    else:
                        assert (path / "ZZZvpn" / "servers.dat").is_file()
                for stage in [f"input{n}" for n in range(10)] + ["retry","boundary"]:
                    with tempfile.TemporaryDirectory(prefix="zzzvpn-https-", dir=scratch) as fresh:
                        env.update(LOCALAPPDATA=fresh, ZZZVPN_TLS_STAGE=stage)
                        case = subprocess.run([sys.argv[1], "--exact", "controller::subscription_test::https_profile_roundtrip",
                                               "--ignored", "--nocapture"], env=env, capture_output=True, timeout=55)
                        if case.returncode:
                            print(stage, case.stderr.decode(errors="replace")[:450])
                            raise AssertionError("field check failed")
            finally:
                server.shutdown()
    assert dict(SEEN) == EXPECT, "per-provider User-Agent sequence mismatch"
    print("TLS rejected unknown CA. HTTPS requests verified before and after DPAPI reload, including 403.")
    print("Same-frame boundary verified: rejected before field update, accepted after update")
    print("Both agents: 5 clean input paths each, retry with duplicate lines and single in-flight refresh verified.")
    for label in ["/a","/b"]:
        sequence = SEEN[label]
        print("Provider", label[-1].upper(), ["Happ" if ua == HAPP else "Standard" for ua in sequence])


if __name__ == "__main__":
    main()
