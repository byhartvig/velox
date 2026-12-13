//! Lucide icon set (ISC, https://lucide.dev), bundled as one compact TSV and rendered
//! through AppKit's native SVG support as template images (tinted via `contentTintColor`).
//! Images are built lazily and cached, so only icons actually shown cost memory.

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::NSImage;
use objc2_core_foundation::{CGFloat, CGSize};
use objc2_foundation::NSData;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

static LUCIDE_TSV: &str = include_str!("../assets/lucide.tsv");

/// (name, comma-separated tags, inner SVG markup)
struct IconDef {
    name: &'static str,
    tags: &'static str,
    body: &'static str,
}

fn index() -> &'static Vec<IconDef> {
    static INDEX: OnceLock<Vec<IconDef>> = OnceLock::new();
    INDEX.get_or_init(|| {
        LUCIDE_TSV
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                Some(IconDef {
                    name: parts.next()?,
                    tags: parts.next()?,
                    body: parts.next()?,
                })
            })
            .collect()
    })
}

fn body_of(name: &str) -> Option<&'static str> {
    let idx = index();
    idx.binary_search_by(|d| d.name.cmp(name))
        .ok()
        .map(|i| idx[i].body)
}

/// Inner SVG markup of a Lucide icon (24×24 viewBox), for HTML pages.
pub fn body(name: &str) -> Option<&'static str> {
    body_of(name)
}

pub fn exists(name: &str) -> bool {
    body_of(name).is_some()
}

thread_local! {
    static CACHE: RefCell<HashMap<(String, u32), Retained<NSImage>>> = RefCell::new(HashMap::new());
}

/// Lucide icon as a template `NSImage` at `size` points (stroke 1.75 for a calm, Apple-like weight).
/// One icon size across the browser: a 17 pt box draws a ~13 pt Lucide glyph.
pub const UI_ICON: CGFloat = 17.0;

pub fn icon(name: &str, size: CGFloat) -> Option<Retained<NSImage>> {
    // Every UI icon (toolbar, dock, headers, menus, chips) gets the same size; only large
    // illustrations such as placeholders keep their own.
    let size = if (11.0..=20.0).contains(&size) { UI_ICON } else { size };
    let key = (name.to_string(), (size * 10.0) as u32);
    if let Some(img) = CACHE.with(|c| c.borrow().get(&key).cloned()) {
        return Some(img);
    }
    let body = body_of(name).or_else(|| body_of("circle-help"))?;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    );
    let data = NSData::with_bytes(svg.as_bytes());
    let img = NSImage::initWithData(NSImage::alloc(), &data)?;
    img.setSize(CGSize::new(size, size));
    img.setTemplate(true);
    CACHE.with(|c| c.borrow_mut().insert(key, img.clone()));
    Some(img)
}

/// Fuzzy-ish search over icon names and tags. Empty query returns a curated starter set.
pub fn search(query: &str, limit: usize) -> Vec<&'static str> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return STARTER
            .iter()
            .copied()
            .filter(|n| exists(n))
            .take(limit)
            .collect();
    }
    let mut scored: Vec<(u8, &'static str)> = index()
        .iter()
        .filter_map(|d| {
            let score = if d.name == q {
                0
            } else if d.name.starts_with(&q) {
                1
            } else if d.name.contains(&q) {
                2
            } else if d.tags.split(',').any(|t| t.starts_with(&q)) {
                3
            } else if d.tags.contains(&q) {
                4
            } else {
                return None;
            };
            Some((score, d.name))
        })
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.len().cmp(&b.1.len())).then(a.1.cmp(b.1)));
    scored.into_iter().take(limit).map(|(_, n)| n).collect()
}

/// Good defaults for tab groups, shown before the user searches.
const STARTER: &[&str] = &[
    "folder", "briefcase", "code", "terminal", "book-open", "graduation-cap", "flask-conical",
    "lightbulb", "rocket", "star", "heart", "bookmark", "house", "shopping-bag", "wallet",
    "chart-line", "newspaper", "music", "film", "gamepad-2", "camera", "palette", "pen-tool",
    "plane", "map", "coffee", "utensils", "dumbbell", "leaf", "sun", "moon", "zap", "flame",
    "users", "message-circle", "mail", "calendar", "clock", "target", "trophy", "gift",
    "globe", "cloud", "shield", "lock", "sparkles", "bot", "brain", "cpu", "database",
    "server", "git-branch", "tv", "at-sign", "sticky-note", "list-todo", "inbox",
];
