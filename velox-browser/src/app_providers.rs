impl BrowserController {
    fn assistant_for(&self, task: &str) -> String {
        let routes = &self.config.ai.routes;
        routes
            .get(&format!("{}:{task}", self.config.current_space))
            .or_else(|| routes.get(task))
            .filter(|v| !v.is_empty())
            .cloned()
            .unwrap_or_else(|| self.ai_drawer.selected_cli_id())
    }
    fn sync_workspace_assistant(&mut self) {
        let id = self
            .config
            .ai
            .routes
            .get(&format!("{}:default", self.config.current_space))
            .unwrap_or(&self.config.ai.preferred_cli);
        if let Some(i) = self.discovered_clis.iter().position(|c| &c.id == id) {
            self.ai_drawer.pick_cli(i, &self.palette);
        }
    }
    fn provider_action(&mut self, wv: &WKWebView, v: &serde_json::Value) {
        use velox_core::providers::{CATALOG, Connection};
        let Some(tab) = self.tabs.iter().find(|t| {
            Some(&t.id) == self.active_tab_id.as_ref()
                && t.space_id != "private"
                && crate::settings_page::is_settings_url(&t.url)
                && t.web_view
                    .as_deref()
                    .is_some_and(|view| std::ptr::eq(view, wv))
        }) else {
            return;
        };
        let tab_id = tab.id.clone();
        let field = |k: &str| v[k].as_str().unwrap_or_default().trim().to_owned();
        let id = field("id");
        match field("kind").as_str() {
            "setup-t3" => return self.configure_t3_launcher(),
            "setup-library" => return self.open_velox_page(crate::settings_page::LATER_URL),
            "setup-finish" => {
                self.navigate_active(crate::settings_page::START_URL);
                return;
            }
            "rescan" => return self.discover_clis(),
            "release-check" => return self.check_release(true),
            "provider-dock" => {
                if let Some(p) = CATALOG.iter().find(|p| p.0 == id && !p.3.is_empty()) {
                    if !self
                        .config
                        .dock_apps
                        .iter()
                        .any(|a| a.url.trim_end_matches('/') == p.3)
                    {
                        self.add_dock_app(p.3);
                    }
                    self.push_settings_state();
                }
                return;
            }
            "provider" => {}
            _ => return,
        }
        if self.continuity.provider_pending {
            self.show_toast("Wait for the current provider check to finish.");
            return;
        }
        let old = self
            .config
            .ai
            .providers
            .iter()
            .find(|c| c.id == id)
            .cloned();
        let key = field("key");
        let op = field("op");
        let endpoint = field("endpoint").trim_end_matches('/').to_owned();
        let reuse = key.is_empty()
            && old
                .as_ref()
                .is_some_and(|c| c.endpoint == endpoint && c.keyed);
        let api = Connection {
            id: id.clone(),
            endpoint,
            model: field("model"),
            additional: {
                let mut seen = HashSet::from([field("model")]);
                field("additional")
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && seen.insert(s.to_string()))
                    .map(str::to_owned)
                    .collect()
            },
            keyed: reuse || !key.is_empty(),
        };
        self.continuity.provider_pending = true;
        std::thread::spawn(move || {
            let outcome = (|| -> Result<(String, Vec<String>), String> {
                if op == "remove" {
                    old.as_ref()
                        .ok_or("Connection not found")?
                        .credential(Some(""))?;
                    return Ok(("Disconnected".into(), vec![]));
                }
                api.validate()?;
                let secret = if reuse { api.credential(None)? } else { key };
                if op == "models" {
                    let data = api.request(&secret, None, 20, None)?;
                    let mut names: Vec<_> = data["data"]
                        .as_array()
                        .ok_or("No catalog. Enter a model ID manually.")?
                        .iter()
                        .filter_map(|m| m["id"].as_str())
                        .filter(|s| s.len() <= 200)
                        .take(1000)
                        .map(str::to_owned)
                        .collect();
                    names.sort();
                    names.dedup();
                    return Ok((format!("{} models available", names.len()), names));
                }
                if !matches!(op.as_str(), "test" | "save") {
                    return Err("Unknown action".into());
                }
                if api.model.is_empty() {
                    return Err("Enter a model ID or load models first.".into());
                }
                if op == "test" {
                    let reply = api.request(&secret, Some("Reply with OK."), 30, None)?;
                    if reply["choices"][0]["message"]["content"].as_str().is_none() {
                        return Err("No text response. Check the model ID.".into());
                    }
                    return Ok(("Connection verified".into(), vec![]));
                }
                if api.keyed && !reuse {
                    if secret.len() > 4096 || !secret.bytes().all(|c| c.is_ascii_graphic()) {
                        return Err("Invalid API key".into());
                    }
                    api.credential(Some(&secret))?;
                }
                Ok(("Connection saved".into(), vec![]))
            })();
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| {
                    c.continuity.provider_pending = false;
                    let (message, models) = match outcome {
                        Ok((msg, models)) => {
                            let mut msg = msg;
                            if op == "remove" || op == "save" {
                                let mut next = c.config.clone();
                                let cli = format!("api-{id}");
                                next.ai.providers.retain(|p| p.id != id);
                                if op == "save" {
                                    if c.discovered_clis.is_empty() {
                                        next.ai.preferred_cli = cli.clone();
                                    }
                                    next.ai.providers.push(api.clone());
                                } else {
                                }
                                let keep = |value: &str| {
                                    if value == cli {
                                        return op == "save";
                                    }
                                    value.strip_prefix(&format!("{cli}:")).is_none_or(|model| {
                                        op == "save" && api.additional.iter().any(|m| m == model)
                                    })
                                };
                                next.ai.routes.retain(|_, picked| keep(picked));
                                if !keep(&next.ai.preferred_cli) {
                                    next.ai.preferred_cli = "claude".into();
                                }
                                if next.save(&velox_core::config_path()).is_ok() {
                                    c.config = next;
                                    if op == "save"
                                        && let Some(previous) = old
                                        && previous.endpoint != api.endpoint
                                        && previous.keyed
                                    {
                                        std::thread::spawn(move || {
                                            let _ = previous.credential(Some(""));
                                        });
                                    }
                                    c.ai_drawer.new_chat();
                                    c.discover_clis();
                                    c.push_settings_state();
                                } else {
                                    msg = "Could not save provider preferences. Check disk access."
                                        .into();
                                }
                            }
                            (msg, models)
                        }
                        Err(error) => (error, vec![]),
                    };
                    if let Some(view) = c
                        .tabs
                        .iter()
                        .find(|t| t.id == tab_id && crate::settings_page::is_settings_url(&t.url))
                        .and_then(|t| t.web_view.as_ref())
                    {
                        let data = serde_json::json!({"message":message,"models":models,"id":id});
                        webview::run_js_void(
                            view,
                            &format!("window.veloxSettings?.result({data})"),
                        );
                    }
                });
            });
        });
    }
    fn check_release(&self, manual: bool) {
        if sparkle_update(self.config.ai.check_updates, manual) {
            return;
        }
        std::thread::spawn(move || {
            let result = release_update();
            DispatchQueue::main().exec_async(move || {
                with_controller(|c| match result {
                    Ok(Some(version)) => {
                        c.show_toast(&format!("Velox {version} available · Settings → About"));
                        if manual {
                            c.open_tab(
                                Some("https://github.com/byhartvig/velox/releases/latest".into()),
                                None,
                                true,
                            );
                        }
                    }
                    Ok(None) if manual => c.show_toast("You’re up to date."),
                    Err(_) if manual => {
                        c.show_toast("No public release available or GitHub is unreachable.")
                    }
                    _ => {}
                });
            });
        });
    }
}

