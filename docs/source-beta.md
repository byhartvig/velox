Velox brings your browser, an optional T3 Code conversation and a local project preview into one Mac window. You can connect your own model provider or use the browser on its own.

**This release contains source code only.** GitHub’s ZIP and tar.gz files contain the project. A signed Mac installer is still pending.

### Build the beta

Use an Apple silicon Mac with macOS 14 or later, Xcode Command Line Tools, Python 3 and [stable Rust](https://rustup.rs/).

```sh
git clone --branch v0.3.0-beta.1 --depth 1 https://github.com/byhartvig/velox.git
cd velox
zsh scripts/bundle_app.sh --no-install
open target/release/Velox.app
```

Open **Settings → AI Providers** to connect your account. For T3 Code, pair your local server, press **⌥⌘K** to find a chat and use **⌥Return** to pin it.

[Setup guide](https://github.com/byhartvig/velox#connect-your-own-accounts) · [Agent permissions](https://github.com/byhartvig/velox/blob/main/docs/agent-mcp.md) · [Report a bug](https://github.com/byhartvig/velox/issues/new/choose)
