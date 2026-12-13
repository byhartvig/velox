use crate::ai_cli::{AiCliResponse, DiscoveredAiCli};
use crate::config::{CustomFocusMod, VeloxConfig};
use crate::memory::MemoryStats;
use crate::storage::{HistoryEntry, TabGroupRecord};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabSummary {
    pub id: String,
    pub group_id: Option<String>,
    pub url: String,
    pub title: String,
    pub is_active: bool,
    pub is_hibernated: bool,
    pub is_https: bool,
    pub active_focus_mods: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopupSummary {
    pub id: String,
    pub url: String,
    pub title: String,
    pub is_https: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserStatus {
    pub app_name: String,
    pub version: String,
    pub pid: u32,
    pub search_engine: String,
    pub https_only_mode: bool,
    pub theme: String,
    pub accent_hex: String,
    pub focus_mods_master_enabled: bool,
    pub memory: MemoryStats,
    pub active_tab_id: Option<String>,
    pub tab_groups_count: usize,
    pub history_count: usize,
    pub open_popups_count: usize,
    pub discovered_ai_clis: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    Status,
    ListTabs,
    OpenTab {
        url: Option<String>,
        group_id: Option<String>,
        activate: Option<bool>,
    },
    CloseTab {
        tab_id: String,
    },
    ActivateTab {
        tab_id: String,
    },
    Navigate {
        input: String,
        tab_id: Option<String>,
    },
    HibernateTab {
        tab_id: String,
    },
    HibernateInactive,
    WakeTab {
        tab_id: String,
    },
    ListTabGroups,
    CreateTabGroup {
        name: String,
    },
    AssignTabGroup {
        tab_id: String,
        group_id: Option<String>,
    },
    ToggleTabGroup {
        group_id: String,
    },
    /// Rename / recolor / change the Lucide icon of a tab group.
    UpdateTabGroup {
        group_id: String,
        name: Option<String>,
        color: Option<String>,
        icon: Option<String>,
    },
    /// Open the floating search bar (optionally pre-typed) or close it.
    CommandBar {
        query: Option<String>,
        close: Option<bool>,
    },
    /// Run a browser command: reader, pip, zen, find:<text>, split, unsplit, pin, reopen,
    /// print, space:<name>, space-id:<id>, mute, peek:<url>, download:<url>, permission-test
    RunCommand {
        command: String,
    },
    /// Drive the Ctrl+Tab switcher: "next", "prev", "commit" or "cancel".
    TabSwitcher {
        action: String,
    },
    /// Open the native group editor popover (name, color, Lucide icon).
    OpenGroupEditor {
        group_id: String,
    },
    /// Delete a group (its tabs stay open, ungrouped).
    DeleteTabGroup {
        group_id: String,
    },
    SearchHistory {
        query: String,
        limit: Option<usize>,
    },
    ClearHistory,
    GetPageContent {
        tab_id: Option<String>,
    },
    EvalJs {
        script: String,
        tab_id: Option<String>,
    },
    ListFocusMods,
    SetFocusMod {
        target: String,
        enabled: bool,
    },
    AddCustomFocusMod {
        mod_def: CustomFocusMod,
    },
    GetConfig,
    UpdateConfig {
        patch: serde_json::Value,
    },
    ListAiClis,
    AskAi {
        prompt: String,
        cli_id: Option<String>,
        include_page_context: Option<bool>,
    },
    ToggleAiDrawer {
        open: Option<bool>,
    },
    OpenSettings {
        open: Option<bool>,
    },
    ListPopups,
    ClosePopup {
        popup_id: String,
    },
    CaptureScreenshot {
        output_path: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl IpcResponse {
    pub fn success<T: Serialize>(value: T) -> Self {
        match serde_json::to_value(value) {
            Ok(v) => Self {
                ok: true,
                error: None,
                data: Some(v),
            },
            Err(e) => Self::err(e.to_string()),
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
            data: None,
        }
    }
}

// Re-export helpers for typed MCP callers
pub type StatusPayload = BrowserStatus;
pub type TabsPayload = Vec<TabSummary>;
pub type GroupsPayload = Vec<TabGroupRecord>;
pub type HistoryPayload = Vec<HistoryEntry>;
pub type AiClisPayload = Vec<DiscoveredAiCli>;
pub type AiResponsePayload = AiCliResponse;
pub type ConfigPayload = VeloxConfig;
pub type PopupsPayload = Vec<PopupSummary>;

pub const MAX_AGENT_REQUEST_BYTES: usize = 96 * 1024;
pub const MAX_AGENT_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_AGENT_TEXT_BYTES: usize = 256 * 1024;
pub const AGENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(12);

pub fn agent_socket_path() -> std::path::PathBuf {
    crate::data_dir().join("agent.sock")
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRequest {
    pub session: String,
    pub agent: String,
    pub thread: Option<String>,
    pub command: AgentCommand,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentCommand {
    ListTabs,
    OpenTab {
        url: String,
        workspace_id: Option<String>,
        activate: Option<bool>,
        thread: Option<String>,
    },
    Context,
    Tab {
        tab_id: String,
        action: AgentAction,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentAction {
    CloseTab,
    ActivateTab,
    ReleaseTab,
    Navigate {
        url: String,
    },
    Back,
    Forward,
    Reload,
    Wait {
        until: AgentWait,
        selector: Option<String>,
        timeout_ms: Option<u64>,
    },
    Read,
    Snapshot,
    Html {
        target: AgentTarget,
    },
    Find {
        selector: Option<String>,
        text: Option<String>,
    },
    Click {
        target: AgentTarget,
    },
    DoubleClick {
        target: AgentTarget,
    },
    Hover {
        target: AgentTarget,
    },
    Type {
        target: AgentTarget,
        text: String,
    },
    Press {
        key: String,
        modifiers: Option<Vec<AgentModifier>>,
    },
    Select {
        target: AgentTarget,
        value: String,
    },
    Scroll {
        target: Option<AgentTarget>,
        dx: Option<f64>,
        dy: Option<f64>,
    },
    Drag {
        from: AgentTarget,
        to: AgentTarget,
    },
    Screenshot,
    Evaluate {
        script: String,
        mode: Option<AgentEvalMode>,
    },
    Console,
    Network,
    Cookies,
    Storage,
    Upload {
        target: AgentTarget,
        path: String,
    },
    Downloads,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum AgentTarget {
    Ref {
        #[serde(rename = "ref")]
        reference: String,
    },
    Point {
        x: f64,
        y: f64,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentWait {
    Load,
    Selector,
    NetworkIdle,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentModifier {
    Shift,
    Control,
    Option,
    Command,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEvalMode {
    Expression,
    Body,
}

/// Truncate to whole milliseconds before giving a deadline to Darwin's socket
/// options. Near an exact second, rounding a fractional microsecond up can
/// otherwise produce an invalid timeval with 1,000,000 microseconds.
fn agent_socket_budget(deadline: std::time::Instant) -> std::io::Result<std::time::Duration> {
    let milliseconds = deadline
        .saturating_duration_since(std::time::Instant::now())
        .as_millis();
    if milliseconds == 0 {
        return Err(std::io::ErrorKind::TimedOut.into());
    }
    Ok(std::time::Duration::from_millis(milliseconds as u64))
}

pub fn read_agent_frame(
    stream: &std::os::unix::net::UnixStream,
    limit: usize,
    timeout: std::time::Duration,
) -> std::io::Result<Option<Vec<u8>>> {
    struct Reader<'a> {
        stream: &'a std::os::unix::net::UnixStream,
        deadline: std::time::Instant,
    }
    impl std::io::Read for Reader<'_> {
        fn read(&mut self, data: &mut [u8]) -> std::io::Result<usize> {
            self.stream
                .set_read_timeout(Some(agent_socket_budget(self.deadline)?))?;
            self.stream.read(data)
        }
    }
    crate::review::read_frame(
        &mut std::io::BufReader::new(Reader {
            stream,
            deadline: std::time::Instant::now() + timeout,
        }),
        limit,
    )
}

pub fn write_agent_frame(
    mut stream: &std::os::unix::net::UnixStream,
    data: &[u8],
    timeout: std::time::Duration,
) -> std::io::Result<()> {
    use std::io::{ErrorKind, Write};

    let deadline = std::time::Instant::now() + timeout;
    for mut pending in [data, b"\n"] {
        while !pending.is_empty() {
            stream.set_write_timeout(Some(agent_socket_budget(deadline)?))?;
            match stream.write(pending) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(sent) => pending = &pending[sent..],
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}
