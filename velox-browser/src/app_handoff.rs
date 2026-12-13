// Preview browser evidence before staging an editable draft in T3.

use crate::workspaces::{Evidence, Mode as WorkspaceMode};

const HANDOFF_CAPTURE: &str = r#"
if (location.href !== expected) return null;
const form = 'input, textarea, select, [contenteditable]:not([contenteditable="false" i])';
const exclude = form + ', script, style, noscript, template, [hidden], [aria-hidden=true]';
const sensitive = new Set();
const fields = document.querySelectorAll(form);
if (fields.length > 2000) return null;
for (const node of fields) {
    for (const value of [node.value, node.getAttribute('value'), node.textContent]) {
        if (value && value.trim().length >= 3 && value.length < 8192) sensitive.add(value.trim());
    }
}
const scrub = (text) => {
    let output = String(text || '').slice(0, 10000);
    for (const value of sensitive) output = output.split(value).join('[redacted]');
    return output;
};
const rangeText = (root, range, max) => {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    let output = '';
    for (let i = 0, node = root.nodeType === Node.TEXT_NODE ? root : walker.nextNode();
        node && i < 10000 && output.length < max; i++, node = walker.nextNode()) {
        const parent = node.parentElement;
        if (!parent || parent.closest(exclude) || (range && !range.intersectsNode(node))) continue;
        if (!parent.checkVisibility({checkOpacity:true, checkVisibilityCSS:true})) continue;
        const start = range?.startContainer === node ? range.startOffset : 0;
        const end = range?.endContainer === node ? range.endOffset : node.length;
        const text = node.data.slice(start, end).replace(/\s+/g,' ').trim();
        if (text) output += (output ? ' ' : '') + text.slice(0, max - output.length);
    }
    return scrub(output);
};
let selection = '';
const selected = document.getSelection();
if (selected && !selected.isCollapsed && selected.rangeCount === 1) {
    const range = selected.getRangeAt(0);
    selection = rangeText(range.commonAncestorContainer, range, 1500);
}
const readable = document.querySelector('article, main, [role=main]') || document.body;
return JSON.stringify({
    title: scrub(document.title).slice(0, 300),
    selection,
    excerpt: readable ? rangeText(readable, null, 2200) : '',
    extra: [['viewport', window.innerWidth + ' × ' + window.innerHeight + ' CSS px · ' + window.devicePixelRatio + '×']].concat(JSON.parse(supplement)).map(([id, value]) => [id, scrub(value)]),
});
"#;

#[derive(Default, serde::Deserialize)]
struct CapturedEvidence {
    title: String,
    selection: String,
    excerpt: String,
    extra: Vec<(String, String)>,
}

struct BrowserHandoff {
    key: uuid::Uuid,
    workspace: String,
    source: InspectorSource,
    sections: Option<Vec<Evidence>>,
    crop: Option<String>,
}

struct HandoffDraft {
    crop: Option<String>,
    id: uuid::Uuid,
    url: url::Url,
    workspace: String,
    navigation: Option<Retained<objc2_web_kit::WKNavigation>>,
    destination: SideKind,
    text: String,
    expires_at: i64,
    bound: bool,
}

