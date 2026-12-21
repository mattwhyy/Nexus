//! The details of a process that Windows hands out one process at a time (its command line and owner), read when the
//! inspector shows the process and kept for the next time. The reading itself is a call that can block, so it runs on a
//! thread of its own (`win::process::read_details`); this is the bookkeeping around it: what has been read, what is on
//! its way, and what has taken too long.
//!
//! Three limits keep a stuck process from costing more than itself: at most `MAX_IN_FLIGHT` reads run at once, a
//! read that has not come back in `PATIENCE` is given up on (shown as not available, and its slot is free again), and
//! at most `CAP` answers are kept.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use super::model::Lazy;
use crate::snapshot::ProcKey;
use crate::win::process::Details;

pub const MAX_IN_FLIGHT: usize = 3;
pub const PATIENCE: Duration = Duration::from_secs(5);
pub const CAP: usize = 64;
/// Reads given up on that have still not returned. Each one is a thread stuck inside Windows that cannot be
/// reclaimed, so past this many no new read starts and the rest show as not available.
pub const MAX_STUCK: usize = 8;

#[derive(Debug, Default)]
pub struct DetailCache {
    done: HashMap<ProcKey, Lazy<Details>>,
    /// Oldest first, for dropping the oldest answer when the cache is full.
    order: VecDeque<ProcKey>,
    /// Reads on their way and when each started.
    pending: HashMap<ProcKey, Instant>,
    /// Reads that were given up on and whose thread has not come back yet.
    stuck: HashSet<ProcKey>,
}

impl DetailCache {
    pub fn get(&self, key: &ProcKey) -> Lazy<Details> {
        match self.done.get(key) {
            Some(v) => v.clone(),
            None => Lazy::Loading,
        }
    }

    /// Whether a read of `key` should be started now: it has no answer and none on its way, and fewer than
    /// `MAX_IN_FLIGHT` are running. Gives up on the reads that have taken too long first. A true answer counts the read
    /// as started.
    pub fn should_start(&mut self, key: ProcKey, now: Instant) -> bool {
        let late: Vec<ProcKey> =
            self.pending.iter().filter(|(_, t)| now.saturating_duration_since(**t) >= PATIENCE).map(|(k, _)| *k).collect();
        for k in late {
            self.pending.remove(&k);
            self.stuck.insert(k);
            self.remember(k, Lazy::Unavailable);
        }
        if self.done.contains_key(&key) || self.pending.contains_key(&key) || self.pending.len() >= MAX_IN_FLIGHT {
            return false;
        }
        if self.stuck.len() >= MAX_STUCK {
            // too many threads already hang in Windows calls: answer without starting another one
            self.remember(key, Lazy::Unavailable);
            return false;
        }
        self.pending.insert(key, now);
        true
    }

    /// A read came back: `None` when Windows refused it or the process had gone.
    pub fn finished(&mut self, key: ProcKey, answer: Option<Details>) {
        self.pending.remove(&key);
        self.stuck.remove(&key);
        // a late answer to a read that was given up on is still the better answer
        self.remember(key, answer.map_or(Lazy::Unavailable, Lazy::Ready));
    }

    fn remember(&mut self, key: ProcKey, value: Lazy<Details>) {
        if self.done.insert(key, value).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > CAP {
            if let Some(old) = self.order.pop_front() {
                self.done.remove(&old);
            }
        }
    }

    #[cfg(test)]
    pub fn in_flight(&self) -> usize {
        self.pending.len()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.done.len()
    }
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's glob brings its own `test` macro, which shadows the built-in one
    use std::time::{Duration, Instant};

    use super::{CAP, DetailCache, MAX_IN_FLIGHT, MAX_STUCK, PATIENCE};
    use crate::inspector::model::Lazy;
    use crate::snapshot::ProcKey;
    use crate::win::process::Details;

    fn key(pid: u32) -> ProcKey {
        ProcKey { pid, start_time: 1 }
    }

    fn details(line: &str) -> Details {
        Details { command_line: Some(line.into()), owner: None }
    }

    #[test]
    fn a_process_is_read_once() {
        let (mut c, t) = (DetailCache::default(), Instant::now());
        assert_eq!(c.get(&key(1)), Lazy::Loading);
        assert!(c.should_start(key(1), t));
        // on its way: not started again
        assert!(!c.should_start(key(1), t));
        c.finished(key(1), Some(details("a")));
        assert_eq!(c.get(&key(1)), Lazy::Ready(details("a")));
        assert!(!c.should_start(key(1), t));
        assert_eq!(c.in_flight(), 0);
    }

    #[test]
    fn a_refused_read_is_not_tried_again() {
        let (mut c, t) = (DetailCache::default(), Instant::now());
        assert!(c.should_start(key(1), t));
        c.finished(key(1), None);
        assert_eq!(c.get(&key(1)), Lazy::Unavailable);
        assert!(!c.should_start(key(1), t));
    }

    #[test]
    fn only_a_few_reads_run_at_once() {
        let (mut c, t) = (DetailCache::default(), Instant::now());
        for pid in 0..MAX_IN_FLIGHT as u32 {
            assert!(c.should_start(key(pid), t));
        }
        assert!(!c.should_start(key(99), t));
        // one comes back and the next can start
        c.finished(key(0), Some(details("x")));
        assert!(c.should_start(key(99), t));
    }

    #[test]
    fn a_read_that_hangs_is_given_up_on_and_frees_its_place() {
        let (mut c, t) = (DetailCache::default(), Instant::now());
        for pid in 0..MAX_IN_FLIGHT as u32 {
            assert!(c.should_start(key(pid), t));
        }
        // before the patience runs out nothing moves
        assert!(!c.should_start(key(99), t + PATIENCE - Duration::from_millis(1)));
        assert_eq!(c.get(&key(0)), Lazy::Loading);
        // after it, the stuck reads show as not available and the next one starts
        assert!(c.should_start(key(99), t + PATIENCE));
        assert_eq!(c.get(&key(0)), Lazy::Unavailable);
        assert_eq!(c.in_flight(), 1);
        // the stuck read answering at last still wins over the give-up
        c.finished(key(0), Some(details("late")));
        assert_eq!(c.get(&key(0)), Lazy::Ready(details("late")));
    }

    #[test]
    fn hung_reads_stop_new_ones_once_too_many_threads_are_stuck() {
        let (mut c, mut t) = (DetailCache::default(), Instant::now());
        let mut pid = 0;
        // every round starts a few reads that never come back
        while c.stuck.len() < MAX_STUCK {
            c.should_start(key(pid), t);
            pid += 1;
            t += PATIENCE;
        }
        // nothing starts now, and the process shows as not available instead of loading for ever
        let started = c.should_start(key(1000), t + PATIENCE);
        assert!(!started);
        assert_eq!(c.get(&key(1000)), Lazy::Unavailable);
        // a stuck thread returning frees one of the places
        c.finished(key(0), None);
        assert!(c.should_start(key(1001), t + PATIENCE));
    }

    #[test]
    fn the_cache_is_capped_and_forgets_the_oldest() {
        let (mut c, t) = (DetailCache::default(), Instant::now());
        for pid in 0..CAP as u32 + 10 {
            assert!(c.should_start(key(pid), t));
            c.finished(key(pid), Some(details("x")));
        }
        assert_eq!(c.len(), CAP);
        // the oldest is gone, so it is read again
        assert!(c.should_start(key(0), t));
        assert!(!c.should_start(key(CAP as u32 + 9), t));
    }
}
