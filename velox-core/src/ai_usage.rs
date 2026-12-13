//! "Usage left" for AI subscriptions, read locally with the user's existing logins:
//! - Claude: Claude Code's OAuth login (Keychain) → the same usage endpoint Claude Code's /usage uses.
//! - Gemini: `agy usage` (Google Antigravity CLI) prints the Gemini quota windows.
//! - ChatGPT / Codex: the Codex CLI login (~/.codex/auth.json) → the usage endpoint Codex's /status uses.
//! - Grok: `grok usage --json` when Grok's background service runs; otherwise the browser reads it
//!   from grok.com with the signed-in session (see `parse_grok_web`).
//! Tokens never leave this machine except to the provider's own API, and are never logged.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UsageWindow {
    /// e.g. "5 hours", "Week"
    pub label: String,
    /// 0..=100 percent used
    pub used_pct: f64,
    /// ISO-8601 reset time, if known
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderUsage {
    pub provider: String,
    /// Where the numbers come from, e.g. "Claude Code login"
    pub source: String,
    pub windows: Vec<UsageWindow>,
    /// Human-readable problem (not signed in, CLI missing…)
    pub error: Option<String>,
}

fn find_bin(name: &str) -> Option<String> {
    let home = std::env::var("HOME").unwrap_or_default();
    [
        format!("{home}/.local/bin/{name}"),
        format!("/opt/homebrew/bin/{name}"),
        format!("/usr/local/bin/{name}"),
        format!("{home}/.bun/bin/{name}"),
        format!("{home}/.npm-global/bin/{name}"),
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).exists())
}

fn run(bin: &str, args: &[&str], timeout_secs: u64) -> Option<String> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed().as_secs() >= timeout_secs => {
                let _ = child.kill();
                return None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => return None,
        }
    }
    let out = child.wait_with_output().ok()?;
    let mut s = String::from_utf8_lossy(&out.stdout).to_string();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    Some(s)
}

// ---- Claude ---------------------------------------------------------------------------------

pub fn claude_usage() -> ProviderUsage {
    let mut u = ProviderUsage { provider: "Claude".into(), source: "Claude Code login".into(), ..Default::default() };
    // Read the OAuth token Claude Code stored (via /usr/bin/security, which is on the item's ACL)
    let Some(raw) = run("/usr/bin/security", &["find-generic-password", "-s", "Claude Code-credentials", "-w"], 10) else {
        u.error = Some("Sign in to Claude Code to see usage".into());
        return u;
    };
    let token = serde_json::from_str::<serde_json::Value>(raw.trim())
        .ok()
        .and_then(|v| v["claudeAiOauth"]["accessToken"].as_str().map(String::from));
    let Some(token) = token else {
        u.error = Some("Sign in to Claude Code to see usage".into());
        return u;
    };
    // Headers go through stdin so the token never appears in the process list.
    // The endpoint rate-limits unknown clients (429 for any other User-Agent), so identify as the
    // Claude Code client whose login this is.
    let Ok(mut child) = Command::new("/usr/bin/curl")
        .args(["-s", "-m", "15", "-H", "@-", "https://api.anthropic.com/api/oauth/usage"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        u.error = Some("Couldn't reach Anthropic".into());
        return u;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = write!(
            stdin,
            "Authorization: Bearer {token}\nanthropic-beta: oauth-2025-04-20\nUser-Agent: claude-code/2.1.0\nAccept: application/json\n"
        );
    }
    let body = child.wait_with_output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    match parse_claude(&body) {
        Some(w) if !w.is_empty() => u.windows = w,
        _ => u.error = Some("Couldn't read Claude usage".into()),
    }
    u
}

pub fn parse_claude(body: &str) -> Option<Vec<UsageWindow>> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let mut out = Vec::new();
    for (key, label) in [("five_hour", "5 hours"), ("seven_day", "Week"), ("seven_day_opus", "Week · Opus"), ("seven_day_sonnet", "Week · Sonnet")] {
        let w = &v[key];
        if let Some(pct) = w["utilization"].as_f64() {
            out.push(UsageWindow {
                label: label.into(),
                used_pct: pct.clamp(0.0, 100.0),
                resets_at: w["resets_at"].as_str().map(String::from),
            });
        }
    }
    Some(out)
}

// ---- ChatGPT / Codex ----------------------------------------------------------------------------

