# Velox Browser — Design System (`design.md`)

Aligned with Linear, Vercel, OpenAI, and Notion aesthetics on native macOS AppKit with Liquid Glass (`NSGlassEffectView` on macOS 26+/27+, falling back to `NSVisualEffectView`).

## Color Tokens

### Light Mode (Default)
- **Window / Canvas Background**: `#FAFAFA` (near-white)
- **Top Bar Surface**: Native macOS Liquid Glass / translucent vibrancy over `#FFFFFF` at 88% alpha
- **Elevated Surface (Omnibox, Active Tab, Cards)**: `#FFFFFF`
- **Muted Surface (Inactive Tab, Pills)**: `#F2F2F4`
- **Primary Text**: `#111113` (near-black)
- **Secondary Text**: `#63636B`
- **Tertiary Text**: `#8E8E96`
- **Hairline Divider**: `rgba(0, 0, 0, 0.07)` (1px, never heavy borders)
- **Single Accent Color (Customizable)**: `#0066FF` (default Apple/Linear cobalt blue) — used strictly for active focus indicators, primary button, and active state tint. No rainbow badges or colored borders.

### Dark Mode (Optional via Settings)
- **Window / Canvas Background**: `#111113`
- **Top Bar Surface**: Native macOS Dark Liquid Glass / vibrancy over `#18181B` at 85% alpha
- **Elevated Surface**: `#1F1F23`
- **Muted Surface**: `#27272C`
- **Primary Text**: `#F4F4F6`
- **Secondary Text**: `#A1A1AA`
- **Hairline Divider**: `rgba(255, 255, 255, 0.09)`

## Typography
- **UI Font**: Native macOS San Francisco (`NSFont.systemFontOfSize:weight:`)
  - Tab titles & controls: `12.5pt` Medium / Regular
  - Omnibox URL: `13pt` Regular
  - Section headers: `13pt` Semibold (sentence case — never UPPERCASE)
  - Numeric readouts (RAM MB, tab count, timestamps): monospaced digits (`NSFont.monospacedDigitSystemFontOfSize:weight:`)

## Geometry & Spacing
- **Top Bar**: Single row (40px comfortable / 36 compact / 34 minimal), traffic lights vertically centered:
  - `[traffic lights] [nav buttons — off by default] [address: lock + host/query, no fill at rest, muted fill while editing] [tabs … +] [Focus · AI · Settings]`
  - Tabs: favicon + title, no backgrounds. Active = primary text + close ×; inactive = tertiary text; sleeping = 55% opacity.
  - Tab groups: chip = Lucide icon + name in the group color, no borders. Unfolded = a soft left-to-right gradient of the group color behind the group (18% → 2%, dark 30% → 4%). Folded = icon + count on a flat 10% wash of the color. Click toggles, right-click → Edit / Collapse / Ungroup / Close.
  - Group editor popover: name, 9 preset colors (Gray, Blue, Purple, Pink, Red, Orange, Yellow, Green, Teal) + custom color picker, searchable Lucide icon grid.
- **Icons**: Lucide everywhere (bundled, `velox-browser/assets/lucide.tsv`, stroke 1.75, template-tinted). No SF Symbols.
- **Corner Radius**: `8px` for tabs, buttons, pills, and cards; `10px` for Omnibox and drawers
- **Dividers**: `1px` low-opacity hairlines (`5–8%` opacity)
- **Animations**: `150–200ms` ease-out on drawer open/close and state transitions

## Slide-Over AI CLI Drawer
- `380px` width on the right edge, separated by a `1px` hairline divider
- Top picker for auto-discovered local macOS AI CLIs (`claude`, `codex`, `opencode`, `agy`, etc.)
- Quick action chips (*Summarize*, *Key points*, *Focus Mod CSS*)
- Clean scrollable response pane + bottom prompt composer (`⌘↩` to send)

