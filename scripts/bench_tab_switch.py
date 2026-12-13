#!/usr/bin/env python3
"""Measure Velox's instrumented AppKit switch paths.

Pass a baseline and an updated binary built with the same Cargo profile.
Use --keyboard for actual shortcuts and --inspector for a second scenario.
Each run uses a temporary profile and a loopback fixture.
"""

import argparse
import contextlib
import ctypes
import functools
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import math
import os
from pathlib import Path
import socket
import sqlite3
import statistics
import subprocess
import tempfile
import threading
import time


class Keyboard:
    COMMAND = 1 << 20
    OPTION = 1 << 19
    CONTROL = 1 << 18

    def __init__(self):
        self.cg = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
        self.cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
        self.cg.CGPreflightPostEventAccess.restype = ctypes.c_bool
        if not self.cg.CGPreflightPostEventAccess():
            raise RuntimeError("Enable Accessibility for the process running this benchmark or use IPC mode")
        self.cg.CGEventCreateKeyboardEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint16, ctypes.c_bool]
        self.cg.CGEventCreateKeyboardEvent.restype = ctypes.c_void_p
        self.cg.CGEventSetFlags.argtypes = [ctypes.c_void_p, ctypes.c_uint64]
        self.cg.CGEventPostToPid.argtypes = [ctypes.c_int, ctypes.c_void_p]
        self.cf.CFRelease.argtypes = [ctypes.c_void_p]

    def key(self, pid, code, flags=0):
        for down in (True, False):
            event = self.cg.CGEventCreateKeyboardEvent(None, code, down)
            self.cg.CGEventSetFlags(event, flags)
            self.cg.CGEventPostToPid(pid, event)
            self.cf.CFRelease(event)


def open_inspector(pid):
    """Select View → Inspector for the spawned process through macOS Accessibility."""
    ax = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
    cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
    pointer = ctypes.c_void_p
    cf.CFStringCreateWithCString.argtypes = [pointer, ctypes.c_char_p, ctypes.c_uint32]
    cf.CFStringCreateWithCString.restype = pointer
    cf.CFStringGetCString.argtypes = [pointer, ctypes.c_char_p, ctypes.c_long, ctypes.c_uint32]
    cf.CFStringGetCString.restype = ctypes.c_bool
    cf.CFArrayGetCount.argtypes = [pointer]
    cf.CFArrayGetCount.restype = ctypes.c_long
    cf.CFArrayGetValueAtIndex.argtypes = [pointer, ctypes.c_long]
    cf.CFArrayGetValueAtIndex.restype = pointer
    cf.CFRelease.argtypes = [pointer]
    ax.AXUIElementCreateApplication.argtypes = [ctypes.c_int]
    ax.AXUIElementCreateApplication.restype = pointer
    ax.AXUIElementCopyAttributeValue.argtypes = [pointer, pointer, ctypes.POINTER(pointer)]
    ax.AXUIElementPerformAction.argtypes = [pointer, pointer]
    utf8 = 0x08000100

    with contextlib.ExitStack() as refs:
        def owned(value):
            if value:
                refs.callback(cf.CFRelease, value)
            return value

        names = {name: owned(cf.CFStringCreateWithCString(None, name.encode(), utf8))
                 for name in ("AXMenuBar", "AXChildren", "AXTitle", "AXPress")}

        def attr(element, name):
            result = pointer()
            if element and ax.AXUIElementCopyAttributeValue(element, names[name], ctypes.byref(result)) == 0:
                return owned(result.value)
            return None

        def children(element):
            items = attr(element, "AXChildren")
            if items:
                return [cf.CFArrayGetValueAtIndex(items, i) for i in range(cf.CFArrayGetCount(items))]
            return []

        def title(element):
            value = attr(element, "AXTitle")
            output = ctypes.create_string_buffer(256)
            if value and cf.CFStringGetCString(value, output, len(output), utf8):
                return output.value.decode()
            return None

        app = owned(ax.AXUIElementCreateApplication(pid))
        view = next((item for item in children(attr(app, "AXMenuBar")) if title(item) == "View"), None)
        if view:
            for menu in children(view):
                inspector = next((item for item in children(menu) if title(item) == "Inspector"), None)
                if inspector and ax.AXUIElementPerformAction(inspector, names["AXPress"]) == 0:
                    return
        raise RuntimeError("Could not select View → Inspector using macOS Accessibility")


WORKSPACES = ("default", "A8E8B18F-2090-453F-8731-74CD82774202", "573B0DB8-8211-4D9B-A31C-D0EF6C69FEF0")


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/.well-known/t3/environment":
            self.reply_json({"environmentId": "velocity-fixture", "label": "Benchmark",
                             "serverVersion": "0.1.14", "orchestrationProtocolVersion": 2})
            return
        if self.path.startswith("/api/orchestration/shell?"):
            self.reply_json({
                "schemaVersion": 2,
                "projects": [{"id": "benchmark", "title": "Benchmark"}],
                "threads": [
                    {"id": f"bench-{i}", "projectId": "benchmark", "title": f"Agent {i}",
                     "lineage": {}, "activityRunStatus": "running"}
                    for i in range(3)
                ],
            })
            return
        title = self.path.removeprefix("/")
        page = f"<title>{title}</title><main>{title} " + "Fixture content. " * 400 + "</main>"
        self.reply("text/html", page)

    def reply_json(self, value):
        self.reply("application/json", json.dumps(value))

    def reply(self, content_type, body):
        data = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


