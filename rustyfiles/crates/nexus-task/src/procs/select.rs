//! Which rows are selected: click, Ctrl+click, Shift+click, Shift+arrows and Ctrl+A as plain functions over the rows'
//! keys, so the rules are tested without a window.
//!
//! The table of gpui-kit keeps one selected row of its own (its "cursor": the arrows move it, and it is the row drawn
//! as selected). `Selection` is the whole set around it. The cursor is always a member of a non-empty set; a heading
//! (`RowKey::Section`) can be the cursor, as the table lets it be clicked, but is never a member.

use std::collections::HashSet;

use super::model::RowKey;

#[derive(Debug, Default, Clone)]
pub struct Selection {
    set: HashSet<RowKey>,
    /// Where a Shift range starts: the last row picked without Shift.
    anchor: Option<RowKey>,
    cursor: Option<RowKey>,
}

impl Selection {
    /// The row the table draws as selected and the arrows move from.
    pub fn cursor(&self) -> Option<&RowKey> {
        self.cursor.as_ref()
    }

    pub fn contains(&self, key: &RowKey) -> bool {
        self.set.contains(key)
    }

    /// How many rows are selected (headings never count).
    pub fn len(&self) -> usize {
        self.set.len()
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    /// More than one row: the batch bar shows.
    pub fn is_multi(&self) -> bool {
        self.set.len() > 1
    }

    /// The members in the rows' order, for a batch action.
    pub fn members<'a>(
        &'a self,
        order: impl IntoIterator<Item = &'a RowKey> + 'a,
    ) -> impl Iterator<Item = &'a RowKey> + 'a {
        order.into_iter().filter(move |k| self.set.contains(*k))
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A plain click or an arrow key: just this row.
    pub fn select_only(&mut self, key: &RowKey) {
        self.set.clear();
        if !matches!(key, RowKey::Section(_)) {
            self.set.insert(key.clone());
        }
        self.anchor = Some(key.clone());
        self.cursor = Some(key.clone());
    }

    /// Ctrl+click: this row in or out of the set. A heading is ignored.
    pub fn toggle(&mut self, key: &RowKey) {
        if matches!(key, RowKey::Section(_)) {
            return;
        }
        if self.set.remove(key) {
            if self.cursor.as_ref() == Some(key) {
                // the table's highlight must not stay on a row that is no longer selected
                self.cursor = self
                    .anchor
                    .clone()
                    .filter(|a| self.set.contains(a))
                    .or_else(|| self.set.iter().next().cloned());
            }
            if self.anchor.as_ref() == Some(key) {
                self.anchor = self.cursor.clone();
            }
        } else {
            self.set.insert(key.clone());
            self.anchor = Some(key.clone());
            self.cursor = Some(key.clone());
        }
    }

    /// Shift+click or Shift+arrow: every row from the anchor to `to`. Without `add` the range replaces the set (as in
    /// Explorer); with it (Ctrl+Shift) the range is added to what was picked. `order` is the rows' keys as shown.
    pub fn range_to(&mut self, order: &[RowKey], to: &RowKey, add: bool) {
        let Some(b) = order.iter().position(|k| k == to) else {
            return;
        };
        // no anchor, or one that has left the list: the range starts at the target itself
        let a = self
            .anchor
            .as_ref()
            .and_then(|a| order.iter().position(|k| k == a))
            .unwrap_or(b);
        if !add {
            self.set.clear();
        }
        let (lo, hi) = (a.min(b), a.max(b));
        self.set
            .extend(order[lo..=hi].iter().filter(|k| !matches!(k, RowKey::Section(_))).cloned());
        if self.anchor.is_none() || !order.iter().any(|k| Some(k) == self.anchor.as_ref()) {
            self.anchor = Some(to.clone());
        }
        self.cursor = Some(to.clone());
        if matches!(to, RowKey::Section(_)) {
            // a heading ended the range: the cursor goes to the nearest member instead
            let mut near = order[lo..=hi].iter().filter(|k| self.set.contains(*k));
            let pick = if b >= a { near.next_back() } else { near.next() };
            self.cursor = pick.cloned();
        }
    }

    /// Shift+Up or Shift+Down: the range's far end moves one row (`delta` is -1 or 1).
    pub fn extend_by(&mut self, order: &[RowKey], delta: isize) {
        if order.is_empty() {
            return;
        }
        let at = self
            .cursor
            .as_ref()
            .and_then(|c| order.iter().position(|k| k == c))
            .map(|i| i as isize);
        let next = match at {
            Some(i) => (i + delta).clamp(0, order.len() as isize - 1) as usize,
            None => {
                if delta < 0 { order.len() - 1 } else { 0 }
            }
        };
        // a heading is stepped over: the range is for processes
        let step = if delta < 0 { -1 } else { 1 };
        let mut next = next as isize;
        while matches!(order[next as usize], RowKey::Section(_)) && (0..order.len() as isize).contains(&(next + step)) {
            next += step;
        }
        let to = order[next as usize].clone();
        self.range_to(order, &to, false);
    }

    /// Ctrl+A: every row but the headings. The cursor and anchor stay where they were, or go to the first row.
    pub fn select_all(&mut self, order: &[RowKey]) {
        self.set = order.iter().filter(|k| !matches!(k, RowKey::Section(_))).cloned().collect();
        if self.set.is_empty() {
            return;
        }
        let keep = |k: &Option<RowKey>| k.as_ref().filter(|k| self.set.contains(*k)).cloned();
        let (cursor, anchor) = (keep(&self.cursor), keep(&self.anchor));
        let first = order.iter().find(|k| self.set.contains(*k)).cloned();
        self.cursor = cursor.or(first.clone());
        self.anchor = anchor.or(first);
    }

    /// After the rows changed (a refresh, a search, a collapsed branch): members that are gone leave the set. Returns
    /// whether anything changed, so the caller can tell the table.
    pub fn retain(&mut self, present: &HashSet<&RowKey>) -> bool {
        let before = (self.set.len(), self.cursor.is_some());
        self.set.retain(|k| present.contains(k));
        if self.anchor.as_ref().is_some_and(|a| !present.contains(a)) {
            self.anchor = None;
        }
        if self.cursor.as_ref().is_some_and(|c| !present.contains(c)) {
            self.cursor = self.anchor.clone().filter(|a| self.set.contains(a)).or_else(|| self.set.iter().next().cloned());
        }
        if self.anchor.is_none() {
            self.anchor = self.cursor.clone();
        }
        before != (self.set.len(), self.cursor.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::model::Kind;
    use crate::snapshot::ProcKey;

    fn k(pid: u32) -> RowKey {
        RowKey::Proc(ProcKey { pid, start_time: 1 })
    }

    /// Rows 1..=n as a process list.
    fn rows(n: u32) -> Vec<RowKey> {
        (1..=n).map(k).collect()
    }

    fn pids(s: &Selection, order: &[RowKey]) -> Vec<u32> {
        s.members(order)
            .map(|k| match k {
                RowKey::Proc(p) => p.pid,
                _ => 0,
            })
            .collect()
    }

    #[test]
    fn a_plain_click_selects_one_row_and_drops_the_rest() {
        let order = rows(5);
        let mut s = Selection::default();
        s.select_only(&k(2));
        s.toggle(&k(4));
        assert_eq!(pids(&s, &order), [2, 4]);
        s.select_only(&k(3));
        assert_eq!(pids(&s, &order), [3]);
        assert_eq!(s.cursor(), Some(&k(3)));
    }

    #[test]
    fn ctrl_click_adds_and_removes() {
        let order = rows(5);
        let mut s = Selection::default();
        s.toggle(&k(1));
        s.toggle(&k(3));
        s.toggle(&k(5));
        assert_eq!(pids(&s, &order), [1, 3, 5]);
        assert!(s.is_multi());
        s.toggle(&k(3));
        assert_eq!(pids(&s, &order), [1, 5]);
        assert!(!s.contains(&k(3)));
    }

    #[test]
    fn taking_the_cursor_row_out_moves_the_cursor_to_a_member() {
        let mut s = Selection::default();
        s.toggle(&k(1));
        s.toggle(&k(2));
        assert_eq!(s.cursor(), Some(&k(2)));
        s.toggle(&k(2));
        assert_eq!(s.cursor(), Some(&k(1)));
        s.toggle(&k(1));
        assert!(s.is_empty());
        assert_eq!(s.cursor(), None);
    }

    #[test]
    fn shift_click_takes_the_range_from_the_anchor_in_either_direction() {
        let order = rows(8);
        let mut s = Selection::default();
        s.select_only(&k(4));
        s.range_to(&order, &k(6), false);
        assert_eq!(pids(&s, &order), [4, 5, 6]);
        // the anchor stays at 4, so the range turns round it
        s.range_to(&order, &k(2), false);
        assert_eq!(pids(&s, &order), [2, 3, 4]);
        assert_eq!(s.cursor(), Some(&k(2)));
    }

    #[test]
    fn ctrl_shift_click_adds_the_range_to_the_picks() {
        let order = rows(9);
        let mut s = Selection::default();
        s.select_only(&k(1));
        s.toggle(&k(7));
        s.range_to(&order, &k(9), true);
        assert_eq!(pids(&s, &order), [1, 7, 8, 9]);
    }

    #[test]
    fn a_range_with_no_anchor_is_the_one_row() {
        let order = rows(4);
        let mut s = Selection::default();
        s.range_to(&order, &k(3), false);
        assert_eq!(pids(&s, &order), [3]);
    }

    #[test]
    fn shift_arrows_grow_and_shrink_the_range_and_stop_at_the_ends() {
        let order = rows(4);
        let mut s = Selection::default();
        s.select_only(&k(2));
        s.extend_by(&order, 1);
        s.extend_by(&order, 1);
        assert_eq!(pids(&s, &order), [2, 3, 4]);
        s.extend_by(&order, 1);
        assert_eq!(pids(&s, &order), [2, 3, 4], "no row past the end");
        s.extend_by(&order, -1);
        assert_eq!(pids(&s, &order), [2, 3]);
        s.extend_by(&order, -1);
        s.extend_by(&order, -1);
        s.extend_by(&order, -1);
        assert_eq!(pids(&s, &order), [1, 2], "the range crosses the anchor and stops at the top");
    }

    #[test]
    fn select_all_takes_every_process_and_no_heading() {
        let heading = RowKey::Section(Kind::App);
        let order = vec![heading.clone(), k(1), k(2), heading.clone(), k(3)];
        let mut s = Selection::default();
        s.select_all(&order);
        assert_eq!(s.len(), 3);
        assert!(!s.contains(&heading));
        assert_eq!(s.cursor(), Some(&k(1)));
        // with a cursor already on a row, it stays
        s.select_only(&k(3));
        s.select_all(&order);
        assert_eq!((s.len(), s.cursor()), (3, Some(&k(3))));
    }

    #[test]
    fn a_range_over_a_heading_leaves_the_heading_out() {
        let heading = RowKey::Section(Kind::Background);
        let order = vec![k(1), k(2), heading.clone(), k(3), k(4)];
        let mut s = Selection::default();
        s.select_only(&k(2));
        s.range_to(&order, &k(4), false);
        assert_eq!(pids(&s, &order), [2, 3, 4]);
        s.select_only(&k(2));
        s.extend_by(&order, 1);
        assert_eq!(s.cursor(), Some(&k(3)), "Shift+Down steps over the heading");
        assert!(!s.contains(&heading));
    }

    #[test]
    fn clicking_a_heading_selects_no_process() {
        let heading = RowKey::Section(Kind::App);
        let mut s = Selection::default();
        s.select_only(&k(1));
        s.select_only(&heading);
        assert!(s.is_empty());
        assert_eq!(s.cursor(), Some(&heading));
        s.toggle(&heading);
        assert!(s.is_empty());
    }

    #[test]
    fn rows_that_are_gone_leave_the_selection() {
        let order = rows(5);
        let mut s = Selection::default();
        s.select_only(&k(2));
        s.toggle(&k(3));
        s.toggle(&k(4));
        let present: HashSet<&RowKey> = [&order[2], &order[3], &order[4]].into_iter().collect();
        assert!(s.retain(&present));
        assert_eq!(pids(&s, &order), [3, 4]);
        assert_eq!(s.cursor(), Some(&k(4)));
        // everything gone: nothing selected and no cursor
        let none: HashSet<&RowKey> = HashSet::new();
        assert!(s.retain(&none));
        assert!(s.is_empty());
        assert_eq!(s.cursor(), None);
        // nothing changed: nothing to tell
        assert!(!s.retain(&none));
    }

    #[test]
    fn a_cursor_row_that_left_moves_to_a_member() {
        let order = rows(3);
        let mut s = Selection::default();
        s.select_only(&k(1));
        s.toggle(&k(2));
        s.toggle(&k(3));
        let present: HashSet<&RowKey> = [&order[0], &order[1]].into_iter().collect();
        s.retain(&present);
        assert_eq!(s.len(), 2);
        assert!(s.cursor().is_some_and(|c| s.contains(c)));
    }
}
