//! A smooth curve that never overshoots: monotone cubic interpolation (Fritsch–Butland tangents). A plain spline
//! swings past its points, so a CPU line at 0 % would dip below the chart and one at 100 % rise above it.

/// One cubic Bézier segment: start, first control point, second control point, end.
pub type Segment = [(f32, f32); 4];

/// The segments of a smooth curve through `points` (x increasing). Each segment's control points lie between its two
/// ends in y, so the curve stays inside the range of the data it was drawn from.
pub fn monotone(points: &[(f32, f32)]) -> Vec<Segment> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let dx: Vec<f32> = points.windows(2).map(|w| w[1].0 - w[0].0).collect();
    let slope: Vec<f32> = points
        .windows(2)
        .zip(&dx)
        .map(|(w, d)| if *d > 0.0 { (w[1].1 - w[0].1) / d } else { 0.0 })
        .collect();

    let mut tangent = vec![0.0f32; n];
    tangent[0] = slope[0];
    tangent[n - 1] = slope[n - 2];
    for i in 1..n - 1 {
        let (a, b) = (slope[i - 1], slope[i]);
        // a peak, a valley or a flat stretch: a level tangent keeps the curve from swinging past the point
        if a * b <= 0.0 {
            continue;
        }
        // weighted harmonic mean of the neighbouring slopes; it never exceeds 3 × the smaller one, which keeps the
        // control points inside their segment's range
        let (w1, w2) = (2.0 * dx[i] + dx[i - 1], dx[i] + 2.0 * dx[i - 1]);
        tangent[i] = (w1 + w2) / (w1 / a + w2 / b);
    }

    (0..n - 1)
        .map(|i| {
            let (p0, p1) = (points[i], points[i + 1]);
            let third = dx[i] / 3.0;
            [
                p0,
                (p0.0 + third, p0.1 + tangent[i] * third),
                (p1.0 - third, p1.1 - tangent[i + 1] * third),
                p1,
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(ys: &[f32]) -> Vec<(f32, f32)> {
        ys.iter().enumerate().map(|(i, y)| (i as f32, *y)).collect()
    }

    #[test]
    fn passes_through_every_point() {
        let p = pts(&[0.0, 30.0, 10.0, 80.0]);
        let segs = monotone(&p);
        assert_eq!(segs.len(), 3);
        for (i, s) in segs.iter().enumerate() {
            assert_eq!(s[0], p[i]);
            assert_eq!(s[3], p[i + 1]);
        }
    }

    #[test]
    fn never_overshoots() {
        let p = pts(&[0.0, 100.0, 100.0, 0.0, 0.0, 50.0, 0.0, 3.0, 97.0, 100.0]);
        for s in monotone(&p) {
            let (lo, hi) = (s[0].1.min(s[3].1), s[0].1.max(s[3].1));
            for c in [s[1], s[2]] {
                assert!(c.1 >= lo - 1e-3 && c.1 <= hi + 1e-3, "{s:?}");
            }
        }
    }

    #[test]
    fn control_points_stay_between_their_ends_in_x() {
        for s in monotone(&pts(&[5.0, 1.0, 9.0])) {
            assert!(s[0].0 <= s[1].0 && s[1].0 <= s[2].0 && s[2].0 <= s[3].0);
        }
    }

    #[test]
    fn a_flat_line_stays_flat() {
        for s in monotone(&pts(&[7.0, 7.0, 7.0])) {
            assert!(s.iter().all(|p| p.1 == 7.0));
        }
    }

    #[test]
    fn fewer_than_two_points_give_no_segments() {
        assert!(monotone(&[]).is_empty());
        assert!(monotone(&[(0.0, 1.0)]).is_empty());
    }
}
