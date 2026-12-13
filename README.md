<div align="center">
  <img src="website/icon.svg" width="82" alt="">
  <h1>Velox for Mac</h1>
  <p>Browse a project, ask a coding agent for a change, and check the result in one window.</p>
  <p><strong>Velox 0.3.1</strong> · Apple silicon · macOS 14 or later</p>
  <p><a href="https://byhartvig.github.io/velox/">Website</a> · <a href="https://github.com/byhartvig/velox/releases/download/v0.3.1/Velox-0.3.1.dmg">Download for Mac</a> · <a href="#build-from-source">Build from source</a> · <a href="#connect-your-own-accounts">Connect your accounts</a> · <a href="docs/agent-mcp.md">Browser agent permissions</a></p>
</div>

![Velox with the AI Providers panel open on a fresh profile](website/providers.png)

## Try a project in Velox

<img align="right" width="290" src="docs/chat-switcher.png" alt="Example pinned chats with running, approval, completed and failed states">

1. Press **⇧⌘K** to make a workspace. Open your local preview and a reference page. Drag one tab onto the other to split the view, then drag the divider to resize it.
2. Connect T3 Code and press **⌥⌘K**. Search by chat, project or branch. Press **⌥Return** to pin the selected chat, then **Return** to open it.
3. Pick an element in the inspector. Use **⇧⌘J** to prepare a handoff. Check the destination and the selected evidence before sending.
4. Review the diff in Changes and check the preview. Use **⌥⌘J** to return to the conversation.

The bots in the dock show activity from the connected T3 server. Right-click a pin to change its avatar. Velox respects Reduce Motion. Up to three inactive pinned chats stay in memory while you work in the same workspace. Save important drafts before switching workspaces or quitting.

<br clear="right">

## Install on your Mac

New signed installations check GitHub and download updates automatically. Choose **Restart to update** or quit normally to install. If you have 0.3.0, use **Settings → About → Check now** and enable **Automatic updates** after upgrading. Existing preferences are preserved. Source builds require manual upgrades.

[Download Velox 0.3.1](https://github.com/byhartvig/velox/releases/download/v0.3.1/Velox-0.3.1.dmg) for Apple silicon and macOS 14 or later. Open the signed, notarized disk image and drag Velox into Applications. Quit any running copy before upgrading. [Release notes and checksum](https://github.com/byhartvig/velox/releases/tag/v0.3.1)

## Build from source

You need an Apple silicon Mac, macOS 14 or later, Xcode Command Line Tools, Python 3 and [stable Rust](https://rustup.rs/) with edition 2024 support.

```sh
git clone https://github.com/byhartvig/velox.git
cd velox
zsh scripts/bundle_app.sh --no-install
open target/release/Velox.app
```

The build creates a locally signed app. To install it, quit Velox and drag the app from `target/release` into Applications. When upgrading, keep a backup of your profile. The [release guide](docs/distribution.md) covers local disk images, signing and verification.

## Connect your own accounts

Browsing works without an AI account. In **Settings → AI Providers**, choose one of the following options.

| Connection | Setup |
| --- | --- |
| Hosted API | Choose a provider, enter your own key, select a model, then save. Testing sends a short request that may incur a charge. |
| Local model | Start Ollama or LM Studio, check the local endpoint and select an installed model. |
| Installed CLI | Sign in with the CLI first, then rescan in Velox. |
| T3 Code | Start your own local T3 server, configure the connection and pair it. T3 manages the models used in its conversations. |

Press **⌘J** for the assistant. Chat subscriptions and API billing can be separate. Direct T3 chat listing depends on a compatible local T3 API.

## Privacy and control

Velox keeps its profile in `~/Library/Application Support/VeloxBrowser`. Saved provider keys use macOS Keychain. People sharing a Mac should use separate macOS accounts. Workspace switching does not isolate provider credentials.

Your selected tool or provider receives the prompts and context you share. Check screenshots and page selections for private data. Optional widgets, usage checks and updates can contact outside services. Page context and automatic Read Later summaries start off.

[Browser agent permissions](docs/agent-mcp.md) explain tab grants, how to stop an agent and the local MCP connections. Only connect trusted clients. Keep the unrestricted developer socket disabled in normal use.

## Development

Run `cargo test --workspace --locked` for the Rust suite and `node --test scripts/check_site.mjs` for the download page. See [Contributing](CONTRIBUTING.md) for native smoke tests and [Security](SECURITY.md) for private reports.

Original Velox code is released under the [MIT license](LICENSE). See [third-party notices](THIRD_PARTY.md) for icons, filter lists and dependencies.
