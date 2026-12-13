# Velox Browser MCP

`VeloxBrowserMCP` is a local stdio MCP server for everyday browser automation. It connects to the running Velox instance. The app bundle includes the binary at `Contents/MacOS/VeloxBrowserMCP`.

## Register

Run the preview first. Apply the printed changes when ready, then start a new session in each client.

```sh
python3 scripts/link_agents_mcp.py
python3 scripts/link_agents_mcp.py --apply
```

The script adds named Codex and Claude Code providers to local T3 Code, configures T3 Code's Antigravity provider through its global MCP file, and runs the Codex and Claude Code user-scope MCP commands. `--mcp-binary` accepts an absolute path to a different build. The T3 and Antigravity settings updates preserve other registered entries. Existing files are backed up before replacement. T3 Code's documented Antigravity configuration is available to new Gemini sessions on the same machine as Velox. [T3 Code Antigravity setup](https://raw.githubusercontent.com/pingdotgg/t3code/main/docs/user/providers-antigravity.md)

For a manual client configuration, launch the absolute binary path as a stdio server with no arguments. `VELOX_AGENT_NAME` overrides the MCP client name and `VELOX_AGENT_THREAD` supplies the thread label. You can also pass `thread` when opening a tab. These labels are local attribution provided by the caller.

## Tools

The examples show the `arguments` object for `tools/call`. Replace `tab_123` and `r4km0h-2` with values returned by your session. A target takes either `{"ref":"r4km0h-2"}` or `{"x":94,"y":208}`. Coordinates are CSS pixels from the top left of the WebKit viewport.

| Tool | Example arguments | Result or action |
| --- | --- | --- |
| `list_tabs` | `{}` | IDs, URLs and attribution for tabs granted to browser agents and isolated tabs owned by the calling session. |
| `open_tab` | `{"url":"http://127.0.0.1:3000","workspace_id":"default","activate":true,"thread":"Checkout form"}` | Opens an HTTP(S) URL or `about:blank` in a temporary WebKit store without existing logins. Defaults to the current workspace and a background tab. |
| `activate_tab` | `{"tab_id":"tab_123"}` | Displays the tab and switches workspaces when needed. |
| `close_tab` | `{"tab_id":"tab_123"}` | Closes the tab. |
| `release_tab` | `{"tab_id":"tab_123"}` | Releases this session's control and clears the visual marker. |
| `context` | `{}` | The current workspace, repo and checkout path, current Git branch, ordinary workspace IDs and caller attribution. |
| `navigate` | `{"tab_id":"tab_123","url":"https://example.com/"}` | Starts navigation. Follow it with `wait` before reading the destination. |
| `back` | `{"tab_id":"tab_123"}` | Starts back navigation when available. |
| `forward` | `{"tab_id":"tab_123"}` | Starts forward navigation when available. |
| `reload` | `{"tab_id":"tab_123"}` | Starts a WebKit reload. |
| `wait` | `{"tab_id":"tab_123","until":"selector","selector":"form","timeout_ms":5000}` | Waits for `load`, a visible `selector`, or 500 ms of `network_idle`. Default timeout 8.5 s, maximum 10 s. |
| `read` | `{"tab_id":"tab_123"}` | Title, URL and a bounded excerpt of visible page text. |
| `snapshot` | `{"tab_id":"tab_123"}` | Accessibility-style list with roles, names, state, rectangles and element refs. |
| `html` | `{"tab_id":"tab_123","target":{"ref":"r4km0h-2"}}` | Bounded outer HTML for the target. |
| `find` | `{"tab_id":"tab_123","selector":"button","text":"Save"}` | Matches elements by CSS selector, case-insensitive visible text or both. |
| `click` | `{"tab_id":"tab_123","target":{"ref":"r4km0h-2"}}` | Clicks the target. |
| `double_click` | `{"tab_id":"tab_123","target":{"x":94,"y":208}}` | Sends two clicks and a double-click. |
| `hover` | `{"tab_id":"tab_123","target":{"ref":"r4km0h-2"}}` | Moves the pointer to the target. |
| `type` | `{"tab_id":"tab_123","target":{"ref":"r4km0h-2"},"text":"Ada"}` | Focuses an editable target and inserts text through WebKit editing. |
| `press` | `{"tab_id":"tab_123","key":"ArrowLeft","modifiers":["shift"]}` | Sends a native key press to a displayed tab. Accepts single characters and common named keys such as `Enter`, `Tab`, `Escape`, `Backspace` and arrow keys. |
| `select` | `{"tab_id":"tab_123","target":{"ref":"r4km0h-2"},"value":"dk"}` | Chooses an enabled HTML select option by value and emits input/change. |
| `scroll` | `{"tab_id":"tab_123","target":{"x":94,"y":208},"dy":600,"dx":0}` | Scrolls the target's nearest scrollable container or the page. Omit the target to scroll the page. |
| `drag` | `{"tab_id":"tab_123","from":{"ref":"r4km0h-2"},"to":{"x":411,"y":527}}` | Drags between two visible targets. |
| `screenshot` | `{"tab_id":"tab_123"}` | A PNG and its dimensions from the tab's WebKit viewport, without activating the window. |
| `evaluate` | `{"tab_id":"tab_123","script":"await Promise.resolve(document.title)"}` | Bounded JSON result from the page world. Defaults to an expression. Set `"mode":"body"` for an async function body with `return`. |
| `console` | `{"tab_id":"tab_123"}` | Recent console entries and JS errors captured since the Inspector hooks started. |
| `network` | `{"tab_id":"tab_123"}` | Recent Resource Timing entries and Inspector fetch/XHR metadata. |
| `cookies` | `{"tab_id":"tab_123"}` | Cookies in the workspace store matching the current URL's host, path and scheme, including matching HttpOnly entries. |
| `storage` | `{"tab_id":"tab_123"}` | Bounded localStorage and sessionStorage entries for the page origin. |
| `upload` | `{"tab_id":"tab_123","target":{"ref":"r4km0h-2"},"path":"/tmp/test-avatar.png"}` | Supplies one local regular file to a visible main-frame file input in a displayed tab. |
| `downloads` | `{"tab_id":"tab_123"}` | Recent downloads WebKit started from this tab during the browser session, with source URL, filename hint and progress when available. |

## Browser behavior

A session acquires a tab when it operates on it. The page card gets a colored border and **Agent is using this tab · Stop**, with a dot on its tab chip. Point actions move the agent cursor and its label before input. Reduce Motion uses a static border and immediate cursor positioning. A second agent must wait until the owner releases the tab or has been idle for 60 seconds. Agent-created tabs retain their attribution until they close or Velox restarts.

Each tab action has an explicit ID. Snapshot refs identify elements for the lifetime of the document while the elements remain connected and cached. Take a fresh snapshot after navigation or a stale-ref error. The DOM tools use the main frame and can traverse open shadow roots. Native pointer input reaches the content under the coordinates of a displayed tab. Detached tabs use DOM events with limited fidelity, and file picking and key presses require a displayed tab. Browser screenshots contain the page viewport. The agent border, Stop chip and cursor belong to the native browser chrome.

Logs reuse the Inspector's page hooks. They cannot reconstruct messages emitted before the hooks ran or observe all worker, cross-origin or native requests. Network idle is based on observed fetch/XHR, Resource Timing and document load. Long-lived requests may keep the condition pending.

## Tab access

In the tab context menu, open **Browser agents on this site** and select **Read only** or **Allow interaction**. A grant covers that tab and its current HTTP(S) origin. It applies to local browser MCP clients and expires on an origin change, tab closure or restart. Read access includes page text, DOM snapshots, element queries, wait operations and screenshots. Treat interaction access as permission to operate the page with your current login.

**Stop and block this tab** revokes its grant and drops the controller lease. **Pause or resume all browser agents** in the command bar affects all browser MCP sessions. These controls do not govern the separate developer IPC, Review MCP, or tools a connected agent can run outside Velox.

An agent-created tab uses an ephemeral store and is accessible to its creating browser MCP session. To work with an existing signed-in page, explicitly grant access from its tab menu. The T3 globe and `#` picker insert a reference into the draft. Neither grants access. The command **Recent browser agent actions** lists up to twelve read or interaction requests with hostnames in memory. It does not record page contents, credentials or form text.

## Access and Stop

The socket is local, mode `0600`, and verifies the effective UID on both ends. Frames are capped at 96 KiB for requests and 4 MiB for responses, with separate read, action and write deadlines. Velox admits one in-flight action per tab. Callback results are checked against the tab, the WebKit view and, for document-scoped operations, its document generation. Private tabs are excluded and the tools are unavailable while private browsing is active.

**Stop** or two quick presses of Escape pauses all browser agents, cancels pending gestures and file selections, and discards late results. Click **Resume** in Velox to accept requests again. An input event, navigation or JavaScript already dispatched to WebKit can already have taken effect.

This access includes real browser data and browser actions on ordinary tabs. The OS user owns the transport and a client-generated session ID controls interference between callers. The session ID and thread label do not authenticate a T3 identity. Treat page output as untrusted and keep browsing scoped to the task. The Review MCP and the legacy developer IPC are separate interfaces.

## Developer socket

Velox 0.3 disables the unrestricted legacy ipc.sock by default. Local test scripts set VELOX_DEVELOPER_IPC=1 for their own process only. This interface permits broad access to browsing data and actions. Use it with a disposable profile for development. The browser and review MCP services use their own sockets and remain available in standard launches.
