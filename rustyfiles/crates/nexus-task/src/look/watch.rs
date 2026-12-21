//! Keeps the look in step with rustyfiles and Windows. A thread of its own reads rustyfiles' settings, the theme
//! folder and Windows' accent every few seconds, so the UI thread never touches the disk or the registry; it sends
//! the result only when something changed.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use futures::channel::mpsc;

use super::accent::{AccentShades, parse_palette};
use super::resolve::Sources;
use super::rf_settings::{RfLook, ThemePref, config_dir, parse_settings};
use super::theme_folder::{ThemeColors, parse_theme_colors, theme_toml_path};

/// How often the sources are checked. Changing a setting in rustyfiles shows up in HyperTask within this time.
const POLL: Duration = Duration::from_secs(2);

/// `None`: the file isn't there (rustyfiles not installed, no theme): use the default. `Some(Err)`: it couldn't be
/// read or parsed, most likely because rustyfiles is writing it right now: keep what was shown, so the window
/// doesn't flash to the default look and back.
fn pick<T: Clone + Default>(prev: &T, read: Option<Result<T, String>>) -> T {
    match read {
        None => T::default(),
        Some(Ok(v)) => v,
        Some(Err(_)) => prev.clone(),
    }
}

pub fn next_sources(
    prev: &Sources,
    settings: Option<Result<RfLook, String>>,
    theme: Option<Result<ThemeColors, String>>,
    windows_accent: Option<AccentShades>,
    mica_supported: bool,
) -> Sources {
    Sources {
        rf: pick(&prev.rf, settings),
        theme: pick(&prev.theme, theme),
        windows_accent,
        mica_supported,
    }
}

/// The look when rustyfiles' settings.toml is not there: defaults, with the theme rustyfiles passed if it did.
fn without_settings(theme_arg: Option<ThemePref>) -> RfLook {
    RfLook {
        theme: theme_arg.unwrap_or_default(),
        ..RfLook::default()
    }
}

fn mica_build(build: &str) -> bool {
    // the GPUI fork applies a system backdrop only from build 22621 (Windows 11 22H2); below that it ignores the
    // request, and a translucent window would show black
    build.trim().parse::<u32>().is_ok_and(|b| b >= 22621)
}

/// A file read only when its modification time changed, so a broken file is parsed (and logged) once, not every poll.
/// Keyed by path too: two theme files can carry the same time (unpacked from one archive).
struct Cached<T> {
    path: Option<PathBuf>,
    stamp: Option<SystemTime>,
    value: Option<Result<T, String>>,
}

impl<T: Clone> Cached<T> {
    fn new() -> Self {
        Self {
            path: None,
            stamp: None,
            value: None,
        }
    }

    fn get(
        &mut self,
        path: Option<&Path>,
        parse: impl Fn(&str) -> Result<T, String>,
    ) -> Option<Result<T, String>> {
        let Some(path) = path else {
            self.stamp = None;
            self.value = None;
            return None;
        };
        if self.path.as_deref() != Some(path) {
            self.path = Some(path.to_path_buf());
            self.stamp = None;
            self.value = None;
        }
        let stamp = match std::fs::metadata(path) {
            Ok(m) => m.modified().ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.stamp = None;
                self.value = None;
                return None;
            }
            Err(e) => {
                log::warn!("{}: {e}", path.display());
                return Some(Err(e.to_string()));
            }
        };
        if stamp.is_none() || stamp != self.stamp || self.value.is_none() {
            let read = std::fs::read_to_string(path)
                .map_err(|e| e.to_string())
                .and_then(|text| parse(&text));
            if let Err(e) = &read {
                log::warn!("{}: {e}", path.display());
            }
            self.stamp = stamp;
            self.value = Some(read);
        }
        self.value.clone()
    }
}