def profile(directory, port):
    config = 'current_space = "default"\n[appearance]\nmorning_brief = false\n'
    rows = []
    for group, space in enumerate(WORKSPACES):
        config += f'\n[[spaces]]\nid = "{space}"\nname = "Benchmark {group}"\ncolor = "#3B87FF"\nicon = "folder"\n'
        for tab in range(10):
            name = f"fixture-{group}-{tab}"
            rows.append((name, f"http://127.0.0.1:{port}/{name}", name, len(rows), int(time.time()) - tab, space))
    (directory / "config.toml").write_text(config)
    with contextlib.closing(sqlite3.connect(directory / "velox.sqlite")) as db, db:
        db.execute("""CREATE TABLE session_tabs (
            id TEXT PRIMARY KEY, group_id TEXT, url TEXT NOT NULL, title TEXT NOT NULL,
            position INTEGER NOT NULL, pinned INTEGER DEFAULT 0, scroll_y REAL DEFAULT 0,
            last_active_at INTEGER NOT NULL, space_id TEXT NOT NULL)""")
        db.executemany("INSERT INTO session_tabs (id,url,title,position,last_active_at,space_id) VALUES (?,?,?,?,?,?)", rows)
        db.execute("""CREATE TABLE t3_launcher_preferences (
            singleton INTEGER PRIMARY KEY CHECK(singleton = 1), origin TEXT NOT NULL)""")
        db.execute("INSERT INTO t3_launcher_preferences VALUES (1, ?)", (f"http://127.0.0.1:{port}",))



def rpc(directory, cmd, **fields):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(10)
        sock.connect(str(directory / "ipc.sock"))
        sock.sendall(json.dumps({"cmd": cmd, **fields}).encode() + b"\n")
        with sock.makefile("rb") as stream:
            reply = json.loads(stream.readline())
    if not reply["ok"]:
        raise RuntimeError(reply["error"])
    return reply.get("data")


@contextlib.contextmanager
def launch(binary, directory):
    (directory / "ipc.sock").unlink(missing_ok=True)
    trace = directory / "trace.log"
    env = dict(os.environ, VELOX_DEVELOPER_IPC="1", VELOX_DATA_DIR=str(directory), VELOX_TRACE="1")
    with trace.open("wb") as stream:
        app = subprocess.Popen([binary], env=env, stdout=stream, stderr=stream)
        try:
            deadline = time.monotonic() + 15
            while not (directory / "ipc.sock").exists() or "first_content" not in trace.read_text(errors="replace"):
                if time.monotonic() > deadline or app.poll() is not None:
                    raise RuntimeError(f"Browser did not start\n{trace.read_text(errors='replace')[-4000:]}")
                time.sleep(0.03)
            yield trace
        finally:
            if app.poll() is None:
                app.terminate()
                try:
                    app.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    app.kill()
                    app.wait()


def trace_events(trace, offset=0):
    with trace.open() as stream:
        stream.seek(offset)
        return [line.split()[1:] for line in stream
                if line.startswith("velox_perf ") and line.endswith("\n")]


def summarize(values):
    if not values:
        return None
    return {"n": len(values), "p50": round(statistics.median(values), 2),
            "p95": round(sorted(values)[math.ceil(len(values) * 0.95) - 1], 2)}


def switches(call, trace, count, workspace=False):
    warm, cold, warm_key, cold_key = [], [], [], []
    duration, strip_counts, key_to_visible, activation = [], [], [], []
    for i in range(count):
        offset = trace.stat().st_size
        call(i)
        deadline = time.monotonic() + 4
        while True:
            events = trace_events(trace, offset)
            terminal = "switch_workspace" if workspace else "activate_tab"
            if any(e[0] == terminal for e in events):
                break
            if time.monotonic() > deadline:
                raise RuntimeError(f"No activation at step {i + 1}. Trace events: {events}")
            time.sleep(0.005)
        start = next(e for e in events if e[0] == "activate_begin")
        end = next(e for e in events if e[0] == "tab_visible")
        keys = [float(e[1]) for e in events if e[0] == "key" and float(e[1]) <= float(start[1])]
        is_warm = start[2] == "warm=true"
        if keys:
            latency = float(end[1]) - keys[-1]
            key_to_visible.append(latency)
            (warm_key if is_warm else cold_key).append(latency)
        activation.extend(float(e[2].removeprefix("ms=")) for e in events if e[0] == "activate_tab")
        (warm if is_warm else cold).append(float(end[1]) - float(start[1]))
        duration.extend(float(e[2].removeprefix("ms=")) for e in events if e[0] == "switch_workspace")
        strip_counts.extend(int(e[2].removeprefix("count=")) for e in events if e[0] == "workspace_strips")
        time.sleep(0.10)
    result = {"warm_mount_ms": summarize(warm), "cold_mount_ms": summarize(cold),
              "activation_ms": summarize(activation), "key_to_visible_ms": summarize(key_to_visible),
              "warm_key_to_visible_ms": summarize(warm_key), "cold_key_to_visible_ms": summarize(cold_key)}
    if duration:
        result.update(workspace_ms=summarize(duration), strip_updates=sorted(set(strip_counts)))
    return result


