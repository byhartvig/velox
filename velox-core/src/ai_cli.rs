use crate::config::{AiConfig, CustomAiCli};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredAiCli {
    pub id: String,
    pub name: String,
    pub binary_path: String,
    pub version: String,
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageContext {
    pub url: String,
    pub title: String,
    pub text: String,
    pub selection: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiCliResponse {
    pub cli_id: String,
    pub cli_name: String,
    pub output: String,
    pub stderr: String,
    pub duration_ms: u64,
    pub exit_code: i32,
}

struct BuiltinCliSpec {
    id: &'static str,
    name: &'static str,
    binary: &'static str,
}

const BUILTIN_CLIS: &[BuiltinCliSpec] = &[
    BuiltinCliSpec {
        id: "claude",
        name: "Claude Code",
        binary: "claude",
    },
    BuiltinCliSpec {
        id: "codex",
        name: "Codex CLI",
        binary: "codex",
    },
    BuiltinCliSpec {
        id: "opencode",
        name: "OpenCode",
        binary: "opencode",
    },
    BuiltinCliSpec {
        id: "agy",
        name: "Antigravity CLI",
        binary: "agy",
    },
    BuiltinCliSpec {
        id: "gemini",
        name: "Gemini CLI",
        binary: "gemini",
    },
    BuiltinCliSpec {
        id: "ollama",
        name: "Ollama",
        binary: "ollama",
    },
    BuiltinCliSpec {
        id: "llm",
        name: "LLM CLI",
        binary: "llm",
    },
];

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let home = std::env::var("HOME").unwrap_or_default();
    for fixed in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
    ] {
        dirs.push(PathBuf::from(fixed));
    }
    if !home.is_empty() {
        dirs.push(PathBuf::from(&home).join(".local/bin"));
        dirs.push(PathBuf::from(&home).join(".cargo/bin"));
        dirs.push(PathBuf::from(&home).join(".npm-global/bin"));
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for p in path_var.split(':') {
            if !p.is_empty() {
                let pb = PathBuf::from(p);
                if !dirs.contains(&pb) {
                    dirs.push(pb);
                }
            }
        }
    }
    dirs
}

