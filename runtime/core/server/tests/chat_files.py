"""Exercise durable attachment bytes and metadata through the admitted room APIs."""

import argparse
import base64
import http.client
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
            assert upload(owner, key, instance, PNG, id=file_id) == file_id
            upload(owner, key, instance, b"other", id=file_id, status=409)
            route = f"/api/chat-files/{file_id}?" + urlencode({"instance": instance})
            with sqlite3.connect(database) as db:
                before = db.execute("SELECT count(*),sum(size) FROM row_chat_files").fetchone()
                assert before == (1, len(PNG))
                db.execute("""CREATE TRIGGER reject_file_revision BEFORE UPDATE ON spaces
                    WHEN NEW.workload='fabrichat'
                    BEGIN SELECT RAISE(ABORT, 'test attachment rollback'); END""")
            rejected = upload(owner, key, instance, b"rollback", status=500)
            with sqlite3.connect(database) as db:
                assert db.execute("SELECT count(*),sum(size) FROM row_chat_files").fetchone() == before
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
            with sqlite3.connect(database) as db:
                assert db.execute("SELECT count(*),sum(size) FROM row_chat_files").fetchone() == (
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
                    INSERT INTO row_chat_files(scope,id,message_id,name,media_type,body,size)
                    SELECT scope,lower(hex(randomblob(16))),message_id,name,media_type,body,size
                    FROM row_chat_files CROSS JOIN slots WHERE id=?""",
                    (seed,),
                )
            upload(owner, other_key, other_instance, b"y", status=413)
            call(port, "/api/chat-rooms", owner.cookie, {
                "action": "revoke", "room": room, "member": peer.id,
            })
            request(port, "GET", route, peer.cookie, status=404)
            request(port, "GET", route, reader_cookie)
        with running_server(binary, database, port):
            request(port, "GET", route, reader_cookie)
            request(port, "GET", route, peer.cookie, status=404)
            assert len(owner.view("fabrichat", instance=instance)["files"]) == 17
    print("FabriChat files: room admission, current revocation, byte and count limits, atomic rollback and restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
