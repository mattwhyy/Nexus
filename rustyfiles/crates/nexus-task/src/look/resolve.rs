//! Everything that decides the look, put together the way rustyfiles' `Palette::for_window` does it.

use gpui_kit::{Hsla, WindowBackgroundAppearance};

use super::accent::{AccentShades, from_color};
use super::palette::{MetricColors, Palette, hex, hexa, metric_colors};
use super::rf_settings::{Backdrop, RfLook, ThemePref};
use super::theme_folder::{ThemeColors, apply_theme};

/// What the look watcher read from the disk and the registry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sources {
    pub rf: RfLook,
    pub theme: ThemeColors,
    pub windows_accent: Option<AccentShades>,
    /// Mica exists from Windows 11 (build 22000). On Windows 10 a see-through window would show black or the desktop.
    pub mica_supported: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub palette: Palette,
    pub material: WindowBackgroundAppearance,
    pub metrics: MetricColors,
    /// rustyfiles' backdrop is HyperGlass and the window may be see-through: the glass is started (`crate::glass`).
    /// `material` stays Mica, which shows while the glass starts and for good if it fails.
    pub glass: bool,
}

/// rustyfiles' surface wash over HyperGlass (`theme::glass_washes` there, and inal-ui's): the window and content alphas for
/// a surface value 0-100. 50 is dark 0.18 / 0.22, light 0.20 / 0.35; 0 no veil; 100 the strength made for Mica.
pub fn glass_washes(dark: bool, surface: u8) -> (f32, f32) {
    let ((w50, c50), (w100, c100)) = if dark { ((0.18, 0.22), (0.40, 0.45)) } else { ((0.20, 0.35), (0.30, 0.50)) };
    let v = f32::from(surface.min(100));
    let lerp = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    if v <= 50.0 {
        let t = v / 50.0;
        (lerp(0.0, w50, t), lerp(0.0, c50, t))
    } else {
        let t = (v - 50.0) / 50.0;
        (lerp(w50, w100, t), lerp(c50, c100, t))
    }
}

/// The look while HyperGlass runs behind the window: the washes are the veil at rustyfiles' strength (Black takes a
/// deeper veil of black), the side and title bars clear, bars that hold text kept readable, and the window transparent.
pub fn over_glass(mut look: Look, surface: u8, black: bool) -> Look {
    let p = &mut look.palette;
    let (w, c) = glass_washes(p.dark, surface);
    let (w, c) = if black { ((w * 2.4).min(0.92), (c * 1.8).min(0.92)) } else { (w, c) };
    p.window_bg.a = w;
    p.content_bg.a = c;
    p.sidebar_bg.a = 0.0;
    p.titlebar_bg.a = 0.0;
    p.bar_bg = Hsla { a: 0.40 + 0.30 * f32::from(surface.min(100)) / 100.0, ..p.card_bg };
    look.material = WindowBackgroundAppearance::Transparent;
    look
}

