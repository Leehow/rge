"""Standalone, loopback-only AGF/0.1 hall backend. Requires only Python 3."""

import argparse
from collections import deque
import copy
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import threading
import time
from urllib.parse import parse_qs, unquote, urlsplit
from uuid import uuid4

HERE = Path(__file__).resolve().parent
WIRE = "agf/0.1"
CONTENT = json.loads((HERE / "content-lock.json").read_text(encoding="utf-8"))["content_hash"]
LIMITS = json.loads((HERE / "valid/00-session-accepted.json").read_text(encoding="utf-8"))["limits"]


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf8")


class RequestError(Exception):
    def __init__(self, status, code):
        super().__init__(code)
        self.status = status


def identifier(value):
    return isinstance(value, str) and bool(
        re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.:/-]{0,127}", value)
    )


def valid_context(context, view):
    if not isinstance(context, dict) or set(context) - {"selected_object_ids", "point"}:
        return False
    ids = context.get("selected_object_ids")
    if (
        not isinstance(ids, list)
        or len(ids) > 256
        or not all(identifier(v) for v in ids)
    ):
        return False
    visible = {e.get("object_id") for e in view["entities"]}
    if len(set(ids)) != len(ids) or not set(ids) <= visible:
        return False
    if "point" not in context:
        return True
    point = context["point"]
    if (
        not isinstance(point, dict)
        or set(point) != {"scene_id", "position"}
        or point["scene_id"] != view["scene_id"]
    ):
        return False
    pos = point["position"]
    return (
        isinstance(pos, dict)
        and set(pos) == {"u", "v", "h"}
        and all(type(v) in (int, float) and abs(v) <= 1000000 for v in pos.values())
        and abs(pos["h"]) <= 10000
    )


class Stream:
    def __init__(self, epoch, capabilities):
        self.capabilities = capabilities
        self.id = str(uuid4())
        self.epoch = epoch
        self.seq = 0
        self.generation = 0
        self.history = deque()
        self.size = 0

    def emit(self, kind, payload):
        self.seq += 1
        msg = dict(
            protocol=WIRE,
            session_id=self.id,
            epoch=self.epoch,
            seq=self.seq,
            type=kind,
            delivery="live",
            payload=copy.deepcopy(payload),
        )
        size = len(encode(msg))
        self.history.append((msg, size))
        self.size += size
        while len(self.history) > 256 or self.size > 8 * 1024 * 1024:
            self.size -= self.history.popleft()[1]


