#!/usr/bin/env python3
"""Capture the standard Velox screenshot set to ~/Desktop/Velox Screenshots (replacing old ones)."""
import glob, json, os, socket, subprocess, sys, time

SOCK = os.path.expanduser("~/Library/Application Support/VeloxBrowser/ipc.sock")
OUT = os.path.expanduser("~/Desktop/Velox Screenshots")


def call(req):
    s = socket.socket(socket.AF_UNIX)
    s.connect(SOCK)
    s.sendall((json.dumps(req) + "\n").encode())
    buf = b""
    while not buf.endswith(b"\n"):
        d = s.recv(1 << 16)
        if not d:
            break
        buf += d
    s.close()
    res = json.loads(buf.decode() or "{}")
    if not res.get("ok"):
        print("IPC error:", req.get("cmd"), res, file=sys.stderr)
    return res.get("data")


def shot(name, wait=4.0):
    time.sleep(wait)
    path = os.path.join(OUT, name)
    call({"cmd": "capture_screenshot", "output_path": path})
    print("saved", path)


def screen_locked():
    out = subprocess.run(["ioreg", "-n", "Root", "-d1", "-a"], capture_output=True, text=True).stdout
    i = out.find("CGSSessionScreenIsLocked")
    return i != -1 and "<true/>" in out[i : i + 80]


if __name__ == "__main__":
    if screen_locked():
        sys.exit("Screen is locked — page content would capture blank. Unlock and rerun.")
    os.makedirs(OUT, exist_ok=True)
    for old in glob.glob(os.path.join(OUT, "*.png")):
        os.remove(old)

    call({"cmd": "update_config", "patch": {"appearance": {"theme": "light"}}})
    call({"cmd": "toggle_ai_drawer", "open": False})
    call({"cmd": "open_settings", "open": False})

    # Demo tab groups with colors + Lucide icons (idempotent)
    groups = {g["name"]: g["id"] for g in (call({"cmd": "list_tab_groups"}) or [])}
    for name, color, icon in [("Focus", "#8B5CF6", "eye"), ("Rust", "#F97316", "code")]:
        gid = groups.get(name) or (call({"cmd": "create_tab_group", "name": name}) or {}).get("id")
        if gid:
            groups[name] = gid
            call({"cmd": "update_tab_group", "group_id": gid, "color": color, "icon": icon})

    # Dedicated tab for the search shot so the user's own tabs are never navigated
    search = call({"cmd": "open_tab", "url": "velox rust macos browser", "activate": True})
    shot("01_main_private_search.png", 5)

    yt = call({"cmd": "open_tab", "url": "https://www.youtube.com/", "activate": True})
    shot("02_youtube_focus.png", 7)

    call({"cmd": "toggle_ai_drawer", "open": True})
    shot("03_ai_drawer.png", 2)

    call({"cmd": "update_config", "patch": {"appearance": {"theme": "dark"}}})
    shot("04_dark_mode.png", 2)
    call({"cmd": "update_config", "patch": {"appearance": {"theme": "light"}}})
    call({"cmd": "toggle_ai_drawer", "open": False})
    if yt and yt.get("id"):
        call({"cmd": "close_tab", "tab_id": yt["id"]})
    if search and search.get("id"):
        call({"cmd": "activate_tab", "tab_id": search["id"]})

    call({"cmd": "open_settings", "open": True})
    shot("05_settings.png", 1.2)
    call({"cmd": "open_settings", "open": False})
    time.sleep(0.6)

    call({"cmd": "command_bar", "query": "rust"})
    shot("08_search_bar.png", 0.8)
    call({"cmd": "command_bar", "close": True})
    time.sleep(0.4)

    # Dock: AI usage + history
    call({"cmd": "run_command", "command": "usage"})
    shot("12_ai_usage.png", 14)
    call({"cmd": "run_command", "command": "history"})
    shot("13_history.png", 1.5)
    call({"cmd": "run_command", "command": "close-panel"})
    time.sleep(0.6)

    # Site style: YouTube Theater (restored to the previous choice afterwards)
    cfg = call({"cmd": "get_config"}) or {}
    previous = ((cfg.get("focus_mods") or {}).get("site_choice") or {}).get("youtube.com", "focus")
    yt2 = call({"cmd": "open_tab", "url": "https://www.youtube.com/watch?v=jNQXAC9IVRw", "activate": True})
    call({"cmd": "run_command", "command": "style:yt-theater"})
    time.sleep(7)
    call({"cmd": "run_command", "command": "media-toggle"})
    shot("14_youtube_theater.png", 1.5)
    call({"cmd": "run_command", "command": f"style:{previous}"})
    if yt2 and yt2.get("id"):
        call({"cmd": "close_tab", "tab_id": yt2["id"]})

    # Ctrl+Tab switcher (driven over MCP/IPC; real use is Ctrl+Tab, release Ctrl to switch)
    call({"cmd": "tab_switcher", "action": "next"})
    time.sleep(0.4)
    call({"cmd": "tab_switcher", "action": "next"})
    shot("06_tab_switcher.png", 0.8)
    call({"cmd": "tab_switcher", "action": "cancel"})
    time.sleep(0.4)

    if groups.get("Rust"):
        call({"cmd": "open_group_editor", "group_id": groups["Rust"]})
        shot("07_group_editor.png", 1.5)
    if search and search.get("id"):
        call({"cmd": "activate_tab", "tab_id": search["id"]})
        time.sleep(1)
        call({"cmd": "run_command", "command": "find:velox"})
        shot("09_find.png", 1.0)
        call({"cmd": "run_command", "command": "close-find"})
        call({"cmd": "run_command", "command": "split"})
        shot("10_split_view.png", 3.0)
        call({"cmd": "run_command", "command": "unsplit"})
        call({"cmd": "run_command", "command": "peek:https://www.rust-lang.org"})
        shot("11_peek.png", 3.0)
        call({"cmd": "run_command", "command": "close-peek"})
        call({"cmd": "close_tab", "tab_id": search["id"]})
