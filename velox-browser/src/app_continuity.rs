#[derive(Default)]
struct Continuity {
    provider_pending: bool,
    windows: HashMap<String, PageWindow>,
    widgets: Option<Vec<String>>,
    previous: Option<String>,
    chat: Option<SideKind>,
    layouts: HashMap<String, WorkspaceLayout>,
    scroll: HashMap<String, (String, f64)>,
    pending: HashSet<String>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct WorkspaceLayout {
    #[serde(default)]
    pin: Option<i64>,
    focus: Option<String>,
    pair: Option<(String, String)>,
    ratio: f64,
}

impl WorkspaceLayout {
    fn validate(&mut self, valid: impl Fn(&str) -> bool) {
        self.focus = self.focus.take().filter(|id| valid(id));
        self.pair = self
            .pair
            .take()
            .filter(|(l, r)| l != r && valid(l) && valid(r));
        self.ratio = if self.ratio.is_finite() {
            self.ratio.clamp(0.0, 1.0)
        } else {
            0.5
        };
    }
}

fn load_layouts() -> HashMap<String, WorkspaceLayout> {
    std::fs::read(velox_core::data_dir().join("layouts.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

impl BrowserController {
    fn open_related_tab(&mut self, source: &str, url: &str, activate: bool) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == source) else {
            return;
        };
        let space = tab.space_id.clone();
        let group = tab.group_id.clone();
        let id = self.allocate_tab(url.to_owned(), group, space.clone());
        self.agent.inherit_store(source, &id);
        if self.continuity.windows.contains_key(source) {
            self.detach_page(&id);
            self.group_page(source, &id);
            if let Some(page) = self
                .continuity
                .windows
                .get(if activate { id.as_str() } else { source })
            {
                page.window.makeKeyAndOrderFront(None);
            }
        } else if activate && self.config.current_space == space {
            self.activate_tab(&id);
        } else {
            self.rebuild_tab_strip();
        }
        self.persist_session();
    }

    fn current_layout(&self) -> WorkspaceLayout {
        WorkspaceLayout {
            pin: match self.continuity.chat {
                Some(SideKind::T3(id)) => Some(id),
                Some(_) => None,
                None => self
                    .continuity
                    .layouts
                    .get(&self.config.current_space)
                    .and_then(|l| l.pin),
            },
            focus: self.active_tab_id.clone(),
            pair: self.split_pair.clone(),
            ratio: self.split_ratio,
        }
    }

    fn remember_layout(&mut self) {
        self.continuity
            .layouts
            .insert(self.config.current_space.clone(), self.current_layout());
    }

    fn save_layouts(&self, tabs: &[PersistedTab]) {
        let mut layouts = self.continuity.layouts.clone();
        layouts.insert(self.config.current_space.clone(), self.current_layout());
        layouts.retain(|space, layout| {
            layout.validate(|id| tabs.iter().any(|t| t.space_id == *space && t.id == id));
            space != "private" && (layout.focus.is_some() || layout.pair.is_some())
        });
        let path = velox_core::data_dir().join("layouts.json");
        if let Ok(bytes) = serde_json::to_vec(&layouts) {
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(tmp, path);
            }
        }
    }

    fn restore_layout(&mut self) -> Option<String> {
        let space = &self.config.current_space;
        let mut layout = self.continuity.layouts.get(space)?.clone();
        layout.validate(|id| self.tabs.iter().any(|t| t.id == id && t.space_id == *space));
        self.split_pair = layout.pair;
        self.split_ratio = layout.ratio;
        layout.focus
    }

    fn sample_scroll(&self) {
        for id in self
            .active_tab_id
            .iter()
            .chain(self.split_tab_id.iter())
            .chain(
                self.continuity
                    .windows
                    .iter()
                    .filter(|(_, p)| p.window.isVisible())
                    .map(|(id, _)| id),
            )
        {
            if self.agent.isolated(id)
                || self.continuity.pending.contains(id)
                || self.dev_preview.tabs.contains_key(id)
            {
                continue;
            }
            let Some(t) = self
                .tabs
                .iter()
                .find(|t| t.id == *id && t.space_id != "private")
            else {
                continue;
            };
            let Some(view) = &t.web_view else { continue };
            if unsafe { view.isLoading() } {
                continue;
            }
            let (id, url, generation) = (id.clone(), t.url.clone(), t.document_generation());
            webview::eval_js_string(view, "window.scrollY", move |result| {
                let Some(y) = result
                    .ok()
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|y| y.is_finite() && *y >= 0.)
                else {
                    return;
                };
                with_controller(|c| {
                    if c.tabs.iter().any(|t| {
                        t.id == id && t.url == url && t.document_generation() == generation
                    }) && !c
                        .continuity
                        .scroll
                        .get(&id)
                        .is_some_and(|(u, old)| u == &url && *old == y)
                    {
                        c.storage.update_scroll(&id, &url, y);
                        c.continuity.scroll.insert(id.clone(), (url.clone(), y));
                    }
                });
            });
        }
    }

    fn restore_scroll(&mut self, id: &str) {
        if !self.continuity.pending.remove(id) {
            return;
        }
        let Some((url, y)) = self.continuity.scroll.get(id) else {
            return;
        };
        if let Some(view) = self
            .tabs
            .iter()
            .find(|t| t.id == id && t.url == *url)
            .and_then(|t| t.web_view.as_ref())
        {
            webview::run_js_void(
                view,
                &format!("requestAnimationFrame(()=>window.scrollTo(0,{y}))"),
            );
        }
    }

    fn last_pinned_chat(&self) -> Option<velox_core::storage::T3Pin> {
        let saved = self.current_layout().pin;
        let pins = self.t3_pins();
        pins.iter()
            .find(|p| Some(p.id) == saved)
            .cloned()
            .or_else(|| pins.into_iter().next())
    }

