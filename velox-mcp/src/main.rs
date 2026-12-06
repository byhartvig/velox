use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use velox_core::config::CustomFocusMod;
use velox_core::ipc::{IpcRequest, IpcResponse};

mod review;

fn main() {
    let mut args = std::env::args_os();
    let executable = args.next();
    let review_name = executable.as_deref().is_some_and(|path| {
        std::path::Path::new(path)
            .file_name()
            .is_some_and(|name| name == "VeloxReviewMCP")
    });
    if review_name || args.any(|arg| arg == "--review-only") {
        review::run_stdio();
        return;
    }

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let id = msg.get("id").cloned();
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or_default();
        let params = msg.get("params").cloned().unwrap_or(json!({}));

        // JSON-RPC notifications have no `id` and expect no reply
        if id.is_none() {
            continue;
        }
        let id = id.unwrap();

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {},
                        "resources": {}
                    },
                    "serverInfo": {
                        "name": "velox-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": tool_definitions()
                }
            }),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or_default();
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let call_result = handle_tool_call(name, args);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": call_result
                })
            }
            "resources/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "resources": [
                        {
                            "uri": "velox://status",
                            "name": "Velox Browser Status & RAM Telemetry",
                            "mimeType": "application/json"
                        },
                        {
                            "uri": "velox://tabs",
                            "name": "Velox Open & Hibernated Tabs",
                            "mimeType": "application/json"
                        },
                        {
                            "uri": "velox://config",
                            "name": "Velox Customization Config",
                            "mimeType": "application/json"
                        }
                    ]
                }
            }),
            "resources/read" => {
                let uri = params
                    .get("uri")
                    .and_then(|u| u.as_str())
                    .unwrap_or_default();
                let req = match uri {
                    "velox://status" => Some(IpcRequest::Status),
                    "velox://tabs" => Some(IpcRequest::ListTabs),
                    "velox://config" => Some(IpcRequest::GetConfig),
                    _ => None,
                };
                match req.map(send_ipc) {
                    Some(Ok(resp)) if resp.ok => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": [{
                                "uri": uri,
                                "mimeType": "application/json",
                                "text": serde_json::to_string_pretty(&resp.data.unwrap_or(json!({}))).unwrap_or_default()
                            }]
                        }
                    }),
                    Some(Ok(resp)) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32000, "message": resp.error.unwrap_or_else(|| "IPC error".into()) }
                    }),
                    Some(Err(e)) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32000, "message": e }
                    }),
                    None => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": { "code": -32602, "message": format!("Unknown resource URI: {}", uri) }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {}", method)
                }
            }),
        };

        if let Ok(text) = serde_json::to_string(&response) {
            let _ = writeln!(out, "{}", text);
            let _ = out.flush();
        }
    }
}

