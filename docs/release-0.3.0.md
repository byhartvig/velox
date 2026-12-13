# Velox 0.3.0 for Apple silicon

Requires macOS 14 or later. Open the disk image, drag Velox into Applications, then launch it from there. If you already use Velox, quit it and back up your profile before replacing the app.

- Group tabs by workspace and drag one tab onto another for a resizable split view.
- Press **⌥⌘K** to find and pin T3 chats. Animated dock avatars show when an agent needs you.
- Send selected page context to a coding agent, inspect changes and check a local preview.
- Connect your own API provider, local model or installed CLI in Settings → AI Providers.

T3 Code is optional and requires a separately configured server. You supply your own credentials. API usage may incur charges. Review [agent permissions](https://github.com/byhartvig/velox/blob/v0.3.0/docs/agent-mcp.md) before granting tab access.

To verify the download, save the DMG and its checksum in the same folder and run `shasum -a 256 -c Velox-0.3.0.dmg.sha256` there.