/// `theme_arg` is `--theme`: rustyfiles' light/dark/black choice as it started the add-on. It is used while its
/// settings.toml can't be found (a portable copy keeps it elsewhere); when the file is there, the file wins, so a
/// change made in rustyfiles later still shows.
pub fn watch(theme_arg: Option<ThemePref>) -> mpsc::Receiver<Sources> {
    let (mut tx, rx) = mpsc::channel::<Sources>(1);
    thread::Builder::new()
        .name("hypertask-look".into())
        .spawn(move || {
            let mica = crate::win::registry::build_number().is_some_and(|b| mica_build(&b));
            let dir = config_dir();
            let mut settings = Cached::new();
            let mut theme = Cached::new();
            let mut prev: Option<Sources> = None;
            loop {
                let base = prev.clone().unwrap_or_default();
                let settings_path = dir.as_ref().map(|d| d.join("settings.toml"));
                let rf = match settings.get(settings_path.as_deref(), parse_settings) {
                    None => without_settings(theme_arg),
                    read => pick(&base.rf, read),
                };
                let theme_path = dir
                    .as_deref()
                    .zip(rf.theme_folder.as_deref())
                    .and_then(|(d, name)| theme_toml_path(d, name));
                let colors = theme.get(theme_path.as_deref(), parse_theme_colors);
                let accent =
                    crate::win::registry::accent_palette().and_then(|raw| parse_palette(&raw));
                let next = next_sources(&base, Some(Ok(rf)), colors, accent, mica);
                if prev.as_ref() != Some(&next) {
                    match tx.try_send(next.clone()) {
                        Ok(()) => prev = Some(next),
                        Err(e) if e.is_disconnected() => break, // the window is gone
                        Err(_) => {} // the UI hasn't taken the last one yet: try again next round
                    }
                }
                thread::sleep(POLL);
            }
        })
        .expect("spawn look watcher thread");
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::rf_settings::{RfLook, ThemePref};

    fn dark() -> Sources {
        Sources {
            rf: RfLook {
                theme: ThemePref::Dark,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn broken_file_keeps_previous_look() {
        let prev = dark();
        let next = next_sources(&prev, Some(Err("eof".into())), None, None, true);
        assert_eq!(next.rf, prev.rf);
    }

    #[test]
    fn missing_settings_file_means_defaults() {
        assert_eq!(
            next_sources(&dark(), None, None, None, true).rf,
            RfLook::default()
        );
    }

    #[test]
    fn without_settings_the_passed_theme_is_used() {
        assert_eq!(without_settings(Some(ThemePref::Black)).theme, ThemePref::Black);
        assert_eq!(without_settings(None), RfLook::default());
        assert_eq!(ThemePref::from_setting("Dark"), ThemePref::Dark);
        assert_eq!(ThemePref::from_setting("neon"), ThemePref::System);
    }

    #[test]
    fn a_good_file_replaces_the_previous_look() {
        let light = RfLook {
            theme: ThemePref::Light,
            ..Default::default()
        };
        assert_eq!(
            next_sources(&dark(), Some(Ok(light.clone())), None, None, false).rf,
            light
        );
    }

    #[test]
    fn mica_and_accent_are_taken_as_given() {
        let a = crate::look::accent::from_color(0x123456);
        let n = next_sources(&dark(), None, None, Some(a), true);
        assert_eq!(n.windows_accent, Some(a));
        assert!(n.mica_supported);
    }

    #[test]
    fn build_number_decides_mica() {
        // the GPUI fork sets the backdrop only from 22621 (Windows 11 22H2); 21H2 would get a see-through window
        assert!(!mica_build("22000"));
        assert!(mica_build("22621"));
        assert!(mica_build(" 26100 "));
        assert!(!mica_build("19045"));
        assert!(!mica_build("garbage"));
    }

    #[test]
    fn another_file_with_the_same_time_is_read_anew() {
        let dir = std::env::temp_dir().join(format!("hypertask-cached-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.toml"), dir.join("b.toml"));
        std::fs::write(&a, "nord").unwrap();
        std::fs::write(&b, "dracula").unwrap();
        let t = std::fs::metadata(&a).unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&b)
            .unwrap()
            .set_modified(t)
            .unwrap();

        let mut cache = Cached::new();
        let read = |s: &str| Ok::<_, String>(s.to_string());
        assert_eq!(cache.get(Some(&a), read), Some(Ok("nord".into())));
        assert_eq!(cache.get(Some(&b), read), Some(Ok("dracula".into())));
        std::fs::remove_dir_all(&dir).ok();
    }
}