/// `system_dark`: Windows is in dark mode (used when rustyfiles leaves the choice to the system).
pub fn resolve(s: &Sources, system_dark: bool) -> Look {
    let own = s.rf.accent.map(from_color);
    let accent = own.as_ref().or(s.windows_accent.as_ref());
    let black = s.rf.theme == ThemePref::Black;
    let mut p = match s.rf.theme {
        ThemePref::Light => Palette::light(accent),
        ThemePref::Dark => Palette::dark(accent),
        ThemePref::Black => Palette::black(accent),
        ThemePref::System if system_dark => Palette::dark(accent),
        ThemePref::System => Palette::light(accent),
    };
    // Black is see-through too, as in rustyfiles: a deep black veil over the backdrop instead of a wall
    let opaque = s.rf.backdrop == Backdrop::Solid || !s.mica_supported;
    if opaque && !black {
        // Windows 11's plain window colour, as rustyfiles' "Solid" material
        p.window_bg = if p.dark { hex(0x202020) } else { hex(0xF3F3F3) };
    }
    if black && !opaque {
        p.window_bg = hexa(0x000000, 0.62);
        p.content_bg = hexa(0x000000, 0.55);
    }
    apply_theme(&mut p, &s.theme);
    let material = if opaque {
        // nothing shows through an opaque window, so a see-through theme colour would paint over garbage
        p.window_bg.a = 1.0;
        WindowBackgroundAppearance::Opaque
    } else {
        match s.rf.backdrop {
            // HyperGlass is rustyfiles' own live glass; Mica is the closest stock material
            Backdrop::Mica | Backdrop::Glass => WindowBackgroundAppearance::MicaBackdrop,
            Backdrop::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
            Backdrop::Acrylic => WindowBackgroundAppearance::Blurred,
            Backdrop::Solid => WindowBackgroundAppearance::Opaque,
        }
    };
    Look {
        palette: p,
        material,
        metrics: metric_colors(p.dark),
        glass: !opaque && s.rf.backdrop == Backdrop::Glass && std::env::var_os("RUSTYFILES_NO_BACKDROP").is_none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::accent::from_color;
    use crate::look::palette::hex;
    use crate::look::rf_settings::{Backdrop, RfLook, ThemePref};
    use crate::look::theme_folder::ThemeColors;

    fn with(rf: RfLook) -> Sources {
        Sources {
            rf,
            mica_supported: true,
            ..Default::default()
        }
    }

    #[test]
    fn system_follows_windows() {
        let s = with(RfLook::default());
        assert!(resolve(&s, true).palette.dark);
        assert!(!resolve(&s, false).palette.dark);
    }

    #[test]
    fn a_pinned_theme_ignores_windows() {
        let s = with(RfLook {
            theme: ThemePref::Light,
            ..Default::default()
        });
        assert!(!resolve(&s, true).palette.dark);
    }

    #[test]
    fn black_is_a_deep_veil_unless_the_backdrop_is_solid() {
        let black = |backdrop| resolve(&with(RfLook { theme: ThemePref::Black, backdrop, ..Default::default() }), false);
        let l = black(Backdrop::Mica);
        assert_eq!(l.material, WindowBackgroundAppearance::MicaBackdrop);
        assert_eq!(l.palette.window_bg, hexa(0x000000, 0.62));
        let solid = black(Backdrop::Solid);
        assert_eq!(solid.material, WindowBackgroundAppearance::Opaque);
        assert_eq!(solid.palette.window_bg, hex(0x000000));
    }

    #[test]
    fn glass_starts_on_mica_and_washes_thin_once_shown() {
        let l = resolve(&with(RfLook { backdrop: Backdrop::Glass, ..Default::default() }), true);
        assert!(l.glass);
        assert_eq!(l.material, WindowBackgroundAppearance::MicaBackdrop);
        let g = over_glass(l, 50, false);
        assert_eq!(g.material, WindowBackgroundAppearance::Transparent);
        assert!((g.palette.window_bg.a - 0.18).abs() < 1e-6);
        assert_eq!(g.palette.sidebar_bg.a, 0.0);
        // a solid backdrop never starts the glass
        assert!(!resolve(&with(RfLook { backdrop: Backdrop::Solid, ..Default::default() }), true).glass);
    }

    #[test]
    fn no_mica_means_opaque_window() {
        let l = resolve(&Sources::default(), false);
        assert_eq!(l.material, WindowBackgroundAppearance::Opaque);
        assert_eq!(l.palette.window_bg.a, 1.0);
    }

    #[test]
    fn mica_keeps_the_translucent_wash() {
        let l = resolve(&with(RfLook::default()), true);
        assert_eq!(l.material, WindowBackgroundAppearance::MicaBackdrop);
        assert!(l.palette.window_bg.a < 1.0);
    }

    #[test]
    fn glass_becomes_mica() {
        let s = with(RfLook {
            backdrop: Backdrop::Glass,
            ..Default::default()
        });
        assert_eq!(
            resolve(&s, true).material,
            WindowBackgroundAppearance::MicaBackdrop
        );
    }

    #[test]
    fn other_materials() {
        let m = |b| {
            resolve(
                &with(RfLook {
                    backdrop: b,
                    ..Default::default()
                }),
                true,
            )
            .material
        };
        assert_eq!(
            m(Backdrop::MicaAlt),
            WindowBackgroundAppearance::MicaAltBackdrop
        );
        assert_eq!(m(Backdrop::Acrylic), WindowBackgroundAppearance::Blurred);
        assert_eq!(m(Backdrop::Solid), WindowBackgroundAppearance::Opaque);
    }

    #[test]
    fn solid_uses_windows_plain_colour() {
        let s = with(RfLook {
            theme: ThemePref::Dark,
            backdrop: Backdrop::Solid,
            ..Default::default()
        });
        assert_eq!(resolve(&s, true).palette.window_bg, hex(0x202020));
    }

    #[test]
    fn own_accent_beats_windows_accent() {
        let s = Sources {
            windows_accent: Some(from_color(0x00FF00)),
            ..with(RfLook {
                accent: Some(0xFF0000),
                ..Default::default()
            })
        };
        assert_eq!(
            resolve(&s, true).palette.accent,
            hex(from_color(0xFF0000).light2())
        );
    }

    #[test]
    fn windows_accent_when_no_own_accent() {
        let s = Sources {
            windows_accent: Some(from_color(0x00FF00)),
            ..with(RfLook::default())
        };
        assert_eq!(
            resolve(&s, false).palette.accent,
            hex(from_color(0x00FF00).dark1())
        );
    }

    #[test]
    fn theme_folder_applies_after_solid() {
        let s = Sources {
            theme: ThemeColors {
                dark: vec![("window_bg".into(), hex(0x112233))],
                light: vec![],
            },
            ..with(RfLook {
                theme: ThemePref::Dark,
                backdrop: Backdrop::Solid,
                ..Default::default()
            })
        };
        assert_eq!(resolve(&s, true).palette.window_bg, hex(0x112233));
    }

    #[test]
    fn a_translucent_theme_colour_is_made_opaque_on_an_opaque_window() {
        let mut see_through = hex(0x112233);
        see_through.a = 0.3;
        let s = Sources {
            theme: ThemeColors {
                dark: vec![("window_bg".into(), see_through)],
                light: vec![],
            },
            ..with(RfLook {
                theme: ThemePref::Dark,
                backdrop: Backdrop::Solid,
                ..Default::default()
            })
        };
        assert_eq!(resolve(&s, true).palette.window_bg.a, 1.0);
    }

    #[test]
    fn metric_colours_follow_dark_or_light() {
        let s = with(RfLook::default());
        assert_eq!(resolve(&s, true).metrics.cpu, hex(0x4f8cff));
        assert_eq!(resolve(&s, false).metrics.cpu, hex(0x2f6fe8));
    }
}
