//! Documents rendered by the local, read-only code panel.
use serde::Serialize;

const MAX_FILE_BYTES: usize = 4_000_000;

#[derive(Serialize)]
pub struct Document {
    pub id: u64,
    #[serde(skip)]
    pub root: std::path::PathBuf,
    pub path: String,
    pub language: &'static str,
    pub text: Option<String>,
    pub notice: Option<String>,
}

impl Document {
    pub fn file(id: u64, root: &std::path::Path, path: String) -> Self {
        let result = crate::files::workspace_path(root, &path)
            .and_then(|_| velox_core::git::read_checkout_text(root, &path, MAX_FILE_BYTES));
        let (text, notice) = match result {
            Ok(text) => (Some(text), None),
            Err(error) => (None, Some(error)),
        };
        Self {
            id,
            root: root.to_owned(),
            language: language(&path),
            path,
            text,
            notice,
        }
    }

    pub fn diff(
        id: u64,
        root: std::path::PathBuf,
        path: String,
        diff: &velox_core::git::FileDiff,
    ) -> Self {
        let binary = diff.text.lines().any(|line| line == "GIT binary patch");
        Self {
            id,
            root,
            path,
            language: "diff",
            text: (!binary).then(|| diff.text.clone()),
            notice: if binary {
                Some("This is a binary diff.".into())
            } else if diff.truncated {
                Some("The diff preview was truncated.".into())
            } else if diff.lossy {
                Some("The diff contains text outside UTF-8.".into())
            } else {
                None
            },
        }
    }

    pub fn selection(&self, first: usize, last: usize, text: &str) -> Option<String> {
        self.text.as_ref()?;
        if first == 0 || last < first || text.len() > 16_000 {
            return None;
        }
        let text = crate::changes::review_text(text)?;
        Some(format!(
            "Selected {} from {} (lines {first}–{last}):\n\n{text}",
            if self.language == "diff" {
                "diff"
            } else {
                "code"
            },
            self.path
        ))
    }
}

fn language(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "tsx" | "jsx" => "jsx",
        "ts" | "js" | "mjs" | "cjs" | "mts" | "cts" => "javascript",
        "css" => "css",
        "html" | "htm" => "html",
        "json" | "jsonc" => "json",
        "rs" => "rust",
        "py" | "pyi" => "python",
        "md" | "mdx" | "markdown" => "markdown",
        "sql" => "sql",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        _ => "text",
    }
}
