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
}

fn system_light() -> bool {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    UISettings::new().ok().and_then(|ui| ui.GetColorValue(UIColorType::Background).ok())
        .is_some_and(|c| u32::from(c.R) + u32::from(c.G) + u32::from(c.B) > 382)
}

fn project(look: &Appearance, light_system: bool) -> Theme {
    let light = look.theme == "light" || (matches!(look.theme.as_str(), "" | "system") && light_system);
    let black = look.theme == "black";
    let solid = black || look.backdrop == "solid";
    let tint = if black { Rgba(0, 0, 0, 255) }
        else if light { Rgba(242, 242, 247, if solid { 255 } else { 179 }) }
        else { Rgba(28, 28, 30, if solid { 255 } else { 184 }) };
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
    let mut theme = project(&look, system_light());
    if let Some(percent) = cfg.island.opacity {
        if theme.backdrop != Backdrop::Solid {
            theme = theme.with_opacity(percent);
        }
    }
    cfg.themes.insert(SHARED.into(), theme);
    cfg.theme = SHARED.into();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_preferences_ignore_unrelated_explorer_settings() {
        let p: Appearance = toml::from_str("theme = \"black\"\naccent_color = \"#ff8800\"\nshow_hidden = true").unwrap();
        let t = project(&p, true);
        assert_eq!(t.tint, Rgba(0, 0, 0, 255));
        assert_eq!(t.backdrop, Backdrop::Solid);
    }
    #[test]
    fn system_light_and_dark_project_without_changing_local_preferences() {
        let p = Appearance { theme: "system".into(), accent_color: "#0078d4".into(), ..Default::default() };
        assert_eq!(project(&p, true).text, Rgba(28, 28, 30, 255));
        assert_eq!(project(&p, false).text, Rgba(255, 255, 255, 255));
    }
}
