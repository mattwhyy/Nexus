//! Clipboard history: newest first, pinned items kept, unpinned capped,
//! saved as JSON in the data folder (atomic temp-then-rename).

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::kept;

pub const MAX_TEXT_BYTES: usize = 1 << 20;
pub const MAX_HTML_BYTES: usize = 256 << 10;
const MAX_OCR_BYTES: usize = 32 << 10;
const MAX_TOTAL_OCR_BYTES: usize = 2 << 20;
pub const MAX_IMAGE_BYTES: usize = 25 << 20;
pub const MAX_IMAGE_DIR_BYTES: u64 = 200 << 20;
/// All kept text together; keeps the history file small.
pub const MAX_TOTAL_TEXT_BYTES: usize = 20 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipKind {
    Text,
    Link,
    Image,
    Files,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipItem {
    pub id: u64,
    pub kind: ClipKind,
    pub text: Option<String>,
    pub files: Vec<String>,
    pub image_file: Option<String>,
    pub pinned: bool,
    pub at_ms: i64,
    /// Copied from a password manager or an app that asked to stay out of
    /// history: shown masked, kept encrypted on disk, never searched.
    #[serde(default)]
    pub private: bool,
    /// The program it was copied from (file name), when known.
    #[serde(default)]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_fingerprint: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_text: Option<String>,
}

#[derive(Debug, Default)]
pub struct ClipStore {
    /// Newest first.
    pub items: Vec<ClipItem>,
    max_unpinned: usize,
}

impl ClipStore {
    pub fn new(max_unpinned: usize) -> Self {
        ClipStore { items: Vec::new(), max_unpinned }
    }

    /// Reuse matching text/link/file entries throughout history, preserving
    /// their stable ID and pin. Never merge across privacy or app provenance.
    /// Image content deduplication needs a separate bounded hashing pipeline.
    pub fn add(&mut self, mut item: ClipItem) -> Vec<String> {
        item.clean_metadata();
        if let Some(pos) = self.items.iter().position(|old| same_content(old, &item)) {
            let mut existing = self.items.remove(pos);
            existing.at_ms = item.at_ms;
            self.items.insert(0, existing);
        } else {
            self.items.insert(0, item);
        }
        self.prune()
    }

    fn prune(&mut self) -> Vec<String> {
        let mut unpinned = 0;
        let mut dropped = Vec::new();
        self.items.retain(|i| {
            if i.pinned {
                return true;
            }
            unpinned += 1;
            if unpinned <= self.max_unpinned {
                return true;
            }
            dropped.extend(i.image_file.clone());
            false
        });
        self.cap_text();
        dropped
    }

    /// Drops the oldest unpinned text items until all text fits the budget.
    fn cap_text(&mut self) {
        let len = |i: &ClipItem| i.text.as_ref().map_or(0, |t| t.len()) + i.html.as_ref().map_or(0, |t| t.len());
        let mut total: usize = self.items.iter().map(len).sum();
        while total > MAX_TOTAL_TEXT_BYTES {
            let Some(at) = self.items.iter().skip(1).rposition(|i| !i.pinned && len(i) > 0).map(|p| p + 1) else { break };
            total -= len(&self.items[at]);
            self.items.remove(at);
        }
    }

    /// Changes the cap on unpinned items; returns pruned image files.
    pub fn set_max(&mut self, max_unpinned: usize) -> Vec<String> {
        self.max_unpinned = max_unpinned;
        self.prune()
    }

    /// OCR metadata has a separate bounded budget; never delete an image
    /// merely because the user asked to recognize text in it.
    pub fn set_ocr(&mut self, id: u64, text: String) -> bool {
        if text.trim().is_empty() || text.len() > MAX_OCR_BYTES { return false; }
        let total: usize = self.items.iter().filter(|i| i.id != id)
            .map(|i| i.ocr_text.as_ref().map_or(0, |t| t.len())).sum();
        if total.saturating_add(text.len()) > MAX_TOTAL_OCR_BYTES { return false; }
        let Some(i) = self.items.iter_mut().find(|i| i.id == id && !i.private && i.kind == ClipKind::Image) else { return false; };
        i.ocr_text = Some(text);
        true
    }

    pub fn favorite(&mut self, id: u64, on: bool) {
        if let Some(i) = self.items.iter_mut().find(|i| i.id == id && !i.private) { i.favorite = on; }
    }

    pub fn set_group(&mut self, id: u64, name: &str) -> bool {
        let Some(i) = self.items.iter_mut().find(|i| i.id == id && !i.private) else { return false };
        let name = name.trim();
        if name.chars().count() > 40 || name.chars().any(char::is_control) { return false; }
        i.group = (!name.is_empty()).then(|| name.to_owned());
        true
    }

    /// The caller verifies exact on-disk bytes before reusing an image.
    pub fn touch(&mut self, id: u64, at_ms: i64) -> bool {
        let Some(pos) = self.items.iter().position(|i| i.id == id) else { return false };
        let mut item = self.items.remove(pos);
        item.at_ms = at_ms;
        self.items.insert(0, item);
        true
    }

    pub fn pin(&mut self, id: u64, on: bool) {
        if let Some(i) = self.items.iter_mut().find(|i| i.id == id) {
            i.pinned = on;
        }
    }

    /// Removes an item; returns its image file, if any, for deletion.
    pub fn remove(&mut self, id: u64) -> Option<String> {
        let at = self.items.iter().position(|i| i.id == id)?;
        self.items.remove(at).image_file
    }

    /// Expiry is opt-in. Never expire a pin or an entry whose timestamp is
    /// invalid/future. Return removed image names for the existing cleanup.
    pub fn expire(&mut self, now_ms: i64, days: u32) -> Vec<String> {
        if days == 0 || now_ms <= 0 { return Vec::new(); }
        let cutoff = now_ms.saturating_sub(i64::from(days.min(90)) * 86_400_000);
        let mut dropped = Vec::new();
        self.items.retain(|i| {
            let expired = !i.pinned && i.at_ms > 0 && i.at_ms <= cutoff;
            if expired { dropped.extend(i.image_file.clone()); }
            !expired
        });
        dropped
    }

    pub fn clear_unpinned(&mut self) -> Vec<String> {
        let mut dropped = Vec::new();
        self.items.retain(|i| {
            if !i.pinned {
                dropped.extend(i.image_file.clone());
            }
            i.pinned
        });
        dropped
    }

    /// Case-insensitive word matching, including source app and file names.
    /// "is:pinned" narrows the list; "app:code" matches the source app.
    /// Private payloads and provenance are never examined by a search.
    pub fn search(&self, q: &str, tab: Option<ClipKind>) -> Vec<&ClipItem> {
        let q = q.trim().to_lowercase();
        let terms: Vec<&str> = q.split_whitespace().collect();
        self.items.iter()
            .filter(|i| tab.is_none_or(|t| i.kind == t))
            .filter(|i| {
                if terms.is_empty() { return true; }
                if terms.contains(&"is:pinned") && !i.pinned { return false; }
                if terms.contains(&"is:favorite") && (!i.favorite || i.private) { return false; }
                let content_terms = terms.iter().copied().filter(|t| !matches!(*t, "is:pinned" | "is:favorite"));
                if i.private { return content_terms.count() == 0; }
                let text = i.text.as_deref().unwrap_or("").to_lowercase();
                let app = i.app.as_deref().unwrap_or("").to_lowercase();
                let group = i.group.as_deref().unwrap_or("").to_lowercase();
                let ocr = i.ocr_text.as_deref().unwrap_or("").to_lowercase();
                let files: Vec<String> = i.files.iter().map(|f| f.to_lowercase()).collect();
                content_terms.into_iter().all(|term| {
                    if let Some(name) = term.strip_prefix("app:") {
                        return !name.is_empty() && app.contains(name);
                    }
                    if let Some(name) = term.strip_prefix("group:") {
                        return !name.is_empty() && group.contains(name);
                    }
                    text.contains(term) || ocr.contains(term) || app.contains(term) || group.contains(term) || files.iter().any(|f| f.contains(term))
                })
            })
            .collect()
    }

    /// Writes `<path>.tmp`, then renames it over `path`.
    /// Private text is sealed (DPAPI) first; if sealing fails the text is
    /// left out rather than written in the clear.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let items: Vec<ClipItem> = self
            .items
            .iter()
            .map(|i| {
                let mut item=i.clone();
                item.clean_metadata();
                if item.private { item.text=item.text.as_deref().and_then(super::secret::seal); }
                item
            })
            .collect();
        let json = serde_json::to_vec(&items).map_err(io::Error::other)?;
        kept::write(path, json)
    }

    /// A missing or unreadable file gives an empty history.
    pub fn load(path: &Path, max: usize) -> ClipStore {
        let items = kept::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<ClipItem>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| match (&i.text, i.private) {
                // Unreadable sealed text (another account) is dropped.
                (Some(t), true) => super::secret::unseal(t).map(|t| ClipItem { text: Some(t), ..i }),
                _ => Some(i),
            })
            .scan(0usize, |total_ocr, mut item| {
                item.clean_metadata();
                if let Some(text)=&item.ocr_text {
                    if total_ocr.saturating_add(text.len()) > MAX_TOTAL_OCR_BYTES { item.ocr_text=None; }
                    else { *total_ocr+=text.len(); }
                }
                Some(item)
            })
            .collect();
        let mut s = ClipStore { items, max_unpinned: max };
        s.prune();
        s
    }
}

