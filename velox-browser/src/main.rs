#![recursion_limit = "512"]
mod ai_drawer;
mod anim;
mod app;
mod dock;
mod media;
mod mini_player;
mod passwords;
mod page_comments;
mod downloads;
mod overlays;
mod changes;
mod command_bar;
mod group_editor;
mod history_panel;
mod icons;
mod inspector;
mod ipc_server;
mod review_diagnostics;
mod review_ipc;
mod review_preview;
mod review_react;
mod review_redaction;
mod review_t3_draft;
mod settings;
mod settings_page;
mod fetcher;
mod t3_panel;
mod t3_live;
mod t3_menu;
mod tab_chip;
mod tab_switcher;
mod theme;
mod webview;

fn main() {
    app::run_browser();
}
