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
    /// Workspaces and their T3 targets (see `velox_core::workspace`).
    Workspace {
        request: crate::workspace::WorkspaceRequest,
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