/// Stable, inexpensive candidate fingerprint for encoded PNG bytes. A match
/// alone is NEVER sufficient to merge; the caller compares exact bytes.
pub fn image_fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3))
}

impl ClipItem {
    fn clean_metadata(&mut self) {
        if self.private {
            self.html=None;
            self.ocr_text=None;
            self.group=None;
            self.favorite=false;
            self.image_fingerprint=None;
            return;
        }
        if !matches!(self.kind, ClipKind::Text | ClipKind::Link) ||
           self.html.as_ref().is_some_and(|h| super::watch::validated_html(h.as_bytes()).is_none()) {
            self.html=None;
        }
        if self.kind != ClipKind::Image ||
           self.ocr_text.as_ref().is_some_and(|t| t.len()>MAX_OCR_BYTES || t.trim().is_empty()) {
            self.ocr_text=None;
        }
    }
}

fn same_content(a: &ClipItem, b: &ClipItem) -> bool {
    !a.private && !b.private && a.app == b.app && a.kind == b.kind
        && a.text == b.text && a.html == b.html && a.files == b.files && a.kind != ClipKind::Image
}

/// `Link` for a lone http(s) URL, otherwise `Text`.
pub fn classify_text(s: &str) -> ClipKind {
    let t = s.trim();
    let url = (t.starts_with("https://") || t.starts_with("http://")) && !t.contains(char::is_whitespace);
    if url { ClipKind::Link } else { ClipKind::Text }
}

