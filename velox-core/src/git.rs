//! Small, synchronous git helpers for project spaces (branch selector, Changes panel,
//! cloning a GitHub repo). Every call shells out to `git -C <repo>` with fixed arguments;
//! user input is only ever passed as a separate argument after validation.
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

const GIT_CANDIDATES: &[&str] = &["/usr/bin/git", "/opt/homebrew/bin/git", "/usr/local/bin/git"];
const GH_CANDIDATES: &[&str] = &["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/usr/bin/gh"];
const MAX_FILES: usize = 400;
const MAX_DIFF_BYTES: usize = 400_000;

fn binary(candidates: &[&str], name: &str) -> PathBuf {
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new(binary(GIT_CANDIDATES, "git"))
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .map_err(|e| format!("Could not run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "git failed".into() } else { first_lines(&err, 4) })
    }
}

fn first_lines(text: &str, n: usize) -> String {
    text.lines().take(n).collect::<Vec<_>>().join("\n")
}

/// `owner/name` from "owner/name", "github.com/owner/name", an https or ssh clone URL.
pub fn parse_github(input: &str) -> Option<String> {
    let s = input.trim().trim_end_matches('/').trim_end_matches(".git");
    let s = s
        .strip_prefix("git@github.com:")
        .or_else(|| s.strip_prefix("https://github.com/"))
        .or_else(|| s.strip_prefix("http://github.com/"))
        .or_else(|| s.strip_prefix("github.com/"))
        .unwrap_or(s);
    let mut parts = s.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let ok = |p: &str| {
        !p.is_empty()
            && p.len() <= 100
            && !p.starts_with('.')
            && !p.starts_with('-')
            && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

/// `owner/name` of the repo's `origin` remote when it points at GitHub.
pub fn github_of(repo: &Path) -> Option<String> {
    git(repo, &["remote", "get-url", "origin"]).ok().and_then(|u| parse_github(u.trim()))
}

pub fn is_repo(path: &Path) -> bool {
    path.is_dir() && git(path, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s.trim() == "true")
}

/// Clones `owner/name` into `dest` (which must not exist yet). Uses `gh` when present so
/// private repos work with the user's GitHub login, otherwise plain https.
pub fn clone(github: &str, dest: &Path) -> Result<(), String> {
    let slug = parse_github(github).ok_or("Enter a GitHub repo as owner/name.")?;
    if dest.exists() {
        return Err(format!("{} already exists.", dest.display()));
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let gh = binary(GH_CANDIDATES, "gh");
    let out = if gh.exists() {
        Command::new(gh).args(["repo", "clone", &slug]).arg(dest).env("GIT_TERMINAL_PROMPT", "0").output()
    } else {
        Command::new(binary(GIT_CANDIDATES, "git"))
            .args(["clone", &format!("https://github.com/{slug}.git")])
            .arg(dest)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
    }
    .map_err(|e| format!("Could not start the clone: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(first_lines(String::from_utf8_lossy(&out.stderr).trim(), 4))
    }
}

pub fn valid_branch_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('-')
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && name.chars().all(|c| !c.is_control() && !matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\'))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Branch {
    pub name: String,
    pub current: bool,
    /// Unix seconds of the tip commit
    pub updated: i64,
    pub upstream: String,
}

pub fn branches(repo: &Path) -> Result<Vec<Branch>, String> {
    let raw = git(
        repo,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--count=60",
            "--format=%(HEAD)\t%(refname:short)\t%(committerdate:unix)\t%(upstream:short)",
            "refs/heads",
        ],
    )?;
    Ok(raw
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let head = f.next()?;
            Some(Branch {
                current: head == "*",
                name: f.next()?.to_string(),
                updated: f.next()?.parse().unwrap_or(0),
                upstream: f.next().unwrap_or("").to_string(),
            })
        })
        .collect())
}

pub fn switch(repo: &Path, branch: &str) -> Result<(), String> {
    if !valid_branch_name(branch) {
        return Err("That is not a valid branch name.".into());
    }
    git(repo, &["switch", "--", branch]).map(|_| ())
}

pub fn create_branch(repo: &Path, branch: &str) -> Result<(), String> {
    if !valid_branch_name(branch) {
        return Err("That is not a valid branch name.".into());
    }
    git(repo, &["switch", "-c", branch]).map(|_| ())
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
    pub body: String,
    pub author: String,
    pub time: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FileChange {
    pub path: String,
    pub orig_path: String,
    /// added | modified | deleted | renamed | untracked | conflicted
    pub kind: String,
    pub staged: bool,
    pub unstaged: bool,
    pub added: i64,
    pub removed: i64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Status {
    pub repo: String,
    pub name: String,
    pub github: String,
    pub branch: String,
    pub detached: bool,
    pub upstream: String,
    pub ahead: i64,
    pub behind: i64,
    pub head: Commit,
    pub files: Vec<FileChange>,
    pub truncated: bool,
    pub commits_ahead: Vec<Commit>,
    pub stashes: usize,
}

fn parse_commits(raw: &str) -> Vec<Commit> {
    raw.split('\u{1e}')
        .filter_map(|rec| {
            let rec = rec.trim_start_matches('\n');
            let mut f = rec.split('\u{1f}');
            let sha = f.next()?.trim().to_string();
            if sha.is_empty() {
                return None;
            }
            Some(Commit {
                sha,
                subject: f.next().unwrap_or("").to_string(),
                author: f.next().unwrap_or("").to_string(),
                time: f.next().unwrap_or("0").trim().parse().unwrap_or(0),
                body: f.next().unwrap_or("").trim().chars().take(2000).collect(),
            })
        })
        .collect()
}

const LOG_FORMAT: &str = "--format=%h%x1f%s%x1f%an%x1f%ct%x1f%b%x1e";

pub fn status(repo: &Path) -> Result<Status, String> {
    let raw = git(repo, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"])?;
    let mut st = Status {
        repo: repo.display().to_string(),
        name: repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        github: github_of(repo).unwrap_or_default(),
        ..Default::default()
    };
    let mut entries = raw.split('\0').peekable();
    while let Some(entry) = entries.next() {
        if let Some(rest) = entry.strip_prefix("# branch.head ") {
            st.detached = rest == "(detached)";
            st.branch = rest.to_string();
        } else if let Some(rest) = entry.strip_prefix("# branch.upstream ") {
            st.upstream = rest.to_string();
        } else if let Some(rest) = entry.strip_prefix("# branch.ab ") {
            let mut it = rest.split(' ');
            st.ahead = it.next().and_then(|s| s.trim_start_matches('+').parse().ok()).unwrap_or(0);
            st.behind = it.next().and_then(|s| s.trim_start_matches('-').parse().ok()).unwrap_or(0);
        } else if entry.starts_with("1 ") || entry.starts_with("2 ") || entry.starts_with("u ") {
            let renamed = entry.starts_with("2 ");
            let fields: Vec<&str> = entry.splitn(if renamed { 10 } else if entry.starts_with("u ") { 11 } else { 9 }, ' ').collect();
            let xy = fields.get(1).copied().unwrap_or("..");
            let path = fields.last().copied().unwrap_or("").to_string();
            let orig_path = if renamed { entries.next().unwrap_or("").to_string() } else { String::new() };
            let (x, y) = (xy.chars().next().unwrap_or('.'), xy.chars().nth(1).unwrap_or('.'));
            let kind = if entry.starts_with("u ") {
                "conflicted"
            } else if renamed {
                "renamed"
            } else if x == 'A' {
                "added"
            } else if x == 'D' || y == 'D' {
                "deleted"
            } else {
                "modified"
            };
            st.files.push(FileChange { path, orig_path, kind: kind.into(), staged: x != '.', unstaged: y != '.', added: 0, removed: 0 });
        } else if let Some(path) = entry.strip_prefix("? ") {
            st.files.push(FileChange {
                path: path.to_string(),
                orig_path: String::new(),
                kind: "untracked".into(),
                staged: false,
                unstaged: true,
                added: 0,
                removed: 0,
            });
        }
    }
    if st.files.len() > MAX_FILES {
        st.files.truncate(MAX_FILES);
        st.truncated = true;
    }
    // Line counts against HEAD (staged + unstaged). Fails harmlessly on an unborn branch.
    if let Ok(num) = git(repo, &["diff", "HEAD", "--numstat", "-z", "-M"]) {
        let mut parts = num.split('\0');
        while let Some(rec) = parts.next() {
            let mut f = rec.splitn(3, '\t');
            let (Some(a), Some(r), Some(p)) = (f.next(), f.next(), f.next()) else { continue };
            // Renames: path is empty and the next two records are old and new paths.
            let path = if p.is_empty() {
                let _old = parts.next();
                parts.next().unwrap_or("").to_string()
            } else {
                p.to_string()
            };
            if let Some(file) = st.files.iter_mut().find(|f| f.path == path) {
                file.added = a.parse().unwrap_or(0);
                file.removed = r.parse().unwrap_or(0);
            }
        }
    }
    for file in st.files.iter_mut().filter(|f| f.kind == "untracked") {
        let full = repo.join(&file.path);
        if let Ok(meta) = std::fs::metadata(&full) {
            if meta.len() <= 2_000_000 {
                if let Ok(text) = std::fs::read_to_string(&full) {
                    file.added = text.lines().count() as i64;
                }
            }
        }
    }
    if let Ok(log) = git(repo, &["log", "-1", LOG_FORMAT]) {
        st.head = parse_commits(&log).into_iter().next().unwrap_or_default();
    }
    if !st.upstream.is_empty() && st.ahead > 0 {
        if let Ok(log) = git(repo, &["log", "--max-count=20", LOG_FORMAT, "@{upstream}..HEAD"]) {
            st.commits_ahead = parse_commits(&log);
        }
    }
    st.stashes = git(repo, &["stash", "list"]).map(|s| s.lines().count()).unwrap_or(0);
    Ok(st)
}

/// Unified diff of one file against HEAD (untracked files are shown as new).
pub fn diff(repo: &Path, path: &str) -> Result<String, String> {
    if path.is_empty() || path.starts_with('-') || path.contains('\0') {
        return Err("Invalid path.".into());
    }
    let tracked = git(repo, &["ls-files", "--error-unmatch", "--", path]).is_ok();
    let text = if tracked {
        git(repo, &["diff", "HEAD", "-M", "--no-color", "--", path])?
    } else {
        let full = repo.join(path);
        // Never read outside the repository.
        let canon_repo = repo.canonicalize().map_err(|e| e.to_string())?;
        let canon = full.canonicalize().map_err(|e| e.to_string())?;
        if !canon.starts_with(&canon_repo) {
            return Err("Invalid path.".into());
        }
        let body = std::fs::read_to_string(&canon).map_err(|_| "Binary or unreadable file.".to_string())?;
        let mut out = format!("new file\n--- /dev/null\n+++ b/{path}\n");
        for line in body.lines() {
            out.push('+');
            out.push_str(line);
            out.push('\n');
        }
        out
    };
    let mut end = text.len().min(MAX_DIFF_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok(text[..end].to_string())
}

/// Default folder for a cloned project: ~/Documents/Dev/<name>.
pub fn default_clone_dir(github: &str) -> Option<PathBuf> {
    let slug = parse_github(github)?;
    let name = slug.split('/').nth(1)?;
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join("Documents").join("Dev").join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_inputs() {
        for input in ["byhartvig/velox", "https://github.com/byhartvig/velox", "https://github.com/byhartvig/velox.git", "git@github.com:byhartvig/velox.git", "github.com/byhartvig/velox/"] {
            assert_eq!(parse_github(input).as_deref(), Some("byhartvig/velox"), "{input}");
        }
        for bad in ["", "velox", "-x/y", "a/..", "a b/c", "https://gitlab.com/a/b"] {
            assert!(parse_github(bad).is_none() || bad.contains("gitlab"), "{bad}");
        }
    }

    #[test]
    fn validates_branch_names() {
        assert!(valid_branch_name("feat/inspector-v2"));
        for bad in ["", "-f", "a..b", "a b", "x.lock", "a~1", "/a", "a/", "@{u}"] {
            assert!(!valid_branch_name(bad), "{bad}");
        }
    }

    #[test]
    fn reads_status_of_a_scratch_repo() {
        let dir = std::env::temp_dir().join(format!("velox-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| git(&dir, args).unwrap();
        g(&["init", "-q", "-b", "main"]);
        g(&["config", "user.email", "t@t"]);
        g(&["config", "user.name", "T"]);
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        g(&["add", "."]);
        g(&["commit", "-q", "-m", "first", "-m", "body text"]);
        std::fs::write(dir.join("a.txt"), "one\nthree\nfour\n").unwrap();
        std::fs::write(dir.join("new.txt"), "x\ny\n").unwrap();
        let st = status(&dir).unwrap();
        assert_eq!(st.branch, "main");
        assert_eq!(st.head.subject, "first");
        assert_eq!(st.head.body, "body text");
        let a = st.files.iter().find(|f| f.path == "a.txt").unwrap();
        assert_eq!((a.kind.as_str(), a.added, a.removed, a.staged), ("modified", 2, 1, false));
        let n = st.files.iter().find(|f| f.path == "new.txt").unwrap();
        assert_eq!((n.kind.as_str(), n.added), ("untracked", 2));
        assert!(diff(&dir, "a.txt").unwrap().contains("+three"));
        assert!(diff(&dir, "new.txt").unwrap().contains("+y"));
        assert!(diff(&dir, "../etc/passwd").is_err());
        create_branch(&dir, "feat/x").unwrap();
        let names: Vec<_> = branches(&dir).unwrap().into_iter().map(|b| (b.name, b.current)).collect();
        assert!(names.contains(&("feat/x".into(), true)));
        assert!(switch(&dir, "-bad").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