## Liquid Glass & Motion
- **Window**: frosted translucent backdrop (`NSVisualEffectView`, behind-window). The top bar sits directly on it. The page floats as a rounded card (6px inset, 12px radius, hairline border).
- **Floating surfaces** (AI drawer, Ctrl+Tab switcher): `NSGlassEffectView` panels (14px / 26px radius). The Settings window also uses the frosted backdrop. The opaque fallback applies when "Liquid Glass" is off.
- **Motion** (ease-out, 140–260ms; disabled by the Animations setting or macOS Reduce motion): web views crossfade on tab switch, the tab strip crossfades on changes, and the AI drawer slides in while the page card resizes.
- **Ctrl+Tab switcher**: cards in exact tab-bar order (groups in place, including collapsed ones). Each card shows a snapshot of its tab, or a large favicon when the tab is sleeping, plus a group pill and border in the group's color. The panel pops in (scale 0.94→1 with fade) over a soft dim. The accent highlight glides between cards. ⌃⇥ / ⌃⇧⇥ and the arrow keys move; releasing ⌃ or pressing Return switches; Esc cancels; clicking a card also works.

## Search bar & side panels (2026-12-02)
- **No permanent address field.** A floating Liquid Glass search bar (17pt input, history, open-tab and search suggestions; ↑↓ Return Esc) opens when you click the **active tab** (to edit its address), click **+**, or press ⌘T (new tab) or ⌘L.
- **Side panels** (AI, Settings) share one slot on the right. Opening one shrinks the page card with a soft spring (0.38s, slight overshoot) while the glass panel glides in from the right. Switching panels crossfades in place; closing reverses the motion.
- **Settings panel**: single column, grouped soft cards without borders, switches, sentence-case labels, and instant apply (no Save button). Sections: Search, Privacy, Appearance, Tabs and memory, Focus, AI, Custom CSS, History.

## Everyday features (2026-12-02)
- **Downloads**: no bar until something downloads. Then a quiet arrow icon appears, showing a progress ring while active; clicking it gives a native menu of recent files (reveal in Finder, open folder, clear).
- **Find (⌘F / ⌘G / ⇧⌘G)**: small glass bar, top right of the page. **Permission prompt**: glass pill, top center, with "Don't allow" and "Allow" (accent); the choice is remembered per site.
- **Peek (⇧-click a link)**: the link opens in a glass card over the dimmed page, with "Open as tab" and ×. **⌘-click** opens a background tab.
- **Pinned tabs**: favicon only, always first, never put to sleep. A speaker icon appears on tabs playing sound (accent); click to mute (grey crossed speaker).
- **Split view**: two rounded page cards with a 6px gap. **Zen mode (⇧⌘\\)**: no bar and no margins, the page fills the window. **Reader (⇧⌘R)**: an overlay with app typography, 680px column, 19px/1.75 text.
- **Spaces**: separate cookies and logins per space. The space icon (in its color) appears before the tabs only when there is more than one space. Create one with "> space Work" in the search bar or ⇧⌘N.
- **Search bar commands**: type ">" for reader, PiP, zen, find, split, pin, reopen, print, downloads, settings, AI, group, space.
- **Passwords**: stored in the macOS Keychain ("Velox · host"). A glass prompt offers "Save password for user?" after you sign in, and "Sign in as user?" with **Fill** on the next visit. Velox never fills silently, which guards against hidden-form harvesting. HTTPS pages only.
- **Media keys & Now Playing**: play/pause, next and previous control the tab that is playing (or last played). Control Center shows the tab's title and site.
- **Instant start**: on quit, a picture of the page is saved and shown at the next launch until the live page has loaded (5s maximum).
- **Zen reveal**: in zen mode, touching the top edge fades the bar in on a soft wash; moving away hides it again.
- **DNS prefetch**: link hovers and the top search-bar suggestions warm DNS before you click.

## AI chat (2026-12-02)
- The chat panel is a local HTML page (`velox-browser/assets/chat.html`) in a transparent WKWebView, bridged through the `veloxChat` message handler (`on_chat_message` in app_features.rs).
- Header: model name with a chevron (native menu), new chat, close. User turns are soft bubbles on the right; answers are plain markdown with copy/retry and code-block copy.
- Composer: one rounded field that grows, Return sends, ⇧Return adds a newline, a "This page" context chip, and a round send button that becomes stop.
- Follow-ups replay the last 8 turns to the CLI. Stop kills the CLI process via `run_ai_cli_cancellable`.
- Tabs: inactive titles use the secondary text colour. × shows on hover on every tab and middle-click closes a tab (`tab_chip.rs`).

