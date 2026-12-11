"""Use four compiled hosts, independent TLS keys, and externally signed viewer statements."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
from pathlib import Path
import select
import socket
import socketserver
import sqlite3
import ssl
import struct
import subprocess
import tempfile
import threading
import time
import uuid

from http_acceptance import call, running_process, running_server
from many_spaces import session


class Relay(socketserver.ThreadingTCPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, target_port):
        self.target_port = target_port
        self.opens = 0
        self.bytes_forwarded = 0
        self.bytes_to_source = 0
        self.tunnels = set()
        self.lock = threading.Lock()
        self.held = threading.Event()
        self.release = threading.Event()
        self.release.set()
        self.reply_held = threading.Event()
        self.reply_release = threading.Event()
        self.reply_release.set()
        super().__init__(("127.0.0.1", 0), Tunnel)

    def disconnect(self):
        with self.lock:
            for sock in self.tunnels:
                try:
                    sock.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass


class Tunnel(socketserver.BaseRequestHandler):
    def handle(self):
        with self.server.lock:
            self.server.opens += 1
            self.server.tunnels.add(self.request)
        with socket.create_connection(("127.0.0.1", self.server.target_port)) as upstream:
            try:
                while True:
                    readable, _, _ = select.select([self.request, upstream], [], [], 10)
                    if not readable:
                        return
                    for source in readable:
                        data = source.recv(65536)
                        if not data:
                            return
                        if source is self.request and not self.server.release.is_set():
                            self.server.held.set()
                            if not self.server.release.wait(timeout=5):
                                return
                        if source is upstream and not self.server.reply_release.is_set():
                            self.server.reply_held.set()
                            if not self.server.reply_release.wait(timeout=5):
                                return
                        time.sleep(0.025)
                        with self.server.lock:
                            (upstream if source is self.request else self.request).sendall(data)
                            self.server.bytes_forwarded += len(data)
                            if source is self.request:
                                self.server.bytes_to_source += len(data)
            except (OSError, ValueError):
                return
            finally:
                with self.server.lock:
                    self.server.tunnels.discard(self.request)


def run(args, cwd):
    return subprocess.check_output(args, cwd=cwd, stderr=subprocess.PIPE, text=True).strip()


def sign(key, request=None):
    tool = Path(__file__).with_name("peer-proof.ts")
    args = ["deno", "run", "--frozen", "--allow-read=" + str(key), str(tool), str(key)]
    if request is not None:
        args.append(json.dumps(request))
    return run(args, tool.parents[2])


def credentials(path, ca_root):
    path.mkdir()
    run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", "key.pem"], path)
    run(["openssl", "req", "-new", "-key", "key.pem", "-subj", "/CN=localhost", "-out", "request.pem"], path)
    (path / "extensions").write_text("subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth,clientAuth\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n")
    run(["openssl", "x509", "-req", "-in", "request.pem", "-CA", str(ca_root/"ca.pem"), "-CAkey", str(ca_root/"ca-key.pem"), "-CAcreateserial", "-days", "1", "-extfile", "extensions", "-out", "cert.pem"], path)
    (path/"ca.pem").write_bytes((ca_root/"ca.pem").read_bytes())
    return sign(path/"key.pem")


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        return sock.getsockname()[1]


def config(path, listen, spaces, *, exports=(), imports=(), bindings=(), measure_exports=False):
    (path/"spaces.json").write_text(json.dumps({"spaces":spaces,"bindings":bindings}))
    (path/"peers.json").write_text(json.dumps({"listen":f"127.0.0.1:{listen}","certificate":"cert.pem","key":"key.pem","ca":"ca.pem","imports":imports,"exports":exports,"measure_exports":measure_exports}))


def verify_unsigned_tls(root, source_port, proof):
    context = ssl.create_default_context(cafile=str(root / "ca.pem"))
    request = json.dumps({"version": 1, "proof": proof}).encode()
    with socket.create_connection(("127.0.0.1", source_port), timeout=5) as tcp:
        try:
            with context.wrap_socket(tcp, server_hostname="localhost") as tls:
                tls.sendall(struct.pack(">I", len(request)) + request)
                assert not tls.recv(1), "Peer without a certificate obtained an application reply"
        except (ssl.SSLError, ConnectionResetError):
            pass


def measure_pushdown(relay, consumer, key, source_http, prefix, owner, host, measured):
    call(source_http, prefix + "/event", owner, {
        "workload": "topics", "action": "file", "id": str(uuid.uuid4()),
        "args": {"title": "Shared", "body": "Second fixed match"},
    })
    query = json.loads(sign(key, {**consumer[3], "select": [7, "Shared", [12]]}))
    tampered, _ = call(*consumer[:3], {**query, "select": [7, "Changed", [12]]}, status=403)
    assert tampered == {"kind": "refused"}
    invalid = json.loads(sign(key, {**query, "select": [7, True, [12]]}))
    assert call(*consumer[:3], invalid, status=400)[0] == {"kind": "invalid"}

    counts = []
    old_count = 2
    connections = relay.opens
    for source_size in (100, 10_000):
        # Load older synthetic history directly into the disposable source.
        # Fixed real matches remain at the same revision and sort positions.
        with sqlite3.connect(host / "board.sqlite") as db:
            db.executemany(
                "INSERT INTO rows(workload,scope,relation,row_key,body) VALUES('topics','','topics',?,?)",
                ((f"fixture-{i}", json.dumps({
                    "number": -i, "issuer": "synthetic", "title": f"Unrelated {i}", "body": "Synthetic fixture",
                })) for i in range(old_count, source_size)),
            )
            assert db.execute(
                "SELECT count(*) FROM rows WHERE workload='topics' AND scope='' AND relation='topics'"
            ).fetchone() == (source_size,)
        old_count = source_size
        offset = relay.bytes_forwarded
        reply, _ = call(*consumer[:3], query)
        assert reply["rows"] == [{"12": 2}, {"12": 1}], reply
        assert reply["position"] == 2
        last_measure = [line for line in measured.read_text().splitlines() if line.startswith("row-peer-export ")][-1]
        metrics = {name: int(value) for name, value in
                   (item.split("=") for item in last_measure.split()[1:])}
        assert metrics["examined"] == 50 and metrics["fullscan"] == metrics["sorts"] == 0, metrics
        # A taller B-tree can add a page lookup for the same indexed window.
        assert metrics["page-hits"] + metrics["page-misses"] <= metrics["examined"], metrics
        counts.append((metrics["steps"], len(reply["rows"]), relay.bytes_forwarded - offset))
        print(f"{source_size} source rows: {metrics}")
    assert relay.opens == connections, "Expected one warmed mTLS connection"
    assert counts[0] == counts[1], counts
    print(f"100 vs 10000 source rows: {counts[0]} (VM steps, records, encrypted bytes)")



def wait_for_source_log(log, marker):
    deadline = time.monotonic() + 5
    while marker not in log.read_text():
        assert time.monotonic() < deadline, marker
        time.sleep(0.02)


def query_at_position(peer, position):
    deadline = time.monotonic() + 5
    while True:
        result, _ = call(*peer)
        if result["position"] == position:
            return result
        assert time.monotonic() < deadline, result
        time.sleep(0.05)


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-mtls-") as temp, ExitStack() as stack:
        root = Path(temp)
        run(["openssl","req","-x509","-newkey","ed25519","-nodes","-keyout","ca-key.pem","-out","ca.pem","-days","1","-subj","/CN=Test CA","-addext","basicConstraints=critical,CA:TRUE","-addext","keyUsage=critical,keyCertSign,cRLSign"],root)
        hosts = [root/f"host-{i}" for i in range(4)]
        did = [credentials(path, root) for path in hosts]
        client_key = root/"viewer.pem"
        run(["openssl","genpkey","-algorithm","ED25519","-out",str(client_key)],root)
        viewer = sign(client_key)
        source_port = port()
        relay = Relay(source_port)
        threading.Thread(target=relay.serve_forever, daemon=True).start()
        stack.callback(relay.server_close)
        stack.callback(relay.shutdown)
        handle = "recent-topics"
        binding = {"consumer":"bridge","source":"board","name":"latest","workload":"topics","export":"topics","lock":{"title":{"id":3},"number":{"id":4}},"fields":[{"id":7,"name":"title","kind":"string"},{"id":12,"name":"number","kind":"integer"}]}
        exports = [{"consumer_did":d,"handle":handle,"space":"bridge","binding":"latest","mirror":d==did[3]} for d in did[1:]]
        config(hosts[0], source_port, ["board","bridge"], exports=exports, bindings=[binding], measure_exports=True)
        measured = root / "source-stderr"
        stderr = stack.enter_context(measured.open("w"))
        _, source_http = stack.enter_context(running_process(binary,hosts[0],stderr=stderr))
        prefix, owner, _ = session(source_http,"board")
        call(source_http,prefix+"/event",owner,{"workload":"topics","action":"file","id":str(uuid.uuid4()),"args":{"title":"Shared","body":"Not exported"}})
        with sqlite3.connect(hosts[0]/"board.sqlite") as db:
            digest=db.execute("SELECT plan_hash FROM spaces WHERE workload='topics' AND scope=''").fetchone()[0]
        grants=[{"peer":d,"consumer":"bridge","binding":"latest","workload":"topics","export":"topics","viewer":viewer,"fields":{"3":"title","4":"number"},"plan_digest":digest} for d in did[1:]]
        grant_file=hosts[0]/"board.exports.json"
        grant_file.write_text(json.dumps(grants))
        clients=[]
        for path,client_did in zip(hosts[1:],did[1:]):
            imports=[{"space":"desk","name":"recent","source_did":did[0],"handle":handle,"address":f"127.0.0.1:{relay.server_address[1]}","tls_name":"localhost"}]
            if client_did == did[3]:
                imports[0]["mirror_source"] = "board"
                imports[0]["fenced_event"] = {"workload": "topics", "action": "file"}
            is_mirror = client_did == did[3]
            config(path,port(),["desk"],imports=imports,measure_exports=is_mirror)
            if is_mirror:
                mirror_log = root / "mirror-stderr"
                mirror_stderr = stack.enter_context(mirror_log.open("w"))
                _, channel = stack.enter_context(running_process(binary, path, stderr=mirror_stderr))
            else:
                channel=stack.enter_context(running_server(binary,path))
            client,cookie,recipient=session(channel,"desk")
            args={"consumer":client_did,"recipient":recipient,"source":did[0],"export":handle,"generation":1,"expires":int(time.time())+180}
            proof=json.loads(sign(client_key,args))
            clients.append((channel,client+"/remote/recent",cookie,proof))
            if client_did != did[3]:
                data,_=call(*clients[-1])
                assert data["rows"]==[{"7":"Shared","12":1}] and data["position"]==1
        assert relay.opens==2 and relay.bytes_forwarded>0
        one, two, mirror = clients
        assert call(*one)[0]["rows"]==[{"7":"Shared","12":1}]
        assert relay.opens==2, "expected TLS connection reuse"
        call(*two[:3],one[3],status=403)
        call(*one[:3],{**one[3],"export":"another"},status=403)
        call(*one[:3],{**one[3],"signature":""},status=403)
        old=json.loads(sign(client_key,{**one[3],"generation":2}))
        missing,_=call(*one[:3],old,status=503)
        assert missing=={"kind":"unavailable"}
        relay.release.clear()
        with ThreadPoolExecutor(max_workers=1) as workers:
            pending=workers.submit(call,*one,status=403)
            try:
                assert relay.held.wait(timeout=4)
                grant_file.write_text(json.dumps(grants[1:]))
            finally:
                relay.release.set()
            assert pending.result()[0]=={"kind":"refused"}
        assert call(*two)[0]["rows"]==[{"7":"Shared","12":1}]
        verify_unsigned_tls(root, source_port, two[3])
        measure_pushdown(relay, two, client_key, source_http, prefix, owner, hosts[0], measured)
        connections = relay.opens
        relay.disconnect()
        assert len(call(*two)[0]["rows"]) == 50
        assert relay.opens == connections + 1, "A stale TLS link must reconnect within one read"
        mirrored, _ = call(*mirror)
        direct, _ = call(*two)
        assert mirrored == direct
        with sqlite3.connect(hosts[3] / "desk.sqlite") as db:
            assert db.execute("SELECT generation FROM row_peer_generations").fetchall() == [(1,)]
        fenced_route = mirror[1] + "/event"
        event_id = str(uuid.uuid4())
        event = {
            "id": event_id, "workload": "topics", "action": "file",
            "args": {"title": "Fenced local event", "body": "Public fixture"},
        }
        framed = {"proof": mirror[3], "position": mirrored["position"], "event": event}
        accepted, _ = call(mirror[0], fenced_route, mirror[2], framed)
        assert accepted["ok"] and accepted["revision"] == 1
        assert call(mirror[0], fenced_route, mirror[2], framed)[0] == accepted
        with sqlite3.connect(hosts[3] / "desk.sqlite") as db:
            assert db.execute(
                "SELECT generation,position FROM row_peer_event_basis WHERE event_id=?", (event_id,)
            ).fetchall() == [(1, 2)]
            assert db.execute("SELECT COUNT(*) FROM receipts WHERE event_id=?", (event_id,)).fetchone() == (1,)
        wait_for_source_log(measured, "row-peer-watch started")
        bytes_before_push = relay.bytes_to_source
        call(source_http, prefix + "/event", owner, {
            "id": str(uuid.uuid4()), "workload": "topics", "action": "file",
            "args": {"title": "New source position", "body": "Public fixture"},
        })
        wait_for_source_log(measured, "row-peer-watch pushed base=2")
        previous = query_at_position(mirror, 3)
        assert previous["position"] == 3
        assert relay.bytes_to_source == bytes_before_push, "Mirror changes must arrive unsolicited"
        stale = {**framed, "event": {**event, "id": str(uuid.uuid4())}}
        assert call(mirror[0], fenced_route, mirror[2], stale, status=409)[0] == {"kind": "stale"}
        wait_for_source_log(measured, "row-peer-watch released")
        assert call(*mirror)[0]["position"] == 3
        relay.disconnect()
        call(source_http, prefix + "/event", owner, {
            "id": str(uuid.uuid4()), "workload": "topics", "action": "file",
            "args": {"title": "Repair after a dropped stream", "body": "Public fixture"},
        })
        repaired = query_at_position(mirror, 4)
        assert repaired["rows"][0]["7"] == "Repair after a dropped stream"
        denied_id = str(uuid.uuid4())
        denied = {**framed, "position": 4, "event": {**event, "id": denied_id}}
        relay.held.clear()
        relay.release.clear()
        with ThreadPoolExecutor(max_workers=1) as workers:
            pending = workers.submit(call, mirror[0], fenced_route, mirror[2], denied, status=403)
            try:
                assert relay.held.wait(timeout=4), "The confirmation request never reached the wire"
                assert not pending.done()
                grant_file.write_text(json.dumps(grants[1:2]))
            finally:
                relay.release.set()
            assert pending.result()[0] == {"kind": "refused"}
        deadline = time.monotonic() + 5
        while True:
            try:
                result, _ = call(*mirror, status=403)
            except AssertionError as error:
                if time.monotonic() >= deadline:
                    raise
                assert error.args[0][1] == 200, error
                time.sleep(0.05)
                continue
            assert result == {"kind": "refused"}
            break
        call(mirror[0], fenced_route, mirror[2], denied, status=409)
        with sqlite3.connect(hosts[3] / "desk.sqlite") as db:
            assert db.execute("SELECT COUNT(*) FROM receipts WHERE event_id=?", (denied_id,)).fetchone() == (0,)
            assert db.execute(
                "SELECT event_id,generation,position FROM row_peer_event_basis"
            ).fetchall() == [(event_id, 1, 2)]
            assert db.execute("SELECT COUNT(*) FROM rows WHERE relation='topics'").fetchone() == (1,)
        assert call(*two)[0]["position"] == 4
        # Re-authorize a new viewer statement in a later generation, then
        # ask the live consumer to accept a signed snapshot from the old one.
        grant_file.write_text(json.dumps(grants[1:]))
        with sqlite3.connect(hosts[0] / "board.sqlite") as db:
            db.execute("UPDATE writer_meta SET generation=2")
        proof2 = json.loads(sign(client_key, {**mirror[3], "generation": 2}))
        assert call(*mirror[:3], proof2)[0]["generation"] == 2
        with sqlite3.connect(hosts[3] / "desk.sqlite") as db:
            assert db.execute("SELECT generation FROM row_peer_generations").fetchall() == [(2,)]
        # Keep signed revocation and heartbeat traffic off the consumer socket.
        # Do not issue a browser read that could itself evict cached rows.
        expired_before = mirror_log.read_text().count("row-peer-watch expired rows")
        withdrawal_started = time.monotonic()
        relay.reply_held.clear()
        relay.reply_release.clear()
        try:
            grant_file.write_text(json.dumps(grants[1:2]))
            assert relay.reply_held.wait(4)
            deadline = time.monotonic() + 4
            while mirror_log.read_text().count("row-peer-watch expired rows") == expired_before:
                assert time.monotonic() < deadline, mirror_log.read_text()
                time.sleep(0.02)
            expired_ms = round((time.monotonic() - withdrawal_started) * 1000)
            relay.disconnect()
        finally:
            relay.reply_release.set()
        print(f"Evicted mirror rows after {expired_ms} ms without a read or source reply")
        assert call(*mirror[:3], proof2, status=403)[0] == {"kind": "refused"}
        grant_file.write_text(json.dumps(grants[1:]))
        with sqlite3.connect(hosts[0] / "board.sqlite") as db:
            db.execute("UPDATE writer_meta SET generation=1")
        stale_generation = json.loads(sign(client_key, {**mirror[3], "expires": mirror[3]["expires"] + 1}))
        assert call(*mirror[:3], stale_generation, status=503)[0] == {"kind": "unavailable"}
        print(f"Passed four mTLS hosts, persistent delayed links, signed viewer scope, mirror and in-flight source revocation ({relay.bytes_forwarded} encrypted bytes)")


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary",type=Path)
    check(parser.parse_args().binary.resolve())
