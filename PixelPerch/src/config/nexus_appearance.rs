//! Read-only appearance projection from Nexus Explorer to the native shell.
use std::sync::Mutex;
use super::{Backdrop, Config, Rgba, Theme};

const SHARED: &str = "nexus-shared";
static LAST: Mutex<Option<Appearance>> = Mutex::new(None);

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
struct Appearance {
    theme: String,
    accent_color: String,
    backdrop: String,
    hg_surface: Option<u8>,
    hg_tint: Option<u8>,
}

fn system_light() -> bool {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    UISettings::new().ok().and_then(|ui| ui.GetColorValue(UIColorType::Background).ok())
        .is_some_and(|c| u32::from(c.R) + u32::from(c.G) + u32::from(c.B) > 382)
}

fn project(look: &Appearance, light_system: bool) -> Theme {
    let light = look.theme == "light" || (matches!(look.theme.as_str(), "" | "system") && light_system);
    let black = look.theme == "black";
    let solid = look.backdrop == "solid";
    // Match the shared material and approximate the HyperGlass wash with the
    // native compositor's acrylic tint, without running a second capture engine.
    let opacity = if solid { 255 } else if look.backdrop == "glass" {
        let surface = u16::from(look.hg_surface.unwrap_or(50).min(100));
        let tint = u16::from(look.hg_tint.unwrap_or(50).min(100));
        let base = if black { 105 } else if light { 65 } else { 75 };
        (base + surface * 70 / 100 + tint * 70 / 100).min(240) as u8
    } else if black { 158 } else if light { 179 } else { 184 };
    let tint = if black { Rgba(0, 0, 0, opacity) }
        else if light { Rgba(242, 242, 247, opacity) }
        else { Rgba(28, 28, 30, opacity) };
    let text = if light { Rgba(28, 28, 30, 255) } else { Rgba(255, 255, 255, 255) };
    let accent = Rgba::parse(&look.accent_color)
        .or_else(super::accent::read)
        .unwrap_or(super::ACCENT);
    Theme {
        backdrop: if solid { Backdrop::Solid } else { Backdrop::Glass },
        tint,
        text,
        subtext: Rgba(text.0, text.1, text.2, 153),
        accent: super::accent::readable_on(accent, tint),
        chosen: true,
    }
}

/// Set the requested Black/OLED + purple look once when upgrading an existing
/// profile. The settings file is shared by the GPUI roles; future edits to
/// Appearance are never overwritten by the shell. Preserve the old TOML.
pub(crate) fn prepare() -> Result<(), String> {
    let dir = super::data_dir();
    let marker = dir.join("unified-appearance-v1");
    if marker.is_file() { return Ok(()); }
    let folder = dir.join("explorer");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let path = folder.join("settings.toml");
    let existing = match std::fs::read_to_string(&path) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.to_string()),
    };
    let mut table: toml::Table = match &existing {
        Some(text) => toml::from_str(text).map_err(|e| format!("Explorer settings not changed: {e}"))?,
        None => {
            toml::from_str("run_in_background = false\nname_index = false\ndock_enabled = false\ndock_bar_app_theme = true\ncatch_explorer_windows = false").map_err(|e| format!("{e}"))?
        }
    };
    // Capture the user's current purple Windows/island accent when available.
    // Fall back to the same purple family, not a random Windows default.
    let purple = |c: &Rgba| c.2 > c.1 && c.0 > c.1 && c.2 > c.0;
    let accent = super::accent::read().filter(purple)
        .or_else(|| std::fs::read_to_string(super::config_path()).ok()
            .and_then(|s| super::parse(&s).ok()).map(|c| c.active_theme().accent).filter(purple))
        .unwrap_or(Rgba(0x8B, 0x4D, 0xFF, 255));
    let hex = format!("#{:02X}{:02X}{:02X}", accent.0, accent.1, accent.2);
    for (key, value) in [("theme", "black"), ("backdrop", "solid"), ("menu_material", "solid"), ("theme_folder", ""), ("accent_color", hex.as_str())] {
        table.insert(key.into(), toml::Value::String(value.into()));
    }
    table.insert("windows_file_explorer_theme".into(), toml::Value::Boolean(false));
    table.remove("tint");
    table.remove("background_image");
    if let Some(text) = existing {
        let backup = folder.join("settings.before-unified-appearance.toml");
        if !backup.exists() { std::fs::write(backup, text).map_err(|e| e.to_string())?; }
    }
    let new = toml::to_string(&table).map_err(|e| e.to_string())?;
    let tmp = folder.join("nexus-appearance-migration.tmp");
    std::fs::write(&tmp, new).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())?;
    std::fs::write(marker, "1").map_err(|e| e.to_string())
}

pub(super) fn apply(cfg: &mut Config) {
    let path = super::data_dir().join("explorer").join("settings.toml");
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match std::fs::read_to_string(path) {
        Ok(text) => {
            if let Ok(look) = toml::from_str::<Appearance>(&text) {
                *last = Some(look);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            *last = Some(Appearance::default());
        }
        Err(_) => {}
    }
    let look = last.clone().unwrap_or_default();
    drop(last);
    // A previous local opacity (e.g. 100% on Black) must not flatten shared glass.
    let theme = project(&look, system_light());
    cfg.themes.insert(SHARED.into(), theme);
    cfg.theme = SHARED.into();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_preferences_ignore_unrelated_explorer_settings() {
        let p: Appearance = toml::from_str("theme = \"black\"\nbackdrop = \"solid\"\naccent_color = \"#ff8800\"\nshow_hidden = true").unwrap();
        let t = project(&p, true);
        assert_eq!(t.tint, Rgba(0, 0, 0, 255));
        assert_eq!(t.backdrop, Backdrop::Solid);
    }
    #[test]
    fn black_glass_remains_translucent() {
        let p = Appearance { theme: "black".into(), backdrop: "glass".into(), accent_color: "#8844ff".into(), ..Default::default() };
        let t = project(&p, false);
        assert_eq!(t.backdrop, Backdrop::Glass);
        assert!(t.tint.3 > 100 && t.tint.3 < 255);
    }
    #[test]
    fn system_light_and_dark_project_without_changing_local_preferences() {
        let p = Appearance { theme: "system".into(), accent_color: "#0078d4".into(), ..Default::default() };
        assert_eq!(project(&p, true).text, Rgba(28, 28, 30, 255));
        assert_eq!(project(&p, false).text, Rgba(255, 255, 255, 255));
    }
}
