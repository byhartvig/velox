#!/usr/bin/env python3
"""Converts EasyList + EasyPrivacy network rules into a WebKit content-blocker JSON.

Only the safe, unambiguous subset is converted: `||domain^` rules (optionally `$third-party`)
become domain-anchored block rules; `@@||domain^` become ignore-previous-rules exceptions.
Cosmetic rules are skipped (one bad selector would make WebKit reject the whole list).
Output: velox-browser/assets/blocklist.json (WebKit limit is 150k rules).
"""
import json, re, sys, urllib.request, pathlib

LISTS = [
    "https://easylist.to/easylist/easylist.txt",
    "https://easylist.to/easylist/easyprivacy.txt",
]
DOMAIN = re.compile(r"^(@@)?\|\|([a-z0-9][a-z0-9.\-]*\.[a-z]{2,})\^(\$(.*))?$")
ALLOWED_OPTS = {"third-party", "script", "image", "stylesheet", "xmlhttprequest", "subdocument", "media", "font", "popup", "other", "ping"}
TYPE_MAP = {"script": "script", "image": "image", "stylesheet": "style-sheet", "media": "media",
            "font": "font", "popup": "popup", "subdocument": "document", "xmlhttprequest": "fetch",
            "ping": "ping", "other": "raw"}

def convert(lines):
    blocks, allows = [], []
    for raw in lines:
        line = raw.strip()
        if not line or line.startswith(("!", "[")) or "##" in line or "#@#" in line or "#?#" in line:
            continue
        m = DOMAIN.match(line)
        if not m:
            continue
        exception, domain, _, opts = m.groups()
        opts = [o for o in (opts or "").split(",") if o]
        if any(o.lstrip("~") not in ALLOWED_OPTS or o.startswith("~") for o in opts):
            continue
        trigger = {"url-filter": r"^https?://([^/]*\.)?" + domain.replace(".", r"\.") + r"[:/]"}
        if "third-party" in opts:
            trigger["load-type"] = ["third-party"]
        types = [TYPE_MAP[o] for o in opts if o in TYPE_MAP]
        if types:
            trigger["resource-type"] = sorted(set(types))
        rule = {"trigger": trigger, "action": {"type": "ignore-previous-rules" if exception else "block"}}
        (allows if exception else blocks).append(rule)
    # Exceptions must come after the blocks they override
    return blocks + allows

def main():
    rules, seen = [], set()
    for url in LISTS:
        print("fetching", url, file=sys.stderr)
        req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (Macintosh) blocklist-builder"})
        text = urllib.request.urlopen(req, timeout=60).read().decode("utf-8", "replace")
        for r in convert(text.splitlines()):
            key = json.dumps(r, sort_keys=True)
            if key not in seen:
                seen.add(key)
                rules.append(r)
    blocks = [r for r in rules if r["action"]["type"] == "block"]
    allows = [r for r in rules if r["action"]["type"] != "block"]
    out = (blocks + allows)[:149000]
    path = pathlib.Path(__file__).resolve().parent.parent / "velox-browser" / "assets" / "blocklist.json"
    path.write_text(json.dumps(out, separators=(",", ":")))
    print(f"{len(blocks)} block + {len(allows)} exception rules -> {path} ({path.stat().st_size // 1024} KB)", file=sys.stderr)

if __name__ == "__main__":
    main()
