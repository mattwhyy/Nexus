//! Per-app rules, remembered: "always efficiency mode for chrome.exe", "mygame.exe always at high priority".
//! A rule is keyed by the program's file name (case-insensitive), so the same name in two folders shares a
//! rule, the usual shape of "this app". Persistence is one small TOML file of our own
//! (`%APPDATA%\hypertask\rules.toml`, or `$HYPERTASK_CONFIG_DIR\rules.toml` — the folder
//! `crate::state::config_dir` names, the same one `state.toml` uses), read once at start by `init` and
//! written when the Processes menu edits a rule. The collector applies a matching rule to a process and,
//! when the rules change, applies a changed rule again; it is told about the change over a channel, never
//! by watching the file, so a slow or roaming profile cannot stall a collection pass. A rule with neither
//! field set is no rule.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::thread;

use futures::channel::oneshot;
use serde::{Deserialize, Serialize};

use gpui_kit::*;

use crate::snapshot::ProcKey;
use crate::win::process::Priority;

/// A process priority a rule can ask for. Real-time is deliberately absent: it needs administrator
/// rights and can starve the machine; Task Manager's other five are all here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriorityRule {
    Idle,
    BelowNormal,
    #[default]
    Normal,
    AboveNormal,
    High,
}

impl PriorityRule {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "idle" => Self::Idle,
            "below_normal" => Self::BelowNormal,
            "normal" => Self::Normal,
            "above_normal" => Self::AboveNormal,
            "high" => Self::High,
            _ => return None,
        })
    }
}

impl From<PriorityRule> for Priority {
    fn from(rule: PriorityRule) -> Self {
        match rule {
            PriorityRule::Idle => Priority::Idle,
            PriorityRule::BelowNormal => Priority::BelowNormal,
            PriorityRule::Normal => Priority::Normal,
            PriorityRule::AboveNormal => Priority::AboveNormal,
            PriorityRule::High => Priority::High,
        }
    }
}

/// What to do with every process of one program file name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// The program file name, lowercased ("chrome.exe").
    pub name: String,
    /// Always run in efficiency mode. Only `true` is stored; absent is `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub efficiency: bool,
    /// Always run at this priority class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<PriorityRule>,
}

impl Rule {
    fn is_empty(&self) -> bool {
        !self.efficiency && self.priority.is_none()
    }
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Serialize, Deserialize)]
struct File {
    #[serde(default)]
    rule: Vec<Rule>,
}

/// The rules file's text: what `write` puts on disk and `parse` reads back.
pub fn render(rules: &[Rule]) -> String {
    toml::to_string(&File { rule: rules.to_vec() }).unwrap_or_default()
}

/// A rules file's text to its rules. An error is handed back, not swallowed: a file that does not parse
/// must not read as "no rules", or the next save would overwrite the user's hand-edited file with one rule.
pub fn parse(text: &str) -> Result<Vec<Rule>, toml::de::Error> {
    Ok(toml::from_str::<File>(text)?
        .rule
        .into_iter()
        .filter(|r| !r.name.trim().is_empty())
        .collect())
}

/// The list with one program's efficiency rule set or cleared, pruned when nothing is left to ask for.
pub fn set_efficiency(rules: &mut Vec<Rule>, name: &str, on: bool) {
    let rule = entry(rules, name);
    rule.efficiency = on;
    prune(rules, name);
}

/// The list with one program's priority rule set or cleared (clicking the set priority again clears it).
pub fn set_priority(rules: &mut Vec<Rule>, name: &str, priority: Option<PriorityRule>) {
    let rule = entry(rules, name);
    rule.priority = priority;
    prune(rules, name);
}

fn entry<'a>(rules: &'a mut Vec<Rule>, name: &str) -> &'a mut Rule {
    let name = name.to_lowercase();
    if let Some(i) = rules.iter().position(|r| r.name == name) {
        &mut rules[i]
    } else {
        rules.push(Rule {
            name,
            efficiency: false,
            priority: None,
        });
        rules.last_mut().expect("just pushed")
    }
}