    fn return_chat(&mut self) {
        if self.config.current_space == "private" {
            return;
        }
        if let Some(kind) = self.continuity.chat {
            if !self.side_open || self.side_kind != kind {
                self.set_side_panel(Some(kind));
            }
            self.focus_side_panel();
            self.mark_displayed_agent_read();
        } else if let Some(pin) = self.last_pinned_chat() {
            self.open_t3_pin(pin.id);
        } else {
            self.open_agents();
        }
    }
}

#[cfg(test)]
mod continuity_tests {
    use super::*;
    #[test]
    fn layout_restores_focus_and_drops_orphan_pairs() {
        let mut layout = WorkspaceLayout {
            pin: None,
            focus: Some("r".into()),
            pair: Some(("l".into(), "r".into())),
            ratio: 0.73,
        };
        layout.validate(|_| true);
        assert_eq!(layout.ratio, 0.73);
        assert!(layout.pair.is_some());
        layout.validate(|id| id == "r");
        assert!(layout.pair.is_none());
        assert_eq!(layout.focus.as_deref(), Some("r"));
        layout.validate(|_| false);
        assert!(layout.focus.is_none());
    }
}

fn library_url(s: &str) -> bool {
    s.len() <= 4096
        && url::Url::parse(s).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.username().is_empty()
                && u.password().is_none()
        })
}

fn bookmark_html(
    entries: Vec<(String, String)>,
    folders: &std::collections::BTreeMap<String, String>,
) -> String {
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }
    let mut html = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<meta charset=\"utf-8\"><title>Velox favorites</title><h1>Favorites</h1><dl><p>\n",
    );
    for (url, title) in entries.into_iter().filter(|(u, _)| library_url(u)) {
        html.push_str(&format!(
            "<dt><a data-folder=\"{}\" href=\"{}\">{}</a>\n",
            esc(folders.get(&url).map(String::as_str).unwrap_or_default()),
            esc(&url),
            esc(&title)
        ));
    }
    html.push_str("</dl><p>");
    html
}

impl BrowserController {
    fn export_favorites(&mut self) {
        let html = bookmark_html(
            self.storage.list_favorites(),
            &self.storage.favorite_folders(),
        );
        let name = format!("Velox favorites {}.html", uuid::Uuid::new_v4().simple());
        let path = crate::downloads::downloads_dir().join(&name);
        use std::io::Write;
        if std::fs::File::create_new(path)
            .and_then(|mut file| file.write_all(html.as_bytes()))
            .is_ok()
        {
            self.show_toast("Favorites exported to Downloads");
        } else {
            self.show_toast("Could not export favorites");
        }
    }
}

fn site_matches(host: &str, record: &str) -> bool {
    !record.is_empty()
        && (host == record
            || host.ends_with(&format!(".{record}"))
            || record.ends_with(&format!(".{host}")))
}

#[cfg(test)]
mod library_tests {
    use super::*;
    #[test]
    fn exported_links_are_escaped_and_filter_credentials() {
        let html = bookmark_html(
            vec![
                ("https://example.org/a?x=1&y=2".into(), "<script>".into()),
                ("javascript:bad()".into(), "bad".into()),
                ("https://u:pass@example.org/".into(), "secret".into()),
            ],
            &Default::default(),
        );
        assert!(html.contains("&lt;script&gt;") && html.contains("1&amp;y"));
        assert!(!html.contains("bad") && !html.contains("secret"));
    }
    #[test]
    fn clearing_site_data_requires_domain_boundary() {
        assert!(site_matches("www.example.com", "example.com"));
        assert!(!site_matches("notexample.com", "example.com"));
        assert!(!site_matches("example.com", "notexample.com"));
    }
}

impl BrowserController {
    fn save_page_sheet(&mut self) {
        let Some(tab) = self.active_tab_idx().map(|i| &self.tabs[i]) else {
            return;
        };
        if tab.space_id == "private" || self.agent.isolated(&tab.id) || !library_url(&tab.url) {
            self.show_toast("Open a regular web page to save it");
            return;
        }
        let (id, url, title) = (tab.id.clone(), tab.url.clone(), tab.title.clone());
        let pref = velox_core::data_dir().join("save-destination");
        let favorite = std::fs::read_to_string(&pref).ok().as_deref() == Some("favorite");
        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str("Save page"));
        alert.setInformativeText(&NSString::from_str(&format!(
            "{}\nRead later saves the page and closes this tab.",
            host_of(&url)
        )));
        for label in if favorite {
            ["Favorites", "Read later", "Cancel"]
        } else {
            ["Read later", "Favorites", "Cancel"]
        } {
            alert.addButtonWithTitle(&NSString::from_str(label));
        }
        let completion =
            block2::RcBlock::new(move |response: objc2_app_kit::NSModalResponse| {
                let first = response == objc2_app_kit::NSAlertFirstButtonReturn;
                if !first && response != objc2_app_kit::NSAlertSecondButtonReturn {
                    return;
                }
                with_controller(|c| {
                    if !c.tabs.iter().any(|t| {
                        t.id == id && t.url == url && c.active_tab_id.as_ref() == Some(&id)
                    }) {
                        return;
                    }
                    if favorite == first {
                        if c.storage.add_favorite(&url, &title).is_ok() {
                            let _ = std::fs::write(&pref, "favorite");
                            c.push_page_states();
                            c.show_toast("Saved to Favorites");
                        } else {
                            c.show_toast("Could not save this favorite");
                        }
                    } else {
                        let _ = std::fs::write(&pref, "later");
                        c.save_read_later();
                    }
                });
            });
        alert.beginSheetModalForWindow_completionHandler(&self.window, Some(&completion));
    }
}
