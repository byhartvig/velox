# Velox for Mac

## Installing and connecting

Use a separate macOS account for each person. Velox stores its profile in the current user's Library, uses WebKit stores for website sessions and saves provider keys as generic passwords in the login Keychain. Workspace routes can differ, but configured providers and CLI accounts are shared within a Mac login.

Open Settings → AI Providers. Existing command-line tools use their own sign-in flows. Rescan after installing one. For a hosted model, choose Connect, check the endpoint and enter a separately issued API key. For Ollama and LM Studio, start the local server first. Use Load models or type a model identifier. Some APIs have no model directory. Use the deployment name for Azure. Test sends a small billable prompt. Save works offline and does not imply the connection has been verified.

Select an assistant in ⌘J or assign saved models to task defaults. Prefix a question with /code, /debug, /research or /summarize. Switching providers starts a new conversation. Explicit summary, tab organization and history search actions can share content from multiple pages. Page context and automatic Read later summaries are off on new profiles. An optional provider website pin opens the website with its own login.

T3 Code is optional. Configure a local connection from AI Providers, pair in T3 and pin a conversation. This does not install T3, grant arbitrary browser access or change the model chosen inside a T3 thread. See [browser agent permissions](agent-mcp.md).

## Packaging

Run on an Apple silicon Mac with Rust, Xcode tools and macOS 14 or newer.

```sh
cargo test --workspace --locked
zsh scripts/package_release.sh --local
zsh scripts/verify_release.sh --local
python3 scripts/check_providers.py
python3 scripts/check_browser_flows.py
python3 scripts/check_download.py
python3 scripts/check_t3_chats.py
node --test scripts/check_site.mjs
```

The local DMG is ad-hoc signed for testing. The script stages only Velox.app and an Applications shortcut. Keep profiles, backups, signing credentials and the rest of the checkout private. Never distribute the local image as a notarized download.

## Public release

1. Confirm the repository and release assets are publicly readable. The site and updater use byhartvig/velox. Use a separate public releases repository and update those references if the source remains private.
2. Install a Developer ID Application identity and store a notarytool profile in Keychain. Set VELOX_IDENTITY and VELOX_NOTARY_PROFILE to their names. Set the workspace version in Cargo.toml and increment CFBundleVersion in scripts/bundle_app.sh for each update. The bundle reads the short version from the workspace.
3. Run `zsh scripts/package_release.sh --public`. It downloads the pinned Sparkle archive, verifies its digest, creates or reuses the dev.velox.browser Ed25519 key in Keychain, signs the components with the hardened runtime, submits the DMG to Apple, staples the ticket and generates the signed update feed. Retain the signing key securely for future updates.
4. Run `zsh scripts/verify_release.sh --public` to check the mounted installer, Gatekeeper, the stapled ticket and the matching signed feed entry. Verify clean installs, Keychain access across updates, and upgrade from the previous release on another Mac. Check every provider you intend to advertise, local agent access and third-party notices. The optional update feed requires a signed public artifact. The local build only checks release metadata.
5. Publish the versioned DMG, checksum and appcast.xml together under the matching vX.Y.Z tag. Deploy the website directory as a static site. It shows a beta preview until the public release exposes all three files. Test the download and a Sparkle upgrade before announcing availability.

Read [Apple notarization guidance](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) and [Sparkle publishing](https://sparkle-project.org/documentation/publishing/). Provider marks come from [Simple Icons](https://github.com/simple-icons/simple-icons) and [Lobe Icons](https://github.com/lobehub/lobe-icons). Notices are in the brands directory.

## GitHub setup

The macOS workflow runs on browser changes pushed to main, version tags, pull requests and manual dispatch. It runs the tests and builds an ad-hoc image on a macOS runner. It never uses signing credentials or publishes the local image. Native UI checks run on an interactive Mac.

Before changing repository visibility, review all remote branches, author metadata, Actions logs and history. Enable private vulnerability reporting and Issues in the repository settings. To publish the site, select GitHub Actions under Settings → Pages and manually run **Publish website** on main. The job only runs on the public upstream repository. Changes to the website on main also trigger a deployment. Only the website directory is published. Before a full release the main button links to source instructions.

## Publish the verified installer

Use a clean checkout of the exact commit you tested. Keep the Developer ID certificate, notarization profile and Sparkle signing key on the release Mac. Set the two environment variables above in the shell. Do not commit credentials. For 0.3.0, after the public build, verification and independent Mac check, the release commands are:

```sh
git tag -a v0.3.0 -m "Velox 0.3.0"
git push origin v0.3.0
gh release create v0.3.0 --verify-tag --draft --title "Velox 0.3.0" --notes-file docs/release-0.3.0.md \
  target/dist/Velox-0.3.0.dmg target/dist/Velox-0.3.0.dmg.sha256 target/dist/appcast.xml
```

Review the draft and publish it as the latest regular release when ready. The landing page and updater use the latest regular release endpoint. Drafts and GitHub prereleases do not enable the download button. Keep the source beta label until the public installer has passed these checks.