def bench(binary, port, count, starts, keyboard, inspector):
    startup = {name: [] for name in ("fresh_chrome", "fresh_content", "repeat_chrome", "repeat_content")}
    with tempfile.TemporaryDirectory(prefix="vxb-", dir="/tmp") as root:
        for i in range(starts):
            directory = Path(root) / str(i)
            directory.mkdir()
            profile(directory, port)
            for phase in ("fresh", "repeat"):
                with launch(binary, directory) as trace:
                    for event, time_ms, *_ in trace_events(trace):
                        if event in ("first_chrome", "first_content"):
                            startup[phase + "_" + event.removeprefix("first_")].append(float(time_ms))
        directory = Path(root) / "0"
        if not directory.exists():
            directory.mkdir()
            profile(directory, port)
        with launch(binary, directory) as trace:
            send = functools.partial(rpc, directory)
            for tab in ("fixture-0-1", "fixture-0-0"):
                send("activate_tab", tab_id=tab)
                time.sleep(0.25)

            pid = send("status")["pid"]
            spaces = (*WORKSPACES[1:], WORKSPACES[0])
            def prepare_inspector():
                if inspector:
                    open_inspector(pid)
                    time.sleep(0.45)

            prepare_inspector()
            tab_step = None
            if keyboard is None:
                def switcher(i):
                    send("tab_switcher", action="next" if i % 2 == 0 else "prev")
                    send("tab_switcher", action="commit")

                def workspace(i):
                    send("run_command", command=f"space-id:{spaces[i % 3]}")
            else:
                def switcher(i):
                    keyboard.key(pid, 48, Keyboard.CONTROL | ((1 << 17) if i % 2 else 0))
                    time.sleep(0.04)
                    keyboard.key(pid, 36)  # Return commits the highlighted card.

                def workspace(i):
                    keyboard.key(pid, 40, Keyboard.COMMAND)
                    time.sleep(0.35)  # Let the workspace palette open before selecting by number.
                    keyboard.key(pid, (19, 20, 18)[i % 3])

                def step(i):
                    keyboard.key(pid, (124, 123)[i % 2], Keyboard.COMMAND | Keyboard.OPTION)

                tab_step = switches(step, trace, count)
            tabs = switches(switcher, trace, count)
            def workspace_with_inspector(i):
                if i > 0:
                    prepare_inspector()
                workspace(i)

            workspaces = switches(workspace_with_inspector, trace, count, workspace=True)
            time.sleep(5.2)
            focused = send("eval_js", script="document.hasFocus()")
            key_reached_document = None
            if keyboard is not None:
                send("eval_js", script="""(() => {
                    window.benchmarkKeyReceived = false;
                    addEventListener('keydown', () => { window.benchmarkKeyReceived = true; }, {once: true});
                    return true;
                })()""")
                keyboard.key(pid, 0)
                time.sleep(0.10)
                key_reached_document = send("eval_js", script="window.benchmarkKeyReceived")
            memory = send("status")["memory"]
            probes = [e[2] for e in trace_events(trace) if e[0] == "t3_probe"]
    return {"binary": binary, "inspector": inspector, "startup_ms": {k: summarize(v) for k, v in startup.items()},
            "tab_switcher": tabs, "tab_step": tab_step, "workspaces": workspaces,
            "document_focused": focused, "key_reached_document": key_reached_document,
            "t3_ready_observed": "ready=true" in probes if probes else None,
            "memory": memory}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs="+", type=lambda p: str(Path(p).resolve()))
    parser.add_argument("--switches", type=int, default=24)
    parser.add_argument("--starts", type=int, default=5)
    parser.add_argument("--keyboard", action="store_true", help="Drive the real shortcuts with macOS events")
    parser.add_argument("--inspector", action="store_true", help="Run with Inspector open via macOS Accessibility")
    options = parser.parse_args()
    keyboard = Keyboard() if options.keyboard else None
    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        server.daemon_threads = True
        threading.Thread(target=server.serve_forever, daemon=True).start()
        for binary in options.binaries:
            print(json.dumps(bench(binary, server.server_port, options.switches, options.starts, keyboard, options.inspector), indent=2), flush=True)


if __name__ == "__main__":
    main()
