use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use velox_core::config::CustomFocusMod;
use velox_core::ipc::{IpcRequest, IpcResponse};
use velox_core::workspace::{TaskOutcome, WorkspaceRequest};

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
    let mut client = String::new();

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
            "initialize" => {
                client = params["clientInfo"]["name"].as_str().unwrap_or("").chars().take(64).collect();
                json!({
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
                    },
                    "instructions": format!(
                        "Velox is the person's browser, organized into workspaces (one per project). {} \
                         Workspace tools default to {}.",
                        velox_core::workspace::AGENT_GUIDE,
                        default_workspace().map(|w| format!("workspace {w}")).unwrap_or_else(|| "the workspace open in the browser".into())
                    )
                }
            })
            }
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
                let call_result = handle_tool_call(name, args, &client);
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
    // Next to us in target/ ("velox-browser") or inside Velox.app ("Velox")
    let browser_bin: PathBuf = self_exe
        .parent()
        .and_then(|p| ["velox-browser", "Velox"].iter().map(|n| p.join(n)).find(|p| p.is_file()))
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

/// The workspace an agent started from Velox belongs to (`VELOX_WORKSPACE`).
fn default_workspace() -> Option<String> {
    std::env::var(velox_core::workspace::WORKSPACE_ENV).ok().filter(|w| !w.trim().is_empty())
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(String::from)
}

fn workspace_arg(args: &Value) -> Option<String> {
    opt_str(args, "workspace").filter(|w| !w.trim().is_empty()).or_else(default_workspace)
}

fn workspace_request(name: &str, args: &Value, client: &str) -> Option<Result<WorkspaceRequest, String>> {
    let agent = || opt_str(args, "agent").or_else(|| (!client.is_empty()).then(|| client.to_string()));
    Some(match name {
        "list_workspaces" => Ok(WorkspaceRequest::List),
        "workspace_context" => Ok(WorkspaceRequest::Context { workspace: workspace_arg(args) }),
        "create_workspace" => req_str(args, "name").map(|name| WorkspaceRequest::Create {
            name,
            repo: opt_str(args, "repo"),
            dev_url: opt_str(args, "dev_url"),
            notes: opt_str(args, "notes"),
        }),
        "update_workspace" => {
            let add_link = match args.get("add_link") {
                None | Some(Value::Null) => Ok(None),
                Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|_| "`add_link` must be {name, url}.".to_string()),
            };
            add_link.map(|add_link| WorkspaceRequest::Update {
                workspace: workspace_arg(args),
                name: opt_str(args, "name"),
                notes: opt_str(args, "notes"),
                repo: opt_str(args, "repo"),
                dev_url: opt_str(args, "dev_url"),
                add_link,
                remove_link: opt_str(args, "remove_link"),
            })
        }
        "switch_workspace" => req_str(args, "workspace").map(|workspace| WorkspaceRequest::Switch { workspace }),
        "task_list" => Ok(WorkspaceRequest::TaskList { workspace: workspace_arg(args), status: opt_str(args, "status") }),
        "task_create" => req_str(args, "title").map(|title| WorkspaceRequest::TaskCreate {
            workspace: workspace_arg(args),
            title,
            note: opt_str(args, "note"),
            url: opt_str(args, "url"),
            context: opt_str(args, "context"),
        }),
        "task_claim" => Ok(WorkspaceRequest::TaskClaim {
            workspace: workspace_arg(args),
            id: args.get("id").and_then(|v| v.as_i64()),
            agent: agent(),
        }),
        "task_report" => {
            let id = args.get("id").and_then(|v| v.as_i64()).ok_or_else(|| "Missing integer `id`.".to_string());
            let outcome = args
                .get("outcome")
                .cloned()
                .ok_or_else(|| "Missing `outcome` (done or blocked).".to_string())
                .and_then(|v| serde_json::from_value::<TaskOutcome>(v).map_err(|_| "`outcome` must be done or blocked.".to_string()));
            let summary = req_str(args, "summary");
            match (id, outcome, summary) {
                (Ok(id), Ok(outcome), Ok(summary)) => Ok(WorkspaceRequest::TaskReport { id, outcome, summary, agent: agent() }),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
            }
        }
        _ => return None,
    })
}