fn prune(rules: &mut Vec<Rule>, name: &str) {
    let name = name.to_lowercase();
    rules.retain(|r| !(r.name == name && r.is_empty()));
}

/// The rule for a program file name, if there is one.
pub fn rule_for<'a>(rules: &'a [Rule], name: &str) -> Option<&'a Rule> {
    rules.iter().find(|r| r.name.eq_ignore_ascii_case(name))
}

/// Where rules live: the config folder `state.toml` uses, with `rules.toml` in it.
fn path() -> Option<PathBuf> {
    crate::state::config_dir().map(|d| d.join("rules.toml"))
}

/// What the one read at start found. `Broken` keeps the reason: no rule is saved over a file that could
/// not be read as rules, so a hand-edited file survives until the user fixes or removes it.
#[derive(Debug, PartialEq)]
enum LoadState {
    Ready(Vec<Rule>),
    Broken(String),
}

static LOADED: OnceLock<LoadState> = OnceLock::new();

/// Reads the file; called once from `main`, before the window opens (as `state::init` does for its file).
pub fn init() {
    let _ = LOADED.set(match path() {
        Some(p) => read(&p),
        None => LoadState::Ready(Vec::new()),
    });
}

/// The rules as they were at start (none when `init` was not called, as in tests, or the file was broken).
pub fn loaded() -> Vec<Rule> {
    match LOADED.get() {
        Some(LoadState::Ready(rules)) => rules.clone(),
        _ => Vec::new(),
    }
}

/// The newest list saved this session, if any (see `SAVED`); a collector rebuilt after a panicked pass
/// seeds from this rather than from `loaded()` alone.
pub fn saved() -> Option<Vec<Rule>> {
    SAVED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Why the rules file could not be taken as rules at start, if it could not.
pub fn broken() -> Option<&'static str> {
    match LOADED.get() {
        Some(LoadState::Broken(reason)) => Some(reason),
        _ => None,
    }
}