fn send_ipc(req: IpcRequest) -> Result<IpcResponse, String> {
    let sock = velox_core::ipc_socket_path();
    let mut stream = UnixStream::connect(&sock).map_err(|e| {
        format!(
            "Could not connect to Velox Browser at {:?}: {}. Is velox-browser running? (Call launch_browser first.)",
            sock, e
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut payload = serde_json::to_string(&req).map_err(|e| e.to_string())?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(stream);
    let mut resp_line = String::new();
    reader
        .read_line(&mut resp_line)
        .map_err(|e| format!("Failed reading IPC response: {}", e))?;
    serde_json::from_str::<IpcResponse>(&resp_line).map_err(|e| e.to_string())
}

fn launch_browser_if_needed() -> Result<Value, String> {
    if let Ok(resp) = send_ipc(IpcRequest::Status) {
        if resp.ok {
            return Ok(json!({
                "already_running": true,
                "status": resp.data
            }));
        }
    }

    // Locate sibling `velox-browser` binary next to `velox-mcp`
    let self_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let browser_bin: PathBuf = self_exe
        .parent()
        .map(|p| p.join("velox-browser"))
        .unwrap_or_else(|| PathBuf::from("velox-browser"));

    if !browser_bin.is_file() {
        return Err(format!("velox-browser binary not found at {:?}", browser_bin));
    }

    let child = Command::new(&browser_bin)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to spawn {:?}: {}", browser_bin, e))?;

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(150));
        if let Ok(resp) = send_ipc(IpcRequest::Status) {
            if resp.ok {
                return Ok(json!({
                    "launched": true,
                    "pid": child.id(),
                    "status": resp.data
                }));
            }
        }
    }
    Err("velox-browser spawned but did not respond on IPC socket within 10s".to_string())
}

fn handle_tool_call(name: &str, args: Value) -> Value {
    if name == "launch_browser" {
        return match launch_browser_if_needed() {
            Ok(val) => mcp_ok(val),
            Err(e) => mcp_err(e),
        };
    }

    let req = match name {
        "browser_status" => Ok(IpcRequest::Status),
        "list_tabs" => Ok(IpcRequest::ListTabs),
        "open_tab" => Ok(IpcRequest::OpenTab {
            url: args.get("url").and_then(|v| v.as_str()).map(String::from),
            group_id: args
                .get("group_id")
                .and_then(|v| v.as_str())
                .map(String::from),
            activate: args.get("activate").and_then(|v| v.as_bool()),
        }),
        "close_tab" => req_str(&args, "tab_id").map(|tab_id| IpcRequest::CloseTab { tab_id }),
        "activate_tab" => req_str(&args, "tab_id").map(|tab_id| IpcRequest::ActivateTab { tab_id }),
        "navigate" => req_str(&args, "input").map(|input| IpcRequest::Navigate {
            input,
            tab_id: args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(String::from),
        }),
        "hibernate_tab" => {
            req_str(&args, "tab_id").map(|tab_id| IpcRequest::HibernateTab { tab_id })
        }
        "hibernate_inactive" => Ok(IpcRequest::HibernateInactive),
        "wake_tab" => req_str(&args, "tab_id").map(|tab_id| IpcRequest::WakeTab { tab_id }),
        "list_tab_groups" => Ok(IpcRequest::ListTabGroups),
        "create_tab_group" => {
            req_str(&args, "name").map(|name| IpcRequest::CreateTabGroup { name })
        }
        "assign_tab_group" => req_str(&args, "tab_id").map(|tab_id| IpcRequest::AssignTabGroup {
            tab_id,
            group_id: args
                .get("group_id")
                .and_then(|v| v.as_str())
                .map(String::from),
        }),
        "toggle_tab_group" => {
            req_str(&args, "group_id").map(|group_id| IpcRequest::ToggleTabGroup { group_id })
        }
        "update_tab_group" => req_str(&args, "group_id").map(|group_id| {
            let opt = |k: &str| args.get(k).and_then(|v| v.as_str()).map(String::from);
            IpcRequest::UpdateTabGroup {
                group_id,
                name: opt("name"),
                color: opt("color"),
                icon: opt("icon"),
            }
        }),
        "command_bar" => Ok(IpcRequest::CommandBar {
            query: args.get("query").and_then(|v| v.as_str()).map(String::from),
            close: args.get("close").and_then(|v| v.as_bool()),
        }),
        "run_command" => req_str(&args, "command").map(|command| IpcRequest::RunCommand { command }),
        "tab_switcher" => req_str(&args, "action").map(|action| IpcRequest::TabSwitcher { action }),
        "open_group_editor" => {
            req_str(&args, "group_id").map(|group_id| IpcRequest::OpenGroupEditor { group_id })
        }
        "delete_tab_group" => {
            req_str(&args, "group_id").map(|group_id| IpcRequest::DeleteTabGroup { group_id })
        }
        "search_history" => Ok(IpcRequest::SearchHistory {
            query: args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            limit: args
                .get("limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize),
        }),
        "clear_history" => Ok(IpcRequest::ClearHistory),
        "get_page_content" => Ok(IpcRequest::GetPageContent {
            tab_id: args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(String::from),
        }),
        "eval_js" => req_str(&args, "script").map(|script| IpcRequest::EvalJs {
            script,
            tab_id: args
                .get("tab_id")
                .and_then(|v| v.as_str())
                .map(String::from),
        }),
        "list_focus_mods" => Ok(IpcRequest::ListFocusMods),
        "set_focus_mod" => {
            let target = req_str(&args, "target");
            let enabled = args
                .get("enabled")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| "Missing boolean `enabled`".to_string());
            target.and_then(|t| enabled.map(|e| IpcRequest::SetFocusMod { target: t, enabled: e }))
        }
        "add_custom_focus_mod" => {
            let name = req_str(&args, "name");
            let host_pattern = req_str(&args, "host_pattern");
            let css = req_str(&args, "css");
            match (name, host_pattern, css) {
                (Ok(name), Ok(host_pattern), Ok(css)) => Ok(IpcRequest::AddCustomFocusMod {
                    mod_def: CustomFocusMod {
                        id: args
                            .get("id")
                            .and_then(|v| v.as_str())
                            .map(String::from)
                            .unwrap_or_else(|| format!("mcp_{}", name.to_ascii_lowercase().replace(' ', "_"))),
                        name,
                        host_pattern,
                        enabled: args.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true),
                        css,
                        js: args
                            .get("js")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string(),
                    },
                }),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
            }
        }
        "get_config" => Ok(IpcRequest::GetConfig),
        "update_config" => Ok(IpcRequest::UpdateConfig {
            patch: args.get("patch").cloned().unwrap_or(args),
        }),
        "list_ai_clis" => Ok(IpcRequest::ListAiClis),
        "ask_ai" => req_str(&args, "prompt").map(|prompt| IpcRequest::AskAi {
            prompt,
            cli_id: args
                .get("cli_id")
                .and_then(|v| v.as_str())
                .map(String::from),
            include_page_context: args.get("include_page_context").and_then(|v| v.as_bool()),
        }),
        "toggle_ai_drawer" => Ok(IpcRequest::ToggleAiDrawer {
            open: args.get("open").and_then(|v| v.as_bool()),
        }),
        "open_settings" => Ok(IpcRequest::OpenSettings {
            open: args.get("open").and_then(|v| v.as_bool()),
        }),
        "list_popups" => Ok(IpcRequest::ListPopups),
        "close_popup" => {
            req_str(&args, "popup_id").map(|popup_id| IpcRequest::ClosePopup { popup_id })
        }
        "capture_screenshot" => {
            req_str(&args, "output_path").map(|output_path| IpcRequest::CaptureScreenshot {
                output_path,
            })
        }
        other => Err(format!("Unknown tool: {}", other)),
    };

    match req {
        Ok(ipc_req) => match send_ipc(ipc_req) {
            Ok(resp) if resp.ok => mcp_ok(resp.data.unwrap_or(json!({ "ok": true }))),
            Ok(resp) => mcp_err(resp.error.unwrap_or_else(|| "Unknown browser error".into())),
            Err(e) => mcp_err(e),
        },
        Err(e) => mcp_err(e),
    }
}