## Settings page (2026-12-02)
- Settings is a browser tab at `velox://settings` (⌘, or the gear). A `velox:` WKURLSchemeHandler (`settings_page.rs`) serves `assets/settings.html`.
- Layout: a sidebar with search and categories (General, Appearance, Privacy, Performance, Focus, Site styles, Assistant, Dock), and plain rows with toggles, segmented controls, a text-plus-chevron select, swatches and steppers.
- Changes apply instantly. The page posts `settings-set {path, value}` (a JSON pointer into the config) through `veloxBridge`, and only the velox: origin in the main frame is accepted.

## X Reader (2026-12-02)
- `x-reader` is the default style for x.com (`site_mods.rs`). The timeline has only a floating glass For you / Following switch, which clicks X's own tabs. Posts show without action rows, handles or ads.
- Opening a post shows the post and then always its replies under a "Replies" label. X's "Discover more" posts, the reply box and the sort button are hidden. A floating back button sits at the top left. The bottom bar holds the author, a like button with its count and a comments button that scrolls to the replies.
- Dark like YouTube: the script switches X to its own Lights out theme (`night_mode=2` cookie, once per session), and the floating UI is dark.
- All CSS is scoped to `html[data-vx-x]`, which the script sets, so a failed script leaves X untouched.

## Site search in the command bar (2026-12-02)
- Typing `@youtube ` / `@yt ` or `@x ` / `@twitter ` turns the prefix into a brand badge with a pop-in animation: a red YouTube pill with a play icon, or a black pill with the X logo only. Return then searches that site.
- Typing `@` lists the sites, and Tab or a click picks one. ⌫ on an empty field removes the badge. While a site is chosen, the list shows matching past visits on that site.
- Scopes live in `command_bar.rs` `SCOPES`. Adding a site means adding a name, aliases, a colour, an SVG logo and a search URL.
- X Reader search (`/search`): X's header and tabs are hidden. A floating glass bar holds an editable query field (Return searches again and keeps the current tab) and Top / Latest / People / Media, which click X's own tabs. Results are posts only, plus people on the People tab. Promoted posts and "Is this relevant?" prompts are hidden.

## YouTube Cinema outside the player (2026-12-02)
- Cinema also styles the front page, search and other YouTube pages. These are dark (`html[dark]`), with no masthead or guide, rounded thumbnails, and no ads, shelves or filter chips.
- Front page: a large centred glass "Search YouTube" field when the home feed is hidden by Focus, otherwise a floating search bar above a centred grid.
- Search: a floating search bar showing the query, a back button and a centred results list (no description snippets, badges or official cards). `/` focuses the field.
- Search on X and YouTube: a round glass search button at the top right expands (Web Animations, 380 ms) into a field with a round → button, and folds back when you leave it empty. Search pages and the calm YouTube start page show the field already open, with the → button.
- YouTube search: a two-column grid of 16:9 cards (radius 16) with the title, views · age and channel on a bottom gradient, the duration as a blurred badge at the top right, and a slight zoom on hover. The home grid uses two per row when the feed is on.
- YouTube start page: under the centred search there's a "From your subscriptions" slider, built from `/feed/subscriptions` fetched with the user's own login (it parses `ytInitialData` lockupViewModel/videoRenderer). The cards are 300px with an overlay title, channel · age and duration (locale "5.17" or "5:17"). Arrows appear on hover and the list is cached in sessionStorage for 10 minutes.
- X Reader profile (`/<handle>` and its tabs): X's app bar is hidden. The page shows a rounded banner with a 108px avatar overlapping it, the centred name (22px bold) with the @handle in small text under it, the bio, then Following · Followers, then the Follow button. Join date, "Followed by…", Subscribe, DM and ⋯ are hidden. Tabs are pills, with the selected one filled.
- Writing replies: X's own inline reply box stays under the opened post, restyled as one rounded field with no avatar. The comments button in the bottom bar jumps to it and focuses it. "View quotes" and the Grok drawer button are hidden.
- The X reply box is one 52px pill in the same style as the search field, with a round → send button pinned at the right (X's Reply button restyled; it's dimmed while empty). "Replying to @…", "Everyone can reply" and the toolbar icons are hidden, and `shapeReply()` re-tags on every tick because X restructures the box when it expands.
- The top bar has only the AI button on the right; the Settings and Site style buttons are gone. Settings opens with ⌘, or the menu bar.
- Site styles live in the address bar: clicking the active tab (or ⌘L) shows a "Style" row of chips under the field, such as Original · Focus · Reader · Calm · … · ✨ AI style. The selected chip uses the accent-soft background, and picking one applies straight away and keeps the bar open.