pub fn codex_usage() -> ProviderUsage {
    let mut u = ProviderUsage { provider: "ChatGPT".into(), source: "Codex login".into(), ..Default::default() };
    let home = std::env::var("HOME").unwrap_or_default();
    let auth = std::fs::read_to_string(format!("{home}/.codex/auth.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let tokens = auth.as_ref().map(|a| &a["tokens"]);
    let (Some(token), Some(account)) = (
        tokens.and_then(|t| t["access_token"].as_str()).map(String::from),
        tokens.and_then(|t| t["account_id"].as_str()).map(String::from),
    ) else {
        u.error = Some("Sign in to Codex with ChatGPT to see usage".into());
        return u;
    };
    // Headers go through stdin so the token never appears in the process list
    let Ok(mut child) = Command::new("/usr/bin/curl")
        .args(["-s", "-m", "15", "-H", "@-", "https://chatgpt.com/backend-api/wham/usage"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        u.error = Some("Couldn't reach ChatGPT".into());
        return u;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = write!(stdin, "Authorization: Bearer {token}\nChatGPT-Account-Id: {account}\nUser-Agent: codex-cli\nAccept: application/json\n");
    }
    let body = child.wait_with_output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    match parse_codex(&body) {
        Some(w) if !w.is_empty() => u.windows = w,
        _ => u.error = Some("Open Codex once to refresh your sign-in".into()),
    }
    u
}

/// Parses `/backend-api/wham/usage`: primary/secondary windows with used_percent,
/// limit_window_seconds and reset_at (unix seconds).
pub fn parse_codex(body: &str) -> Option<Vec<UsageWindow>> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let rl = v.get("rate_limit")?;
    let mut out = Vec::new();
    for key in ["primary_window", "secondary_window"] {
        let w = &rl[key];
        if w.is_null() {
            continue;
        }
        let secs = w["limit_window_seconds"].as_f64().unwrap_or(0.0);
        let label = if secs > 0.0 && secs <= 6.0 * 3600.0 {
            "5 hours".to_string()
        } else if secs >= 6.0 * 86400.0 {
            "Week".to_string()
        } else {
            format!("{:.0} hours", secs / 3600.0)
        };
        let resets_at = w["reset_at"]
            .as_i64()
            .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
            .map(|t| t.to_rfc3339());
        out.push(UsageWindow { label, used_pct: w["used_percent"].as_f64().unwrap_or(0.0).clamp(0.0, 100.0), resets_at });
    }
    out.sort_by_key(|w| if w.label == "5 hours" { 0 } else { 1 });
    Some(out)
}

// ---- Gemini (via Antigravity) ---------------------------------------------------------------------

pub fn gemini_usage() -> ProviderUsage {
    let mut u = ProviderUsage { provider: "Gemini".into(), source: "Google Antigravity".into(), ..Default::default() };
    let Some(bin) = find_bin("agy") else {
        u.error = Some("Install Google Antigravity CLI (agy) to see Gemini usage".into());
        return u;
    };
    match run(&bin, &["usage"], 20) {
        Some(out) => {
            let w = parse_agy(&out, "Gemini");
            if w.is_empty() {
                u.error = Some("Sign in to Antigravity to see Gemini usage".into());
            } else {
                u.windows = w;
            }
        }
        None => u.error = Some("Antigravity didn't answer".into()),
    }
    u
}

/// Parses `agy usage` lines: "<model family>\t<Window> Limit Remaining\t<NN>%\t<reset ISO>"
pub fn parse_agy(out: &str, family_prefix: &str) -> Vec<UsageWindow> {
    let mut v: Vec<UsageWindow> = out.lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
            if cols.len() < 3 || !cols[0].starts_with(family_prefix) {
                return None;
            }
            let remaining: f64 = cols[2].trim_end_matches('%').parse().ok()?;
            let label = if cols[1].to_lowercase().contains("five hour") {
                "5 hours"
            } else if cols[1].to_lowercase().contains("week") {
                "Week"
            } else {
                cols[1]
            };
            let resets = cols.get(3).filter(|r| !r.starts_with("1970")).map(|r| r.to_string());
            Some(UsageWindow { label: label.into(), used_pct: (100.0 - remaining).clamp(0.0, 100.0), resets_at: resets })
        })
        .collect();
    // Shortest window first, like Claude
    v.sort_by_key(|w| if w.label == "5 hours" { 0 } else { 1 });
    v
}

// ---- Grok --------------------------------------------------------------------------------------

