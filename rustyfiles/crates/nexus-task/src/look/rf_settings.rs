//! The four rustyfiles settings HyperTask follows: light/dark/black, accent, window material and theme folder. Read
//! from rustyfiles' own `settings.toml` and never written: rustyfiles owns that file.

use std::path::PathBuf;

use super::accent::parse_hex;

/// rustyfiles' `ThemePref` (`settings.rs` there), stored lowercase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
    Black,
}

impl ThemePref {
    /// The value as rustyfiles stores it (and passes it in `--theme`); anything unknown follows the system.
    pub fn code(&self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
            ThemePref::Black => "black",
        }
    }

    pub fn from_setting(value: &str) -> ThemePref {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => ThemePref::Light,
            "dark" => ThemePref::Dark,
            "black" => ThemePref::Black,
            _ => ThemePref::System,
        }
    }
}

/// rustyfiles' `AnimPref` (Settings > Appearance > Animations): the charts glide only when it allows motion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Animations {
    /// As Windows' "Animation effects" says.
    #[default]
    System,
    On,
    Off,
}

/// rustyfiles' `BackdropPref`, stored lowercase. `Glass` is rustyfiles' HyperGlass, which HyperTask doesn't reproduce.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
    Solid,
    Glass,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RfLook {
    pub theme: ThemePref,
    /// The user's own accent as 0xRRGGBB; `None` means Windows' accent.
    pub accent: Option<u32>,
    pub backdrop: Backdrop,
    pub theme_folder: Option<String>,
    pub animations: Animations,
    /// rustyfiles' interface font (Settings › Appearance › Font); `None` is its default.
    pub font: Option<String>,
    /// rustyfiles' text size, percent of the usual (87, 100, 112); 0 when the file doesn't say, read as 100.
    pub text_percent: u16,
    /// rustyfiles writes in classic Segoe UI: its File Explorer look with Explorer's own measures.
    pub explorer_font: bool,
    /// rustyfiles' HyperGlass look, 0-100 each: frost, tint, refraction, saturation, surface wash (its Settings ›
    /// HyperGlass), and whether a glass behind other windows may rest.
    pub hg: [u8; 5],
    pub hg_freeze_behind: bool,
}

/// rustyfiles' own HyperGlass defaults, for keys its settings file doesn't have.
pub const HG_DEFAULT: [u8; 5] = [52, 50, 67, 62, 50];

impl Default for RfLook {
    fn default() -> Self {
        Self {
            theme: ThemePref::default(),
            accent: None,
            backdrop: Backdrop::default(),
            theme_folder: None,
            animations: Animations::default(),
            font: None,
            text_percent: 0,
            explorer_font: false,
            hg: HG_DEFAULT,
            hg_freeze_behind: false,
        }
    }
}

impl RfLook {
    /// The font rustyfiles' windows write in, by rustyfiles' own rule (`settings::apply_font` there): the chosen one,
    /// else Segoe UI with the File Explorer measures, else Windows 11's Segoe UI Variable where it is installed.
    pub fn ui_font(&self, segoe_variable_installed: bool) -> Option<String> {
        if let Some(f) = &self.font {
            return Some(f.clone());
        }
        if self.explorer_font {
            return Some("Segoe UI".into());
        }
        segoe_variable_installed.then(|| "Segoe UI Variable Text".into())
    }

    /// The windows' base size (rem) for the text size, as rustyfiles' `rem_for`: 16 px times the percent, within 75-125 %.
    pub fn rem(&self) -> f32 {
        let percent = if self.text_percent == 0 { 100 } else { self.text_percent };
        16.0 * f32::from(percent.clamp(75, 125)) / 100.0
    }
}

/// Reads the keys one by one instead of deserializing the whole file: a newer rustyfiles may write a value HyperTask
/// doesn't know, and that must fall back to the default for that key, not throw away the whole look.
pub fn parse_settings(text: &str) -> Result<RfLook, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
    let str_of = |key: &str| table.get(key).and_then(|v| v.as_str()).map(str::trim);
    let theme = str_of("theme").map_or(ThemePref::System, ThemePref::from_setting);
    let backdrop = match str_of("backdrop") {
        Some("micaalt") => Backdrop::MicaAlt,
        Some("acrylic") => Backdrop::Acrylic,
        Some("solid") => Backdrop::Solid,
        Some("glass") => Backdrop::Glass,
        _ => Backdrop::Mica,
    };
    let animations = match str_of("animations") {
        Some("on") => Animations::On,
        Some("off") => Animations::Off,
        _ => Animations::System,
    };
    let bool_of = |key: &str| table.get(key).and_then(|v| v.as_bool()).unwrap_or(false);
    let mut hg = HG_DEFAULT;
    for (slot, key) in hg.iter_mut().zip(["hg_frost", "hg_tint", "hg_refraction", "hg_saturation", "hg_surface"]) {
        if let Some(v) = table.get(key).and_then(|v| v.as_integer()) {
            *slot = v.clamp(0, 100) as u8;
        }
    }
    Ok(RfLook {
        hg,
        hg_freeze_behind: bool_of("hg_freeze_behind"),
        font: str_of("font").filter(|s| !s.is_empty()).map(String::from),
        text_percent: table
            .get("text_percent")
            .and_then(|v| v.as_integer())
            .and_then(|v| u16::try_from(v).ok())
            .unwrap_or(0),
        explorer_font: bool_of("windows_file_explorer_theme") && bool_of("explorer_metrics"),
        animations,
        theme,
        accent: str_of("accent_color").and_then(parse_hex),
        backdrop,
        theme_folder: str_of("theme_folder")
            .filter(|s| !s.is_empty())
            .map(String::from),
    })
}