fn read(path: &Path) -> LoadState {
    match std::fs::read_to_string(path) {
        Ok(text) => match parse(&text) {
            Ok(rules) => LoadState::Ready(rules),
            Err(e) => {
                log::warn!("{} does not parse, so no rules are taken from it and it is left alone: {e}", path.display());
                LoadState::Broken(format!("the rules file does not parse ({e})"))
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => LoadState::Ready(Vec::new()),
        Err(e) => {
            log::warn!("could not read {}: {e}; no rules are applied and the file is left alone", path.display());
            LoadState::Broken(format!("the rules file could not be read ({e})"))
        }
    }
}

/// The newest saved list, waiting for the collector to take it. A mutex slot rather than a channel: the
/// list is state, not a queue — the collector applies only the newest, and a still-waiting older one is
/// simply replaced, never applied last. Registered by `collector::spawn`, which owns the taking.
static PENDING: Mutex<Option<RulesRx>> = Mutex::new(None);

/// The newest list saved this session, for a collector rebuilt after a panicked pass to seed from: the
/// slot above holds it until the collector takes it, and this holds it after that, so rules edited since
/// start are not dropped (to the ones at start) until the next edit.
static SAVED: Mutex<Option<Vec<Rule>>> = Mutex::new(None);

pub type RulesRx = std::sync::Arc<Mutex<Option<Vec<Rule>>>>;

/// Makes the slot the collector takes from, and registers it here for `save` to leave lists in. Called
/// once, by the collector's spawn.
pub fn channel() -> RulesRx {
    let rx: RulesRx = std::sync::Arc::new(Mutex::new(None));
    *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx.clone());
    rx
}

/// Take the list `save` last left, if any; the collector calls this once a pass.
pub fn take(rx: &RulesRx) -> Option<Vec<Rule>> {
    rx.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Tell the collector the rules are now `rules`, replacing any list still waiting its turn.
fn publish(rules: &[Rule]) {
    if let Some(rx) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        *rx.lock().unwrap_or_else(|e| e.into_inner()) = Some(rules.to_vec());
    }
}

/// Remember the rules: the whole list onto its own thread, one write at a time in the order of the clicks,
/// to a temporary file renamed over the old one — so a crash or a full disk mid-write leaves the previous
/// file whole. The returned oneshot resolves once the file holds exactly these rules (and the collector
/// has been told), or with the reason it was not written: the file did not parse at start, there is no
/// config folder, or the write failed.
pub fn save(rules: Vec<Rule>) -> Result<oneshot::Receiver<Result<(), String>>, String> {
    let (tx, rx) = oneshot::channel();
    // one write at a time, in the order of the clicks: two threads must not race on the same temporary file
    static WRITE: Mutex<()> = Mutex::new(());
    let spawned = thread::Builder::new().name("hypertask-rules".into()).spawn(move || {
        let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        let result = write_rules(&rules);
        if result.is_ok() {
            // kept for a collector rebuilt after a panicked pass, whose slot was emptied by taking
            *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(rules.clone());
            publish(&rules);
        }
        let _ = tx.send(result);
    });
    match spawned {
        Ok(_) => Ok(rx),
        Err(e) => Err(format!("could not start the thread that saves the rules: {e}")),
    }
}

fn write_rules(rules: &[Rule]) -> Result<(), String> {
    if let Some(LoadState::Broken(reason)) = LOADED.get() {
        return Err(format!("{reason}, so no rule is saved over it; fix or remove rules.toml and restart HyperTask"));
    }
    let Some(path) = path() else { return Err("no config folder".into()) };
    write(&path, rules).map_err(|e| format!("{}: {e}", path.display()))
}

/// Written to a temporary file and renamed over the old one, so a crash or a full disk mid-write leaves the
/// previous file whole instead of a half-written one.
fn write(path: &Path, rules: &[Rule]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, render(rules))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// What one process is owed: the live rule that has not been put on it yet. A process is identified by
/// its `ProcKey` (pid plus start time), the same identity the snapshot uses everywhere else, so a pid
/// reused after an exit is a different process and is judged on its own.
///
/// `due` is the bookkeeping: one entry per process whose rule is not (yet) known to be on it. A process
/// with no entry is either ruled by nothing or already done; the difference is `marked`, which remembers
/// the exact rule each finished process carries. `plan` reads `marked` to decide what is still owed;
/// `done` moves a process from `due` to `marked`; `set_rules` rewrites `due` from the new list (a changed
/// rule re-enters its processes, an unchanged one leaves their marks alone, so what the user set by hand
/// since is not put back) and forgets marks whose rule changed or went away. Exited processes leave both
/// maps, so neither grows without bound over a long session.
///
/// A refused application is retried less and less often: the first few failures go on successive passes (a
/// process still starting gets its rule promptly), then one pass in thirty, so a permanent refusal (an
/// elevated or protected process of the same name) costs one `OpenProcess` a half minute instead of one a
/// second, and it is logged once, by `log_refusal`. `attempts` counts a process's consecutive refusals;
/// `refused` is the set already logged, pruned with the others.
#[derive(Default)]
pub struct RuleBook {
    /// The live rules, by lowercase program file name.
    rules: HashMap<String, Rule>,
    /// Processes still owed their rule (and refusals, retried at the pace `attempts` sets).
    due: HashSet<ProcKey>,
    /// The exact rule each finished process now carries.
    marked: HashMap<ProcKey, Rule>,
    /// Each process's consecutive refusals of one rule, since it was last planned (or done):
    /// the rule the count belongs to, and how many times it was refused under it.
    attempts: HashMap<ProcKey, (Rule, u32)>,
    /// Processes whose refusal of one rule has been logged, and which rule: a second refusal of
    /// the same rule is not logged again; a changed rule is, once.
    refused: HashMap<ProcKey, Rule>,
    /// Passes since the book was made; the pace is counted in passes, one `plan` per pass.
    passes: u64,
}

/// Retries after this many consecutive failures slow to one in `SLOW_EVERY` passes.
const FAST_FAILURES: u32 = 3;
/// After `FAST_FAILURES`, a refused process is retried once every this many passes.
const SLOW_EVERY: u64 = 30;

impl RuleBook {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self {
            rules: rules.into_iter().map(|r| (r.name.to_lowercase(), r)).collect(),
            due: HashSet::new(),
            marked: HashMap::new(),
            attempts: HashMap::new(),
            refused: HashMap::new(),
            passes: 0,
        }
    }

    /// Whether no rules are live: the collector asks once a pass without cloning the list to find out.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn set_rules(&mut self, rules: Vec<Rule>) {
        let fresh: HashMap<String, Rule> = rules.into_iter().map(|r| (r.name.to_lowercase(), r)).collect();
        // a mark survives only while its program's rule is still exactly that rule
        self.marked.retain(|_, carried| {
            fresh.get(&carried.name.to_lowercase()).is_some_and(|live| live == carried)
        });
        self.rules = fresh;
        // everything still owed is re-judged against the new list on the next plan. A refusal's
        // pace and single log belong to the rule refused under: an unchanged rule keeps both (so
        // re-saving the same list neither re-logs nor speeds the retry up), a changed one starts
        // afresh on both counts.
        self.due.clear();
        let live_rules = self.rules.clone();
        self.attempts
            .retain(|_, (rule, _)| live_rules.get(&rule.name.to_lowercase()) == Some(rule));
        self.refused
            .retain(|_, rule| live_rules.get(&rule.name.to_lowercase()) == Some(rule));
    }

    /// `(process, rule)` pairs to apply now, for the given `(key, program file name)` rows: every process
    /// whose live rule is not yet marked on it and whose retry pace is due. A refused application stays
    /// unmarked, so it is planned again at the pace `attempts` sets; the caller marks each success with
    /// `done` and each refusal with `log_refusal`.
    pub fn plan(&mut self, procs: &[(ProcKey, &str)]) -> Vec<(ProcKey, Rule)> {
        self.passes += 1;
        let mut out = Vec::new();
        let mut live = HashSet::with_capacity(procs.len());
        for (key, name) in procs {
            live.insert(*key);
            let Some(rule) = self.rules.get(&name.to_lowercase()) else {
                continue;
            };
            if self.marked.get(key) == Some(rule) {
                continue;
            }
            // a process refused often enough under this rule is retried once in SLOW_EVERY passes
            let attempts = self
                .attempts
                .get(key)
                .filter(|(refused_rule, _)| refused_rule == rule)
                .map(|(_, n)| *n)
                .unwrap_or(0);
            if attempts >= FAST_FAILURES && !self.passes.is_multiple_of(SLOW_EVERY) {
                continue;
            }
            self.due.insert(*key);
            out.push((*key, rule.clone()));
        }
        // processes that exited leave the maps, so none of them grows without bound over a long session
        self.due.retain(|key| live.contains(key));
        self.marked.retain(|key, _| live.contains(key));
        self.attempts.retain(|key, _| live.contains(key));
        self.refused.retain(|key, _| live.contains(key));
        out
    }

    /// The rule is on this process; it is not planned again until its program's rule changes. A process
    /// with no live rule (its rule went away between plan and done) keeps no mark.
    pub fn done(&mut self, key: ProcKey, rule: Rule) {
        self.due.remove(&key);
        if self.rules.values().any(|r| r == &rule) {
            self.marked.insert(key, rule);
        }
        self.attempts.remove(&key);
        self.refused.remove(&key);
    }

    /// A refusal of `rule` for this process: counted for the retry pace, and `true` the first time
    /// under this rule, so the caller logs it once per process per rule instead of every pass.
    pub fn refused(&mut self, key: ProcKey, rule: &Rule) -> bool {
        let slot = self.attempts.entry(key).or_insert_with(|| (rule.clone(), 0));
        if slot.0 == *rule {
            slot.1 += 1;
        } else {
            *slot = (rule.clone(), 1);
        }
        let already = self.refused.insert(key, rule.clone()).is_some_and(|kept| kept == *rule);
        !already
    }
}