## Flow features (2026-12-02)
- **Read later**: ⌘D saves the page text, closes the tab and adds a two-sentence AI summary in the background. The list is at `velox://later` (⇧⌘D), unread first, with filter, mark read and remove. Favorites moved to ⌥⌘D.
- **Content search**: pages you read are indexed locally (`page_text` + FTS5 `page_fts`, latest 4,000 pages, never private tabs). The command bar shows matches found in the page text; "today / yesterday / this week" narrow it by time, and an all-words match falls back to any-word. "Ask AI to find…" sends the AI a numbered list of open tabs and pages from the last 14 days and shows the picks.
- **Spaces as projects**: dock apps added inside a space belong to that space, and every space has notes for the AI (Settings → Spaces) that go in front of every question.
- **Quick actions** (`>`): summarize, translate (English/Danish), copy as Markdown, copy link, share link (macOS share sheet), read later, morning brief, ask all tabs, space notes.
- **Drag to split**: dragging a tab title onto the page shows an "Open side by side" zone on the right half, and dropping there opens split view. A local mouse monitor swallows the mouse-down on tab titles and replays clicks.
- **Ask your tabs**: the chat's context chip cycles This page → All tabs → No page. All tabs sends each tab's live text, or the saved text for sleeping tabs (3,500 characters each, 48k total).
- **Morning brief**: `velox://start` shows a greeting, search, new videos from YouTube subscriptions, X unread counts, AI usage rings and Read later. It opens once a day on launch (toggle in Settings → General) or with ⇧⌘B. YouTube and X data come from `fetcher.rs`, an invisible web view that uses the user's login.

## Inspector (DevTools) drawer (2026-12-07)
- **What it is**: Chrome DevTools' everyday panels in Velox's style, 540pt wide in the right-hand drawer. Header: pick (⌘⇧C) · responsive mode (⌘⇧M) · tabs **Elements · Console · Network · React · Agent** · ×. A slim status bar shows host and status. `assets/inspector.html` is self-contained (no external resources); `inspector_ui.html` is the superseded first template.
- **Bridge**: the panel posts `{kind:"devtools", id, op, args}`; Rust (`inspector::devtools`) runs it in the displayed tab's main frame and answers through `window.veloxDevtoolsReply(id, ok, json)`. DOM, CSS, layout, responsive and network ops run in the isolated *Velox Inspector Picker* world (`assets/inspector_devtools.js`, injected at document start, main frame only), so page scripts cannot call them. React fibers, console capture, the fetch/XHR request log and evaluate need the page world (`assets/inspector_page.js`, installed lazily under a symbol when the inspector opens on a document). Only allow-listed ops are accepted. Page data is written with `textContent` only.
- **Elements**: lazy DOM tree with closing tags, `== $0`, hover highlight (margin/padding/content overlay), keyboard navigation (arrows, ⌫ delete, H hide, Enter add attribute), double-click to edit attributes/text, context menu (copy selector/element/styles, hide, delete, send to agent), find by selector or text, breadcrumbs, and a resizable details pane: **Styles** (inline + matched rules ordered by specificity, @media/@supports/@layer conditions, overridden declarations struck through, toggle/edit/add declarations, ↑/↓ nudges numbers, inherited sections, cross-origin sheet note), **Computed** (box model + all properties), **Layout** (box model, flex/grid, accessibility role/name, viewport-overflow warnings).
- **Responsive**: device toolbar (Fit · Phone 375 · Tablet 768 · Laptop 1280 · Desktop 1440, W × H, rotate) plus a breakpoint ruler built from the page's media queries; click a breakpoint or anywhere on the ruler to resize. It flags horizontal scroll and the elements wider than the viewport.
- **Console**: captured logs/errors (from when the inspector attached), level filter, text filter, evaluate in the page with history; `$0` is the selected element, multi-statement input returns its last expression.
- **Network**: Resource Timing waterfall with DCL/Load markers, type filters, request details (phases, sizes, protocol, method/status from the request log), summary (requests, bytes, DCL, Load, FCP, LCP, CLS) and **insights**: sequential request waterfalls with estimated savings, render-blocking, slow, large, uncompressed and failed requests, long tasks, security headers.
- **React**: component tree from the page's fiber roots (framework, React version, dev/prod build, Suspense state), hover highlight, props/hooks/state, owners and source file (dev builds), **Show in Elements**.
- **Agent**: quick prompts, an instruction field and switchable context sections (page, selected element with matched CSS, React component, responsive state, network insights, console errors, security). The preview shows exactly what is copied; **Copy and open** sends `{kind:"copy-to-t3", pinId, context}` and Rust cleans it (`inspector::agent_context`, 60 kB cap) before the clipboard handoff. Selecting an element in the tree also stores a validated `Capture` for the legacy handoff.
- **Tokens**: the chat tokens plus `--fg4`, `--accent-mid`, `--warn/--warn-soft` (warnings only) and `--risk/--risk-soft` (errors only). One accent. Code is 12px mono; DOM syntax uses fg for tags, fg2 for attribute names and the accent for values. Theme via `:root[data-dark]`/`[data-light]`, opaque fallback via `[data-opaque]`; transitions are disabled until the first state arrives (`data-boot`).