/// CLI path; returns None when the CLI can't report here (the browser then asks grok.com).
pub fn grok_usage_cli() -> Option<ProviderUsage> {
    let bin = find_bin("grok")?;
    let out = run(&bin, &["usage", "--json"], 15)?;
    let v: serde_json::Value = serde_json::from_str(out.trim()).ok()?;
    let windows = parse_grok_json(&v);
    if windows.is_empty() {
        return None;
    }
    Some(ProviderUsage { provider: "Grok".into(), source: "Grok CLI".into(), windows, error: None })
}

fn parse_grok_json(v: &serde_json::Value) -> Vec<UsageWindow> {
    let mut out = Vec::new();
    let mut push = |label: &str, w: &serde_json::Value| {
        let used = w["used_pct"].as_f64().or_else(|| w["utilization"].as_f64()).or_else(|| {
            let rem = w["remainingQueries"].as_f64().or_else(|| w["remaining"].as_f64())?;
            let tot = w["totalQueries"].as_f64().or_else(|| w["limit"].as_f64())?;
            (tot > 0.0).then(|| 100.0 - rem / tot * 100.0)
        });
        if let Some(u) = used {
            out.push(UsageWindow {
                label: label.into(),
                used_pct: u.clamp(0.0, 100.0),
                resets_at: w["resets_at"].as_str().or_else(|| w["resetsAt"].as_str()).map(String::from),
            });
        }
    };
    if v.is_array() {
        for (i, w) in v.as_array().unwrap().iter().enumerate() {
            let label = w["label"].as_str().or_else(|| w["window"].as_str()).map(String::from).unwrap_or_else(|| format!("Limit {}", i + 1));
            push(&label, w);
        }
    } else {
        push("Limit", v);
    }
    out
}

/// grok.com `/rest/rate-limits` response → window ("remainingQueries" / "totalQueries" / "windowSizeSeconds").
pub fn parse_grok_web(json: &str) -> Option<UsageWindow> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let rem = v["remainingQueries"].as_f64().or_else(|| v["remainingTokens"].as_f64())?;
    let tot = v["totalQueries"].as_f64().or_else(|| v["totalTokens"].as_f64())?;
    if tot <= 0.0 {
        return None;
    }
    let secs = v["windowSizeSeconds"].as_f64().unwrap_or(0.0);
    let label = if secs >= 86_400.0 * 6.0 {
        "Week".to_string()
    } else if secs >= 3600.0 {
        format!("{} hours", (secs / 3600.0).round())
    } else {
        "Limit".to_string()
    };
    Some(UsageWindow { label, used_pct: (100.0 - rem / tot * 100.0).clamp(0.0, 100.0), resets_at: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_and_claude() {
        let agy = "Gemini Models\tWeekly Limit Remaining\t96%\t2026-12-09T17:37:34Z\nGemini Models\tFive Hour Limit Remaining\t84%\t2026-12-02T22:37:34Z\nClaude and GPT models\tWeekly Limit Remaining\t100%\t1970-01-01T00:00:00Z";
        let w = parse_agy(agy, "Gemini");
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].label, "5 hours");
        assert!((w[0].used_pct - 16.0).abs() < 0.01);
        let c = parse_claude(r#"{"five_hour":{"utilization":24.0,"resets_at":"2026-12-02T23:10:00+00:00"},"seven_day":{"utilization":20.0,"resets_at":null},"seven_day_opus":null}"#).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].label, "5 hours");
        let g = parse_grok_web(r#"{"windowSizeSeconds":7200,"remainingQueries":25,"totalQueries":30}"#).unwrap();
        assert_eq!(g.label, "2 hours");
    }

    #[test]
    fn parses_codex_usage() {
        let body = r#"{"rate_limit":{"primary_window":{"used_percent":12,"limit_window_seconds":18000,"reset_at":1796806204},"secondary_window":{"used_percent":40,"limit_window_seconds":604800,"reset_at":1796806204}}}"#;
        let w = parse_codex(body).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].label, "5 hours");
        assert_eq!(w[0].used_pct, 12.0);
        assert_eq!(w[1].label, "Week");
        assert!(w[1].resets_at.as_deref().unwrap().starts_with("2026"));
        let weekly_only = r#"{"rate_limit":{"primary_window":{"used_percent":0,"limit_window_seconds":604800,"reset_at":1796806204},"secondary_window":null}}"#;
        assert_eq!(parse_codex(weekly_only).unwrap()[0].label, "Week");
    }
}
