#!/usr/bin/env python3
"""Add an opt-in Codex provider to T3 Code v0.1.13 or v0.1.14 (macOS/POSIX)."""

import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import shlex
import shutil
import stat
import sys


INSTANCE_ID = "velox-review"
DISPLAY_NAME = "Codex · Velox Review"
DEFAULT_SETTINGS = "~/.t3/userdata/settings.json"
DEFAULT_MCP = "/Applications/Velox.app/Contents/MacOS/VeloxReviewMCP"
JSON_SPACE = re.compile(r"[ \t\r\n]*")
LINE_ENDING = re.compile(r"\r\n|\r|\n")
JSON_STRING = r'"(?:[^"\\]|\\[^\r\n])*"'
JSONC_TOKEN = re.compile(rf'({JSON_STRING})|//[^\r\n]*|/\*[\s\S]*?\*/|["/]')
JSONC_TRAILING_COMMA = re.compile(rf'({JSON_STRING})|,(?=[ \t\r\n]*[}}\]])')


class SetupError(Exception):
    pass


def executable(option, path):
    if not os.path.isabs(path) or not os.path.isfile(path) or not os.access(path, os.X_OK):
        raise SetupError(f"{option} must be an absolute path to an executable file.")
    path.encode("utf-8")
    return path


def provider(codex_path, mcp_path):
    # JSON basic strings are TOML-compatible here, with DEL escaped explicitly.
    command = json.dumps(mcp_path, ensure_ascii=False).replace("\x7f", r"\u007f")
    override = shlex.quote(f"mcp_servers.velox_review.command={command}")
    return {
        "driver": "codex",
        "displayName": DISPLAY_NAME,
        "enabled": True,
        "config": {
            "setupMode": "existing",
            "binaryPath": codex_path,
            "launchArgs": f"-c {override}",
        },
    }


