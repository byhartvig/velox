//! Small, synchronous git helpers for project spaces (branch selector, Changes panel,
//! cloning a GitHub repo). Every call shells out to `git -C <repo>` with fixed arguments;
//! user input is only ever passed as a separate argument after validation.
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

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

fn git_command(repo: &Path) -> Command {
    let mut command = Command::new(binary(GIT_CANDIDATES, "git"));
    command.arg("-C").arg(repo).arg("--literal-pathspecs")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C");
    for name in [
        "GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE",
    ] {
        command.env_remove(name);
    }
    command
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    command_output(git_command(repo).args(args), "git")
}

fn command_output(command: &mut Command, name: &str) -> Result<String, String> {
    let out = command.stdin(Stdio::null()).output().map_err(|e| format!("Could not run {name}: {e}"))?;
    output_text(out, name)
}

fn output_text(out: Output, name: &str) -> Result<String, String> {
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(if err.trim().is_empty() { format!("{name} failed") } else { first_lines(err.trim(), 4) })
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

/// Current branch name (or "HEAD" when detached), cheap enough for a list of projects.
pub fn current_branch(repo: &Path) -> Option<String> {
    git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GithubRepo {
    /// owner/name
    pub slug: String,
    pub description: String,
    pub private: bool,
    /// ISO 8601 time of the last push
    pub pushed: String,
}

/// Repos the signed-in `gh` user owns, collaborates on or reaches through an org,
/// most recently pushed first.
pub fn github_repos() -> Result<Vec<GithubRepo>, String> {
    let gh = binary(GH_CANDIDATES, "gh");
    if !gh.exists() {
        return Err("Install the GitHub CLI (gh) and run gh auth login to list your repos.".into());
    }
    let out = Command::new(gh)
        .args([
            "api",
            "user/repos?sort=pushed&per_page=100&affiliation=owner,collaborator,organization_member",
            "--jq",
            r#".[] | [.full_name, (.private|tostring), .pushed_at, ((.description // "") | gsub("[\t\n]"; " "))] | @tsv"#,
        ])
        .env("GH_PROMPT_DISABLED", "1")
        .output()
        .map_err(|e| format!("Could not run gh: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(if err.contains("auth login") || err.contains("401") {
            "Sign in to GitHub first: run gh auth login in a terminal.".into()
        } else {
            first_lines(err.trim(), 2)
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let slug = parse_github(f.next()?)?;
            Some(GithubRepo {
                slug,
                private: f.next() == Some("true"),
                pushed: f.next().unwrap_or("").to_string(),
                description: f.next().unwrap_or("").chars().take(200).collect(),
            })
        })
        .collect())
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
    pub staged_kind: &'static str,
    pub unstaged_kind: &'static str,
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
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub commits_ahead: Vec<Commit>,
    pub stashes: usize,
    pub revision: String,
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

fn side_kind(code: char, conflicted: bool) -> &'static str {
    if conflicted {
        return "conflicted";
    }
    match code {
        'A' => "added",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'T' => "type changed",
        _ => "modified",
    }
}

pub fn status(repo: &Path) -> Result<Status, String> {
    let raw = porcelain(repo)?;
    let mut st = Status {
        repo: repo.display().to_string(),
        name: repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        github: github_of(repo).unwrap_or_default(),
        revision: status_revision(&raw),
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
            let conflict = kind == "conflicted";
            st.files.push(FileChange {
                path, orig_path, kind: kind.into(), staged: x != '.', unstaged: y != '.',
                staged_kind: side_kind(x, conflict), unstaged_kind: side_kind(y, conflict),
                added: 0, removed: 0,
            });
        } else if let Some(path) = entry.strip_prefix("? ") {
            st.files.push(FileChange {
                path: path.to_string(),
                orig_path: String::new(),
                kind: "untracked".into(),
                staged: false,
                unstaged: true,
                staged_kind: "",
                unstaged_kind: "new",
                added: 0,
                removed: 0,
            });
        }
    }
    st.staged_count = st.files.iter().filter(|file| file.staged).count();
    st.unstaged_count = st.files.iter().filter(|file| file.unstaged).count();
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
        if let Ok(text) = read_checkout_text(repo, &file.path, 2_000_000) {
            file.added = text.lines().count() as i64;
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

/// Resolve the selected worktree, including linked worktrees and workspace subfolders.
pub fn checkout(repo: &Path) -> Result<PathBuf, String> {
    let root = git(repo, &["rev-parse", "--show-toplevel"])?;
    Path::new(root.strip_suffix('\n').unwrap_or(&root)).canonicalize().map_err(|e| e.to_string())
}

pub fn valid_checkout_path(path: &str) -> bool {
    !path.is_empty() && path.len() <= 4096 && !path.contains(['\0', '\u{fffd}'])
        && path.split('/').all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

/// Refuse symlinks at every component. Requiring the canonical relative path to
/// match the input also keeps resolution independent of Git pathspec syntax.
pub fn checkout_path(repo: &Path, path: &str) -> Result<PathBuf, String> {
    if !valid_checkout_path(path) {
        return Err("Invalid checkout path.".into());
    }
    let repo = repo.canonicalize().map_err(|e| e.to_string())?;
    let full = repo.join(path);
    let canonical = full.canonicalize().map_err(|e| format!("File unavailable: {e}"))?;
    if canonical != full {
        return Err("Symbolic links cannot be opened in the checkout.".into());
    }
    Ok(canonical)
}

pub fn read_checkout_text(repo: &Path, path: &str, limit: usize) -> Result<String, String> {
    let full = checkout_path(repo, path)?;
    let meta = std::fs::symlink_metadata(&full).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Only regular files can be opened.".into());
    }
    if meta.len() > limit as u64 {
        return Err(format!("This file exceeds the {} MB preview limit.", limit.div_ceil(1_000_000)));
    }
    let mut data = Vec::new();
    std::fs::File::open(full).map_err(|e| e.to_string())?.take(limit as u64 + 1)
        .read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() > limit {
        return Err("The file grew beyond the preview limit.".into());
    }
    if data.contains(&0) {
        return Err("This is a binary file.".into());
    }
    String::from_utf8(data).map_err(|_| "This file is binary or uses an unsupported text encoding.".into())
}

pub fn listed_files(repo: &Path) -> Result<Vec<String>, String> {
    let output = git(repo, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    let mut paths: Vec<_> = output.split('\0').filter(|path| valid_checkout_path(path)).map(str::to_owned).collect();
    paths.sort_unstable();
    paths.dedup();
    Ok(paths)
}

/// Changed paths for the explorer without line counts, commit history or network calls.
pub fn file_markers(repo: &Path) -> Result<std::collections::HashMap<String, &'static str>, String> {
    let raw = porcelain(repo)?;
    let mut markers = std::collections::HashMap::new();
    let mut entries = raw.split('\0');
    while let Some(entry) = entries.next() {
        let marker = if let Some(path) = entry.strip_prefix("? ") {
            Some((path, "new"))
        } else if entry.starts_with("1 ") || entry.starts_with("2 ") || entry.starts_with("u ") {
            let renamed = entry.starts_with("2 ");
            let conflicted = entry.starts_with("u ");
            let mut fields = entry.splitn(if renamed { 10 } else if conflicted { 11 } else { 9 }, ' ');
            let xy = fields.nth(1).unwrap_or("");
            let path = fields.last().unwrap_or("");
            if renamed {
                entries.next();
            }
            Some((path, if xy.starts_with('A') { "new" } else { "modified" }))
        } else {
            None
        };
        if let Some((path, marker)) = marker.filter(|(path, _)| valid_checkout_path(path)) {
            markers.insert(path.to_owned(), marker);
        }
    }
    Ok(markers)
}

fn porcelain(repo: &Path) -> Result<String, String> {
    git(repo, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"])
}

fn status_revision(raw: &str) -> String {
    let mut hash = DefaultHasher::new();
    raw.hash(&mut hash);
    format!("{:016x}", hash.finish())
}

pub fn check_revision(repo: &Path, expected: &str) -> Result<(), String> {
    if status_revision(&porcelain(repo)?) != expected {
        return Err("The checkout changed. Review the refreshed Changes panel and try again.".into());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiffSide {
    Staged,
    Unstaged,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileDiff {
    pub text: String,
    /// Line offsets of hunks that can be applied independently.
    pub hunks: Vec<usize>,
    pub truncated: bool,
    pub lossy: bool,
    #[serde(skip)]
    fingerprint: u64,
}

fn file_paths(file: &FileChange) -> Result<Vec<&str>, String> {
    if !valid_checkout_path(&file.path) || (!file.orig_path.is_empty() && !valid_checkout_path(&file.orig_path)) {
        return Err("Invalid checkout path.".into());
    }
    let mut paths = vec![file.path.as_str()];
    if !file.orig_path.is_empty() {
        paths.push(&file.orig_path);
    }
    Ok(paths)
}

fn file_patch(repo: &Path, file: &FileChange, side: DiffSide) -> Result<(String, bool, bool, u64), String> {
    let paths = file_paths(file)?;
    let mut args = vec!["-c", "core.quotePath=true", "diff", "--no-ext-diff", "--no-textconv",
        "--no-color", "--no-relative", "--src-prefix=a/", "--dst-prefix=b/", "--binary",
        "--diff-algorithm=myers", "--no-indent-heuristic", "--unified=3", "--submodule=short"];
    let untracked = file.kind == "untracked";
    if untracked {
        let path = checkout_path(repo, &file.path)?;
        let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !metadata.is_file() {
            return Err("Diffs are available for regular files.".into());
        }
        args.extend(["--no-index", "--", "/dev/null", &file.path]);
    } else {
        if side == DiffSide::Staged {
            args.push("--cached");
        }
        args.extend(["--find-renames", "--"]);
        args.extend(paths);
    }
    let mut child = git_command(repo).args(args).stdin(Stdio::null())
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let stderr = child.stderr.take().ok_or("Could not read Git stderr.")?;
    let errors = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let mut reader = std::io::BufReader::new(stderr);
        let _ = (&mut reader).take(16_384).read_to_end(&mut bytes);
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
        bytes
    });
    let mut stdout = child.stdout.take().ok_or("Could not read Git stdout.")?;
    let mut preview = Vec::new();
    let mut hash = DefaultHasher::new();
    let mut buffer = [0; 8192];
    let mut used = 0;
    let mut truncated = false;
    let read = loop {
        match stdout.read(&mut buffer[used..]) {
            Ok(0) => {
                hash.write(&buffer[..used]);
                break Ok(());
            }
            Ok(count) => {
                let keep = count.min(MAX_DIFF_BYTES - preview.len());
                preview.extend_from_slice(&buffer[used..used + keep]);
                truncated |= keep < count;
                used += count;
                if used == buffer.len() {
                    hash.write(&buffer);
                    used = 0;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => break Err(error.to_string()),
        }
    };
    if read.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let stderr = errors.join().unwrap_or_default();
    read?;
    if !(status.success() || untracked && status.code() == Some(1)) {
        let error = String::from_utf8_lossy(&stderr);
        return Err(if error.trim().is_empty() { "Git could not load the diff.".into() } else { first_lines(error.trim(), 4) });
    }
    if let Err(error) = std::str::from_utf8(&preview) {
        if truncated && error.error_len().is_none() {
            preview.truncate(error.valid_up_to());
        }
    }
    let decoded = String::from_utf8_lossy(&preview);
    let lossy = matches!(decoded, std::borrow::Cow::Owned(_));
    Ok((decoded.into_owned(), truncated, lossy, hash.finish()))
}

pub fn diff_for_side(repo: &Path, file: &FileChange, side: DiffSide) -> Result<FileDiff, String> {
    let (text, truncated, lossy, fingerprint) = file_patch(repo, file, side)?;
    let header = text.split("\n@@ ").next().unwrap_or("");
    let structural = header.lines().any(|line| line.starts_with("old mode") || line.starts_with("rename ")
        || line.starts_with("copy ") || line.ends_with(" 160000"));
    let hunks = if truncated || lossy || structural || file.kind == "conflicted" || !file.orig_path.is_empty()
        || text.lines().filter(|l| l.starts_with("diff --git ")).count() != 1
    {
        Vec::new()
    } else {
        text.lines().enumerate().filter(|(_, l)| l.starts_with("@@ ")).map(|(i, _)| i).collect()
    };
    Ok(FileDiff { text, hunks, truncated, lossy, fingerprint })
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileAction {
    Stage,
    Unstage,
    Discard,
}

/// Whole-file actions use literal pathspecs. Hunk actions apply only a freshly
/// regenerated patch that matches the exact diff shown to the user.
pub fn change_file(
    repo: &Path,
    revision: &str,
    file: &FileChange,
    side: DiffSide,
    action: FileAction,
    hunk: Option<usize>,
    displayed: Option<&FileDiff>,
) -> Result<(), String> {
    let allowed = match (side, action) {
        (DiffSide::Staged, FileAction::Unstage) => file.staged,
        (DiffSide::Unstaged, FileAction::Stage) => file.unstaged,
        (DiffSide::Unstaged, FileAction::Discard) => file.unstaged && file.kind != "conflicted",
        _ => false,
    };
    if !allowed {
        return Err("This action is unavailable for that change.".into());
    }
    check_revision(repo, revision)?;
    let paths = file_paths(file)?;
    let fresh = if displayed.is_some() || hunk.is_some() || matches!(action, FileAction::Discard) {
        let shown = displayed.ok_or("Open the diff and review it before applying this action.")?;
        let fresh = diff_for_side(repo, file, side)?;
        if fresh.fingerprint != shown.fingerprint {
            return Err("The file changed. Open the refreshed diff and try again.".into());
        }
        Some(fresh)
    } else {
        None
    };
    if let Some(hunk) = hunk {
        let fresh = fresh.ok_or("Open the diff first.")?;
        let position = fresh.hunks.iter().position(|&i| i == hunk).ok_or("That hunk is unavailable.")?;
        let lines: Vec<_> = fresh.text.split_inclusive('\n').collect();
        let end = fresh.hunks.get(position + 1).copied().unwrap_or(lines.len());
        let patch = [lines[..fresh.hunks[0]].concat(), lines[hunk..end].concat()].concat();
        let mut args = vec!["apply", "--whitespace=nowarn"];
        match action {
            FileAction::Stage => args.push("--cached"),
            FileAction::Unstage => args.extend(["--cached", "--reverse"]),
            FileAction::Discard => args.push("--reverse"),
        }
        let mut child = git_command(repo).args(args).arg("-").stdin(Stdio::piped())
            .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let written = child.stdin.take().ok_or("Could not open Git stdin.")?
            .write_all(patch.as_bytes());
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        output_text(out, "git")?;
        written.map_err(|e| e.to_string())?;
        return Ok(());
    }
    let mut args = match action {
        FileAction::Stage => vec!["add", "-A", "--"],
        FileAction::Unstage if git(repo, &["rev-parse", "--verify", "HEAD"]).is_err() => {
            vec!["rm", "--cached", "-f", "--"]
        }
        FileAction::Unstage => vec!["restore", "--staged", "--"],
        FileAction::Discard if file.kind == "untracked" => {
            return std::fs::remove_file(checkout_path(repo, &file.path)?).map_err(|e| e.to_string());
        }
        FileAction::Discard => vec!["restore", "--worktree", "--no-recurse-submodules", "--"],
    };
    if side == DiffSide::Unstaged && file.staged {
        args.push(&file.path);
    } else {
        args.extend(paths);
    }
    git(repo, &args).map(|_| ())
}

/// Combined diff for existing consumers.
pub fn diff(repo: &Path, path: &str) -> Result<String, String> {
    if !valid_checkout_path(path) {
        return Err("Invalid checkout path.".into());
    }
    let repo = checkout(repo)?;
    let text = if git(&repo, &["ls-files", "--error-unmatch", "--", path]).is_ok() {
        let base = git(&repo, &["rev-parse", "--verify", "HEAD"]).is_ok();
        let mut args = vec!["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
        args.push(if base { "HEAD" } else { "--cached" });
        args.extend(["--", path]);
        git(&repo, &args)?
    } else {
        let file = FileChange { path: path.into(), orig_path: String::new(), kind: "untracked".into(),
            staged: false, unstaged: true, staged_kind: "", unstaged_kind: "new", added: 0, removed: 0 };
        return diff_for_side(&repo, &file, DiffSide::Unstaged).map(|d| d.text);
    };
    let mut end = text.len().min(MAX_DIFF_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok(text[..end].to_owned())
}

pub fn commit(repo: &Path, revision: &str, message: &str, amend: bool) -> Result<(), String> {
    if message.trim().is_empty() || message.len() > 32_000 || message.contains('\0') {
        return Err("Enter a commit message of up to 32 KB.".into());
    }
    check_revision(repo, revision)?;
    let mut args = vec!["commit", "--message", message];
    if amend {
        args.push("--amend");
    }
    git(repo, &args).map(|_| ())
}

fn branch_remote(repo: &Path, branch: &str) -> Result<(String, String), String> {
    if !valid_branch_name(branch) {
        return Err("Switch to a local branch first.".into());
    }
    let remote = git(repo, &["config", "--get", &format!("branch.{branch}.remote")])
        .map(|r| r.trim().to_owned()).unwrap_or_else(|_| "origin".into());
    let target = git(repo, &["config", "--get", &format!("branch.{branch}.merge")])
        .map(|r| r.trim().to_owned()).unwrap_or_else(|_| format!("refs/heads/{branch}"));
    if remote.starts_with('-') || remote.is_empty() || remote == "."
        || !git(repo, &["remote"])?.lines().any(|r| r == remote)
        || !target.strip_prefix("refs/heads/").is_some_and(valid_branch_name)
    {
        return Err("Configure a remote for this branch first.".into());
    }
    Ok((remote, target))
}

pub fn push(repo: &Path, revision: &str, status: &Status) -> Result<(), String> {
    check_revision(repo, revision)?;
    let (remote, target) = branch_remote(repo, &status.branch)?;
    let refspec = format!("refs/heads/{}:{target}", status.branch);
    let mut args = vec!["push"];
    if status.upstream.is_empty() {
        args.push("--set-upstream");
    }
    args.extend(["--", &remote, &refspec]);
    git(repo, &args).map(|_| ())
}

pub fn fetch(repo: &Path) -> Result<(), String> {
    git(repo, &["fetch", "--all"]).map(|_| ())
}

pub fn pull(repo: &Path, revision: &str, status: &Status) -> Result<(), String> {
    check_revision(repo, revision)?;
    if status.upstream.is_empty() {
        return Err("Set an upstream before pulling.".into());
    }
    let (remote, target) = branch_remote(repo, &status.branch)?;
    git(repo, &["pull", "--ff-only", "--", &remote, &target]).map(|_| ())
}

#[derive(Debug, Clone, Serialize)]
pub struct PrDraft {
    pub title: String,
    pub body: String,
}

pub fn pr_draft(repo: &Path, status: &Status) -> Result<PrDraft, String> {
    let (remote, _) = branch_remote(repo, &status.branch)?;
    let default_ref = format!("refs/remotes/{remote}/HEAD");
    let base = git(repo, &["symbolic-ref", "--quiet", &default_ref]).map(|s| s.trim().to_owned())
        .ok().or_else(|| ["main", "master"].iter().find_map(|branch| {
            let reference = format!("refs/remotes/{remote}/{branch}");
            git(repo, &["show-ref", "--verify", &reference]).ok().map(|_| reference)
        }));
    let range = base.as_deref().map(|base| format!("{base}..HEAD")).unwrap_or_else(|| "HEAD".into());
    let commits = parse_commits(&git(repo, &["log", "--max-count=25", LOG_FORMAT, &range])?);
    let first = commits.last().ok_or("This branch has no commits ahead of the default branch.")?;
    let body = if commits.len() == 1 { first.body.clone() } else {
        commits.iter().rev().map(|c| format!("- {}", c.subject)).collect::<Vec<_>>().join("\n")
    };
    Ok(PrDraft { title: first.subject.clone(), body })
}

fn github_cli(repo: &Path, args: &[&str]) -> Result<String, String> {
    command_output(Command::new(binary(GH_CANDIDATES, "gh")).current_dir(repo)
        .env("GH_PROMPT_DISABLED", "1").args(args), "gh")
}

fn pr_target(repo: &Path, status: &Status) -> Result<(String, String), String> {
    let (remote, target) = branch_remote(repo, &status.branch)?;
    let url = git(repo, &["remote", "get-url", "--", &remote])?;
    let url = url.trim();
    let slug = if let Some(path) = url.strip_prefix("git@github.com:") {
        parse_github(path)
    } else {
        url::Url::parse(url).ok()
            .filter(|url| url.host_str() == Some("github.com") && matches!(url.scheme(), "https" | "ssh"))
            .and_then(|url| parse_github(url.path().trim_start_matches('/')))
    }.ok_or("This branch needs a GitHub remote.")?;
    Ok((slug, target.trim_start_matches("refs/heads/").to_owned()))
}

pub fn create_draft_pr(repo: &Path, revision: &str, status: &Status, title: &str, body: &str) -> Result<(), String> {
    check_revision(repo, revision)?;
    if status.upstream.is_empty() || status.ahead != 0 || status.behind != 0 {
        return Err("Push the branch and bring it up to date before creating a pull request.".into());
    }
    if title.trim().is_empty() || title.len() > 1000 || body.len() > 32_000 || title.contains('\0') || body.contains('\0') {
        return Err("Enter a title and a body of up to 32 KB.".into());
    }
    let (remote, reference) = branch_remote(repo, &status.branch)?;
    let head_oid = git(repo, &["rev-parse", "--verify", "HEAD"])?;
    let published = git(repo, &["ls-remote", "--exit-code", "--refs", "--", &remote, &reference])?;
    if published.split_whitespace().next() != Some(head_oid.trim()) {
        return Err("The remote branch has changed. Fetch and review it before creating a pull request.".into());
    }
    let (slug, head) = pr_target(repo, status)?;
    github_cli(repo, &["pr", "create", "--draft", "--repo", &slug, "--head", &head,
        "--title", title, "--body", body]).map(|_| ())
}

pub fn pr_status(repo: &Path, status: &Status) -> Result<Option<serde_json::Value>, String> {
    let (slug, head) = pr_target(repo, status)?;
    let result = github_cli(repo, &["pr", "view", "--repo", &slug,
        "--json", "number,title,url,isDraft,state,reviewDecision,statusCheckRollup,headRefOid", "--", &head]);
    match result {
        Ok(json) => serde_json::from_str(&json).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.contains("no pull requests found") => Ok(None),
        Err(e) => Err(e),
    }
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

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "velox-git-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            ));
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn repo(&self) -> PathBuf {
            let repo = self.0.join("checkout");
            std::fs::create_dir(&repo).unwrap();
            for args in [
                &["init", "-q", "-b", "main"][..],
                &["config", "user.email", "t@t"],
                &["config", "user.name", "T"],
                &["config", "commit.gpgsign", "false"],
                &["config", "core.hooksPath", "/dev/null"],
            ] {
                git(&repo, args).unwrap();
            }
            repo
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn change(
        repo: &Path,
        path: &str,
        side: DiffSide,
        action: FileAction,
        hunk: Option<usize>,
    ) -> Result<(), String> {
        let st = status(repo)?;
        let file = st.files.iter().find(|f| f.path == path).expect("changed file");
        let diff = diff_for_side(repo, file, side).ok();
        change_file(repo, &st.revision, file, side, action, hunk, diff.as_ref())
    }

    #[test]
    fn stages_and_reverses_individual_hunks() {
        let scratch = Scratch::new();
        let repo = scratch.repo();
        let path = "log[1]*.txt";
        let original = (1..=35).map(|i| format!("line {i}\n")).collect::<String>();
        std::fs::write(repo.join(path), &original).unwrap();
        git(&repo, &["add", "--", path]).unwrap();
        git(&repo, &["commit", "-m", "base"]).unwrap();
        let edited = original.replace("line 2\n", "second\n").replace("line 30\n", "thirtieth\n");
        std::fs::write(repo.join(path), &edited).unwrap();

        let st = status(&repo).unwrap();
        let diff = diff_for_side(&repo, &st.files[0], DiffSide::Unstaged).unwrap();
        assert_eq!(diff.hunks.len(), 2);
        change(&repo, path, DiffSide::Unstaged, FileAction::Stage, Some(diff.hunks[1])).unwrap();
        let st = status(&repo).unwrap();
        let file = &st.files[0];
        assert!(file.staged && file.unstaged);
        let staged = diff_for_side(&repo, file, DiffSide::Staged).unwrap();
        assert!(staged.text.contains("+thirtieth") && !staged.text.contains("+second"));
        let worktree = diff_for_side(&repo, file, DiffSide::Unstaged).unwrap();
        change(&repo, path, DiffSide::Unstaged, FileAction::Discard, Some(worktree.hunks[0])).unwrap();
        assert_eq!(std::fs::read_to_string(repo.join(path)).unwrap(), original.replace("line 30\n", "thirtieth\n"));
        change(&repo, path, DiffSide::Staged, FileAction::Unstage, Some(staged.hunks[0])).unwrap();
        assert!(!status(&repo).unwrap().files[0].staged);
        change(&repo, path, DiffSide::Unstaged, FileAction::Discard, None).unwrap();
        assert_eq!(std::fs::read_to_string(repo.join(path)).unwrap(), original);
    }

    #[test]
    fn handles_unborn_index_untracked_hunks_and_stale_discard() {
        let scratch = Scratch::new();
        let repo = scratch.repo();
        let path = "-new.txt";
        std::fs::write(repo.join(path), "first\n").unwrap();
        let stale = status(&repo).unwrap();
        let old = diff_for_side(&repo, &stale.files[0], DiffSide::Unstaged).unwrap();
        let hunk = old.hunks[0];
        std::fs::write(repo.join(path), "later\n").unwrap();
        assert!(change_file(&repo, &stale.revision, &stale.files[0], DiffSide::Unstaged,
            FileAction::Discard, None, Some(&old)).is_err());
        assert_eq!(std::fs::read_to_string(repo.join(path)).unwrap(), "later\n");
        change(&repo, path, DiffSide::Unstaged, FileAction::Stage, Some(hunk)).unwrap();
        assert!(status(&repo).unwrap().files[0].staged);
        change(&repo, path, DiffSide::Staged, FileAction::Unstage, None).unwrap();
        change(&repo, path, DiffSide::Unstaged, FileAction::Discard, Some(hunk)).unwrap();
        assert!(!repo.join(path).exists());
    }

    #[test]
    fn handles_staged_rename_without_disturbing_worktree() {
        let scratch = Scratch::new();
        let repo = scratch.repo();
        std::fs::write(repo.join("old.txt"), "file content\n").unwrap();
        git(&repo, &["add", "."]).unwrap();
        git(&repo, &["commit", "-m", "base"]).unwrap();
        git(&repo, &["mv", "old.txt", "new.txt"]).unwrap();
        std::fs::write(repo.join("new.txt"), "worktree edit\n").unwrap();
        change(&repo, "new.txt", DiffSide::Staged, FileAction::Unstage, None).unwrap();
        assert!(status(&repo).unwrap().files.iter().all(|f| !f.staged));
        assert_eq!(std::fs::read_to_string(repo.join("new.txt")).unwrap(), "worktree edit\n");
    }

    #[test]
    fn lists_visible_files_and_refuses_paths_outside_the_checkout() {
        let scratch = Scratch::new();
        let repo = scratch.repo();
        std::fs::write(repo.join(".gitignore"), "ignored.txt\n").unwrap();
        std::fs::write(repo.join("ignored.txt"), "ignore").unwrap();
        std::fs::write(repo.join("visible.txt"), "visible").unwrap();
        let outside = scratch.0.join("outside.txt");
        std::fs::write(&outside, "outside").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, repo.join("link.txt")).unwrap();
            assert!(read_checkout_text(&repo, "link.txt", 100).is_err());
        }
        let paths = listed_files(&repo).unwrap();
        assert!(paths.iter().any(|path| path == "visible.txt"));
        assert!(!paths.iter().any(|path| path == "ignored.txt"));
        assert!(read_checkout_text(&repo, "../outside.txt", 100).is_err());
        assert!(read_checkout_text(&repo, ".git/config", 100).is_err());
        assert!(read_checkout_text(&repo, "visible.txt", 3).is_err());
        std::fs::write(repo.join("visible.txt"), b"a\0b").unwrap();
        assert!(read_checkout_text(&repo, "visible.txt", 100).is_err());
    }

    #[test]
    fn commits_amends_pushes_fetches_and_fast_forwards_with_a_local_remote() {
        let scratch = Scratch::new();
        let repo = scratch.repo();
        let remote = scratch.0.join("remote.git");
        std::fs::create_dir(&remote).unwrap();
        git(&remote, &["init", "-q", "--bare", "-b", "main"]).unwrap();
        git(&repo, &["remote", "add", "origin", remote.to_str().unwrap()]).unwrap();
        std::fs::write(repo.join("a.txt"), "first\n").unwrap();
        change(&repo, "a.txt", DiffSide::Unstaged, FileAction::Stage, None).unwrap();
        let first = status(&repo).unwrap();
        commit(&repo, &first.revision, "Initial commit", false).unwrap();
        assert!(commit(&repo, &first.revision, "Old checkout", true).is_err());
        let next = status(&repo).unwrap();
        commit(&repo, &next.revision, "Added a file\n\nThis is the PR body", true).unwrap();
        let current = status(&repo).unwrap();
        let draft = pr_draft(&repo, &current).unwrap();
        assert_eq!(draft.title, "Added a file");
        assert_eq!(draft.body, "This is the PR body");
        push(&repo, &current.revision, &current).unwrap();
        let pushed = status(&repo).unwrap();
        assert_eq!(pushed.upstream, "origin/main");

        let other = scratch.0.join("other");
        git(&scratch.0, &["clone", "-q", remote.to_str().unwrap(), other.to_str().unwrap()]).unwrap();
        git(&other, &["config", "user.email", "t@t"]).unwrap();
        git(&other, &["config", "user.name", "T"]).unwrap();
        std::fs::write(other.join("a.txt"), "from remote\n").unwrap();
        git(&other, &["-c", "commit.gpgsign=false", "commit", "-am", "Remote commit"]).unwrap();
        git(&other, &["push"]).unwrap();
        fetch(&repo).unwrap();
        let behind = status(&repo).unwrap();
        assert_eq!(behind.behind, 1);
        pull(&repo, &behind.revision, &behind).unwrap();
        assert_eq!(std::fs::read_to_string(repo.join("a.txt")).unwrap(), "from remote\n");
    }

    #[test]
    fn reads_status_of_a_scratch_repo() {
        let scratch = Scratch::new();
        let dir = scratch.repo();
        let g = |args: &[&str]| git(&dir, args).unwrap();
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
    }
}
