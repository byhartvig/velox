//! OpenAI-compatible chat endpoints. Only routing metadata belongs in config.toml.
use crate::ai_cli::AiCliResponse;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Connection {
    pub id: String,
    pub endpoint: String,
    pub model: String,
    #[serde(default)]
    pub additional: Vec<String>,
    pub keyed: bool,
}

pub const CATALOG: &[(&str, &str, &str, &str)] = &[
    (
        "openai",
        "OpenAI",
        "https://api.openai.com/v1",
        "https://chatgpt.com",
    ),
    (
        "anthropic",
        "Anthropic",
        "https://api.anthropic.com/v1",
        "https://claude.ai",
    ),
    (
        "google",
        "Google Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "https://gemini.google.com",
    ),
    ("xai", "Grok", "https://api.x.ai/v1", "https://grok.com"),
    (
        "openrouter",
        "OpenRouter",
        "https://openrouter.ai/api/v1",
        "https://openrouter.ai",
    ),
    (
        "mistral",
        "Mistral",
        "https://api.mistral.ai/v1",
        "https://chat.mistral.ai",
    ),
    (
        "deepseek",
        "DeepSeek",
        "https://api.deepseek.com/v1",
        "https://chat.deepseek.com",
    ),
    (
        "perplexity",
        "Perplexity",
        "https://api.perplexity.ai",
        "https://www.perplexity.ai",
    ),
    (
        "groq",
        "Groq",
        "https://api.groq.com/openai/v1",
        "https://console.groq.com",
    ),
    ("azure", "Azure OpenAI", "", "https://ai.azure.com"),
    ("local", "Ollama", "http://127.0.0.1:11434/v1", ""),
    ("lmstudio", "LM Studio", "http://127.0.0.1:1234/v1", ""),
    ("custom", "OpenAI-compatible", "", ""),
];
pub fn catalog() -> Value {
    Value::Array(CATALOG.iter().map(|(id,name,endpoint,site)|json!({"id":id,"name":name,"endpoint":endpoint,"site":site})).collect())
}
impl Connection {
    pub fn name(&self) -> &str {
        CATALOG
            .iter()
            .find(|p| p.0 == self.id)
            .map_or("Unknown", |p| p.1)
    }
    pub fn validate(&self) -> Result<(), String> {
        let preset = CATALOG
            .iter()
            .find(|p| p.0 == self.id)
            .ok_or("Unknown provider")?;
        let url = url::Url::parse(&self.endpoint).map_err(|_| "Enter the full API base URL")?;
        let host = url.host_str().ok_or("Missing API host")?;
        let local = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
        if (!preset.2.is_empty() && preset.2 != self.endpoint)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !matches!(url.scheme(), "https") && !(local && url.scheme() == "http")
            || self.endpoint.len() > 512
            || self
                .endpoint
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err("Use an HTTPS API base URL without credentials or query parameters. HTTP is limited to loopback.".into());
        }
        if self.id == "azure"
            && !(host.ends_with(".openai.azure.com") || host.ends_with(".services.ai.azure.com"))
        {
            return Err("Enter an Azure OpenAI base URL ending in /openai/v1".into());
        }
        if !local && !self.keyed {
            return Err("Enter your API key".into());
        }
        if self.additional.len() > 20
            || self
                .additional
                .iter()
                .any(|m| m.trim().is_empty() || m.len() > 200 || m.chars().any(char::is_control))
            || self.model.len() > 200
            || self.model.chars().any(char::is_control)
        {
            return Err("Invalid model name".into());
        }
        Ok(())
    }
    fn account(&self) -> String {
        format!("{} {}", self.id, self.endpoint)
    }
    pub fn credential(&self, write: Option<&str>) -> Result<String, String> {
        self.validate()?;
        if !self.keyed {
            return Ok(String::new());
        }
        #[cfg(target_os = "macos")]
        {
            use security_framework::passwords::*;
            let service = "dev.velox.browser.provider";
            let account = self.account();
            let error =
                |_| "Keychain unavailable. Reconnect this provider in Settings.".to_string();
            match write {
                Some("") => {
                    if let Err(e) = delete_generic_password(service, &account) {
                        if e.code() != -25300 {
                            return Err(error(e));
                        }
                    }
                    Ok(String::new())
                }
                Some(key) => {
                    set_generic_password(service, &account, key.as_bytes()).map_err(error)?;
                    Ok(String::new())
                }
                None => String::from_utf8(get_generic_password(service, &account).map_err(error)?)
                    .map_err(|_| "Invalid Keychain entry".into()),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = write;
            Err("Requires macOS Keychain".into())
        }
    }
    pub fn request(
        &self,
        key: &str,
        prompt: Option<&str>,
        timeout: u64,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<Value, String> {
        self.validate()?;
        if self.keyed
            && (key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err("Invalid API key".into());
        }
        let route = if prompt.is_some() {
            "chat/completions"
        } else {
            "models"
        };
        let mut config = String::new();
        // curl reads headers and JSON from a private pipe, never argv, disk or the environment.
        let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
        if self.keyed {
            let auth = if self.id == "azure" {
                format!("api-key: {key}")
            } else {
                format!("Authorization: Bearer {key}")
            };
            config.push_str(&format!("header = {}\n", quoted(&auth)));
        }
        if let Some(text) = prompt {
            if self.model.trim().is_empty() {
                return Err("Choose a model first".into());
            }
            let body=json!({"model":self.model,"messages":[{"role":"user","content":text}],"stream":false}).to_string();
            if body.len() > 4_000_000 {
                return Err("Reduce the amount of shared text".into());
            }
            config.push_str(&format!("data-binary = {}\n", quoted(&body)));
        }
        let mut child = Command::new("/usr/bin/curl")
            .args([
                "-q",
                "--silent",
                "--globoff",
                "--max-filesize",
                "8388608",
                "--max-time",
                &timeout.clamp(1, 300).to_string(),
                "--connect-timeout",
                "10",
                "-H",
                "Content-Type: application/json",
                "--write-out",
                "\n%{http_code}",
                "--config",
                "-",
                "--url",
                &format!("{}/{route}", self.endpoint),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Cannot start network request")?;
        let mut stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.take(8_388_612).read_to_end(&mut buf);
            buf
        });
        let sent = stdin.write_all(config.as_bytes()).is_ok();
        drop(stdin);
        drop(config);
        let status = loop {
            if cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed))
            {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Cancelled".into());
            }
            if let Some(s) = child
                .try_wait()
                .map_err(|_| "Network request interrupted")?
            {
                break s;
            }
            std::thread::sleep(Duration::from_millis(45));
        };
        if !sent || !status.success() {
            return Err(
                "Could not reach the provider. Check the URL, network and local server.".into(),
            );
        }
        let bytes = reader.join().map_err(|_| "Incomplete response")?;
        let sep = bytes
            .iter()
            .rposition(|b| *b == b'\n')
            .ok_or("Invalid response")?;
        let (data, code) = (&bytes[..sep], &bytes[sep + 1..]);
        match code {
            b"200" => {
                serde_json::from_slice(data).map_err(|_| "Unexpected provider response".into())
            }
            b"401" | b"403" => Err("Access denied. Check the key and model permissions.".into()),
            b"429" => Err("Provider rate or billing limit reached".into()),
            _ => Err(format!(
                "Provider returned HTTP {}. Check the endpoint and model.",
                String::from_utf8_lossy(code)
            )),
        }
    }
    pub fn run(
        &self,
        prompt: &str,
        timeout: u64,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<AiCliResponse, String> {
        let start = Instant::now();
        let data = self.request(&self.credential(None)?, Some(prompt), timeout, cancel)?;
        let output = data["choices"][0]["message"]["content"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("No text returned by this model")?;
        Ok(AiCliResponse {
            cli_id: format!("api-{}", self.id),
            cli_name: self.name().into(),
            output: output.into(),
            stderr: String::new(),
            duration_ms: start.elapsed().as_millis() as u64,
            exit_code: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(endpoint: &str) -> Connection {
        Connection {
            id: "custom".into(),
            endpoint: endpoint.into(),
            keyed: true,
            model: "fixture".into(),
            additional: vec![],
        }
    }

    #[test]
    fn credentials_are_bound_to_provider_and_endpoint() {
        let a = fixture("https://one.example/v1");
        let b = fixture("https://two.example/v1");
        assert_ne!(a.account(), b.account());
        assert!(
            Connection {
                id: "openai".into(),
                ..a
            }
            .validate()
            .is_err()
        );
    }
    #[test]
    fn rejects_credentials_and_insecure_remote_urls() {
        for value in [
            "http://example.test",
            "file:///tmp/fixture",
            "https://secret@host.test",
            "https://host.test/?token=key",
            "https://host.test/#frag",
            "http://localhost.example",
        ] {
            assert!(fixture(value).validate().is_err(), "{value}");
        }
        let mut local = fixture("http://[::1]:1234/v1");
        local.keyed = false;
        assert!(local.validate().is_ok());
        local.endpoint = "https://models.example".into();
        assert!(local.validate().is_err());
    }
    #[test]
    fn preset_endpoints_are_valid() {
        for &(id, _, endpoint, _) in CATALOG.iter().filter(|p| !p.2.is_empty()) {
            assert!(
                Connection {
                    id: id.into(),
                    ..fixture(endpoint)
                }
                .validate()
                .is_ok(),
                "{id}"
            );
        }
    }
    #[test]
    fn cannot_inject_headers() {
        assert_eq!(
            fixture("https://example.test")
                .request("bad\nheader: x", None, 2, None)
                .unwrap_err(),
            "Invalid API key"
        );
    }
}