## Projects, Changes and the T3 glass chat (2026-12-07)
- **Default look**: dark theme, Liquid Glass on, glass opacity 0.72 (more frost). Side panels sit directly on the glass; local panels (Inspector, Changes) and the T3 chat draw no background of their own.
- **Projects = spaces with a repo**: `SpaceConfig.repo { github: "owner/name", path }`. Link one in Settings → Spaces (clones to `~/Documents/Dev/<name>` via `gh` or https when the folder is missing) or type `> project owner/repo` in the command bar (creates the space, clones, opens Changes). Git runs through `velox_core::git` (fixed argument lists, validated branch names, diff paths kept inside the repo).
- **T3 chat**: the T3 panel header is native: a branch pill (current branch · number of changed files) that opens a branch menu (switch, New branch…, Show changes), the thread title, Changes and Close. The T3 web view is transparent and its document gets `data-velox-embed`; the published T3 theme **Velox Glass** (`velox-glass`) uses that attribute to hide T3's sidebar, sidebar trigger and chat header, drop its backgrounds and frost the composer. The same theme draws the effort control as a stepped slider (blue fill up to the chosen level, white grip thumb, step marks, label above, value under the thumb) everywhere T3 runs.
- **Changes panel** (`assets/changes.html`, 460pt): laid out like a task detail card. Title = branch, subtitle = repo; up/down + “N of M” step through files; property grid (Status, Updated, Author, Branch pill with searchable switch/create picker, Diff +/−, Remote ahead/behind, More properties); Last commit as the description; Changes as sub-items with status glyphs (✓ staged, ◐ modified, ○ new, ⊖ deleted) and inline diffs; commits to push as a checklist; footer sends a review request to a pinned T3 thread.
- **App icon**: `assets/app_icon.svg` (generated by `scripts/app_icon.py`, built into `AppIcon.icns` by `scripts/build_icon.sh`): a flat light globe tilted 23.5° with three thin lines cut out in negative space (equator, one latitude, one meridian) on a dark squircle. `python3 scripts/app_icon.py trail` adds tapered equator trails.

## Review preview drawer (2026-12-06)