pub fn resolve_binary(bin: &str) -> Option<PathBuf> {
    let p = Path::new(bin);
    if p.is_absolute() && p.is_file() {
        return Some(p.to_path_buf());
    }
    for dir in search_dirs() {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn quick_version(path: &Path, discovery_deadline: Instant) -> String {
    use std::io::{Read, Seek, SeekFrom};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_PROBE: AtomicU64 = AtomicU64::new(0);
    let deadline = discovery_deadline.min(Instant::now() + Duration::from_millis(750));
    if deadline <= Instant::now() {
        return String::new();
    }

    // A temp file avoids a blocking pipe read if a CLI launches a child or writes too much.
    let output_path = std::env::temp_dir().join(format!(
        "velox-cli-{}-{}",
        std::process::id(),
        NEXT_PROBE.fetch_add(1, Ordering::Relaxed),
    ));
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let Ok(mut output) = options.open(&output_path) else { return String::new() };
    #[cfg(unix)]
    let _ = std::fs::remove_file(&output_path);
    let result = (|| {
        let mut child = Command::new(path)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::from(output.try_clone().ok()?))
            .stderr(Stdio::null())
            .spawn().ok()?;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
        output.seek(SeekFrom::Start(0)).ok()?;
        let mut bytes = Vec::new();
        (&mut output).take(4096).read_to_end(&mut bytes).ok()?;
        Some(String::from_utf8_lossy(&bytes).lines().next().unwrap_or("").trim().to_string())
    })().unwrap_or_default();
    #[cfg(not(unix))]
    {
        drop(output);
        let _ = std::fs::remove_file(output_path);
    }
    result
}

/// Auto-discovers all installed AI CLIs and probes their versions within a shared time budget.
pub fn discover_ai_clis(cfg: &AiConfig) -> Vec<DiscoveredAiCli> {
    find_ai_clis(cfg, true)
}

fn find_ai_clis(cfg: &AiConfig, probe_versions: bool) -> Vec<DiscoveredAiCli> {
    let deadline = Instant::now() + Duration::from_secs(3);
    let version = |path: &Path| {
        if probe_versions { quick_version(path, deadline) } else { String::new() }
    };
    let mut found = Vec::new();
    for spec in BUILTIN_CLIS {
        if let Some(path) = resolve_binary(spec.binary) {
            found.push(DiscoveredAiCli {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                binary_path: path.to_string_lossy().to_string(),
                version: version(&path),
                is_custom: false,
            });
        }
    }
    for custom in &cfg.custom_clis {
        if let Some(path) = resolve_binary(&custom.binary) {
            found.push(DiscoveredAiCli {
                id: custom.id.clone(),
                name: custom.name.clone(),
                binary_path: path.to_string_lossy().to_string(),
                version: version(&path),
                is_custom: true,
            });
        }
    }
    for api in &cfg.providers {
        if api.validate().is_ok() {
            for model in std::iter::once(&api.model).chain(&api.additional) {
                let id = if model == &api.model { format!("api-{}",api.id) } else { format!("api-{}:{model}",api.id) };
                found.push(DiscoveredAiCli {
                    id, name: format!("{} · {model}",api.name()),
                    binary_path:String::new(), version:model.clone(),is_custom:true,
                });
            }
        }
    }
    found
}

pub fn build_prompt_with_context(
    user_prompt: &str,
    ctx: Option<&PageContext>,
    max_chars: usize,
) -> String {
    let Some(page) = ctx else {
        return user_prompt.to_string();
    };
    let mut prompt = String::new();
    prompt.push_str("You are assisting inside Velox Browser on macOS. Be concise, accurate, and directly answer the user's request based on the current browser tab.\n\n");
    if let Ok(mut url) = url::Url::parse(&page.url) {
        if matches!(url.scheme(),"http"|"https") {
            let _=url.set_username("");let _=url.set_password(None);
            url.set_query(None);url.set_fragment(None);
            prompt.push_str(&format!("Current URL: {url}\n"));
        }
    }
    if !page.title.trim().is_empty() {
        prompt.push_str(&format!("Page Title: {}\n", page.title));
    }
    if !page.selection.trim().is_empty() {
        prompt.push_str(&format!(
            "\nSelected Text:\n{}\n",
            truncate_chars(&page.selection, max_chars / 2)
        ));
    }
    if !page.text.trim().is_empty() {
        prompt.push_str(&format!(
            "\nPage Content Excerpt:\n{}\n",
            truncate_chars(&page.text, max_chars)
        ));
    }
    prompt.push_str(&format!("\nUser Request:\n{}\n", user_prompt));
    prompt
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars).collect();
        out.push_str("\n...[truncated]");
        out
    }
}

/// Runs the selected local macOS AI CLI non-interactively with optional page context.
pub fn run_ai_cli(
    cli_id: &str,
    user_prompt: &str,
    ctx: Option<&PageContext>,
    cfg: &AiConfig,
) -> Result<AiCliResponse, String> {
    run_ai_cli_cancellable(cli_id, user_prompt, ctx, cfg, None)
}