/// rustyfiles' settings folder: `RUSTYFILES_CONFIG_DIR` when set (its test copies), else `%APPDATA%\rustyfiles`.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_from(
        std::env::var_os("RUSTYFILES_CONFIG_DIR"),
        std::env::var_os("APPDATA"),
    )
}

fn config_dir_from(
    override_dir: Option<std::ffi::OsString>,
    appdata: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    match override_dir.filter(|d| !d.is_empty()) {
        Some(d) => Some(PathBuf::from(d)),
        None => appdata
            .filter(|d| !d.is_empty())
            .map(|d| PathBuf::from(d).join("rustyfiles")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_four_keys() {
        let l = parse_settings(
            "theme = \"black\"\naccent_color = \"#FF8800\"\nbackdrop = \"solid\"\ntheme_folder = \"Nord\"\nother = 1",
        )
        .unwrap();
        assert_eq!(
            l,
            RfLook {
                theme: ThemePref::Black,
                accent: Some(0xFF8800),
                backdrop: Backdrop::Solid,
                theme_folder: Some("Nord".into()),
                animations: Animations::System,
                font: None,
                text_percent: 0,
                explorer_font: false,
                hg: HG_DEFAULT,
                hg_freeze_behind: false,
            }
        );
        let hg = parse_settings("hg_frost = 37\nhg_surface = 148\nhg_tint = \"x\"\nhg_freeze_behind = true").unwrap();
        assert_eq!(hg.hg, [37, 50, 67, 62, 100]);
        assert!(hg.hg_freeze_behind);
        assert_eq!(parse_settings("animations = \"on\"").unwrap().animations, Animations::On);
        assert_eq!(parse_settings("animations = \"off\"").unwrap().animations, Animations::Off);
    }

    #[test]
    fn the_font_and_text_size_follow_rustyfiles_rule() {
        let l = parse_settings("font = \"Cal Sans UI\"\ntext_percent = 112").unwrap();
        assert_eq!(l.ui_font(true).as_deref(), Some("Cal Sans UI"));
        assert!((l.rem() - 17.92).abs() < 1e-3);
        // no font chosen: Segoe UI Variable where installed, else gpui-kit's own
        let d = parse_settings("").unwrap();
        assert_eq!(d.ui_font(true).as_deref(), Some("Segoe UI Variable Text"));
        assert_eq!(d.ui_font(false), None);
        assert_eq!(d.rem(), 16.0);
        // the File Explorer look with its measures writes in classic Segoe UI
        let e = parse_settings("windows_file_explorer_theme = true\nexplorer_metrics = true").unwrap();
        assert_eq!(e.ui_font(true).as_deref(), Some("Segoe UI"));
        // out of range sizes are held to 75-125 %
        assert_eq!(parse_settings("text_percent = 300").unwrap().rem(), 20.0);
        assert_eq!(parse_settings("text_percent = \"big\"").unwrap().rem(), 16.0);
    }

    #[test]
    fn every_backdrop_value_is_known() {
        for (v, b) in [
            ("mica", Backdrop::Mica),
            ("micaalt", Backdrop::MicaAlt),
            ("acrylic", Backdrop::Acrylic),
            ("solid", Backdrop::Solid),
            ("glass", Backdrop::Glass),
        ] {
            assert_eq!(
                parse_settings(&format!("backdrop = \"{v}\""))
                    .unwrap()
                    .backdrop,
                b
            );
        }
    }

    #[test]
    fn missing_keys_and_empty_values_mean_default() {
        assert_eq!(parse_settings("").unwrap(), RfLook::default());
        assert_eq!(
            parse_settings("accent_color = \"\"\ntheme_folder = \"\"").unwrap(),
            RfLook::default()
        );
    }

    #[test]
    fn unknown_values_mean_default() {
        let l = parse_settings(
            "theme = \"sepia\"\nbackdrop = \"glass2\"\naccent_color = \"red\"\ntheme_folder = 5",
        )
        .unwrap();
        assert_eq!(l, RfLook::default());
    }

    #[test]
    fn broken_toml_is_an_error() {
        assert!(parse_settings("theme = \"dark").is_err());
    }

    #[test]
    fn config_dir_prefers_the_test_folder() {
        assert_eq!(
            config_dir_from(
                Some(r"D:\cfg".into()),
                Some(r"C:\Users\u\AppData\Roaming".into())
            ),
            Some(PathBuf::from(r"D:\cfg"))
        );
        assert_eq!(
            config_dir_from(Some("".into()), Some(r"C:\Roaming".into())),
            Some(PathBuf::from(r"C:\Roaming\rustyfiles"))
        );
        assert_eq!(config_dir_from(None, None), None);
    }
}
