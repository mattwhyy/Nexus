//! Command line. rustyfiles starts the add-on with `--lang <code>` and `--theme <system|light|dark|black>`
//! (gelenmedya/rustyfiles#1156); both `--lang ru-RU` and `--lang=ru-RU` are read. Anything else is ignored, so a
//! newer rustyfiles that passes more does not stop an older add-on from starting.

use crate::elevate::{Job, OPEN_TASKMGR_ARG, REPLACE_ARG, RESTORE_ARG, Toggle};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub lang: Option<String>,
    /// rustyfiles' `theme` setting; used while its settings.toml can't be found (see `look::watch`).
    pub theme: Option<String>,
    /// `--after <pid>`: the instance that restarted this one as administrator; waited for before anything else.
    pub after: Option<u32>,
    /// `--replace-task-manager` / `--restore-task-manager` / `--open-task-manager`: this start is the
    /// elevated helper that does its one job and exits (gelenmedya/hypertask#1).
    pub job: Option<Job>,
}

impl Args {
    /// The arguments for a new instance that replaces this one (the restart as administrator).
    pub fn restart_args(&self, pid: u32) -> Vec<String> {
        let mut v = vec!["--nexus-task-manager".to_string()];
        for (name, value) in [("--lang", &self.lang), ("--theme", &self.theme)] {
            if let Some(value) = value {
                v.extend([name.to_string(), value.clone()]);
            }
        }
        v.extend(["--after".to_string(), pid.to_string()]);
        v
    }
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Args {
    let mut out = Args::default();
    let mut it = args.into_iter().peekable();
    while let Some(a) = it.next() {
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) => (n.to_string(), Some(v.to_string())),
            None => (a, None),
        };
        if name == "--after" {
            out.after = inline.or_else(|| it.next_if(|v| !v.starts_with("--"))).and_then(|v| v.parse().ok());
            continue;
        }
        if name == REPLACE_ARG {
            out.job = Some(Job::Toggle(Toggle::Replace));
            continue;
        }
        if name == RESTORE_ARG {
            out.job = Some(Job::Toggle(Toggle::Restore));
            continue;
        }
        if name == OPEN_TASKMGR_ARG {
            out.job = Some(Job::OpenTaskManager);
            continue;
        }
        let slot = match name.as_str() {
            "--lang" => &mut out.lang,
            "--theme" => &mut out.theme,
            _ => continue,
        };
        // a missing value leaves the next option where it is
        *slot = inline
            .or_else(|| it.next_if(|v| !v.starts_with("--")))
            .filter(|v| !v.is_empty());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Args {
        parse(a.iter().map(|s| s.to_string()))
    }

    #[test]
    fn both_forms_are_read() {
        assert_eq!(p(&["--lang", "ru-RU"]).lang.as_deref(), Some("ru-RU"));
        assert_eq!(p(&["--lang=de-DE"]).lang.as_deref(), Some("de-DE"));
        let a = p(&["--theme", "black", "--lang", "en"]);
        assert_eq!((a.theme.as_deref(), a.lang.as_deref()), (Some("black"), Some("en")));
    }

    #[test]
    fn after_takes_a_pid() {
        assert_eq!(p(&["--after", "1234"]).after, Some(1234));
        assert_eq!(p(&["--after", "x"]).after, None);
    }

    /// What a restart as administrator passes on: the language and theme, never an old `--after`.
    #[test]
    fn restart_args_keep_language_and_theme() {
        let a = p(&["--lang", "ru-RU", "--after", "9", "--theme", "dark"]);
        assert_eq!(a.restart_args(42), vec!["--nexus-task-manager", "--lang", "ru-RU", "--theme", "dark", "--after", "42"]);
        assert_eq!(Args::default().restart_args(7), vec!["--nexus-task-manager", "--after", "7"]);
    }

    #[test]
    fn the_task_manager_toggle_flags_are_read() {
        assert_eq!(p(&["--replace-task-manager"]).job, Some(crate::elevate::Job::Toggle(crate::elevate::Toggle::Replace)));
        assert_eq!(p(&["--restore-task-manager", "--lang", "ru-RU"]).job, Some(crate::elevate::Job::Toggle(crate::elevate::Toggle::Restore)));
        assert_eq!(p(&["--open-task-manager"]).job, Some(crate::elevate::Job::OpenTaskManager));
        assert_eq!(p(&["--open-task-manager", "--lang", "ru-RU"]).lang.as_deref(), Some("ru-RU"));
        assert_eq!(p(&["--replace-task-manager", "--lang", "ru-RU"]).lang.as_deref(), Some("ru-RU"));
        assert_eq!(Args::default().job, None);
    }

    #[test]
    fn unknown_and_missing_values_are_ignored() {
        assert_eq!(p(&["--future", "x", "--lang"]), Args::default());
        assert_eq!(p(&["--lang", "--theme", "dark"]).lang, None);
        assert_eq!(p(&["--lang", "--theme", "dark"]).theme.as_deref(), Some("dark"));
    }

    /// From #14: when Windows launches HyperTask as the Task Manager replacement, it passes this exe's path
    /// as the first argument; the parser must not let it swallow the options that follow.
    #[test]
    fn ifeo_target_path_argument_is_ignored() {
        let a = p(&[r"C:\Windows\System32\taskmgr.exe", "--lang", "fr-FR"]);
        assert_eq!(a.lang.as_deref(), Some("fr-FR"));
        assert_eq!(a.theme, None);
        assert_eq!(a.after, None);
    }
}