def unique_object(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise SetupError("Settings contain duplicate JSON keys.")
    return result


def reject_constant(_value):
    raise SetupError("Settings contain an invalid JSON number.")


def equivalent(existing, desired):
    if not isinstance(existing, dict) or not isinstance(existing.get("config"), dict):
        return False
    config = existing["config"]
    # Accept explicit defaults T3 may write when it serializes this provider.
    if config.get("enabled", True) is not True or existing.get("enabled", True) is not True:
        return False
    defaults = {"enabled": True, "homePath": "", "shadowHomePath": "", "customModels": []}
    config = {
        key: value for key, value in config.items() if key not in defaults or value != defaults[key]
    }
    return {**existing, "enabled": True, "config": config} == desired


def mask_jsonc(source):
    # Match the T3 settings parser's comments and trailing commas while keeping offsets.
    def mask_comment(match):
        if match[1]:
            return match[0]
        if len(match[0]) == 1:
            raise SetupError("Settings contain an unterminated string or invalid comment.")
        return " " * len(match[0])

    without_comments = JSONC_TOKEN.sub(mask_comment, source)
    return JSONC_TRAILING_COMMA.sub(lambda match: match[1] or " ", without_comments)


def add_instance(raw, desired):
    source = raw.decode("utf-8")
    parsed = mask_jsonc(source)
    decoder = json.JSONDecoder(object_pairs_hook=unique_object, parse_constant=reject_constant)
    settings = decoder.decode(parsed)
    if not isinstance(settings, dict):
        raise SetupError("Settings must contain a JSON object.")
    instances = settings.get("providerInstances", {})
    if not isinstance(instances, dict):
        raise SetupError("providerInstances must be a JSON object.")
    if INSTANCE_ID in instances:
        if equivalent(instances[INSTANCE_ID], desired):
            return None
        raise SetupError("The reserved provider ID velox-review already has a different configuration.")

    opening = JSON_SPACE.match(parsed).end()
    closing = len(parsed.rstrip(" \t\r\n")) - 1
    if "providerInstances" in settings:
        # Locate the top-level value in the validated copy, using the original offsets.
        index = opening + 1
        while True:
            key, end = decoder.raw_decode(parsed, JSON_SPACE.match(parsed, index).end())
            colon = JSON_SPACE.match(parsed, end).end()
            value = JSON_SPACE.match(parsed, colon + 1).end()
            _, end = decoder.raw_decode(parsed, value)
            if key == "providerInstances":
                break
            index = JSON_SPACE.match(parsed, end).end() + 1
        opening, closing = value, end - 1
        new_member, populated, indent = {INSTANCE_ID: desired}, bool(instances), 4
    else:
        new_member = {"providerInstances": {INSTANCE_ID: desired}}
        populated, indent = bool(settings), 2
    line_ending = LINE_ENDING.search(source)
    newline = line_ending[0] if line_ending else "\n"
    lines = json.dumps(new_member, ensure_ascii=False, indent=2).split("\n")[1:-1]
    member = newline.join(" " * (indent - 2) + line for line in lines)
    separator = "," if populated else ""
    start = len(parsed[:closing].rstrip(" \t\r\n"))
    if source[start:closing] != parsed[start:closing]:
        # Prepend when appending would move trailing comments or reuse a trailing comma.
        start = opening + 1
        suffix = "" if source.startswith(("\r", "\n"), start) else newline
        insertion = newline + member + separator + suffix
    else:
        suffix = newline + " " * (indent - 2) if start == closing else ""
        insertion = separator + newline + member + suffix
    return (source[:start] + insertion + source[start:]).encode("utf-8")


def snapshot(info):
    return info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def read_settings(directory, name):
    try:
        before = os.stat(name, dir_fd=directory, follow_symlinks=False)
    except FileNotFoundError:
        return None
    if not stat.S_ISREG(before.st_mode):
        raise SetupError("Settings must be a regular, non-symlink file.")
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    with os.fdopen(os.open(name, flags, dir_fd=directory), "rb") as stream:
        info = os.fstat(stream.fileno())
        if snapshot(before) != snapshot(info):
            raise SetupError("Settings changed while being opened.")
        data = stream.read()
        after = os.stat(name, dir_fd=directory, follow_symlinks=False)
        if snapshot(info) != snapshot(after):
            raise SetupError("Settings changed while being read.")
    return data, info


def write_temp(directory, prefix, data, original=None):
    name = prefix + secrets.token_hex(16)
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
    fd = os.open(name, flags, 0o600, dir_fd=directory)
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            if original is None:
                os.fchmod(fd, 0o600)
            else:
                current = os.fstat(fd)
                if (current.st_uid, current.st_gid) != (original.st_uid, original.st_gid):
                    os.fchown(fd, original.st_uid, original.st_gid)
                os.fchmod(fd, stat.S_IMODE(original.st_mode))
            os.fsync(fd)
    except BaseException:
        os.unlink(name, dir_fd=directory)
        raise
    return name


def install(directory, settings, existing, updated):
    prefix = f".{settings.name}.velox-review."
    original, info = existing if existing is not None else (None, None)
    backup = None
    published = False
    try:
        if existing is not None:
            backup = write_temp(directory, prefix + "backup-", original)
        temp = write_temp(directory, prefix + "tmp-", updated, info)
        try:
            if existing is None:
                # Publish a complete file atomically, failing if another writer created the name.
                try:
                    os.link(
                        temp, settings.name, src_dir_fd=directory, dst_dir_fd=directory,
                        follow_symlinks=False,
                    )
                except FileExistsError:
                    raise SetupError("Settings appeared before creation. Retry with T3 Code stopped.") from None
            else:
                os.fsync(directory)
                current = read_settings(directory, settings.name)
                if current is None or current[0] != original or snapshot(current[1]) != snapshot(info):
                    raise SetupError("Settings changed before replacement. Retry with T3 Code stopped.")
                os.replace(temp, settings.name, src_dir_fd=directory, dst_dir_fd=directory)
                temp = None
            published = True
        finally:
            if temp is not None:
                os.unlink(temp, dir_fd=directory)
    finally:
        if backup is not None and not published:
            os.unlink(backup, dir_fd=directory)
    if backup is None:
        print(f"Created {settings}", flush=True)
    else:
        print(settings.parent / backup, flush=True)
    os.fsync(directory)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--apply", action="store_true", help="Write settings. The default is dry-run.")
    parser.add_argument("--settings", default=DEFAULT_SETTINGS, help=f"JSON or JSONC file in an existing directory (default: {DEFAULT_SETTINGS}).")
    parser.add_argument("--codex-binary", help="Absolute Codex executable path (default: find codex on PATH).")
    parser.add_argument("--mcp-binary", default=DEFAULT_MCP, help=f"Absolute MCP executable path (default: {DEFAULT_MCP}).")
    args = parser.parse_args()
    try:
        codex = args.codex_binary
        if codex is None:
            found = shutil.which("codex")
            if found is None:
                raise SetupError("Codex was not found on PATH. Supply --codex-binary.")
            codex = os.path.join(os.getcwd(), found)
        codex = executable("--codex-binary", codex)
        if codex[-1].isspace() or codex.endswith("\ufeff"):
            raise SetupError("T3 Code trims trailing whitespace from --codex-binary.")
        desired = provider(codex, executable("--mcp-binary", args.mcp_binary))
        requested = Path(args.settings).expanduser()
        if not requested.name:
            raise SetupError("--settings must name a settings file.")
        settings = requested.parent.resolve(strict=True) / requested.name
        directory = os.open(settings.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            if args.apply:
                # This lock survives replacement of the settings inode and serializes script writers.
                fcntl.flock(directory, fcntl.LOCK_EX | fcntl.LOCK_NB)
            existing = read_settings(directory, settings.name)
            raw = existing[0] if existing is not None else b"{}\n"
            updated = add_instance(raw, desired)
            if updated is None:
                print("Velox Review is already configured.")
            elif args.apply:
                install(directory, settings, existing, updated)
            elif existing is None:
                print("Dry run: would create settings with the Velox Review provider.")
            else:
                print("Dry run: would add the Velox Review provider.")
        finally:
            os.close(directory)
    except SetupError as error:
        print(f"Error: {error}", file=sys.stderr)
        return 1
    except (ValueError, RecursionError, RuntimeError):
        print("Error: invalid JSON/JSONC, path, or text encoding.", file=sys.stderr)
        return 1
    except BlockingIOError:
        print("Error: the settings directory is busy. Retry when the other writer finishes.", file=sys.stderr)
        return 1
    except OSError as error:
        print(f"Error: settings or executable filesystem operation failed ({error.strerror}).", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