/// The context menu's priority items: "always this priority for this app", carrying the choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetRulePriority(pub PriorityRule);

impl Action for SetRulePriority {
    fn boxed_clone(&self) -> Box<dyn Action> {
        Box::new(*self)
    }

    fn partial_eq(&self, other: &dyn Action) -> bool {
        other.as_any().downcast_ref::<Self>().is_some_and(|o| o == self)
    }

    fn name(&self) -> &'static str {
        "SetRulePriority"
    }

    fn name_for_type() -> &'static str
    where
        Self: Sized,
    {
        "SetRulePriority"
    }

    fn build(value: serde_json::Value) -> Result<Box<dyn Action>> {
        let name = value.get("priority").and_then(|v| v.as_str()).unwrap_or_default();
        match PriorityRule::from_name(name) {
            Some(priority) => Ok(Box::new(Self(priority))),
            None => Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("unknown priority rule: {name}")).into()),
        }
    }
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's glob brings its own `test` attribute, which shadows the built-in one
    use super::{LoadState, Rule, RuleBook, parse, read, render, rule_for, set_efficiency, set_priority, write};
    use crate::rules::PriorityRule;
    use crate::snapshot::ProcKey;

    fn key(pid: u32) -> ProcKey {
        ProcKey { pid, start_time: 7 }
    }

    #[test]
    fn a_rendered_file_parses_back() {
        let rules = vec![
            Rule { name: "chrome.exe".into(), efficiency: true, priority: None },
            Rule { name: "game.exe".into(), efficiency: false, priority: Some(PriorityRule::High) },
        ];
        let text = render(&rules);
        assert!(text.contains("name = \"chrome.exe\""), "{text}");
        assert!(text.contains("priority = \"high\""), "{text}");
        assert_eq!(parse(&text).unwrap(), rules);
        assert!(parse("this is not [toml").is_err(), "a broken file reports an error, not an empty set");
        assert_eq!(parse("").unwrap(), Vec::<Rule>::new());
    }

    #[test]
    fn editing_a_rule_sets_clears_and_prunes() {
        let mut rules = Vec::new();
        set_efficiency(&mut rules, "Chrome.EXE", true);
        assert!(rule_for(&rules, "chrome.exe").unwrap().efficiency);
        set_priority(&mut rules, "chrome.exe", Some(PriorityRule::Idle));
        assert_eq!(rule_for(&rules, "chrome.exe").unwrap().priority, Some(PriorityRule::Idle));
        set_priority(&mut rules, "chrome.exe", None);
        set_efficiency(&mut rules, "chrome.exe", false);
        assert!(rules.is_empty(), "an emptied rule is removed: {rules:?}");
    }

    #[test]
    fn an_applied_rule_is_planned_until_done_and_replanned_only_when_it_changes() {
        let chrome = |priority| Rule { name: "chrome.exe".into(), efficiency: false, priority: Some(priority) };
        let mut engine = RuleBook::new(vec![chrome(PriorityRule::BelowNormal)]);
        let procs = [(key(10), "chrome.exe"), (key(11), "other.exe")];
        let planned = engine.plan(&procs);
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].0, key(10));
        assert_eq!(engine.plan(&procs).len(), 1, "not marked done, so it is planned again: the retry");
        engine.done(key(10), planned[0].1.clone());
        assert!(engine.plan(&procs).is_empty(), "on, so it is not put on again");
        // a new process of the same app (restarted, or a second window) gets it once too
        let second = engine.plan(&[(key(12), "Chrome.exe")]);
        assert_eq!(second.len(), 1);
        engine.done(key(12), second[0].1.clone());
        // another app gains a rule: chrome's processes keep theirs (a hand change is not undone). The
        // chrome process keeps the same priority it was marked done with below normal.
        engine.set_rules(vec![
            chrome(PriorityRule::BelowNormal),
            Rule { name: "other.exe".into(), efficiency: true, priority: None },
        ]);
        let both = engine.plan(&procs);
        assert_eq!(both.len(), 2, "chrome's second window and other.exe are planned");
        for (key, rule) in both {
            engine.done(key, rule);
        }
        // chrome's rule changes: only its process is planned with the new one. other.exe's rule is gone,
        // so its mark went too, but with no rule now nothing is planned for it.
        engine.set_rules(vec![chrome(PriorityRule::High)]);
        let again = engine.plan(&procs);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].1.priority, Some(PriorityRule::High));
        engine.done(key(10), again[0].1.clone());
        // the rule goes away and comes back exactly: its mark went with it, so it is applied again
        engine.set_rules(vec![]);
        assert!(engine.plan(&procs).is_empty());
        engine.set_rules(vec![chrome(PriorityRule::High)]);
        assert_eq!(engine.plan(&procs).len(), 1);
    }

    #[test]
    fn a_refusal_is_logged_once_and_retried_less_and_less_often() {
        let chrome = |priority| Rule { name: "chrome.exe".into(), efficiency: false, priority: Some(priority) };
        let high = chrome(PriorityRule::High);
        let idle = chrome(PriorityRule::Idle);
        let mut book = RuleBook::new(vec![high.clone()]);
        let procs = [(key(10), "chrome.exe")];
        assert!(!book.is_empty());
        // the first refusals come on successive passes and only the first is logged
        assert_eq!(book.plan(&procs).len(), 1);
        assert!(book.refused(key(10), &high), "the first refusal is the one to log");
        assert_eq!(book.plan(&procs).len(), 1);
        assert!(!book.refused(key(10), &high), "a second refusal is not logged again");
        assert_eq!(book.plan(&procs).len(), 1);
        assert!(!book.refused(key(10), &high));
        // past the fast failures the retry slows to one pass in thirty: most passes plan nothing
        let mut planned = 0;
        for _ in 0..60 {
            planned += book.plan(&procs).len();
            book.refused(key(10), &high);
        }
        assert_eq!(planned, 2, "two of sixty passes retry: the slow pace, not every pass");
        // a changed rule resets the pace and allows one fresh log
        book.set_rules(vec![idle.clone()]);
        assert_eq!(book.plan(&procs).len(), 1, "a changed rule is planned at once");
        assert!(book.refused(key(10), &idle), "and its refusal is logged once afresh");
        // re-saving the unchanged rule keeps its single log (and its pace: the refusal logged
        // under idle counts with the two after it, so the pace slows on the same schedule)
        book.set_rules(vec![idle.clone()]);
        assert_eq!(book.plan(&procs).len(), 1, "the next refusal comes at once");
        assert!(!book.refused(key(10), &idle), "and is not logged again");
        assert_eq!(book.plan(&procs).len(), 1);
        assert!(!book.refused(key(10), &idle));
        let mut planned = 0;
        for _ in 0..60 {
            planned += book.plan(&procs).len();
            book.refused(key(10), &idle);
        }
        assert_eq!(planned, 2, "the unchanged rule's pace survived the re-save");
        // done clears both the count and the log
        book.done(key(10), idle.clone());
        assert!(book.plan(&procs).is_empty(), "marked done, so nothing is owed");
        assert!(RuleBook::new(vec![]).is_empty());
    }

    #[test]
    fn the_file_is_written_whole_and_read_back() {
        let dir = std::env::temp_dir().join(format!("hypertask-rules-{}", std::process::id()));
        let path = dir.join("sub").join("rules.toml");
        let rules = vec![
            Rule { name: "chrome.exe".into(), efficiency: true, priority: None },
            Rule { name: "game.exe".into(), efficiency: false, priority: Some(PriorityRule::High) },
        ];
        write(&path, &rules).unwrap();
        assert_eq!(read(&path), LoadState::Ready(rules));
        assert!(!path.with_extension("toml.tmp").exists());
        let _ = std::fs::write(&path, "this is not [toml");
        assert!(matches!(read(&path), LoadState::Broken(_)), "a broken file is kept as broken, not as no rules");
        assert_eq!(read(&dir.join("missing.toml")), LoadState::Ready(Vec::new()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