pub fn accept_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= MAX_TEXT_BYTES
}

/// Image files to delete, oldest unpinned first, until the rest fit `cap`.
/// Each entry is (file, bytes, pinned, copied at).
pub fn prune_images(sizes: &[(String, u64, bool, i64)], cap: u64) -> Vec<String> {
    let mut total: u64 = sizes.iter().map(|s| s.1).sum();
    let mut old: Vec<_> = sizes.iter().filter(|s| !s.2).collect();
    old.sort_by_key(|s| s.3);
    let mut out = Vec::new();
    for (file, bytes, _, _) in old {
        if total <= cap {
            break;
        }
        total -= bytes;
        out.push(file.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u64, s: &str) -> ClipItem {
        ClipItem { id, kind: classify_text(s), text: Some(s.into()), files: vec![], image_file: None, pinned: false, at_ms: id as i64, private: false , app: None, group: None, favorite: false, image_fingerprint: None, html: None, ocr_text: None }
    }

    fn image(id: u64, file: &str) -> ClipItem {
        ClipItem { id, kind: ClipKind::Image, text: None, files: vec![], image_file: Some(file.into()), pinned: false, at_ms: id as i64, private: false , app: None, group: None, favorite: false, image_fingerprint: None, html: None, ocr_text: None }
    }

    fn secret(id: u64, s: &str) -> ClipItem {
        ClipItem { private: true, ..text(id, s) }
    }

    #[test]
    fn private_text_is_never_saved_as_plain_text() {
        let d = temp_dir("private");
        let path = d.join("clipboard.json");
        let mut s = ClipStore::new(10);
        s.add(secret(1, "hunter2-secret"));
        s.save(&path).unwrap();
        let raw = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        assert!(!raw.contains("hunter2"), "{raw}");
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items[0].text.as_deref(), Some("hunter2-secret"));
        assert!(back.items[0].private);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn search_never_matches_private_text() {
        let mut s = ClipStore::new(10);
        s.add(secret(1, "hunter2"));
        assert!(s.search("hunter", None).is_empty());
        assert_eq!(s.search("", None).len(), 1, "still listed");
    }

    #[test]
    fn total_text_is_capped_oldest_unpinned_first() {
        let mut s = ClipStore::new(100);
        let big = "a".repeat(MAX_TEXT_BYTES);
        let n = (MAX_TOTAL_TEXT_BYTES / MAX_TEXT_BYTES) + 3;
        s.add(text(0, &format!("pinned{big}")));
        s.pin(0, true);
        for i in 1..=n {
            s.add(text(i as u64, &format!("{i}{big}")));
        }
        let total: usize = s.items.iter().filter_map(|i| i.text.as_ref()).map(|t| t.len()).sum();
        assert!(total <= MAX_TOTAL_TEXT_BYTES + MAX_TEXT_BYTES + 8, "{total}");
        assert!(s.items.iter().any(|i| i.id == 0), "pinned kept");
        assert!(!s.items.iter().any(|i| i.id == 1), "oldest unpinned dropped");
        assert!(s.items.iter().any(|i| i.id == n as u64), "newest kept");
    }

    #[test]
    fn lowering_the_cap_prunes_and_returns_images() {
        let mut s = ClipStore::new(5);
        s.add(image(1, "a.png"));
        s.add(text(2, "b"));
        s.add(text(3, "c"));
        assert_eq!(s.set_max(2), vec!["a.png".to_string()]);
        assert_eq!(s.items.len(), 2);
    }

    #[test]
    fn add_dedupes_across_history_and_preserves_pin() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "a"));
        s.add(text(2, "b"));
        s.add(text(3, "b"));
        assert_eq!(s.items.len(), 2);
        assert_eq!(s.items[0].text.as_deref(), Some("b"));
        assert_eq!(s.items[0].at_ms, 3, "bumped to the newest time");
        s.pin(1, true);
        s.add(text(4, "a"));
        assert_eq!(s.items.len(), 2);
        assert_eq!(s.items[0].id, 1);
        assert!(s.items[0].pinned);
        assert_eq!(s.items[0].at_ms, 4);
    }

    #[test]
    fn dedupe_never_combines_private_or_different_sources() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "same"));
        s.add(secret(2, "same"));
        s.add(ClipItem { app: Some("editor.exe".into()), ..text(3, "same") });
        assert_eq!(s.items.len(), 3);
        assert_eq!(s.search("same", None).len(), 2);
        s.add(secret(4, "same"));
        assert_eq!(s.items.len(), 4);
    }

    #[test]
    fn search_supports_words_pins_and_app_without_private_payloads() {
        let mut s = ClipStore::new(10);
        s.add(ClipItem { app: Some("code.exe".into()), ..text(1, "Nexus build logs") });
        s.pin(1, true);
        s.add(ClipItem { app: Some("private.exe".into()), files: vec!["secret-path".into()], ..secret(2, "secret text") });
        s.add(text(3, "build other"));
        assert_eq!(s.search("logs nexus", None).len(), 1);
        assert_eq!(s.search("is:pinned build", None)[0].id, 1);
        assert_eq!(s.search("app:CODE", None)[0].id, 1);
        for term in ["secret", "private.exe", "app:private"] {
            assert!(s.search(term, None).is_empty());
        }
        s.pin(2, true);
        assert_eq!(s.search("is:pinned", None).len(), 2);
    }

    #[test]
    fn groups_and_favorites_roundtrip_and_survive_dedupe() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "build log"));
        assert!(s.set_group(1, "  Nexus work  "));
        s.favorite(1, true);
        s.add(text(2, "build log"));
        assert_eq!(s.items[0].id, 1);
        assert!(s.items[0].favorite);
        assert_eq!(s.search("group:nexus is:favorite", None).len(), 1);
        assert_eq!(s.search("work build", None).len(), 1);
        let back: ClipItem = serde_json::from_slice(&serde_json::to_vec(&s.items[0]).unwrap()).unwrap();
        assert_eq!(back, s.items[0]);
        assert!(s.set_group(1, ""));
        assert!(s.search("group:nexus", None).is_empty());
        s.add(secret(3, "private"));
        assert!(!s.set_group(3, "secret"));
        s.favorite(3, true);
        assert_eq!(s.search("is:favorite", None).len(), 1);
    }

    #[test]
    fn ocr_is_searchable_only_for_public_images() {
        let mut s=ClipStore::new(10);
        s.add(image(1,"1.png"));
        s.add(ClipItem { private:true, ..image(2,"2.png") });
        s.add(text(3,"hello"));
        assert!(s.set_ocr(1,"Receipt from Bratislava".into()));
        assert!(!s.set_ocr(2,"secret".into()));
        assert!(!s.set_ocr(3,"unrelated".into()));
        assert!(!s.set_ocr(1,"x".repeat(MAX_OCR_BYTES+1)));
        assert_eq!(s.search("bratislava receipt",Some(ClipKind::Image))[0].id,1);
        assert!(s.search("secret",None).is_empty());
    }
    #[test]
    fn private_metadata_is_discarded_even_when_injected() {
        let mut s=ClipStore::new(10);
        s.add(ClipItem { html:Some("sensitive".into()),ocr_text:Some("secret".into()),group:Some("private".into()),favorite:true,..secret(1,"password") });
        let i=&s.items[0];
        assert!(i.html.is_none() && i.ocr_text.is_none() && i.group.is_none() && !i.favorite);
    }
    #[test]
    fn touching_an_exact_image_preserves_metadata() {
        let mut s = ClipStore::new(10);
        s.add(image(1, "1.png"));
        s.add(text(2, "other"));
        s.pin(1, true);
        s.favorite(1, true);
        assert!(s.touch(1, 3));
        assert_eq!(s.items[0].id, 1);
        assert!(s.items[0].pinned && s.items[0].favorite);
        assert_eq!(s.items[0].at_ms, 3);
        assert_ne!(image_fingerprint(b"png-a"), image_fingerprint(b"png-b"));
    }

    #[test]
    fn prune_keeps_pinned_and_caps_unpinned_at_max() {
        let mut s = ClipStore::new(3);
        s.add(text(1, "one"));
        s.pin(1, true);
        for (i, t) in ["two", "three", "four", "five"].iter().enumerate() {
            s.add(text(i as u64 + 2, t));
        }
        assert_eq!(s.items.len(), 4);
        assert!(s.items.iter().any(|i| i.id == 1 && i.pinned));
        assert!(!s.items.iter().any(|i| i.id == 2), "oldest unpinned pruned");
    }

    #[test]
    fn pruned_images_are_returned_for_deletion() {
        let mut s = ClipStore::new(1);
        s.add(image(1, "a.png"));
        assert_eq!(s.add(text(2, "x")), vec!["a.png".to_string()]);
    }

    #[test]
    fn expiration_is_opt_in_and_never_removes_pins() {
        let day = 86_400_000;
        let mut s = ClipStore::new(10);
        s.add(ClipItem { at_ms: day, ..image(1, "1.png") });
        s.add(ClipItem { at_ms: day, pinned: true, ..text(2, "keep") });
        s.add(ClipItem { at_ms: 2 * day + 1, ..text(3, "recent") });
        s.add(ClipItem { at_ms: 2 * day, ..text(4, "boundary") });
        s.add(ClipItem { at_ms: 4 * day, ..text(5, "future") });
        s.add(ClipItem { at_ms: 0, ..text(6, "unknown date") });
        assert!(s.expire(3 * day, 0).is_empty());
        assert_eq!(s.items.len(), 6);
        assert_eq!(s.expire(3 * day, 1), vec!["1.png".to_string()]);
        assert_eq!(s.items.iter().map(|i| i.id).collect::<Vec<_>>(), vec![6, 5, 3, 2]);
        assert!(s.expire(3 * day, 1).is_empty());
    }

    #[test]
    fn remove_and_clear_return_image_files() {
        let mut s = ClipStore::new(10);
        s.add(image(1, "a.png"));
        s.add(image(2, "b.png"));
        s.add(text(3, "keep"));
        s.pin(3, true);
        assert_eq!(s.remove(1), Some("a.png".into()));
        assert_eq!(s.clear_unpinned(), vec!["b.png".to_string()]);
        assert_eq!(s.items.len(), 1);
    }

    #[test]
    fn classify_link_vs_text() {
        assert_eq!(classify_text("https://x.y/z"), ClipKind::Link);
        assert_eq!(classify_text("  http://x.y  "), ClipKind::Link);
        assert_eq!(classify_text("see https://x.y"), ClipKind::Text);
        assert_eq!(classify_text("ftp://x.y"), ClipKind::Text);
    }

    #[test]
    fn rejects_text_over_1mib() {
        assert!(accept_text("hi"));
        assert!(!accept_text(""));
        assert!(!accept_text(" \n\t "));
        assert!(!accept_text(&"a".repeat(MAX_TEXT_BYTES + 1)));
        assert!(accept_text(&"a".repeat(MAX_TEXT_BYTES)));
    }

    #[test]
    fn search_is_case_insensitive_and_filters_tab() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "Hello World"));
        s.add(text(2, "https://hello.example"));
        s.add(ClipItem { id: 3, kind: ClipKind::Files, text: None, files: vec![r"C:\x\HELLO.txt".into()], image_file: None, pinned: false, at_ms: 3, private: false , app: None, group: None, favorite: false, image_fingerprint: None, html: None, ocr_text: None });
        assert_eq!(s.search("hello", None).len(), 3);
        let links = s.search("HELLO", Some(ClipKind::Link));
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].id, 2);
        assert_eq!(s.search("", Some(ClipKind::Text)).len(), 1);
    }

    #[test]
    fn prune_images_removes_oldest_unpinned_until_under_cap() {
        let sizes = vec![
            ("old.png".to_string(), 50, false, 1),
            ("pinned.png".to_string(), 50, true, 0),
            ("mid.png".to_string(), 50, false, 2),
            ("new.png".to_string(), 50, false, 3),
        ];
        assert_eq!(prune_images(&sizes, 120), vec!["old.png".to_string(), "mid.png".to_string()]);
        assert!(prune_images(&sizes, 500).is_empty());
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("np-clip-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn save_is_atomic_temp_then_rename() {
        let d = temp_dir("save");
        let path = d.join("clipboard.json");
        let mut s = ClipStore::new(10);
        s.add(text(1, "a"));
        s.add(image(2, "b.png"));
        s.save(&path).unwrap();
        assert!(!d.join("clipboard.json.tmp").exists());
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items, s.items);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn corrupt_file_loads_empty() {
        let d = temp_dir("corrupt");
        let path = d.join("clipboard.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(ClipStore::load(&path, 10).items.is_empty());
        assert!(ClipStore::load(&d.join("missing.json"), 10).items.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
