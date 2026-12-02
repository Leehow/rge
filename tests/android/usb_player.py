"""Exercise the Android NativeActivity, the actual touchscreen router and the independent HTTP backend."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import threading
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "examples"))
from hall_backend import Hall, Server

PACKAGE = "org.rge.agf.usbtest"
ACTIVITY = PACKAGE + "/android.app.NativeActivity"


class Device:
    def __init__(self, serial, out):
        self.serial = serial
        self.out = out
        self.adb = ["adb", "-s", serial]
        self.captures = []

    def call(self, *args, check=True, input=None):
        return subprocess.run(
            [*self.adb, *map(str, args)],
            capture_output=True,
            check=check,
            input=input,
            timeout=90,
        )

    def shell(self, *args, check=True):
        return (
            self.call("shell", *args, check=check)
            .stdout.decode(errors="replace")
            .strip()
        )

    def report(self):
        p = self.call(
            "exec-out", "run-as", PACKAGE, "cat", "files/proof/frame.json", check=False
        )
        try:
            return json.loads(p.stdout)
        except (ValueError, UnicodeError):
            return None

    def wait(self, label, predicate, timeout=40):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            f = self.report()
            if f and predicate(f):
                return f
            time.sleep(0.18)
        err = self.shell("run-as", PACKAGE, "cat", "files/agf-error.txt", check=False)
        raise RuntimeError(
            f"{label}: {err or 'frame condition not observed'}; last frame {self.report()}"
        )

    def tap(self, xy):
        assert len(xy) == 2
        self.shell("input", "tap", str(round(xy[0])), str(round(xy[1])))

    def label(self, f, label):
        hits = [w for w in f["widgets"] if w["label"] == label]
        assert hits, (label, [v["label"] for v in f["widgets"]])
        self.tap(hits[0]["pixel"])

    def select(self, f, object_id):
        target = next(v for v in f["objects"] if v["object_id"] == object_id)
        self.tap(target["pixel"])
        return self.wait(
            object_id,
            lambda r: r["profile"] == f["profile"]
            and r["state"]["semantic"]["selection"] == [object_id],
        )

    def start(self):
        # The runtime's frame receipt is the readiness barrier on all devices.
        # Some Android builds can return a failed launch-wait status even after
        # ActivityTaskManager has displayed the newly started NativeActivity.
        result = self.call(
            "shell", "am", "start", "--activity-single-top", "-n", ACTIVITY, check=False
        )
        if result.returncode != 0 or b"Error:" in result.stdout + result.stderr:
            raise RuntimeError((result.stdout + result.stderr).decode(errors="replace"))

    def stop(self):
        self.shell("am", "force-stop", PACKAGE)

    def clear_proof(self):
        self.shell(
            "run-as",
            PACKAGE,
            "rm",
            "-f",
            "files/proof/frame.json",
            "files/agf-error.txt",
        )

    def save(self, f, name):
        (self.out / (name + ".json")).write_text(
            json.dumps(f, ensure_ascii=False, indent=2)
        )
        image = f["image"]
        assert image["file"] in [f"{f['profile']}-{slot}.png" for slot in (0, 1)]
        png = self.call(
            "exec-out", "run-as", PACKAGE, "cat", "files/proof/" + image["file"]
        ).stdout
        assert (
            png.startswith(b"\x89PNG")
            and hashlib.sha256(png).hexdigest() == image["sha256"]
        ), "GPU evidence changed before it could be collected"
        (self.out / (name + ".png")).write_bytes(png)
        # The device compositor screenshot is independent of final_sdr readback.
        focus = self.shell("dumpsys", "activity", "activities")
        if not any(
            PACKAGE in line
            for line in focus.splitlines()
            if "mResumedActivity" in line or "topResumedActivity" in line
        ):
            raise RuntimeError("system screenshot requires the foreground player")
        shot = self.call("exec-out", "screencap", "-p").stdout
        assert shot.startswith(b"\x89PNG")
        (self.out / (name + "-display.png")).write_bytes(shot)
        self.captures.append(
            {
                "state": name + ".json",
                "gpu_image": name + ".png",
                "gpu_sha256": image["sha256"],
                "display_image": name + "-display.png",
                "display_sha256": hashlib.sha256(shot).hexdigest(),
                "frame_id": f["frame_id"],
                "device_epoch": f["device_epoch"],
                "profile": f["profile"],
                "revision": f["state"]["semantic"]["revision"],
            }
        )

    def resume_selected(self, frame):
        pid = self.shell("pidof", PACKAGE)
        self.shell("input", "keyevent", "KEYCODE_HOME")
        end = time.monotonic() + 10
        while time.monotonic() < end:
            own = False
            stopped = False
            for line in self.shell("dumpsys", "activity", "activities").splitlines():
                if "Hist  #" in line:
                    own = PACKAGE + "/" in line
                elif own and line.strip().startswith("state=STOPPED"):
                    stopped = True
                    break
            if stopped:
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("Android did not stop the background activity")
        self.clear_proof()
        self.start()
        # The first new rendered frame proves the player's surface is ready
        # for touch. The Activity can be marked resumed earlier than this.
        frame = self.wait(
            "new surface after resume",
            lambda r: r["profile"] == "3d"
            and r["state"]["semantic"]["selection"] == ["archive-gate"],
        )
        self.label(frame, "2D")
        flat = self.wait(
            "touch after resume",
            lambda r: r["profile"] == "2d"
            and r["state"]["semantic"]["selection"] == ["archive-gate"],
        )
        self.label(flat, "3D")
        resumed = self.wait(
            "resume selected scene",
            lambda r: r["profile"] == "3d"
            and r["state"]["semantic"]["selection"] == ["archive-gate"],
        )
        assert self.shell("pidof", PACKAGE) == pid
        self.save(resumed, "3d-resumed")
        return resumed

    def live(self, mode, locked):
        posts = []

        class Observed(Hall):
            def submit(self, stream, body):
                receipt = super().submit(stream, body)
                posts.append(
                    {
                        "input": body["input"],
                        "command_id": body["command_id"],
                        "receipt": receipt["status"],
                    }
                )
                return receipt

        token = secrets.token_urlsafe(32)
        hall = Observed(token, locked, ROOT / "examples/archive-room/project.agf.json")
        server = Server(0, hall)
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        mapping = None
        try:
            # Bind an explicit port at both ends. --no-rebind preserves any
            # mapping owned by another application on the device.
            port = str(server.server_port)
            self.call("reverse", "--no-rebind", "tcp:" + port, "tcp:" + port)
            mapping = port
            self.clear_proof()
            config = json.dumps(
                {"url": "http://127.0.0.1:" + mapping, "token": token}
            ).encode()
            self.call(
                "shell",
                "run-as",
                PACKAGE,
                "sh",
                "-c",
                "'cat > files/agf-mobile-session.json'",
                input=config,
            )
            self.start()
            f = self.wait(
                "live ready",
                lambda r: r["state"]["semantic"]["ready"] and r["profile"] == "2d",
            )
            if mode == "3d":
                self.label(f, "3D")
                f = self.wait("3D profile", lambda r: r["profile"] == "3d")
            f = self.select(f, "archive-gate")
            self.save(f, mode + "-selected")
            if mode == "3d":
                f = self.resume_selected(f)
            self.label(f, "打开")
            end = time.monotonic() + 12
            while not posts and time.monotonic() < end:
                time.sleep(0.03)
            assert len(posts) == 1 and posts[0]["input"]["targets"] == [
                {"kind": "object", "object_id": "archive-gate"}
            ], posts
            with hall.changed:
                outcome = hall.commands[posts[0]["command_id"]][1]
            assert outcome["status"] == ("rejected" if locked else "succeeded"), outcome
            rev = 0 if locked else 1
            f = self.wait(
                "authoritative state",
                lambda r: r["state"]["semantic"]["revision"] == rev
                and r["state"]["input"]["last_command_target_ids"] == ["archive-gate"]
                and outcome["message"] in [w["label"] for w in r["widgets"]],
            )
            assert f["state"]["semantic"]["entities_by_object"]["archive-gate"][
                "state"
            ] == ("closed" if locked else "open")
            assert f["backend"] == "Vulkan" and f["samples"] == 4
            self.save(f, mode + "-action")
            result = {
                "profile": mode,
                "gpu": f["gpu"],
                "backend": f["backend"],
                "revision": rev,
                "result": outcome,
                "command": posts[0],
            }
            (self.out / (mode + "-result.json")).write_text(
                json.dumps(result, ensure_ascii=False, indent=2)
            )
            return result
        except Exception:
            foreground = self.shell("dumpsys", "activity", "activities")
            if any(
                PACKAGE in line and "topResumedActivity" in line
                for line in foreground.splitlines()
            ):
                (self.out / (mode + "-failure-display.png")).write_bytes(
                    self.call("exec-out", "screencap", "-p").stdout
                )
            (self.out / (mode + "-failure.json")).write_text(
                json.dumps(
                    {
                        "profile": mode,
                        "sessions": len(hall.sessions),
                        "posted": len(posts),
                        "device_port": mapping,
                        "backend_port": server.server_port,
                        "connected": self.shell("pidof", PACKAGE, check=False) != "",
                    }
                )
            )
            raise
        finally:
            self.stop()
            self.shell("run-as", PACKAGE, "rm", "-f", "files/agf-mobile-session.json")
            if mapping:
                self.call("reverse", "--remove", "tcp:" + mapping, check=False)
            server.shutdown()
            server.server_close()
            worker.join()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--serial", required=True)
    ap.add_argument("--apk", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    dev = Device(args.serial, args.out)
    usb_path = dev.call("get-devpath").stdout.decode().strip()
    if not usb_path.startswith("usb:"):
        raise ValueError(
            f"USB qualification requires a physical USB transport, got {usb_path}"
        )
    installed = dev.call("install", "-r", args.apk)
    assert b"Success" in installed.stdout, (installed.stdout, installed.stderr)
    dev.stop()
    dev.clear_proof()
    dev.shell("run-as", PACKAGE, "rm", "-f", "files/agf-mobile-session.json")
    dev.start()
    f = dev.wait("offline first frame", lambda r: r["profile"] == "2d")
    dev.save(f, "offline-2d")
    dev.label(f, "3D")
    f = dev.wait("offline 3D", lambda r: r["profile"] == "3d")
    dev.save(f, "offline-3d")
    dev.stop()
    results = [dev.live("2d", False), dev.live("3d", True)]
    report = {
        "model": dev.shell("getprop", "ro.product.model"),
        "sdk": dev.shell("getprop", "ro.build.version.sdk"),
        "abi": dev.shell("getprop", "ro.product.cpu.abi"),
        "version": dev.shell("getprop", "ro.build.version.release"),
        "size": f["size"],
        "gpu": f["gpu"],
        "backend": f["backend"],
        "apk_sha256": hashlib.sha256(args.apk.read_bytes()).hexdigest(),
        "transport": usb_path,
        "input": "Android system touch events",
        "samples": f["samples"],
        "captures": dev.captures,
        "runs": results,
    }
    (args.out / "report.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2)
    )
    print(json.dumps(report, ensure_ascii=False))


if __name__ == "__main__":
    main()
