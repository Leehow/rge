"""Run the sample backend with deterministic disconnect points for the Rust tests."""

import json
import os
from pathlib import Path
import sys
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "examples"))
from hall_backend import Hall, Handler, Server

folder = Path(sys.argv[1])
scenario = sys.argv[2]
token = os.environ["AGF_BACKEND_TOKEN"]
lock = threading.Lock()


def record(**event):
    with lock, (folder / "events.jsonl").open("a") as f:
        f.write(json.dumps(event, ensure_ascii=False) + "\n")


class ObservedHall(Hall):
    def handshake(self, body):
        accepted = super().handshake(body)
        if scenario == "patch_limit":
            accepted["limits"] = dict(accepted["limits"], max_ops=1)
        if scenario == "wrong_content":
            accepted["content_hash"] = "sha256:" + "0" * 64
        return accepted

    def attach(self, stream, last_id, force):
        record(kind="attach", cursor=last_id, force=force)
        generation, cursor, batch = super().attach(stream, last_id, force)
        if scenario == "backlog" and generation == 1:
            with self.changed:
                for _ in range(2048):
                    stream.emit("session.notice", dict(code="sync_complete", message="流压力", retryable=False))
                    batch.append(stream.history[-1][0])
                cursor = stream.seq
                record(kind="burst", count=len(batch))
        return generation, cursor, batch

    def submit(self, stream, body):
        if scenario == "slow_submit":
            record(kind="waiting_before_receipt")
            deadline = time.monotonic() + 12
            while not (folder / "release").exists() and time.monotonic() < deadline:
                time.sleep(0.01)
        if scenario == "unknown":
            record(kind="not_registered", id=body["command_id"])
            raise ConnectionResetError(
                "simulated disconnect before command registration"
            )
        receipt = super().submit(stream, body)
        record(
            kind="posted", body=body, status=receipt["status"], revision=self.revision
        )
        return receipt

    def status(self, stream, cid):
        v = super().status(stream, cid)
        record(kind="queried", id=cid, status=v["status"])
        return v


class FaultServer(Server):
    def server_activate(self):
        if scenario != "delayed_listen":
            super().server_activate()

    cut = False
    lost = False

    def drop_receipt(self, receipt):
        if (
            scenario == "reconnect"
            and not self.lost
            and receipt["status"] == "accepted"
        ):
            self.lost = True
            record(kind="lost_receipt", id=receipt["command_id"])
            return True
        return False

    def drop_event(self, msg):
        if scenario == "semantic_trace":
            record(kind="wire", envelope=msg)
        if scenario == "draft" and msg["type"] == "view.patch":
            deadline = time.monotonic() + 12
            while not (folder / "release").exists() and time.monotonic() < deadline:
                time.sleep(0.01)
        if (
            msg["type"] == "view.patch"
            and not self.cut
            and scenario in ("reconnect", "gap", "remove")
        ):
            self.cut = True
            if scenario == "gap":
                # Skip one committed event on the wire while the socket stays open.
                # The handler uses this modified envelope only for this one write.
                msg["seq"] += 2
                record(kind="gap")
                return False
            if scenario == "remove":
                with self.hall.changed:
                    self.hall.view["entities"] = [
                        e
                        for e in self.hall.view["entities"]
                        if e["object_id"] != "door-study"
                    ]
                    self.hall.revision += 1
                    self.hall.publish(
                        "view.patch",
                        dict(
                            base_revision=self.hall.revision - 1,
                            revision=self.hall.revision,
                            ops=[{"op": "entity.remove", "id": "view-door"}],
                        ),
                    )
                return True
            with self.hall.changed:
                self.hall.sessions[msg["session_id"]].emit(
                    "session.notice",
                    dict(
                        code="sync_complete", message="旧连接同步标记", retryable=False
                    ),
                )
            record(kind="lost_stream")
            return True
        if (
            self.cut
            and scenario == "reconnect"
            and msg["type"] == "session.notice"
            and msg["payload"]["code"] == "sync_complete"
            and msg["delivery"] == "live"
        ):
            deadline = time.monotonic() + 15
            while not (folder / "release").exists() and time.monotonic() < deadline:
                time.sleep(0.01)
        return False


backend = FaultServer(
    0,
    ObservedHall(
        token,
        locked=scenario == "reject",
        project=Path(sys.argv[3]) if len(sys.argv)>3 else (
            Path(__file__).resolve().parents[2]
            / "examples/archive-room/project.agf.json"
            if scenario == "archive"
            else None
        ),
    ),
)
if scenario == "backlog":
    class BurstHandler(Handler):
        # Flush the controlled first batch in one write, then use normal framing.
        wbufsize = 1024 * 1024
    backend.RequestHandlerClass = BurstHandler
print(f"http://127.0.0.1:{backend.server_port}", flush=True)
if scenario == "delayed_listen":
    deadline = time.monotonic() + 10
    while not (folder / "listen").exists() and time.monotonic() < deadline:
        time.sleep(0.01)
    Server.server_activate(backend)
backend.serve_forever()
