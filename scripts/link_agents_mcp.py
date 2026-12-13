#!/usr/bin/env python3
"""Preview or register VeloxBrowserMCP with local T3 Code, Codex and Claude Code."""

import argparse
import fcntl
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys

import link_t3_review as settings_io


NAME = "velox_browser"
DEFAULT_MCP = "/Applications/Velox.app/Contents/MacOS/VeloxBrowserMCP"


def executable(command):
    return shutil.which(command) or command


def describe_provider(driver, binary, mcp):
    label = "Codex" if driver == "codex" else "Claude Code"
    if driver == "codex":
        command = json.dumps(mcp, ensure_ascii=False).replace("\x7f", r"\u007f")
        overrides = [
            f"mcp_servers.{NAME}.command={command}",
            f'mcp_servers.{NAME}.env.VELOX_AGENT_NAME="T3 Code · Codex"',
        ]
        arguments = shlex.join(arg for override in overrides for arg in ("-c", override))
        config = {"setupMode": "existing"}
    else:
        server = {"type": "stdio", "command": mcp, "env": {"VELOX_AGENT_NAME": "T3 Code · Claude"}}
        arguments = shlex.join(["--mcp-config", json.dumps({"mcpServers": {NAME: server}})])
        config = {}
    return {
        "driver": driver,
        "displayName": f"{label} · Velox Browser",
        "enabled": True,
        "config": {**config, "binaryPath": binary, "launchArgs": arguments},
    }


def t3_update(raw, providers):
    source = raw
    previous_id = settings_io.INSTANCE_ID
    try:
        for provider_id, provider in providers.items():
            settings_io.INSTANCE_ID = provider_id
            try:
                source = settings_io.add_instance(source, provider) or source
            except settings_io.SetupError as error:
                raise settings_io.SetupError(str(error).replace("velox-review", provider_id)) from error
    finally:
        settings_io.INSTANCE_ID = previous_id
    return source


def antigravity_update(raw, mcp):
    parsed = json.loads(raw, object_pairs_hook=settings_io.unique_object,
                        parse_constant=settings_io.reject_constant)
    if not isinstance(parsed, dict) or not isinstance(parsed.setdefault("mcpServers", {}), dict):
        raise settings_io.SetupError("Antigravity settings must contain an mcpServers object.")
    servers = parsed["mcpServers"]
    desired = {"command": mcp, "args": [], "env": {"VELOX_AGENT_NAME": "T3 Code · Gemini"}}
    if NAME in servers:
        if servers[NAME] == desired:
            return raw
        raise settings_io.SetupError(f"Antigravity already has a different {NAME} server.")
    servers[NAME] = desired
    return (json.dumps(parsed, ensure_ascii=False, indent=2) + "\n").encode()


def update_settings(path, update, description, apply):
    path = path.expanduser()
    if not path.parent.exists():
        if not apply:
            update(b"{}\n")
            print(f"Would create {path} with {description}.")
            return
        path.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
    directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        if apply:
            fcntl.flock(directory, fcntl.LOCK_EX | fcntl.LOCK_NB)
        existing = settings_io.read_settings(directory, path.name)
        raw = existing[0] if existing else b"{}\n"
        updated = update(raw)
        if updated == raw:
            print(f"{path} already contains {description}.")
        elif apply:
            settings_io.install(directory, path, existing, updated)
            print(f"Registered {description} in {path}.")
        else:
            print(f"Would register {description} in {path}.")
    finally:
        os.close(directory)


def cli_update(args, apply):
    print(f"{'Running' if apply else 'Would run'} {shlex.join(args)}", flush=True)
    if apply:
        subprocess.run(args, check=True, timeout=30)


def codex_update(codex, mcp, apply):
    command = [codex, "mcp", "add", NAME, "--env", "VELOX_AGENT_NAME=Codex CLI", "--", mcp]
    if apply:
        existing = subprocess.run([codex, "mcp", "get", NAME, "--json"],
                                  capture_output=True, check=False, timeout=10)
        if existing.returncode == 0:
            transport = json.loads(existing.stdout).get("transport", {})
            if transport.get("command") == mcp and not transport.get("args"):
                print("Codex already has the Velox browser registered.")
                return
            raise settings_io.SetupError(f"Codex already has a different {NAME} server.")
    cli_update(command, apply)


def claude_update(claude, mcp, apply):
    command = [claude, "mcp", "add", "--scope", "user", "--transport", "stdio", NAME,
               "--env", "VELOX_AGENT_NAME=Claude Code", "--", mcp]
    if apply:
        # Read the user scope only. A project's configuration may shadow the same name.
        path = Path.home() / ".claude.json"
        if path.is_file():
            existing = json.loads(path.read_bytes()).get("mcpServers", {}).get(NAME)
            if existing is not None:
                if existing.get("command") == mcp and not existing.get("args"):
                    print("Claude Code already has the Velox browser registered.")
                    return
                raise settings_io.SetupError(f"Claude Code already has a different {NAME} server.")
    cli_update(command, apply)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--apply", action="store_true", help="Write settings. The default is dry-run.")
    parser.add_argument("--settings", type=Path, default=Path(settings_io.DEFAULT_SETTINGS), help="T3 Code settings JSON or JSONC")
    parser.add_argument("--antigravity-settings", type=Path, default=Path("~/.gemini/config/mcp_config.json"))
    parser.add_argument("--mcp-binary", default=DEFAULT_MCP)
    parser.add_argument("--codex-binary", default="codex")
    parser.add_argument("--claude-binary", default="claude")
    args = parser.parse_args()
    codex = executable(args.codex_binary)
    claude = executable(args.claude_binary)
    mcp = os.path.abspath(os.path.expanduser(args.mcp_binary))
    providers = {
        f"velox-browser-{driver}": describe_provider(driver, binary, mcp)
        for driver, binary in (("codex", codex), ("claude", claude))
    }
    try:
        if args.apply:
            for name, path in (("--mcp-binary", mcp), ("--codex-binary", codex), ("--claude-binary", claude)):
                settings_io.executable(name, path)
        update_settings(args.settings, lambda raw: t3_update(raw, providers),
                        "the Codex and Claude Code · Velox Browser providers", args.apply)
        update_settings(args.antigravity_settings, lambda raw: antigravity_update(raw, mcp),
                        "the Antigravity (Gemini) MCP server", args.apply)
        codex_update(codex, mcp, args.apply)
        claude_update(claude, mcp, args.apply)
    except (OSError, ValueError, settings_io.SetupError, subprocess.SubprocessError) as error:
        print(f"Error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