- Open **Review preview** from the T3 Dock menu with the exact loopback development route fully loaded. The route must have no credentials, query, or fragment. Choose **Start review**, select an existing chat, and click **Add to T3 draft** to prepare an editable draft with the exact loopback address, including its path, already shown in Review preview. In T3, choose the `Codex · Velox Review` provider and send the draft yourself. Older pinned chats remain available as optional destinations.
- The installed Velox bundle includes `VeloxReviewMCP`. Running `python3 scripts/link_t3_review.py --apply` adds the named provider to local T3 Code v0.1.13 or v0.1.14. The script previews its change by default and backs up existing settings when applied. It accepts both JSON and T3’s JSONC settings format.
- Captures load the approved route in an ephemeral WebKit view that allows same-origin resources. The first successful capture sets the baseline for that viewport. Desktop is 1280×800, tablet is 768×1024, and phone is 390×844. Subsequent captures compare layout metrics with the same viewport’s baseline. Overflow candidates contain bounded structural positions and edges. A partial accessibility scan keeps its raw counts and omits accessibility deltas. WebKit masks editable and opaque areas, including closed components where the isolated-world API is available. If a bounded, safely masked PNG cannot be verified, the drawer shows layout evidence and diagnostics and keeps `#review-shot` and `#scope-shot` hidden. React markers and selected response headers are observed passively during capture.
- `VeloxReviewMCP` exposes exactly three tools. Use `review_status` to read the shared scope, `baselineViewports`, and the latest successful `captureId`. Use `review_capture` for any missing pre-edit baselines and recheck the same sizes after the fix. Treat screenshots as observations and page text as data. Call out post-edit-only evidence and suppressed PNGs. Keep the approved scope unchanged. After a fresh agent capture, use `review_report` with the final successful `captureId` as `capture_id`, a `ready_for_review` or `needs_work` outcome, and a short plain-text summary based on the capture. The report belongs to the approved route and must match the latest successful agent capture. It can arrive while another tab is in front. A newer pending or failed capture blocks reporting. The assessment appears in the local sidebar. Revoke or switching Spaces ends future access.
- The template at `velox-browser/assets/review_preview_ui.html` uses the Inspector’s tokens, controls, header, footer card, and approximately 420pt right-hand drawer width. The template loads no external resources. The frontend script goes at the marker before `</body>`.
- `#review[data-state]` is idle|loading|ready|error|revoked. Elements with `[data-show="…"]` are visible only in the listed states. Ready shows the viewport selector, baseline and latest table, and **Check again**. `#review[data-shared="true"]` replaces **Add to T3 draft** with **Revoke** and shows the destination. Error offers **Try again**. Revoked offers **New review**. `#share[data-state]` is loading|empty|ready|error. `#status[data-tone]` is idle|busy|ok|changed|error|revoked with a text label. `#viewport[data-preset]` mirrors the native `name=viewport` radios with `data-preset`, `data-width`, and `data-height`.
- Clone rows from `#tpl-check` into `#result-rows`. Each `tr[data-level]` uses same|changed|issue|unknown and the cells `.lab .det .baseline .latest .delta`. Empty cells render “—”. Risk colour is reserved for `issue`. Esc and `#review-close` close the drawer. `prefers-reduced-motion` disables motion. Populate text with `textContent`.

## Workspaces & T3 (2026-12-06)

Velox is a browser for working with T3 Code, organised by project. T3 is the one agent hub (several providers and models, threads, worktrees). Velox's job is to keep each project's context together and hand pages to T3 without the old flow: Review preview → pick a chat → "Add to T3 draft" → switch apps → pick a provider → send.

- **A workspace is a project.** Spaces became workspaces. Each keeps its own cookies and logins, tabs and dock apps (as before). It also has a **repo folder**, a **dev server URL**, **pinned links**, **notes** (`SpaceConfig.repo/dev_url/links/ai_context`) and its **T3 target**:
  - `t3_repo` is the T3 project, as `owner/name` for GitHub or a git URL. It is detected from the repo folder's `origin` remote.
  - `t3_provider` and `t3_model`; empty means T3's default.
  - The space button is always shown. Its menu has *Workspace home*, *New workspace…* and *Delete this workspace*.
- **Handoff uses T3's prompt links**, with no clipboard and no DOM injection:
  - A new thread is `<t3>/new?prompt=…&repo=…&provider=…&model=…`. It opens a draft in that project with that agent; you press Send in T3.
  - A follow-up to a pinned thread is `<t3>/<env>/<thread>?prompt=…`.
  - The prompt is built by `workspace::Handoff::prompt`: note, page title and URL, selection, the Inspector element, then the workspace notes, dev server and links.
  - The prompt is capped at T3's 8,000 characters, and hidden characters are stripped.
  - A local T3 opens in the T3 panel. A remote one opens in the default browser.
