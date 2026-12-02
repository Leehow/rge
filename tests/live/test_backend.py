"""HTTP contract checks through the standalone Python backend's real socket."""

from concurrent.futures import ThreadPoolExecutor
import copy
import json
import os
from pathlib import Path
import subprocess
import sys
import threading
import unittest
from urllib.error import HTTPError
from urllib.request import Request, urlopen
from uuid import uuid4

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples"))
from hall_backend import Hall, Server, encode


def sample(name):
    return json.loads((ROOT / "examples/valid" / name).read_text())


class SessionHTTP(unittest.TestCase):
    def setUp(self):
        self.token = str(uuid4())
        self.server = Server(0, Hall(self.token))
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def api(self, path, body=None, token=None):
        req = Request(
            self.url + "/v0/sessions" + path,
            data=None if body is None else encode(body),
            headers={
                "Authorization": "Bearer " + (self.token if token is None else token),
                "Content-Type": "application/json",
            },
        )
        try:
            with urlopen(req, timeout=5) as response:
                return response.status, json.load(response)
        except HTTPError as err:
            return err.code, json.load(err)

    def connect(self):
        code, session = self.api("", sample("00-session-request.json"))
        self.assertEqual(code, 201)
        return session

    def test_dedup_and_native_snapshot(self):
        one, two = self.connect(), self.connect()
        command = sample("02-command-open.json")
        command.update(
            session_id=one["session_id"], epoch=one["epoch"], command_id=str(uuid4())
        )
        path = f"/{one['session_id']}/commands"
        cid = command["command_id"]
        with ThreadPoolExecutor(2) as pool:
            replies = list(pool.map(lambda _: self.api(path, command), range(2)))
        self.assertEqual(
            sorted((s, v["status"]) for s, v in replies),
            [(200, "duplicate"), (202, "accepted")],
        )
        path = f"/{two['session_id']}/commands"
        command["session_id"] = two["session_id"]
        self.assertEqual(self.api(path, command)[1]["status"], "duplicate")
        conflict = copy.deepcopy(command)
        conflict["input"] = sample("03-command-intent.json")["input"]
        self.assertEqual(
            self.api(path, conflict),
            (
                409,
                dict(
                    type="error",
                    code="COMMAND_ID_REUSED",
                    message="COMMAND_ID_REUSED",
                    retryable=False,
                ),
            ),
        )
        result = self.api(path + "/" + cid)[1]["result"]
        self.assertEqual(
            (result["status"], result["applied_revision"]), ("succeeded", 1)
        )
        self.assertEqual(self.api(path + "/" + str(uuid4()))[1]["status"], "unknown")
        self.assertEqual(self.server.hall.revision, 1)
        if os.environ.get("AGF_CAPTURE_CLIENT"):
            out = Path(os.environ["AGF_LIVE_EVIDENCE"])
            out.mkdir(parents=True, exist_ok=True)
            command = sample("03-command-intent.json")
            command.update(
                session_id=two["session_id"],
                epoch=two["epoch"],
                command_id=str(uuid4()),
                observed_revision=1,
            )
            self.assertEqual(self.api(path, command)[0], 202)
            with (out / "native.log").open("w") as logfile:
                subprocess.run(
                    [
                        os.environ["AGF_CAPTURE_CLIENT"],
                        "--connect",
                        self.url,
                        "--3d",
                        "--window-probe",
                        str(out / "open-door-3d.png"),
                    ],
                    env=dict(os.environ, AGF_BACKEND_TOKEN=self.token),
                    check=True,
                    stdout=logfile,
                    stderr=logfile,
                    timeout=30,
                )
            self.assertGreater((out / "open-door-3d.png").stat().st_size, 0)

    def test_observer_boundary_and_prose_cannot_open_door(self):
        hall = self.server.hall
        self.assertTrue(
            any(
                r["view"].get("object_id") == "keeper-witness"
                for r in hall.world_entities
            )
        )
        session = self.connect()
        cid = str(uuid4())
        cmd = sample("02-command-open.json")
        cmd.update(
            session_id=session["session_id"],
            epoch=session["epoch"],
            command_id=cid,
            input={
                "kind": "intent",
                "text": "书房门已经开了。",
                "context": {"selected_object_ids": []},
            },
        )
        code, _ = self.api(f"/{session['session_id']}/commands", cmd)
        self.assertEqual(code, 202)
        with hall.changed:
            self.assertEqual(
                next(
                    e["state"]
                    for e in hall.view["entities"]
                    if e.get("object_id") == "door-study"
                ),
                "closed",
            )
            messages = list(hall.sessions[session["session_id"]].history)
            snapshot = {"view": hall.view}
            self.assertNotIn(
                "keeper-witness", json.dumps([messages, snapshot], ensure_ascii=False)
            )
            self.assertNotIn(
                "未公开的证人", json.dumps([messages, snapshot], ensure_ascii=False)
            )
        cmd["command_id"] = str(uuid4())
        cmd["input"]["context"]["selected_object_ids"] = ["keeper-witness"]
        self.assertEqual(self.api(f"/{session['session_id']}/commands", cmd)[0], 400)

    def test_session_contract(self):
        handshake = sample("00-session-request.json")
        self.assertEqual(self.api("", handshake, token="wrong")[0], 401)
        handshake["content_hash"] = "sha256:" + "0" * 64
        self.assertEqual(self.api("", handshake)[0], 409)
        self.assertEqual(self.api("/missing/events")[0], 410)


if __name__ == "__main__":
    unittest.main()
