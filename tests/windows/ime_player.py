"""Exercise the user's installed Windows input method against a single AGF player window."""

import argparse, ctypes as c, ctypes.wintypes as w, json, os, secrets, subprocess, sys, threading, time
from pathlib import Path


def run(player, project, backend_dir, out):
    sys.path.insert(0, str(backend_dir))
    from PIL import ImageGrab
    from hall_backend import Hall, Server

    api = c.windll.user32
    imm = c.windll.imm32
    api.SetProcessDpiAwarenessContext(c.c_void_p(-4))
    enum = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    api.GetForegroundWindow.restype = w.HWND
    api.GetKeyboardLayout.argtypes = [w.DWORD]
    api.GetKeyboardLayout.restype = w.HANDLE
    api.GetKeyboardLayoutList.argtypes = [c.c_int, c.POINTER(w.HANDLE)]
    api.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
    api.SendMessageTimeoutW.argtypes = [
        w.HWND,
        w.UINT,
        w.WPARAM,
        w.LPARAM,
        w.UINT,
        w.UINT,
        c.POINTER(c.c_size_t),
    ]
    imm.ImmGetContext.argtypes = [w.HWND]
    imm.ImmGetContext.restype = w.HANDLE
    imm.ImmSetOpenStatus.argtypes = [w.HANDLE, w.BOOL]
    imm.ImmSetConversionStatus.argtypes = [w.HANDLE, w.DWORD, w.DWORD]
    imm.ImmReleaseContext.argtypes = [w.HWND, w.HANDLE]
    api.MapVirtualKeyW.argtypes = [w.UINT, w.UINT]
    prev = api.GetForegroundWindow()
    info = {
        "scope": "interactive desktop, OS virtual-key events, OS IME, actual independent HTTP backend",
        "steps": [],
    }

    def step(name, **values):
        info["steps"].append(dict(step=name, **values))
        (out / "report.json").write_text(
            json.dumps(info, indent=2, ensure_ascii=False), encoding="utf8"
        )

    def until(check, seconds=12):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            value = check()
            if value:
                return value
            time.sleep(0.07)
        raise TimeoutError("no observation before deadline")

    token = secrets.token_hex(16)
    seen = []
    ready = threading.Event()

    class Observed(Hall):
        def attach(self, *args):
            result = super().attach(*args)
            ready.set()
            return result

        def submit(self, stream, body):
            result = super().submit(stream, body)
            seen.append(body["input"].copy())
            return result

    server = Server(0, Observed(token, project=project))
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    window = None
    with (out / "player.log").open("wb") as log:
        proc = subprocess.Popen(
            [
                player,
                "--project",
                project,
                "--connect",
                f"http://127.0.0.1:{server.server_port}",
                "--profile",
                "2d",
            ],
            stdout=log,
            stderr=subprocess.STDOUT,
            env=dict(os.environ, AGF_BACKEND_TOKEN=token),
        )
        try:

            def own_window():
                result = []

                @enum
                def visit(handle, _):
                    pid = w.DWORD()
                    api.GetWindowThreadProcessId(handle, c.byref(pid))
                    if pid.value == proc.pid and api.IsWindowVisible(handle):
                        r = w.RECT()
                        api.GetClientRect(handle, c.byref(r))
                        if r.right > 300 and r.bottom > 200:
                            result.append(handle)
                    return True

                api.EnumWindows(visit, 0)
                return result[0] if result else None

            window = until(own_window)
            api.ShowWindow(window, 9)
            api.SetForegroundWindow(window)

            def active():
                if api.GetForegroundWindow() != window:
                    raise RuntimeError("AGF did not own the foreground")

            active()
            if not ready.wait(10):
                raise RuntimeError("session did not reach event stream")
            time.sleep(0.65)

            def shot(name):
                active()
                r = w.RECT()
                p = w.POINT()
                api.GetClientRect(window, c.byref(r))
                api.ClientToScreen(window, c.byref(p))
                im = ImageGrab.grab(
                    bbox=(p.x, p.y, p.x + r.right, p.y + r.bottom), all_screens=True
                ).convert("RGB")
                im.save(out / (name + ".png"))
                return im

            def field(im):
                # Find the dark multiline input canvas inside the left panel, bracketed by its label and button.
                scale = api.GetDpiForWindow(window) / 96
                x = int(65 * scale)
                rows = [
                    y
                    for y in range(int(70 * scale), min(im.height, int(400 * scale)))
                    if max(im.getpixel((x, y))) <= 15
                    and max(im.getpixel((int(135 * scale), y))) <= 15
                ]
                runs = []
                for y in rows:
                    if runs and runs[-1][-1] + 1 == y:
                        runs[-1].append(y)
                    else:
                        runs.append([y])
                regions = [a for a in runs if len(a) >= 15 * scale]
                if not regions:
                    raise RuntimeError("text area bounds missing on the AGF surface")
                a = regions[0]
                return x, (a[0] + a[-1]) // 2

            def painted_field():
                im = shot("initial")
                if im.getpixel((im.width // 2, im.height // 3)) == (255, 255, 255):
                    return None
                try:
                    return field(im)
                except RuntimeError:
                    return None

            x, y = until(painted_field, 12)
            pos = x | (y << 16)
            api.PostMessageW(window, 0x200, 0, pos)
            api.PostMessageW(window, 0x201, 1, pos)
            api.PostMessageW(window, 0x202, 0, pos)
            time.sleep(0.15)
            tid = api.GetWindowThreadProcessId(window, None)
            before = api.GetKeyboardLayout(tid)
            count = api.GetKeyboardLayoutList(0, None)
            ls = (w.HANDLE * count)()
            api.GetKeyboardLayoutList(count, ls)
            chinese = next((v for v in ls if v and v & 0xFFFF == 0x804), None)
            if not chinese:
                raise RuntimeError(
                    "configured Chinese layout not loaded in desktop session"
                )
            res = c.c_size_t()
            api.SendMessageTimeoutW(window, 0x50, 0, chinese, 2, 1500, c.byref(res))
            until(lambda: (api.GetKeyboardLayout(tid) & 0xFFFF) == 0x804, 3)
            ctx = imm.ImmGetContext(window)
            if ctx:
                imm.ImmSetOpenStatus(ctx, True)
                imm.ImmSetConversionStatus(ctx, 1, 0)
                imm.ImmReleaseContext(window, ctx)
            step(
                "initial_focus",
                size=shot("focus").size,
                field=[x, y],
                input_language=hex(api.GetKeyboardLayout(tid) & 0xFFFF),
            )

            def key(v):
                active()
                # keybd_event enters Windows' keyboard input stream; no WM_CHAR or Unicode text injection.
                scan = api.MapVirtualKeyW(v, 0)
                api.keybd_event(v, scan, 0, 0)
                api.keybd_event(v, scan, 2, 0)
                time.sleep(0.08)

            for v in b"ZHONG":
                key(v)
            time.sleep(0.25)
            shot("preedit-cancel")
            key(0x1B)
            time.sleep(0.1)
            if seen:
                raise RuntimeError("IME cancel submitted an action")
            for v in b"NIHAO":
                key(v)
            time.sleep(0.3)
            shot("preedit-commit")
            key(0x20)
            time.sleep(0.25)
            shot("committed")
            if seen:
                raise RuntimeError("IME selection submitted the form prematurely")
            key(0x0D)
            until(lambda: len(seen) > 0, 4)
            step("backend", submitted=seen)
            if [x.get("text") for x in seen] != ["你好"]:
                raise RuntimeError("unexpected committed intent text")
            # Exercise native minimize/restore with the same window, client process and live session.
            api.ShowWindow(window, 6)
            until(lambda: api.IsIconic(window), 3)
            api.ShowWindow(window, 9)
            api.SetForegroundWindow(window)
            until(
                lambda: api.GetForegroundWindow() == window
                and not api.IsIconic(window),
                4,
            )
            time.sleep(0.45)
            shot("restored")
            step("window_restored", same_process=proc.poll() is None)
            info["status"] = "passed"
        except Exception as ex:
            info.update(status="not_qualified", reason=str(ex), submitted=seen)
        finally:
            if window:
                api.PostMessageW(window, 0x10, 0, 0)
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
            server.shutdown()
            server.server_close()
            if (
                prev
                and api.IsWindow(prev)
                and api.GetForegroundWindow() in (None, window)
            ):
                api.SetForegroundWindow(prev)
            (out / "report.json").write_text(
                json.dumps(info, ensure_ascii=False, indent=2), encoding="utf8"
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--player", type=Path, required=True)
    parser.add_argument("--project", type=Path, required=True)
    parser.add_argument(
        "--backend-dir",
        type=Path,
        default=Path(__file__).resolve().parents[2] / "examples",
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=False)
    try:
        run(
            args.player.resolve(),
            args.project.resolve(),
            args.backend_dir.resolve(),
            out,
        )
    except Exception as exc:
        (out / "report.json").write_text(
            json.dumps({"status": "not_qualified", "reason": str(exc)}), encoding="utf8"
        )
    sys.exit(
        0 if json.loads((out / "report.json").read_bytes())["status"] == "passed" else 3
    )
