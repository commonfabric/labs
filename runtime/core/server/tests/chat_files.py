"""Exercise durable attachment bytes and metadata through the admitted room APIs."""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import http.client
import json
from pathlib import Path
import sqlite3
from tempfile import TemporaryDirectory
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from view_subscription import subscribe


PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC"
)
BLOCK = 2 * 1024 * 1024


def request(port, method, route, cookie, body=None, status=200, *, chunked=False):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        headers = {"Cookie": cookie, "Content-Type": "application/octet-stream"}
        if chunked:
            headers["Transfer-Encoding"] = "chunked"
        elif body and len(body) > BLOCK:
            headers["Content-Length"] = str(len(body))
            headers["Expect"] = "100-continue"
            body = None
        try:
            conn.request(method, route, body, headers, encode_chunked=chunked)
        except BrokenPipeError:
            if not chunked or status != 413:
                raise
        response = conn.getresponse()
        contents = response.read()
        assert response.status == status, (route, response.status, contents[:500])
        return response, contents
    finally:
        conn.close()


def upload(actor, message, instance, body, *, name="photo.png", id=None, status=200):
    file_id = id or str(uuid4())
    route = "/api/chat-files?" + urlencode({
        "instance": instance, "message": message, "id": file_id, "name": name,
    })
    request(actor.port, "POST", route, actor.cookie, body, status)
    return file_id


def compose_packet(instance, action, args, files, event_id=None):
    event = {"id": event_id or str(uuid4()), "workload": "fabrichat", "action": action,
             "args": args, "instance": instance}
    header = json.dumps({
        "event": event,
        "files": [{"id": id, "name": name, "size": len(body)} for id, name, body in files],
    }).encode()
    return len(header).to_bytes(4, "big") + header + b"".join(body for _, _, body in files)


def compose(actor, instance, action, args, files, *, event_id=None, status=200):
    packet = compose_packet(instance, action, args, files, event_id)
    chunked = len(packet) > BLOCK
    return json.loads(request(actor.port, "POST", "/api/chat-compose", actor.cookie,
                              [packet] if chunked else packet, status, chunked=chunked)[1])


def composed(binary):
    with TemporaryDirectory(prefix="row-chat-compose-") as folder:
        database = Path(folder) / "chat.sqlite"
        with running_server(binary, database) as port:
            owner, peer, outsider = [Actor(port) for _ in range(3)]
            room = str(uuid4())
            instance = "shared:" + room
            call(port, "/api/chat-rooms", owner.cookie, {
                "action": "create", "room": room, "title": "Composing room",
            })
            call(port, "/api/chat-rooms", owner.cookie, {
                "action": "grant", "room": room, "member": peer.id,
            })
            first = [(str(uuid4()), "photo.png", PNG), (str(uuid4()), "notes.txt", b"notes")]
            first_id = str(uuid4())
            owner.event("fabrichat", "sendAttached", {"text": ""}, instance=instance, status=422)
            compose(owner, instance, "send", {"text": ""}, [], status=400)
            compose(owner, instance, "send", {"text": ""}, first * 2, status=400)
            compose(outsider, instance, "send", {"text": ""}, first, status=404)
            with subscribe(peer, "fabrichat", instance) as feed:
                receipt = compose(owner, instance, "send", {"text": ""}, first, event_id=first_id)
                feed.delta(receipt["revision"])
                root, = feed.state["view"]["messages"]
                assert root["text"] == "" and root["issuer"] == owner.id
                assert [file["messageId"] for file in feed.state["view"]["files"]] == [root["$key"]] * 2
            assert compose(owner, instance, "send", {"text": ""}, first, event_id=first_id) == receipt
            altered = [(first[0][0], first[0][1], b"other"), first[1]]
            compose(owner, instance, "send", {"text": ""}, altered, event_id=first_id, status=409)
            compose(owner, instance, "send", {"text": ""}, first, status=409)
            def count(db):
                return db.execute("SELECT count(*) FROM row_attachment_files").fetchone()[0]

            reply = (str(uuid4()), "peer.txt", b"concurrent peer")
            new_root = (str(uuid4()), "owner.txt", b"concurrent owner")
            args = {"rootId": root["$key"], "text": ""}
            compose(peer, instance, "reply", {**args, "rootId": "missing"}, [reply], status=422)
            with sqlite3.connect(database) as db:
                assert count(db) == 2
                db.execute("""CREATE TRIGGER fail_bundle BEFORE INSERT ON row_attachment_files
                    WHEN NEW.name='abort.txt' BEGIN SELECT RAISE(ABORT, 'forced rollback'); END""")
            aborted = [(str(uuid4()), "before.txt", b"before"), (str(uuid4()), "abort.txt", b"abort")]
            compose(owner, instance, "send", {"text": "Should roll back"}, aborted, status=500)
            with sqlite3.connect(database) as db:
                assert count(db) == 2
                db.execute("DROP TRIGGER fail_bundle")
            assert owner.view("fabrichat", instance=instance)["messages"] == [root]
            with ThreadPoolExecutor(max_workers=2) as concurrent:
                one = concurrent.submit(compose, owner, instance, "send", {"text": "Owner message"}, [new_root])
                two = concurrent.submit(compose, peer, instance, "reply", args, [reply])
                assert one.result()["revision"] != two.result()["revision"]
            current = owner.view("fabrichat", instance=instance)
            assert len(current["messages"]) == 3
            by_file = {file["id"]: file["messageId"] for file in current["files"]}
            by_message = {message["$key"]: message for message in current["messages"]}
            assert by_message[by_file[reply[0]]]["replyTo"] == root["$key"]
            assert by_message[by_file[reply[0]]]["text"] == ""
            assert by_message[by_file[new_root[0]]]["issuer"] == owner.id
            packet = compose_packet(
                instance, "send", {"text": ""}, [(str(uuid4()), "revoked.txt", b"denied")],
            )
            with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as in_flight:
                in_flight.putrequest("POST", "/api/chat-compose")
                in_flight.putheader("Cookie", peer.cookie)
                in_flight.putheader("Content-Type", "application/octet-stream")
                in_flight.putheader("Content-Length", str(len(packet)))
                in_flight.endheaders(packet[:-1])
                call(port, "/api/chat-rooms", owner.cookie, {
                    "action": "revoke", "room": room, "member": peer.id,
                })
                in_flight.send(packet[-1:])
                response = in_flight.getresponse()
                assert response.status == 404, response.read()
            route = f"/api/chat-files/{reply[0]}?" + urlencode({"instance": instance})
            request(port, "GET", route, peer.cookie, status=404)
        with running_server(binary, database, port):
            assert compose(owner, instance, "send", {"text": ""}, first, event_id=first_id) == receipt
            assert owner.view("fabrichat", instance=instance) == current
            assert request(port, "GET", route, owner.cookie)[1] == reply[2]
            request(port, "GET", route, peer.cookie, status=404)
    print("FabriChat composer: one-frame attachment-only send, concurrency, rollback, replay and revocation")