class Hall:
    def __init__(self, token, locked=False, project=None):
        self.token = token
        self.locked = locked
        self.changed = threading.Condition()
        self.sessions = {}
        self.commands = {}
        self.epoch = str(uuid4())
        self.revision = 0
        self.view = json.loads((HERE / "valid/01-snapshot.json").read_text(encoding="utf-8"))[
            "payload"
        ]["view"]
        self.project_id = "agf-demo"
        self.content_hash = CONTENT
        if project is not None:
            project = Path(project)
            config = json.loads(project.read_text(encoding="utf-8"))
            self.project_id = config["project_id"]
            self.content_hash = json.loads(
                (project.parent / "content.lock").read_text(encoding="utf-8")
            )["content_hash"]
            self.view = json.loads((project.parent / "initial-view.json").read_text(encoding="utf-8"))[
                "payload"
            ]["view"]
        # The host retains its own world. Player snapshots and patches are produced
        # from its disclosed records, including when an action names an object.
        self.world_entities = [
            {"audience": "player", "view": entity} for entity in self.view["entities"]
        ]
        self.world_entities.append(
            {
                "audience": "keeper",
                "view": {
                    "id": "keeper-witness",
                    "object_id": "keeper-witness",
                    "prefab": "actor.investigator",
                    "pose": {"u": 0, "v": 0, "h": 0, "yaw_rad": 0},
                    "state": "idle",
                    "label": "未公开的证人",
                    "pickable": False,
                    "actions": [],
                },
            }
        )
        self.view["entities"] = [
            record["view"]
            for record in self.world_entities
            if record["audience"] == "player"
        ]
        # This example advertises only implemented actions.
        self.view["ui"]["actions"] = []

    def handshake(self, body):
        fields = {
            "type",
            "protocols",
            "client_id",
            "client",
            "project_id",
            "content_hash",
            "capabilities",
        }
        caps = body.get("capabilities")
        client = body.get("client")
        if (
            set(body) != fields
            or body.get("type") != "session.request"
            or not identifier(body.get("client_id"))
            or not isinstance(client, dict)
            or set(client) != {"name", "version"}
            or any(
                not isinstance(client[k], str) or not 1 <= len(client[k]) <= limit
                for k, limit in (("name", 64), ("version", 32))
            )
            or not isinstance(caps, list)
            or len(caps) > 32
            or not all(identifier(c) for c in caps)
            or len(set(caps)) != len(caps)
        ):
            raise RequestError(400, "INVALID_HANDSHAKE")
        if (
            body["protocols"] != [WIRE]
            or body["project_id"] != self.project_id
            or body["content_hash"] != self.content_hash
        ):
            raise RequestError(409, "INCOMPATIBLE_SESSION")
        with self.changed:
            if len(self.sessions) >= 32:
                raise RequestError(429, "SESSION_LIMIT")
            stream = Stream(
                self.epoch, [c for c in ("text_intent", "stream_text") if c in caps]
            )
            self.sessions[stream.id] = stream
            return dict(
                protocol=WIRE,
                type="session.accepted",
                session_id=stream.id,
                epoch=self.epoch,
                content_hash=self.content_hash,
                capabilities=stream.capabilities,
                controlled_actor_ids=["actor-investigator"],
                heartbeat_ms=15000,
                limits=LIMITS,
            )

    def publish(self, kind, payload):
        for stream in self.sessions.values():
            if kind == "narration.delta" and "stream_text" not in stream.capabilities:
                continue
            stream.emit(kind, payload)
        self.changed.notify_all()

    def submit(self, stream, body):
        cid = body.get("command_id")
        if (
            body.get("type") != "player.command"
            or body.get("protocol") != WIRE
            or body.get("session_id") != stream.id
            or not isinstance(cid, str)
            or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.:/-]{0,127}", cid)
        ):
            raise RequestError(400, "INVALID_COMMAND")
        if set(body) != {
            "type",
            "protocol",
            "session_id",
            "epoch",
            "command_id",
            "observed_revision",
            "actor_ids",
            "input",
        }:
            raise RequestError(400, "INVALID_COMMAND")
        if (
            not isinstance(body["actor_ids"], list)
            or not all(identifier(v) for v in body["actor_ids"])
            or len(body["actor_ids"]) > 256
        ):
            raise RequestError(400, "INVALID_ACTORS")
        logical = [body["actor_ids"], body["input"]]
        with self.changed:
            now = time.monotonic()
            self.commands = {
                k: v
                for k, v in self.commands.items()
                if now - v[2] < LIMITS["dedup_retention_ms"] / 1000
            }
            previous = self.commands.get(cid)
            if previous:
                if previous[0] != logical:
                    raise RequestError(409, "COMMAND_ID_REUSED")
                return self.receipt(stream, cid, "duplicate")
            if len(self.commands) >= 8192:
                raise RequestError(429, "COMMAND_LIMIT")
            if body.get("epoch") != self.epoch:
                raise RequestError(409, "EPOCH_MISMATCH")
            rev = body.get("observed_revision")
            if type(rev) is not int or not 0 <= rev <= self.revision:
                raise RequestError(400, "INVALID_REVISION")
            input_data = body.get("input")
            if not isinstance(input_data, dict):
                raise RequestError(400, "INVALID_INPUT")
            if (
                input_data.get("kind") == "intent"
                and "text_intent" not in stream.capabilities
            ):
                raise RequestError(400, "UNSUPPORTED_CAPABILITY")
            # The mutex covers dedup, game transition, result, and event order.
            result = self.apply(cid, body["actor_ids"], input_data)
            self.commands[cid] = (logical, result, now)
            self.publish("command.result", result)
            return self.receipt(stream, cid, "accepted")

    @staticmethod
    def receipt(stream, cid, status):
        return dict(
            protocol=WIRE,
            type="command.receipt",
            session_id=stream.id,
            command_id=cid,
            status=status,
        )

    def apply(self, cid, actors, inp):
        result = dict(
            command_id=cid,
            status="rejected",
            code="ACTION_UNAVAILABLE",
            message="当前无法执行该动作",
            applied_revision=None,
        )
        if actors != ["actor-investigator"]:
            return result
        targets = inp.get("targets", [])
        target = (
            targets[0].get("object_id")
            if isinstance(targets, list)
            and len(targets) == 1
            and isinstance(targets[0], dict)
            else None
        )
        door = next(
            (e for e in self.view["entities"] if e.get("object_id") == target), None
        )
        ops = []
        if inp.get("kind") == "intent":
            text = inp.get("text")
            context = inp.get("context")
            if (
                set(inp) != {"kind", "text", "context"}
                or not isinstance(text, str)
                or not 1 <= len(text) <= 16384
                or not valid_context(context, self.view)
            ):
                raise RequestError(400, "INVALID_INTENT")
            log_kind = "dialogue"
            message = text
        elif (
            inp.get("kind") == "action"
            and inp.get("action_id") == "door.open"
            and door is not None
            and inp.get("targets") == [{"kind": "object", "object_id": target}]
            and inp.get("args") == {}
        ):
            if door["state"] == "closed" and not any(
                a["action_id"] == "door.open" and a["enabled"] for a in door["actions"]
            ):
                return result
            if self.locked:
                result.update(code="DOOR_LOCKED", message="门锁着，推不开。")
                return result
            if door["state"] != "closed":
                result.update(code="ALREADY_OPEN", message="书房门已经打开。")
                return result
            door.update(state="open", actions=[])
            ops.append({"op": "entity.upsert", "entity": door})
            log_kind, message = "narration", "门缓缓打开。"
        else:
            return result
        ui = self.view["ui"]
        message_id = str(uuid4())
        if inp["kind"] == "intent":
            parts = [message[i : i + 64] for i in range(0, len(message), 64)]
            for i, part in enumerate(parts):
                self.publish(
                    "narration.delta",
                    dict(message_id=message_id, chunk_index=i, text=part),
                )
        ui["log"].append(dict(message_id=message_id, kind=log_kind, text=message))
        while len(ui["log"]) > 200 or len(encode(ui["log"])) > 192 * 1024:
            ui["log"].pop(0)
        ops.append({"op": "ui.replace", "ui": ui})
        self.revision += 1
        self.publish(
            "view.patch",
            dict(base_revision=self.revision - 1, revision=self.revision, ops=ops),
        )
        if inp["kind"] == "action":
            self.publish(
                "presentation",
                dict(
                    event_id=str(uuid4()),
                    after_revision=self.revision,
                    kind="float_text",
                    target_view_id=door["id"],
                    text=message,
                    duration_ms=900,
                    ttl_ms=1500,
                ),
            )
        result.update(
            status="succeeded",
            code="OK",
            message="行动已记录" if inp["kind"] == "intent" else message,
            applied_revision=self.revision,
        )
        return result

    def status(self, stream, cid):
        with self.changed:
            entry = self.commands.get(cid)
            return dict(
                protocol=WIRE,
                type="command.status",
                session_id=stream.id,
                command_id=cid,
                status="terminal" if entry else "unknown",
                result=entry[1] if entry else None,
            )

    def attach(self, stream, last_id, force):
        # Reserve snapshot/replay and the fresh live barrier under the same lock as commits.
        with self.changed:
            stream.generation += 1
            replay = []
            first = stream.history[0][0]["seq"] if stream.history else stream.seq + 1
            epoch, _, seq = (last_id or "").rpartition(":")
            if (
                not force
                and epoch == stream.epoch
                and seq.isdecimal()
                and len(seq) <= 16
                and first - 1 <= int(seq) <= stream.seq
            ):
                replay = [
                    dict(msg, delivery="replay")
                    for msg, _ in stream.history
                    if msg["seq"] > int(seq)
                ]
            else:
                stream.emit(
                    "view.snapshot", dict(revision=self.revision, view=self.view)
                )
                replay = [stream.history[-1][0]]
            stream.emit(
                "session.notice",
                dict(code="sync_complete", message="已同步", retryable=False),
            )
            batch = [*replay, stream.history[-1][0]]
            self.changed.notify_all()
            return stream.generation, stream.seq, batch