fn req_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(String::from)
        .ok_or_else(|| format!("Missing required string argument `{}`", key))
}

fn mcp_ok(val: Value) -> Value {
    let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn mcp_err(msg: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": msg }],
        "isError": true
    })
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "launch_browser",
            "description": "Launch Velox Browser on macOS if it is not already running and wait until its IPC socket is ready.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "browser_status",
            "description": "Get Velox Browser status including live RAM telemetry (MB), active vs hibernated tabs, private search engine, Focus Mods state, open OAuth popups, and discovered local macOS AI CLIs.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "list_tabs",
            "description": "List all open and hibernated tabs with URL, title, group, HTTPS state, and active Focus Mods.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "open_tab",
            "description": "Open a new tab with an optional URL or private search query, optional tab group ID, and optional activate flag.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "group_id": { "type": "string" },
                    "activate": { "type": "boolean" }
                }
            }
        },
        {
            "name": "close_tab",
            "description": "Close a tab by ID.",
            "inputSchema": {
                "type": "object",
                "required": ["tab_id"],
                "properties": { "tab_id": { "type": "string" } }
            }
        },
        {
            "name": "activate_tab",
            "description": "Activate a tab by ID (automatically wakes it if hibernated).",
            "inputSchema": {
                "type": "object",
                "required": ["tab_id"],
                "properties": { "tab_id": { "type": "string" } }
            }
        },
        {
            "name": "navigate",
            "description": "Navigate the active (or specified) tab to a URL (auto-upgraded to HTTPS) or search query using the configured private search engine.",
            "inputSchema": {
                "type": "object",
                "required": ["input"],
                "properties": {
                    "input": { "type": "string" },
                    "tab_id": { "type": "string" }
                }
            }
        },
        {
            "name": "hibernate_tab",
            "description": "Hibernate an inactive tab to release its WebKit WebView and reclaim RAM.",
            "inputSchema": {
                "type": "object",
                "required": ["tab_id"],
                "properties": { "tab_id": { "type": "string" } }
            }
        },
        {
            "name": "hibernate_inactive",
            "description": "Hibernate all inactive tabs immediately and return updated memory stats.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "wake_tab",
            "description": "Wake a hibernated tab by ID.",
            "inputSchema": {
                "type": "object",
                "required": ["tab_id"],
                "properties": { "tab_id": { "type": "string" } }
            }
        },
        {
            "name": "list_tab_groups",
            "description": "List all persisted tab groups.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "create_tab_group",
            "description": "Create a new tab group in the top bar.",
            "inputSchema": {
                "type": "object",
                "required": ["name"],
                "properties": { "name": { "type": "string" } }
            }
        },
        {
            "name": "assign_tab_group",
            "description": "Assign a tab to a tab group (or null to ungroup).",
            "inputSchema": {
                "type": "object",
                "required": ["tab_id"],
                "properties": {
                    "tab_id": { "type": "string" },
                    "group_id": { "type": ["string", "null"] }
                }
            }
        },
        {
            "name": "toggle_tab_group",
            "description": "Collapse or expand a tab group in the top bar.",
            "inputSchema": {
                "type": "object",
                "required": ["group_id"],
                "properties": { "group_id": { "type": "string" } }
            }
        },
        {
            "name": "update_tab_group",
            "description": "Rename a tab group, set its color (hex like #3B82F6) and/or its Lucide icon name (e.g. 'briefcase', 'code', 'music').",
            "inputSchema": {
                "type": "object",
                "required": ["group_id"],
                "properties": {
                    "group_id": { "type": "string" },
                    "name": { "type": "string" },
                    "color": { "type": "string" },
                    "icon": { "type": "string" }
                }
            }
        },
        {
            "name": "command_bar",
            "description": "Open the floating search/address bar (optionally pre-typed with `query` to show suggestions), or close it with close=true.",
            "inputSchema": {
                "type": "object",
                "properties": { "query": { "type": "string" }, "close": { "type": "boolean" } }
            }
        },
        {
            "name": "run_command",
            "description": "Run a browser feature: reader, pip, zen, find:<text>, split, unsplit, pin, reopen, print, space:<name>, space-id:<id>, mute, peek:<url>, download:<url>. Returns browser state after the command.",
            "inputSchema": {
                "type": "object",
                "required": ["command"],
                "properties": { "command": { "type": "string" } }
            }
        },
        {
            "name": "tab_switcher",
            "description": "Drive the Ctrl+Tab tab switcher overlay (cards in tab-bar order): 'next' / 'prev' opens or moves the selection, 'commit' switches to the selected tab, 'cancel' closes it.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": { "action": { "type": "string", "enum": ["next", "prev", "commit", "cancel"] } }
            }
        },
        {
            "name": "open_group_editor",
            "description": "Open the group customization popover (name, color swatches, Lucide icon picker) for visual validation.",
            "inputSchema": {
                "type": "object",
                "required": ["group_id"],
                "properties": { "group_id": { "type": "string" } }
            }
        },
        {
            "name": "delete_tab_group",
            "description": "Delete a tab group; its tabs stay open, ungrouped.",
            "inputSchema": {
                "type": "object",
                "required": ["group_id"],
                "properties": { "group_id": { "type": "string" } }
            }
        },
        {
            "name": "search_history",
            "description": "Search persisted SQLite browser history by URL or title.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer" }
                }
            }
        },
        {
            "name": "get_page_content",
            "description": "Extract the current tab's URL, title, readable body text, and selection.",
            "inputSchema": {
                "type": "object",
                "properties": { "tab_id": { "type": "string" } }
            }
        },
        {
            "name": "eval_js",
            "description": "Evaluate JavaScript in the active (or specified) tab and return its JSON-serialized result.",
            "inputSchema": {
                "type": "object",
                "required": ["script"],
                "properties": {
                    "script": { "type": "string" },
                    "tab_id": { "type": "string" }
                }
            }
        },
        {
            "name": "list_focus_mods",
            "description": "Inspect master, YouTube, X, and custom Focus Mods configuration.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "set_focus_mod",
            "description": "Enable or disable a Focus Mod live (`master`, `youtube`, `x`, or custom mod ID).",
            "inputSchema": {
                "type": "object",
                "required": ["target", "enabled"],
                "properties": {
                    "target": { "type": "string" },
                    "enabled": { "type": "boolean" }
                }
            }
        },
        {
            "name": "add_custom_focus_mod",
            "description": "Add and immediately apply a custom Focus Mod for any host pattern (e.g. `reddit.com`).",
            "inputSchema": {
                "type": "object",
                "required": ["name", "host_pattern", "css"],
                "properties": {
                    "id": { "type": "string" },
                    "name": { "type": "string" },
                    "host_pattern": { "type": "string" },
                    "css": { "type": "string" },
                    "js": { "type": "string" },
                    "enabled": { "type": "boolean" }
                }
            }
        },
        {
            "name": "get_config",
            "description": "Read the full Velox customization configuration.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "update_config",
            "description": "Deep-merge a partial JSON patch into Velox configuration and apply it live (theme, accent_hex, top_bar_density, liquid_glass, search_engine, auto_hibernate_secs, etc.).",
            "inputSchema": {
                "type": "object",
                "required": ["patch"],
                "properties": { "patch": { "type": "object" } }
            }
        },
        {
            "name": "list_ai_clis",
            "description": "Discover all supported AI CLIs installed on this Mac (claude, codex, opencode, agy, gemini, ollama, llm).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ask_ai",
            "description": "Run a local macOS AI CLI with optional current browser page context.",
            "inputSchema": {
                "type": "object",
                "required": ["prompt"],
                "properties": {
                    "prompt": { "type": "string" },
                    "cli_id": { "type": "string" },
                    "include_page_context": { "type": "boolean" }
                }
            }
        },
        {
            "name": "toggle_ai_drawer",
            "description": "Open, close, or toggle the native slide-over AI CLI drawer in the browser window.",
            "inputSchema": {
                "type": "object",
                "properties": { "open": { "type": "boolean" } }
            }
        },
        {
            "name": "open_settings",
            "description": "Open or close Velox's Deep Customization & History window.",
            "inputSchema": {
                "type": "object",
                "properties": { "open": { "type": "boolean" } }
            }
        },
        {
            "name": "list_popups",
            "description": "List currently open OAuth/child popup windows with their URLs and HTTPS status.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "close_popup",
            "description": "Close an open OAuth popup window by ID.",
            "inputSchema": {
                "type": "object",
                "required": ["popup_id"],
                "properties": { "popup_id": { "type": "string" } }
            }
        },
        {
            "name": "capture_screenshot",
            "description": "Capture a PNG screenshot of the live Velox Browser macOS window to the specified file path.",
            "inputSchema": {
                "type": "object",
                "required": ["output_path"],
                "properties": { "output_path": { "type": "string" } }
            }
        }
    ])
}