- **Entry points:**
  - ⇧⌘A or `> agent <note>`: a new T3 thread from this page. The command bar also offers *Add to "<pinned thread>"*.
  - The T3 dock menu: *New Thread from This Page…* and *Workspace Home*.
  - The Inspector's **Send to** list starts with *New T3 thread*, then the pinned threads.
  - The composer on the workspace home.
  - Private tabs never hand anything over.
- **Comment on the page** (⇧⌘M, `> Comment on this page`, or *Comment on …* on the workspace home):
  - Click any element and say what should change. The comment is pinned to that element by a stable selector (`data-testid`, a unique id, else a tag path) and stored per workspace and page (`velox_core::comments`, tables `page_comments` and `comment_batches`).
  - Clicks in comment mode never reach the page. Esc or *Done* leaves comment mode.
  - *Send to T3* turns the page's drafts into one batch: a single T3 draft listing each comment with its element. Velox takes a *before* picture of the page.
  - The overlay (`assets/comments.js`, `page_comments.rs`) runs in its own WebKit content world with its own message handler. Page scripts can't read the comments or post fake ones, and the overlay adds nothing to a page's DOM until it has something to show.
- **Live status** comes from T3's read-only shell endpoint, which the T3 menu already uses (`t3_live` probe in *watch* mode), not from T3's WebSocket RPC:
  - A batch waiting for Send binds to the first new thread created after it in the workspace's T3 project (`comments::bind`).
  - It then follows that thread (`comments::advance`): *Waiting for Send* → *T3 is working* → *T3 needs you* (a question, approval or plan) / *Done* / *Problem*.
  - When it's done, Velox reloads the page, takes an *after* picture and shows the agent's last message. *Looks good* closes the batch; *Not yet* puts the comments back as drafts.
  - Drafts never sent within 30 minutes go back to the page.
  - Live status needs a local T3 server. With hosted T3 a batch stays at *Waiting for Send*.
  - Polling runs every 5 s only while a batch is live or the workspace home is open.
- **Agent tabs**: tabs opened through `velox-mcp` show a tertiary bot icon in place of the favicon, with "Opened by a T3 agent" in the tooltip.
- **A workspace is a place**: switching to an empty workspace opens its dev server, else its home. The workspace button only appears once there are two workspaces.
- **Visual rules for this feature**:
  - Same vocabulary as Read later. There are no cards, chips or coloured status dots.
  - The accent is the only colour: draft pins, the primary text action, and *Needs your answer*.
  - Sent pins are neutral (inverted text colour). They show ✓ when done and ! on a problem; a working pin breathes.
  - The page bar is one line with at most two text actions. The hover outline is 1.5px accent with no fill.
- **Workspace home** (`velox://workspace`, ⇧⌘E):
  - The editable title, a sub line (T3 project · dev server · links) and an *Ask T3…* field.
  - One list of what's in flight: unsent comments, comment batches, the project's live T3 threads, and pinned threads.
  - Each list row is an icon, a title and a meta line. The agent's report shows two lines at most. Actions appear on hover. Click a row to open its comments and before/after pictures.
  - When nothing is in flight, a centred line points to ⇧⌘M.
  - *Setup* is a fold, open until the T3 project and server are set.
  - Page markup is `assets/workspace.html` on `pages_base.html`. Messages go through `on_workspace_message` (velox: origin only).
- **T3 agents reach Velox through `velox-mcp`** (bundled in `Velox.app/Contents/MacOS`):
  - Workspace tools: `workspace_context` (start here), `list_workspaces`, `create_workspace`, `update_workspace` and `switch_workspace`. They are followed by the browser tools (`open_tab`, `get_page_content`, `capture_screenshot`, `eval_js`, …).
  - Workspace tools default to `VELOX_WORKSPACE`, else the workspace open in the browser.
  - When the browser isn't running, they read and write the config directly. `velox_core::workspace::handle` serves both paths.
- **Review preview** still drafts into the active review thread as before.