fn clean_handoff_url(raw: &str) -> Option<String> {
    let mut url = url::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

fn clean_handoff_text(raw: &str, max_bytes: usize) -> String {
    let raw = raw
        .chars()
        .filter(|c| {
            (!c.is_control() || matches!(c, '\n' | '\t'))
                && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect::<String>();
    if raw.lines().any(|line| line.contains("PRIVATE KEY-----")) {
        return "[redacted]".into();
    }
    let mut cleaned = String::new();
    let mut redact_next_value = false;
    for line in raw.lines() {
        let lower = line.to_ascii_lowercase();
        let sensitive = [
            "authorization",
            "bearer ",
            "cookie",
            "password",
            "credential",
            "secret",
            "token",
            "api_key",
            "apikey",
            "api-key",
            "access_key",
            "private_key",
            "sessionid",
            "session_id",
            "service_role",
            "service-role",
        ]
        .iter()
        .any(|key| lower.contains(key));
        if !cleaned.is_empty() {
            cleaned.push('\n');
        }
        let continuation = redact_next_value && !line.trim().is_empty();
        if sensitive || continuation {
            cleaned.push_str("[redacted]");
        } else {
            // Preserve spacing in CSS and diffs while cleaning any embedded URL.
            for word in line.split_inclusive(char::is_whitespace) {
                let start = word.find("https://").or_else(|| word.find("http://"));
                if let Some(start) = start {
                    cleaned.push_str(&word[..start]);
                    let tail = &word[start..];
                    let end = tail
                        .find(|c: char| {
                            c.is_whitespace() || matches!(c, '"' | '\'' | ')' | '>' | '`')
                        })
                        .unwrap_or(tail.len());
                    cleaned.push_str(
                        &clean_handoff_url(&tail[..end]).unwrap_or_else(|| "[redacted]".into()),
                    );
                    cleaned.push_str(&tail[end..]);
                } else if [
                    "://",
                    "sk-",
                    "ghp_",
                    "gho_",
                    "github_pat_",
                    "sb_secret_",
                    "eyJ",
                    "AKIA",
                    "xoxb-",
                    "xoxp-",
                ]
                .iter()
                .any(|pattern| word.contains(pattern))
                {
                    cleaned.push_str("[redacted]");
                } else {
                    cleaned.push_str(word);
                }
            }
        }
        if !line.trim().is_empty() {
            redact_next_value = sensitive && line.trim_end().ends_with([':', '=']);
        }
        if cleaned.len() >= max_bytes {
            break;
        }
    }
    let mut end = cleaned.len().min(max_bytes);
    while !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    cleaned[..end].trim().to_owned()
}

fn handoff_sections(source: &InspectorSource, captured: CapturedEvidence) -> Vec<Evidence> {
    let mut sections = Vec::new();
    let mut add = |id, label, content: &str, limit| {
        let text = clean_handoff_text(content, limit);
        if !text.is_empty() {
            sections.push(Evidence {
                id,
                label,
                text: format!("{label}\n{text}"),
            });
        }
    };
    add("selection", "Selection", &captured.selection, 1200);
    if let Some(url) = clean_handoff_url(&source.url) {
        add(
            "page",
            "Page title and link",
            &format!("{}\n{url}", captured.title),
            1000,
        );
    }
    add("excerpt", "Readable text excerpt", &captured.excerpt, 1900);
    for (id, label, limit) in [
        ("viewport", "Page viewport", 100),
        ("dom", "Selected DOM", 950),
        ("css", "Matched CSS", 1150),
        ("console", "Console errors", 1250),
        ("diff", "Diff", 1900),
    ] {
        if let Some((_, text)) = captured.extra.iter().find(|(kind, _)| kind == id) {
            add(id, label, text, limit);
        }
    }
    sections
}

impl BrowserController {
    fn open_handoff(&mut self, extra: Vec<(String, String)>) {
        if self.config.current_space == "private" {
            self.show_toast("Send to agent is unavailable in private browsing.");
            return;
        }
        let Some((source, view)) = self.current_inspector_source() else {
            self.show_toast("Open a normal web page to send context to an agent.");
            return;
        };
        if !self.can_share_handoff_source(&source) {
            self.show_toast("Choose a browser page to share with T3.");
            return;
        }

        let key = uuid::Uuid::new_v4();
        let args_origin = NSString::from_str(&source.url);
        let args_extra = NSString::from_str(&serde_json::to_string(&extra).unwrap_or_default());
        let args = objc2_foundation::NSDictionary::from_slices(
            &[
                &*NSString::from_str("expected"),
                &*NSString::from_str("supplement"),
            ],
            &[&***args_origin, &***args_extra],
        );
        self.workspace_ui.handoff = Some(BrowserHandoff {
            key,
            workspace: self.config.current_space.clone(),
            source,
            sections: None,
            crop: None,
        });
        self.open_workspaces(WorkspaceMode::Handoff);
        self.refresh_agents();

        let completion = block2::RcBlock::new(
            move |value: *mut objc2::runtime::AnyObject, error: *mut objc2_foundation::NSError| {
                let capture = unsafe { value.as_ref() }
                    .filter(|_| error.is_null())
                    .and_then(|value| value.downcast_ref::<NSString>())
                    .filter(|value| value.length() < 65_536)
                    .and_then(|value| {
                        serde_json::from_str::<CapturedEvidence>(&value.to_string()).ok()
                    });
                with_controller(|c| c.finish_handoff_capture(key, capture));
            },
        );
        unsafe {
            let world = objc2_web_kit::WKContentWorld::worldWithName(
                &NSString::from_str("Velox Browser Handoff"),
                self.mtm,
            );
            view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str(HANDOFF_CAPTURE),
                Some(&args),
                None,
                &world,
                Some(&completion),
            );
        }
    }

    fn open_changes_handoff(
        &mut self,
        path: Option<String>,
        side: Option<velox_core::git::DiffSide>,
        revision: Option<&str>,
    ) {
        use velox_core::git::DiffSide;
        let Some(path) = path else {
            self.open_handoff(Vec::new());
            return;
        };
        let Some(status) = revision.and_then(|revision| self.project_snapshot(revision)) else {
            self.show_toast("Refresh Changes before sharing a diff.");
            return;
        };
        let diff = [DiffSide::Staged, DiffSide::Unstaged]
            .into_iter()
            .filter(|candidate| side.is_none_or(|side| side == *candidate))
            .filter_map(|side| {
                let staged = side == DiffSide::Staged;
                let diff = self.projects.diffs.get(&(path.clone(), staged))?;
                let label = if staged { "Staged" } else { "Unstaged" };
                Some(format!(
                    "{label} · {} · {path}\n{}",
                    status.branch, diff.text
                ))
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        if diff.is_empty() || crate::files::is_secret(&path) {
            self.show_toast("Open a readable diff before sharing it.");
            return;
        }
        let excerpt = diff.chars().take(3500).collect::<String>();
        self.open_handoff(vec![("diff".into(), excerpt)]);
    }

    fn can_share_handoff_source(&self, source: &InspectorSource) -> bool {
        self.config.current_space != "private"
            && url::Url::parse(&source.url).is_ok_and(|url| {
                let origin = url.origin().ascii_serialization();
                origin != velox_core::t3::HOSTED_ORIGIN
                    && self.storage.t3_launcher_origin().ok().as_deref() != Some(&origin)
                    && self.storage.t3_link(&source.url).is_err()
            })
    }

    fn handoff_source_matches(&self, handoff: &BrowserHandoff) -> bool {
        self.config.current_space == handoff.workspace
            && self
                .current_inspector_source()
                .is_some_and(|(source, _)| source == handoff.source)
    }

    fn finish_handoff_capture(&mut self, key: uuid::Uuid, capture: Option<CapturedEvidence>) {
        let Some(handoff) = self.workspace_ui.handoff.as_ref().filter(|handoff| {
            handoff.key == key && self.workspace_ui.open == Some(WorkspaceMode::Handoff)
        }) else {
            return;
        };
        if !self.handoff_source_matches(handoff) || capture.is_none() {
            self.close_workspaces();
            self.show_toast("Page context could not be captured. Try again on the current page.");
            return;
        }
        let sections = handoff_sections(&handoff.source, capture.unwrap_or_default());
        if let Some(handoff) = self.workspace_ui.handoff.as_mut() {
            handoff.sections = Some(sections);
        }
        self.render_workspaces();
    }

    fn toggle_handoff_crop(&mut self, key: &str) {
        let Some(handoff) =
            self.workspace_ui.handoff.as_ref().filter(|h| {
                uuid::Uuid::parse_str(key) == Ok(h.key) && self.handoff_source_matches(h)
            })
        else {
            return;
        };
        if handoff.crop.is_some() {
            if let Some(h) = self.workspace_ui.handoff.as_mut() { h.crop = None; }
            self.render_workspaces();
            return;
        }
        let Some(pick) = self
            .inspector
            .capture
            .as_ref()
            .filter(|p| p.source == handoff.source)
        else {
            return;
        };
        let Some(view) = self.active_webview() else {
            return;
        };
        let Some(rect) = pick
            .capture
            .crop_rect(view.bounds().size, unsafe { view.pageZoom() })
        else {
            self.show_toast("Pick a visible element in the main page.");
            return;
        };
        let key = handoff.key;
        let cfg = unsafe { objc2_web_kit::WKSnapshotConfiguration::new(self.mtm) };
        unsafe {
            cfg.setRect(rect);
        }
        let done = block2::RcBlock::new(
            move |image: *mut NSImage, _: *mut objc2_foundation::NSError| {
                let Some(image) = (unsafe { image.as_ref() }) else {
                    return;
                };
                with_controller(|c| {
                    if !c
                        .workspace_ui
                        .handoff
                        .as_ref()
                        .is_some_and(|h| h.key == key && c.handoff_source_matches(h))
                    {
                        return;
                    }
                    if let Some(png) = crate::review_preview::encode_crop(image) {
                        if let Some(h) = c.workspace_ui.handoff.as_mut() { h.crop = Some(png); }
                        c.render_workspaces();
                    } else {
                        c.show_toast("Image unavailable. Try a smaller element.");
                    }
                });
            },
        );
        unsafe {
            view.takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &done);
        }
    }

    fn submit_handoff(&mut self, key: &str, id: &str, selected: &[String], copy: bool) {
        let Some(handoff) = self.workspace_ui.handoff.as_ref().filter(|handoff| {
            uuid::Uuid::parse_str(key) == Ok(handoff.key) && self.handoff_source_matches(handoff)
        }) else {
            self.close_workspaces();
            self.show_toast("The page changed. Open Send to agent again.");
            return;
        };
        let Some(sections) = &handoff.sections else {
            return;
        };
        if copy && handoff.crop.is_some() {
            self.show_toast("Remove the image to copy text only.");
            return;
        }
        let crop = handoff.crop.clone();
        let text = sections
            .iter()
            .filter(|section| selected.iter().any(|id| id == section.id))
            .map(|section| section.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        if text.is_empty() {
            return;
        }
        if let Some(pin) = id
            .strip_prefix("pin:")
            .and_then(|pin| pin.parse::<i64>().ok())
            .filter(|_| !copy)
        {
            let Ok((_, link)) = resolve_t3_pin(&self.storage, &self.config.current_space, pin)
            else {
                self.show_toast("The selected conversation is no longer pinned.");
                return;
            };
            let url = link.web_url();
            if velox_core::t3::loopback_origin(&url.origin().ascii_serialization()).is_none() {
                self.show_toast("Choose Copy and open for a hosted T3 chat.");
                return;
            }
            let request = match self.prepare_t3(pin) {
                Ok(request) => request,
                Err(error) => {
                    self.show_toast(&error);
                    return;
                }
            };
            let destination = SideKind::T3(pin);
            self.close_workspaces();
            self.set_side_panel(Some(destination));
            let Some(view) = self.t3_panel.as_ref().map(|p| &p.panel.web_view) else {
                return;
            };
            let loaded = !unsafe { view.isLoading() }
                && unsafe { view.URL() }
                    .and_then(|u| u.absoluteString())
                    .is_some_and(|s| s.to_string() == url.as_str());
            let navigation = if loaded {
                None
            } else {
                unsafe { view.loadRequest(&request) }
            };
            if !loaded && navigation.is_none() {
                self.show_toast("Could not load the pinned thread");
                return;
            }
            let key = uuid::Uuid::new_v4();
            self.workspace_ui.pending_draft = Some(HandoffDraft {
                crop,
                id: key,
                url,
                navigation,
                destination,
                workspace: self.config.current_space.clone(),
                text,
                expires_at: chrono::Utc::now().timestamp_millis() + 16_000,
                bound: false,
            });
            schedule_t3(std::time::Duration::from_secs(16), move || {
                with_controller(|c| c.fail_handoff_draft(key));
            });
            if loaded {
                self.try_handoff_draft(key);
            }
            return;
        }
        if let Some(pin) = id
            .strip_prefix("pin:")
            .and_then(|pin| pin.parse().ok())
            .filter(|_| copy)
        {
            match self.prepare_t3(pin) {
                Ok(request) if copy_review_receipt(&text) => {
                    self.close_workspaces();
                    if self.open_t3_request(pin, &request) {
                        self.show_toast("Copied. Paste into the T3 draft.");
                    }
                }
                Ok(_) => self.show_toast("Could not copy the draft."),
                Err(error) => self.show_toast(&error),
            }
            return;
        }
        let Some((agent, _)) = self.resolve_inbox_agent(id) else {
            self.show_toast("Refresh Agents to find this thread.");
            return;
        };
        if self.workspace_ui.inbox.stale && !copy {
            self.show_toast("Reconnect to T3 to open a draft, or choose Copy and open.");
            return;
        }
        let Some(url) =
            t3_live::direct_thread_url(&agent.origin, &agent.environment, &agent.thread)
        else {
            return;
        };
        if copy && !copy_review_receipt(&text) {
            self.show_toast("Could not copy the draft.");
            return;
        }
        match self.navigate_to_agent(&agent, None) {
            Ok(_) if copy => self.show_toast("Copied. Paste into the T3 draft."),
            Ok(navigation) => {
                let id = uuid::Uuid::new_v4();
                self.workspace_ui.pending_draft = Some(HandoffDraft {
                    crop,
                    id,
                    url,
                    navigation: Some(navigation),
                    destination: SideKind::T3Launcher,
                    workspace: self.config.current_space.clone(),
                    text,
                    expires_at: chrono::Utc::now().timestamp_millis() + 16_000,
                    bound: false,
                });
                schedule_t3(std::time::Duration::from_secs(16), move || {
                    with_controller(|c| c.fail_handoff_draft(id));
                });
            }
            Err(error) => self.show_toast(&error),
        }
    }

    fn try_handoff_draft(&mut self, id: uuid::Uuid) {
        let Some(draft) = self
            .workspace_ui
            .pending_draft
            .as_ref()
            .filter(|draft| draft.id == id)
        else {
            return;
        };
        let view = self.t3_panel.as_ref().map(|panel| &panel.panel.web_view);
        let destination_matches = view.is_some_and(|view| {
            !unsafe { view.isLoading() }
                && unsafe { view.URL() }
                    .and_then(|url| url.absoluteString())
                    .is_some_and(|url| url.to_string() == draft.url.as_str())
        });
        if !destination_matches
            || self.config.current_space != draft.workspace
            || !self.side_open
            || self.side_kind != draft.destination
            || chrono::Utc::now().timestamp_millis() >= draft.expires_at
        {
            self.fail_handoff_draft(id);
            return;
        }
        let Some(view) = view else { return };
        crate::review_t3_draft::stage(
            view,
            self.mtm,
            id,
            &draft.url,
            draft.expires_at,
            draft.bound.then_some(draft.text.as_str()),
            draft.crop.as_deref().filter(|_| draft.bound),
            move |result| {
                with_controller(|c| c.handoff_draft_result(id, result));
            },
        );
    }

    fn handoff_draft_result(
        &mut self,
        id: uuid::Uuid,
        result: crate::review_t3_draft::DraftResult,
    ) {
        use crate::review_t3_draft::DraftResult;
        let Some(draft) = self
            .workspace_ui
            .pending_draft
            .as_mut()
            .filter(|draft| draft.id == id)
        else {
            return;
        };
        match result {
            DraftResult::Bound | DraftResult::Waiting => {
                draft.bound = true;
                schedule_t3(std::time::Duration::from_millis(150), move || {
                    with_controller(|c| c.try_handoff_draft(id));
                });
            }
            DraftResult::Inserted | DraftResult::AlreadyPresent | DraftResult::ImageRejected => {
                let image = draft.crop.is_some();
                self.workspace_ui.pending_draft = None;
                if let Some(panel) = &self.t3_panel {
                    crate::review_t3_draft::clear(&panel.panel.web_view, self.mtm, id);
                }
                self.show_toast(if result == DraftResult::ImageRejected {
                    "Text added. T3 did not accept the image."
                } else if image { "Check the image and draft in T3 before sending." }
                else { "Draft added. Send it when you’re ready in T3." });
            }
            _ => self.fail_handoff_draft(id),
        }
    }

    fn fail_handoff_draft(&mut self, id: uuid::Uuid) {
        if self
            .workspace_ui
            .pending_draft
            .as_ref()
            .is_none_or(|draft| draft.id != id)
        {
            return;
        }
        let Some(draft) = self.workspace_ui.pending_draft.take() else {
            return;
        };
        let current = self.t3_panel.as_ref().is_some_and(|panel| {
            let view = &panel.panel.web_view;
            crate::review_t3_draft::clear(view, self.mtm, id);
            unsafe { view.URL() }
                .and_then(|url| url.absoluteString())
                .is_some_and(|url| url.to_string() == draft.url.as_str())
        });
        if !current
            || self.window.attachedSheet().is_some()
            || !self.side_open
            || self.side_kind != draft.destination
            || self.config.current_space != draft.workspace
        {
            self.show_toast("The T3 destination changed before the draft could be added.");
            return;
        }

        let alert = NSAlert::new(self.mtm);
        alert.setMessageText(&NSString::from_str("Could not add the draft"));
        alert.setInformativeText(&NSString::from_str(
            "Copy the preview text to paste it into T3.",
        ));
        alert.addButtonWithTitle(&NSString::from_str("Copy draft"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let completion = block2::RcBlock::new(move |response: objc2_app_kit::NSModalResponse| {
            if response == objc2_app_kit::NSAlertFirstButtonReturn
                && copy_review_receipt(&draft.text)
            {
                with_controller(|c| c.show_toast("Copied. Paste into the T3 draft."));
            }
        });
        alert.beginSheetModalForWindow_completionHandler(&self.window, Some(&completion));
    }
}

pub fn page_can_handoff(tab_id: &str, view: &WKWebView) -> bool {
    with_controller(|c| {
        c.current_inspector_source()
            .is_some_and(|(source, active)| {
                source.tab_id == tab_id
                    && std::ptr::eq(view, &*active)
                    && c.can_share_handoff_source(&source)
            })
    })
    .unwrap_or(false)
}

pub fn open_page_handoff(tab_id: &str) {
    with_controller(|c| {
        if c.active_tab_id.as_deref() == Some(tab_id) {
            c.open_handoff(Vec::new());
        }
    });
}

#[cfg(test)]
mod handoff_tests {
    use super::*;

    #[test]
    fn handoff_removes_url_credentials_and_diagnostic_secrets() {
        assert_eq!(
            clean_handoff_url("https://name:pass@example.com/docs?token=hidden#private").as_deref(),
            Some("https://example.com/docs"),
        );
        let clean = clean_handoff_text(
            "GET https://example.com/api?q=hidden\nAuthorization: Bearer private\n+ SUPABASE_SERVICE_ROLE_KEY=private",
            2000,
        );
        assert_eq!(clean, "GET https://example.com/api\n[redacted]\n[redacted]");
    }
}