fn release_update() -> Result<Option<String>, ()> {
    let output = std::process::Command::new("/usr/bin/curl")
        .args([
            "-q",
            "-fsS",
            "--max-time",
            "10",
            "--max-filesize",
            "524288",
            "https://api.github.com/repos/byhartvig/velox/releases/latest",
        ])
        .output()
        .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    let meta: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|_| ())?;
    let tag = meta["tag_name"].as_str().ok_or(())?.trim_start_matches('v');
    let parse = |s: &str| -> Result<[u32; 3], ()> {
        s.split('.')
            .map(|x| x.parse::<u32>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ())?
            .try_into()
            .map_err(|_| ())
    };
    Ok((parse(tag)? > parse(env!("CARGO_PKG_VERSION"))?).then(|| tag.to_string()))
}

thread_local! {
    static PENDING_INSTALL: std::cell::RefCell<Option<block2::RcBlock<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
}

// Only the Developer ID distribution contains the framework and update key.
fn sparkle_update(automatic: bool, manual: bool) -> bool {
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSBundle;
    thread_local! { static UPDATER: std::cell::OnceCell<(Retained<AnyObject>, Retained<VeloxActionTarget>)>=const{std::cell::OnceCell::new()}; }
    let bundle = NSBundle::mainBundle();
    if bundle
        .objectForInfoDictionaryKey(&NSString::from_str("SUPublicEDKey"))
        .is_none()
    {
        return false;
    }
    let Some(dir) = bundle.privateFrameworksPath() else {
        return false;
    };
    let Some(framework) =
        NSBundle::bundleWithPath(&NSString::from_str(&format!("{dir}/Sparkle.framework")))
    else {
        return false;
    };
    if !unsafe { framework.load() } {
        return false;
    }
    let Some(class) = AnyClass::get(c"SPUStandardUpdaterController") else {
        return false;
    };
    UPDATER.with(|cell| unsafe {
        let first = cell.get().is_none();
        let (controller, _delegate) = cell.get_or_init(|| {
            let delegate = VeloxActionTarget::new(MainThreadMarker::new().unwrap());
            let alloc: *mut AnyObject = msg_send![class, alloc];
            let raw: *mut AnyObject = msg_send![alloc, initWithStartingUpdater:false,
                updaterDelegate:&*delegate, userDriverDelegate:None::<&AnyObject>];
            (Retained::from_raw(raw).expect("Sparkle controller"), delegate)
        });
        let updater: Retained<AnyObject> = msg_send![&**controller, updater];
        let _: () = msg_send![&*updater, setAutomaticallyChecksForUpdates:automatic];
        let _: () = msg_send![&*updater, setAutomaticallyDownloadsUpdates:automatic];
        if first {
            let _: () = msg_send![&**controller, startUpdater];
        }
        if manual {
            let _: () = msg_send![&**controller, checkForUpdates:None::<&AnyObject>];
        }
        true
    })
}