def check(binary):
    with TemporaryDirectory(prefix="row-chat-files-") as folder:
        database = Path(folder) / "chat.sqlite"
        with running_server(binary, database) as port:
            owner, peer, outsider = [Actor(port) for _ in range(3)]
            room, other = str(uuid4()), str(uuid4())
            instance, other_instance = "shared:" + room, "shared:" + other
            for key, title in [(room, "Photos"), (other, "Other room")]:
                call(port, "/api/chat-rooms", owner.cookie, {
                    "action": "create", "room": key, "title": title,
                })
            files_route = "/api/chat-files?" + urlencode({"instance": instance})
            other_files = "/api/chat-files?" + urlencode({"instance": other_instance})
            call(port, files_route, status=401)
            call(port, files_route, outsider.cookie, status=404)
            assert call(port, files_route, owner.cookie)[0] == {"ok": True, "files": []}
            _, reader_cookie = call(port, "/api/session?role=reader")
            reader_cookie = reader_cookie.split(";")[0]
            reader = call(port, "/api/session", reader_cookie)[0]["actor"]["id"]
            for member in (peer.id, reader):
                call(port, "/api/chat-rooms", owner.cookie, {
                    "action": "grant", "room": room, "member": member,
                })
            owner.event("fabrichat", "send", {"text": "Room photo"}, instance=instance)
            key = owner.view("fabrichat", instance=instance)["messages"][0]["$key"]
            too_big = b"x" * (BLOCK + 1)
            upload(owner, key, instance, too_big, status=413)
            stream_route = "/api/chat-files?" + urlencode({
                "instance": instance, "message": key, "id": str(uuid4()),
                "name": "stream.bin",
            })
            request(port, "POST", stream_route, owner.cookie, [too_big], status=413, chunked=True)
            upload(owner, key, instance, b"", status=400)
            upload(owner, key, instance, PNG, name="../invalid.png", status=400)
            upload(owner, key, other_instance, PNG, status=404)
            upload(peer, key, instance, PNG, status=404)
            upload(outsider, key, instance, PNG, status=404)
            assert owner.view("fabrichat", instance=instance)["files"] == []
            with subscribe(peer, "fabrichat", instance) as feed:
                file_id = upload(owner, key, instance, PNG)
                feed.delta(2)
                assert feed.state["view"]["files"] == [{
                    "id": file_id, "messageId": key, "name": "photo.png",
                    "mediaType": "image/png", "size": len(PNG),
                }]
            for cookie in (owner.cookie, peer.cookie, reader_cookie):
                listing, items = request(port, "GET", files_route, cookie)
                assert listing.getheader("Cache-Control") == "no-store"
                assert json.loads(items) == {"ok": True, "files": feed.state["view"]["files"]}
            assert call(port, other_files, owner.cookie)[0]["files"] == []
            assert call(port, "/api/chat-files", reader_cookie)[0]["files"] == []
            assert upload(owner, key, instance, PNG, id=file_id) == file_id
            upload(owner, key, instance, b"other", id=file_id, status=409)
            route = f"/api/chat-files/{file_id}?" + urlencode({"instance": instance})
            with sqlite3.connect(database) as db:
                before = db.execute("SELECT count(*),sum(size) FROM row_attachment_files").fetchone()
                assert before == (1, len(PNG))
                db.execute("""CREATE TRIGGER reject_file_revision BEFORE UPDATE ON spaces
                    WHEN NEW.workload='fabrichat'
                    BEGIN SELECT RAISE(ABORT, 'test attachment rollback'); END""")
            rejected = upload(owner, key, instance, b"rollback", status=500)
            with sqlite3.connect(database) as db:
                assert db.execute("SELECT count(*),sum(size) FROM row_attachment_files").fetchone() == before
                db.execute("DROP TRIGGER reject_file_revision")
            request(port, "GET", route.replace(file_id, rejected), owner.cookie, status=404)
            preview, contents = request(port, "GET", route + "&preview=true", reader_cookie)
            assert contents == PNG
            assert preview.getheader("Content-Type") == "image/png"
            assert preview.getheader("Content-Disposition").startswith("inline")
            assert preview.getheader("Cache-Control") == "no-store"
            assert preview.getheader("X-Content-Type-Options") == "nosniff"
            downloaded, contents = request(port, "GET", route, peer.cookie)
            assert downloaded.getheader("Cache-Control") == "no-store"
            assert contents == PNG and downloaded.getheader("Content-Disposition").startswith("attachment")
            owner.event("fabrichat", "editMessage", {"messageId": key, "text": "Edited photo"}, instance=instance)
            assert request(port, "GET", route, peer.cookie)[1] == PNG
            request(port, "GET", route, outsider.cookie, status=404)
            request(port, "GET", f"/api/chat-files/{file_id}?instance={other_instance}", owner.cookie, status=404)
            script = b'<svg xmlns="http://www.w3.org/2000/svg"><script>test()</script></svg>'
            disguised = upload(owner, key, instance, script, name="active.png")
            response, contents = request(port, "GET", route.replace(file_id, disguised) + "&preview=true", peer.cookie)
            assert contents == script and response.getheader("Content-Type") == "application/octet-stream"
            assert response.getheader("Content-Disposition").startswith("attachment")
            for _ in range(15):
                upload(owner, key, instance, b"x" * BLOCK, name="bound.dat")
            upload(owner, key, instance, b"x" * BLOCK, name="overflow.dat", status=413)
            compose(owner, instance, "send", {"text": "Too much data"}, [
                (str(uuid4()), "small.txt", b"small"), (str(uuid4()), "large.dat", b"x" * BLOCK),
            ], status=413)
            assert len(owner.view("fabrichat", instance=instance)["messages"]) == 1
            with sqlite3.connect(database) as db:
                assert db.execute("SELECT count(*),sum(size) FROM row_attachment_files").fetchone() == (
                    17, 15 * BLOCK + len(PNG) + len(script),
                )
            owner.event("fabrichat", "send", {"text": "Many small files"}, instance=other_instance)
            other_key = owner.view("fabrichat", instance=other_instance)["messages"][0]["$key"]
            seed = upload(owner, other_key, other_instance, b"x", name="small.dat")
            with sqlite3.connect(database) as db:
                db.execute("PRAGMA foreign_keys=ON")
                db.execute(
                    """WITH RECURSIVE slots(n) AS (
                       VALUES (1) UNION ALL SELECT n+1 FROM slots WHERE n<255
                    )
                    INSERT INTO row_attachment_files(workload,scope,relation,id,message_id,name,media_type,body,size)
                    SELECT workload,scope,relation,lower(hex(randomblob(16))),message_id,name,media_type,body,size
                    FROM row_attachment_files CROSS JOIN slots WHERE id=?""",
                    (seed,),
                )
            upload(owner, other_key, other_instance, b"y", status=413)
            compose(owner, other_instance, "send", {"text": ""}, [
                (str(uuid4()), "one.txt", b"one"),
            ], status=413)
            call(port, "/api/chat-rooms", owner.cookie, {
                "action": "revoke", "room": room, "member": peer.id,
            })
            request(port, "GET", route, peer.cookie, status=404)
            request(port, "GET", route, reader_cookie)
            call(port, files_route, peer.cookie, status=404)
            assert len(call(port, other_files, owner.cookie)[0]["files"]) == 256
            retained, _ = call(port, files_route, reader_cookie)
            assert len(retained["files"]) == 17
        with running_server(binary, database, port):
            request(port, "GET", route, reader_cookie)
            request(port, "GET", route, peer.cookie, status=404)
            assert len(owner.view("fabrichat", instance=instance)["files"]) == 17
            assert call(port, files_route, reader_cookie)[0] == retained
            call(port, files_route, peer.cookie, status=404)
    print("FabriChat files: room admission, current revocation, byte and count limits, atomic rollback and restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    check(binary)
    composed(binary)
