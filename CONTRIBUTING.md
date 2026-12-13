# Contributing to Velox

Use an Apple silicon Mac and follow the [build instructions](README.md#build-from-source). Keep changes focused. Explain what you tested and include a screenshot using sample data for visual changes.

```sh
cargo test --workspace --locked
node --test scripts/check_site.mjs
zsh scripts/bundle_app.sh --no-install
python3 scripts/check_providers.py
python3 scripts/check_browser_flows.py
python3 scripts/check_download.py
python3 scripts/check_t3_chats.py
```

Use a disposable macOS account for the native checks. They launch a separate Velox process with temporary data and developer IPC. WebKit login data and Keychain may be shared within an OS account. The download test writes a temporary file in Downloads. The T3 switcher test uses a local fixture and requires Accessibility access to send keys. Run the tests one at a time.

Never attach a browser profile, Keychain export, unredacted logs or live chat contents to a pull request. Report sensitive problems [privately](SECURITY.md).