/// Same as [`run_ai_cli`], but stops (kills the CLI) as soon as `cancel` is set.
pub fn run_ai_cli_cancellable(
    cli_id: &str,
    user_prompt: &str,
    ctx: Option<&PageContext>,
    cfg: &AiConfig,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
) -> Result<AiCliResponse, String> {
    if let Some(id) = cli_id.strip_prefix("api-") {
        let (id,variant) = id.split_once(':').map_or((id,None),|(id,v)|(id,Some(v)));
        let mut api = cfg.providers.iter().find(|p|p.id==id).ok_or("Provider disconnected. Choose another assistant.")?.clone();
        if let Some(model)=variant {
            if !api.additional.iter().any(|name|name==model){return Err("This model is no longer saved.".into());}
            api.model=model.into();
        }
        let prompt = if cfg.include_page_text { build_prompt_with_context(user_prompt,ctx,cfg.max_context_chars) } else { user_prompt.to_owned() };
        return api.run(&prompt,cfg.timeout_secs,cancel).map(|response|AiCliResponse{cli_id:cli_id.into(),..response});
    }
    let available = find_ai_clis(cfg, false);
    if available.is_empty() {
        return Err(
            "No supported AI CLI found on this Mac (checked claude, codex, opencode, agy, gemini, ollama, llm)."
                .to_string(),
        );
    }

    let chosen = available
        .iter()
        .find(|c| c.id == cli_id)
        .ok_or("Selected assistant is unavailable. Choose another in AI Providers.")?;

    let full_prompt = if cfg.include_page_text {
        build_prompt_with_context(user_prompt, ctx, cfg.max_context_chars)
    } else {
        user_prompt.to_string()
    };

    let custom_spec: Option<&CustomAiCli> = cfg.custom_clis.iter().find(|c| c.id == chosen.id);
    let mut cmd = Command::new(&chosen.binary_path);
    let mut write_stdin: Option<String> = None;

    if let Some(custom) = custom_spec {
        let mut substituted = false;
        for arg in &custom.args {
            if arg.contains("{prompt}") {
                cmd.arg(arg.replace("{prompt}", &full_prompt));
                substituted = true;
            } else {
                cmd.arg(arg);
            }
        }
        if !substituted {
            write_stdin = Some(full_prompt.clone());
        }
    } else {
        match chosen.id.as_str() {
            "claude" => {
                cmd.args(["-p", "--output-format", "text", &full_prompt]);
            }
            "codex" => {
                // `codex exec -` reads prompt cleanly from stdin
                cmd.args(["exec", "-"]);
                write_stdin = Some(full_prompt.clone());
            }
            "opencode" => {
                cmd.args(["run", &full_prompt]);
            }
            "agy" => {
                cmd.args(["-p", "--disable-slash-commands", "--output-format", "text", &full_prompt]);
            }
            "gemini" => {
                cmd.args(["-p", &full_prompt]);
            }
            "ollama" => {
                cmd.args(["run", "llama3.2", &full_prompt]);
            }
            "llm" => {
                cmd.arg(&full_prompt);
            }
            _ => {
                cmd.arg(&full_prompt);
            }
        }
    }

    // Ensure standard Homebrew & local bin paths are in PATH for child helpers
    let extra_path = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin";
    let existing_path = std::env::var("PATH").unwrap_or_default();
    cmd.env("PATH", format!("{}:{}", extra_path, existing_path));
    cmd.stdin(if write_stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let started = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn {}: {}", chosen.binary_path, e))?;

    if let Some(input) = write_stdin {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
    }

    let timeout = Duration::from_secs(cfg.timeout_secs.max(10));
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if cancel.as_ref().is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Stopped".to_string());
                }
                if started.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "{} timed out after {}s",
                        chosen.name,
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            Err(e) => return Err(format!("Wait error: {}", e)),
        }
    }

    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();

    Ok(AiCliResponse {
        cli_id: chosen.id.clone(),
        cli_name: chosen.name.clone(),
        output: if stdout.is_empty() && !stderr.is_empty() {
            stderr.clone()
        } else {
            stdout
        },
        stderr,
        duration_ms: started.elapsed().as_millis() as u64,
        exit_code: out.status.code().unwrap_or(-1),
    })
}

/// Extracts a ```css ... ``` fenced block if an AI response contains generated Focus Mod CSS.
pub fn extract_css_block(response: &str) -> Option<String> {
    let lower = response.to_ascii_lowercase();
    let start_marker = lower.find("```css")?;
    let after_fence = &response[start_marker + 6..];
    let end_marker = after_fence.find("```")?;
    let css = after_fence[..end_marker].trim().to_string();
    if css.is_empty() {
        None
    } else {
        Some(css)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_configured_cli_without_installed_providers() {
        let path = std::env::current_exe().unwrap();
        let mut cfg = AiConfig::default();
        cfg.custom_clis.push(CustomAiCli {
            id: "fixture".into(),
            name: "Test provider".into(),
            binary: path.to_string_lossy().into_owned(),
            args: vec![],
        });
        let clis = find_ai_clis(&cfg, false);
        let fixture = clis.iter().find(|cli| cli.id == "fixture").unwrap();
        assert!(fixture.is_custom);
        assert_eq!(Path::new(&fixture.binary_path), path);
    }

    #[test]
    fn extracts_css_from_ai_response() {
        let md = "Here is your mod:\n```css\n.sidebar { display: none !important; }\n```\nDone.";
        assert_eq!(
            extract_css_block(md).as_deref(),
            Some(".sidebar { display: none !important; }")
        );
    }
}
