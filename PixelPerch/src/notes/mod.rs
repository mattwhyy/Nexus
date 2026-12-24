//! The Notes tab: short notes, kept in `data\notes.json` by themselves.

pub mod panel;
pub mod window;

use serde::{Deserialize, Serialize};

/// The most notes there are.
pub const MOST: usize = 100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    /// When it was last written in (ms since 1970).
    pub at_ms: i64,
    /// Optional metadata: older notes without this field still load.
    #[serde(default)]
    pub pinned: bool,
}

impl Note {
    pub fn new(text: String, at_ms: i64) -> Self {
        Self { text, at_ms, pinned: false }
    }

    pub fn matches(&self, query: &str) -> bool {
        let q = query.to_lowercase();
        let mut terms = q.split_whitespace();
        if q.trim().is_empty() { return true; }
        let text = self.text.to_lowercase();
        terms.all(|term| if term == "is:pinned" { self.pinned } else { text.contains(term) })
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Its first line with something in it.
    pub fn title(&self) -> &str {
        self.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(crate::i18n::tr("New note"))
    }
}

/// Without the blank ones, the last written in first.
pub fn tidied(notes: &[Note]) -> Vec<Note> {
    let mut out: Vec<Note> = notes.iter().filter(|n| !n.is_blank()).cloned().collect();
    out.sort_by_key(|n| (std::cmp::Reverse(n.pinned), std::cmp::Reverse(n.at_ms)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str, at_ms: i64) -> Note {
        Note::new(text.into(), at_ms)
    }

    #[test]
    fn older_notes_load_without_metadata_and_pins_roundtrip() {
        let mut n: Note = serde_json::from_str(r#"{"text":"Legacy","at_ms":12}"#).unwrap();
        assert_eq!(n, note("Legacy", 12));
        n.pinned = true;
        assert_eq!(serde_json::from_slice::<Note>(&serde_json::to_vec(&n).unwrap()).unwrap(), n);
    }

    #[test]
    fn pins_sort_first_and_search_matches_words_in_any_order() {
        let mut pinned = note("Nexus\nMarkdown notes", 1);
        pinned.pinned = true;
        let new = note("Nexus build", 100);
        assert!(pinned.matches("MARKDOWN nexus"));
        assert!(pinned.matches("is:pinned nexus"));
        assert!(!new.matches("is:pinned"));
        assert_eq!(tidied(&[new.clone(), pinned.clone()]), vec![pinned, new]);
    }

    #[test]
    fn a_note_is_called_by_its_first_words() {
        assert_eq!(note("\n  Shopping \nmilk", 0).title(), "Shopping");
        assert_eq!(note(" \n", 0).title(), "New note");
    }

    #[test]
    fn the_last_written_comes_first_and_blank_ones_go() {
        let n = tidied(&[note("old", 1), note("  ", 9), note("new", 5)]);
        assert_eq!(n, [note("new", 5), note("old", 1)]);
    }
}