class Server(ThreadingHTTPServer):
    daemon_threads = True

    def drop_event(self, message):
        return False

    def drop_receipt(self, receipt):
        return False

    def __init__(self, port, hall):
        self.hall = hall
        super().__init__(("127.0.0.1", port), Handler)


class Handler(BaseHTTPRequestHandler):
    # A streaming response ends when the socket closes. HTTP/1.0 makes that framing explicit.
    def log_message(self, *args):
        pass

    def reply(self, status, body):
        data = encode(body)
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def dispatch(self, method):
        try:
            hall = self.server.hall
            auth = self.headers.get("Authorization", "").encode()
            if not hmac.compare_digest(auth, ("Bearer " + hall.token).encode()):
                raise RequestError(401, "UNAUTHORIZED")
            url = urlsplit(self.path)
            parts = [unquote(p) for p in url.path.strip("/").split("/")]
            if parts[:2] != ["v0", "sessions"]:
                raise RequestError(404, "NOT_FOUND")
            if method == "POST":
                n = int(self.headers.get("Content-Length", "0"))
                if not 0 < n <= 256 * 1024:
                    raise RequestError(413, "BODY_LIMIT")
                body = json.loads(self.rfile.read(n))
                if not isinstance(body, dict):
                    raise RequestError(400, "INVALID_BODY")
                if len(parts) == 2:
                    return self.reply(201, hall.handshake(body))
            if len(parts) < 4:
                raise RequestError(404, "NOT_FOUND")
            with hall.changed:
                stream = hall.sessions.get(parts[2])
            if not stream:
                raise RequestError(410, "SESSION_GONE")
            if parts[3:] == ["commands"] and method == "POST":
                v = hall.submit(stream, body)
                if self.server.drop_receipt(v):
                    return
                return self.reply(202 if v["status"] == "accepted" else 200, v)
            if parts[3] == "commands" and len(parts) == 5 and method == "GET":
                return self.reply(200, hall.status(stream, parts[4]))
            if parts[3:] == ["events"] and method == "GET":
                return self.events(
                    hall, stream, parse_qs(url.query).get("mode") == ["snapshot"]
                )
            raise RequestError(404, "NOT_FOUND")
        except RequestError as e:
            self.reply(
                e.status,
                dict(type="error", code=str(e), message=str(e), retryable=False),
            )
        except (ValueError, TypeError, KeyError):
            self.reply(
                400,
                dict(
                    type="error",
                    code="INVALID_BODY",
                    message="invalid body",
                    retryable=False,
                ),
            )
        except (BrokenPipeError, ConnectionResetError, TimeoutError):
            pass

    def do_POST(self):
        self.dispatch("POST")

    def do_GET(self):
        self.dispatch("GET")

    def events(self, hall, stream, force):
        gen, cursor, batch = hall.attach(
            stream, self.headers.get("Last-Event-ID"), force
        )
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.end_headers()
        while True:
            for stored in batch:
                msg = dict(stored)
                if self.server.drop_event(msg):
                    return
                self.wfile.write(
                    f"id: {stream.epoch}:{msg['seq']}\nevent: agf\ndata: ".encode()
                    + encode(msg)
                    + b"\n\n"
                )
            if not batch:
                self.wfile.write(b": heartbeat\n\n")
            self.wfile.flush()
            with hall.changed:
                hall.changed.wait_for(
                    lambda: stream.generation != gen or stream.seq > cursor, timeout=15
                )
                if stream.generation != gen:
                    return
                batch = [msg for msg, _ in stream.history if msg["seq"] > cursor]
                if batch and batch[0]["seq"] != cursor + 1:
                    return
                cursor = stream.seq


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--stop-on-eof",
        action="store_true",
        help="stop when the owning test process closes stdin",
    )
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--project", type=Path)
    parser.add_argument("--locked-door", action="store_true")
    parser.add_argument("--client", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    token = os.environ.get("AGF_BACKEND_TOKEN") or (
        secrets.token_urlsafe(32) if args.client else None
    )
    if not token:
        parser.error("set AGF_BACKEND_TOKEN for standalone service")
    project = args.project
    if args.client and "--project" in args.client:
        project = Path(args.client[args.client.index("--project") + 1])
    server = Server(args.port, Hall(token, args.locked_door, project))
    url = f"http://127.0.0.1:{server.server_port}"
    if not args.client:
        if args.stop_on_eof:

            def owner():
                sys.stdin.buffer.read()
                server.shutdown()

            threading.Thread(target=owner, daemon=True).start()
        print(url, flush=True)
        try:
            server.serve_forever()
        finally:
            server.server_close()
        return 0
    t = threading.Thread(target=server.serve_forever, daemon=True)
    t.start()
    try:
        return subprocess.run(
            [args.client[0], "--connect", url, *args.client[1:]],
            env=dict(os.environ, AGF_BACKEND_TOKEN=token),
        ).returncode
    finally:
        server.shutdown()
        server.server_close()
        t.join()


if __name__ == "__main__":
    sys.exit(main())
