//! How busy a process is, as the background of its cell, the way Windows 11's Task Manager shows it: a pale yellow for
//! a little load that deepens through orange towards red as the load grows. The number itself keeps the text colour,
//! so it stays readable on any fill. Each column is "full" at the value where the earlier design called it hot.

use gpui_kit::{Hsla, hsla};

/// 0 (no fill) ..= 1 (the strongest fill). Below `floor` there is no fill at all, so idle processes stay plain.
fn intensity(value: f64, floor: f64, full: f64) -> f32 {
    if !value.is_finite() || value < floor {
        return 0.0;
    }
    (value / full).clamp(0.0, 1.0) as f32
}

/// `pct`: share of the whole machine, 0..=100. Full at 25 %.
pub fn cpu(pct: f32) -> f32 {
    intensity(pct as f64, 0.1, 25.0)
}

/// Share of physical memory; full at 15 %. With an unknown total there is no fill.
pub fn memory(bytes: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    intensity(bytes as f64 / total as f64 * 100.0, 0.2, 15.0)
}

/// Full at 20 MB/s.
pub fn io(bytes_per_s: u64) -> f32 {
    intensity(bytes_per_s as f64, 64.0 * 1024.0, 20.0 * 1_048_576.0)
}

/// Share of the busiest engine; full at 25 %, as CPU.
pub fn gpu(pct: f32) -> f32 {
    intensity(pct as f64, 0.1, 25.0)
}

/// Bits per second; full at 20 Mbit/s.
pub fn net(bits_per_s: u64) -> f32 {
    intensity(bits_per_s as f64, 8_000.0, 20_000_000.0)
}

/// The cell's background for an intensity: `None` without load. The hue runs from yellow to a red-orange; the fill
/// is stronger on a light window, where a faint yellow would not show.
pub fn fill(t: f32, dark: bool) -> Option<Hsla> {
    if t <= 0.0 {
        return None;
    }
    let hue = (48.0 - 38.0 * t) / 360.0;
    let (lightness, alpha) = if dark {
        (0.56, 0.16 + 0.50 * t)
    } else {
        (0.55, 0.22 + 0.58 * t)
    };
    Some(hsla(hue, 0.95, lightness, alpha))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_fills_from_a_tenth_of_a_percent_and_is_full_at_a_quarter() {
        assert_eq!(cpu(0.05), 0.0);
        assert!(cpu(0.1) > 0.0);
        assert_eq!(cpu(12.5), 0.5);
        assert_eq!(cpu(25.0), 1.0);
        assert_eq!(cpu(90.0), 1.0);
        assert_eq!(cpu(f32::NAN), 0.0);
    }

    #[test]
    fn memory_is_share_of_ram() {
        let t: u64 = 100 << 30;
        assert_eq!(memory(t / 1000, t), 0.0); // 0.1 %
        assert!(memory(t / 100, t) > 0.0); // 1 %
        assert_eq!(memory(t * 15 / 100, t), 1.0);
        assert_eq!(memory(1 << 30, 0), 0.0);
    }

    #[test]
    fn io_is_full_at_twenty_megabytes() {
        assert_eq!(io(1024), 0.0);
        assert!(io(1_048_576) > 0.0);
        assert_eq!(io(20 * 1_048_576), 1.0);
    }

    #[test]
    fn the_fill_deepens_and_reddens_with_load() {
        assert_eq!(fill(0.0, true), None);
        let low = fill(0.1, true).unwrap();
        let high = fill(1.0, true).unwrap();
        assert!(high.a > low.a);
        assert!(high.h < low.h, "towards red");
        assert!(fill(0.5, false).unwrap().a > fill(0.5, true).unwrap().a);
    }
}