/// Through the browser when it runs; straight to the config and database when it doesn't,
/// so agents can read the inbox and report while the browser is closed.
fn run_workspace(request: WorkspaceRequest) -> Result<Value, String> {
    if std::os::unix::net::UnixStream::connect(velox_core::ipc_socket_path()).is_ok() {
        let resp = send_ipc(IpcRequest::Workspace { request })?;
        return if resp.ok { Ok(resp.data.unwrap_or(json!({}))) } else { Err(resp.error.unwrap_or_else(|| "Unknown browser error".into())) };
    }
    let path = velox_core::config_path();
    let mut cfg = velox_core::config::VeloxConfig::load_or_default(&path);
    let storage = velox_core::storage::BrowserStorage::open(&velox_core::db_path())?;
    let out = velox_core::workspace::handle(request, &mut cfg, &storage, None)?;
    if out.config_changed {
        cfg.save(&path)?;
    }
    Ok(out.data)
}

fn handle_tool_call(name: &str, args: Value, client: &str) -> Value {
    if let Some(request) = workspace_request(name, &args, client) {
        return match request.and_then(run_workspace) {
            Ok(val) => mcp_ok(val),
            Err(e) => mcp_err(e),
        };
    }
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
    let ws = json!({ "type": "string", "description": "Workspace id or name. Defaults to the agent's workspace, else the one open in the browser." });
    let mut tools = json!([
        {
            "name": "workspace_context",
            "description": "Start here. The workspace (project) you're working in: notes from the person, repo folder, dev server URL, pinned links, open tabs and the inbox of tasks handed to agents.",
            "inputSchema": { "type": "object", "properties": { "workspace": ws } }
        },
        {
            "name": "task_claim",
            "description": "Take the next open task from the workspace inbox (or a specific one by id). Returns the task with its page URL, the person's note and what the browser captured (selection, picked element, page excerpt), or task: null when the inbox is empty.",
            "inputSchema": { "type": "object", "properties": {
                "workspace": ws,
                "id": { "type": "integer" },
                "agent": { "type": "string", "description": "Your name as the person should see it" }
            } }
        },
        {
            "name": "task_report",
            "description": "Finish a task: outcome done (with what you changed) or blocked (with what you need from the person). The report shows in the browser right away.",
            "inputSchema": { "type": "object", "required": ["id", "outcome", "summary"], "properties": {
                "id": { "type": "integer" },
                "outcome": { "type": "string", "enum": ["done", "blocked"] },
                "summary": { "type": "string", "description": "Short plain text, at most 4000 characters" },
                "agent": { "type": "string" }
            } }
        },
        {
            "name": "task_list",
            "description": "List tasks in a workspace inbox, newest first. status: open, working, done, blocked, archived or all (default: everything but archived).",
            "inputSchema": { "type": "object", "properties": { "workspace": ws, "status": { "type": "string" } } }
        },
        {
            "name": "task_create",
            "description": "Add a task to a workspace inbox, e.g. a follow-up you found or work for another agent.",
            "inputSchema": { "type": "object", "required": ["title"], "properties": {
                "workspace": ws,
                "title": { "type": "string" },
                "note": { "type": "string" },
                "url": { "type": "string" },
                "context": { "type": "string" }
            } }
        },
        {
            "name": "list_workspaces",
            "description": "List the person's workspaces (projects) with repo, dev server and inbox counts.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "create_workspace",
            "description": "Create a workspace for a project: its own logins and tabs, notes for agents, repo folder and dev server.",
            "inputSchema": { "type": "object", "required": ["name"], "properties": {
                "name": { "type": "string" },
                "repo": { "type": "string", "description": "Absolute path or ~/…" },
                "dev_url": { "type": "string" },
                "notes": { "type": "string" }
            } }
        },
        {
            "name": "update_workspace",
            "description": "Change a workspace's name, notes for agents, repo folder or dev server, or add/remove a pinned link.",
            "inputSchema": { "type": "object", "properties": {
                "workspace": ws,
                "name": { "type": "string" },
                "notes": { "type": "string" },
                "repo": { "type": "string" },
                "dev_url": { "type": "string" },
                "add_link": { "type": "object", "properties": { "name": { "type": "string" }, "url": { "type": "string" } }, "required": ["url"] },
                "remove_link": { "type": "string", "description": "URL of the link to remove" }
            } }
        },
        {
            "name": "switch_workspace",
            "description": "Show a workspace in the browser. Only when the person asks: it changes what they see.",
            "inputSchema": { "type": "object", "required": ["workspace"], "properties": { "workspace": ws } }
        }
    ]);
    if let (Some(list), Value::Array(rest)) = (tools.as_array_mut(), browser_tool_definitions()) {
        list.extend(rest);
    }
    tools
}

fn browser_tool_definitions() -> Value {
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
