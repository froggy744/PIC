//! Regular pointy-top hexagons. Gap is measured perpendicular to every edge.
pub(super) const GAP: f64 = 2.0;

/// How a hexagon photo is cut: the same for every photo in the view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(super) struct HexEdge {
    /// A band this wide (logical pixels) centred on the hexagon's edge stays
    /// empty; its inner half comes off the photo.
    pub(super) separator: u32,
    /// Percent: 0 keeps the six corners sharp, 100 makes the photo a circle.
    pub(super) roundness: u32,
}

// GTK allocations are integral; fit a truly regular polygon inside them
// rather than stretching six vertices to the rounded rectangular bounds.
fn fitted_bounds(w: f64, h: f64) -> (f64, f64, f64, f64) {
    let radius = (w / 3.0_f64.sqrt()).min(h / 2.0);
    let width = radius * 3.0_f64.sqrt();
    let height = radius * 2.0;
    ((w - width) / 2.0, (h - height) / 2.0, width, height)
}
pub(super) fn vertices(w: f64, h: f64) -> [(f64, f64); 6] {
    let (x, y, w, h) = fitted_bounds(w, h);
    [
        (x + w / 2.0, y),
        (x + w, y + h / 4.0),
        (x + w, y + 3.0 * h / 4.0),
        (x + w / 2.0, y + h),
        (x, y + 3.0 * h / 4.0),
        (x, y + h / 4.0),
    ]
}
/// The middles of the six corner arcs, from the top clockwise, and their
/// radius, for a line `inset` pixels inside the hexagon. Lines at any inset
/// share their middles with the photo's own corners, so they run parallel.
fn corners(w: f64, h: f64, edge: HexEdge, inset: f64) -> ([(f64, f64); 6], f64) {
    let to_edge = fitted_bounds(w, h).2 / 2.0;
    let line = (to_edge - inset).max(0.0);
    let photo = (to_edge - f64::from(edge.separator) / 2.0).max(0.0);
    let round = f64::from(edge.roundness.min(100)) / 100.0;
    let middles = if round > 0.0 {
        (photo * (1.0 - round)).min(line)
    } else {
        line
    };
    let scale = if to_edge > 0.0 {
        middles / to_edge
    } else {
        0.0
    };
    let points = vertices(w, h).map(|(x, y)| {
        (
            w / 2.0 + (x - w / 2.0) * scale,
            h / 2.0 + (y - h / 2.0) * scale,
        )
    });
    (points, line - middles)
}
/// Add the outline `inset` pixels inside the hexagon to the path. The photo
/// itself ends at half the separator.
pub(super) fn trace(cr: &gtk4::cairo::Context, w: f64, h: f64, edge: HexEdge, inset: f64) {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_3, FRAC_PI_6};
    let (middles, radius) = corners(w, h, edge, inset);
    for (corner, (x, y)) in middles.into_iter().enumerate() {
        let towards = corner as f64 * FRAC_PI_3 - FRAC_PI_2;
        cr.arc(x, y, radius, towards - FRAC_PI_6, towards + FRAC_PI_6);
    }
    cr.close_path();
}
/// Whether the point is on the hexagon, its rounded-off corners left out. The
/// separator counts as the photo's: a click there still lands.
pub(super) fn contains(w: f64, h: f64, roundness: u32, x: f64, y: f64) -> bool {
    let edge = HexEdge {
        separator: 0,
        roundness,
    };
    let (middles, radius) = corners(w, h, edge, 0.0);
    let cut_off = vertices(w, h).iter().zip(middles).any(|(tip, middle)| {
        let (dx, dy) = (x - middle.0, y - middle.1);
        let (tx, ty) = (tip.0 - middle.0, tip.1 - middle.1);
        let away = dx.hypot(dy);
        // In the 60 degrees the corner's arc spans, and past it.
        away > radius && dx * tx + dy * ty > away * tx.hypot(ty) * 0.75_f64.sqrt()
    });
    let (ox, oy, w, h) = fitted_bounds(w, h);
    let (x, y) = (x - ox, y - oy);
    !cut_off
        && w > 0.0
        && h > 0.0
        && x >= 0.0
        && x <= w
        && y >= 0.0
        && y <= h
        && (x - w / 2.0).abs() / w * 0.5 <= y.min(h - y) / h
}
pub(super) fn metrics(viewport: f64, target: f64, gap: f64) -> (usize, f64, f64, f64, f64) {
    let viewport = viewport.max(1.0);
    let columns = (viewport / target.max(1.0)).round().max(1.0) as usize;
    let dx = viewport / columns as f64;
    let w = dx - gap.min(dx * 0.5);
    let h = 2.0 * w / 3.0_f64.sqrt();
    (columns, w, h, dx, 3.0_f64.sqrt() * dx / 2.0)
}

/// Separating-axis test; no allocations and no selection through transparent corners.
pub(super) fn intersects_rect(w: f64, h: f64, x: f64, y: f64, rw: f64, rh: f64) -> bool {
    if x > w || y > h || x + rw < 0.0 || y + rh < 0.0 {
        return false;
    }
    let hex = vertices(w, h);
    let rect = [(x, y), (x + rw, y), (x + rw, y + rh), (x, y + rh)];
    for i in 0..6 {
        let (ax, ay) = (hex[(i + 1) % 6].1 - hex[i].1, hex[i].0 - hex[(i + 1) % 6].0);
        let project = |(px, py): (f64, f64)| px * ax + py * ay;
        let min = hex
            .iter()
            .map(|&p| project(p))
            .fold(f64::INFINITY, f64::min);
        let max = hex
            .iter()
            .map(|&p| project(p))
            .fold(f64::NEG_INFINITY, f64::max);
        let rmin = rect
            .iter()
            .map(|&p| project(p))
            .fold(f64::INFINITY, f64::min);
        let rmax = rect
            .iter()
            .map(|&p| project(p))
            .fold(f64::NEG_INFINITY, f64::max);
        if rmax < min || rmin > max {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rubberband_does_not_select_empty_corners() {
        assert!(!intersects_rect(180.0, 208.0, 0.0, 0.0, 10.0, 10.0));
        assert!(intersects_rect(180.0, 208.0, 85.0, 0.0, 10.0, 10.0));
        assert!(intersects_rect(180.0, 208.0, -10.0, 80.0, 200.0, 10.0));
        assert!(!intersects_rect(180.0, 208.0, 185.0, 80.0, 10.0, 10.0));
    }
    #[test]
    fn integer_gtk_allocations_keep_regular_edges() {
        let p = vertices(181.0, 209.0);
        let edge = (p[0].0 - p[1].0).hypot(p[0].1 - p[1].1);
        for i in 0..6 {
            assert!(
                ((p[i].0 - p[(i + 1) % 6].0).hypot(p[i].1 - p[(i + 1) % 6].1) - edge).abs() < 1e-8
            );
        }
    }
    #[test]
    fn regular_shape_and_corner_hit_testing() {
        let h = 200.0;
        let w = h * 3.0_f64.sqrt() / 2.0;
        let p = vertices(w, h);
        for i in 0..6 {
            assert!(
                ((p[i].0 - p[(i + 1) % 6].0).hypot(p[i].1 - p[(i + 1) % 6].1) - 100.0).abs() < 1e-8
            );
        }
        assert!(contains(w, h, 0, w / 2.0, 1.0));
        assert!(contains(w, h, 0, 1.0, h / 2.0));
        assert!(!contains(w, h, 0, 1.0, 1.0));
        assert!(!contains(w, h, 0, w - 1.0, h - 1.0));
        assert!(!contains(w, h, 0, -1.0, h / 2.0));
    }
    /// A hexagon 200 px high: the default takes 2.4 px off each corner, a
    /// full circle 13.4 px. The flat sides stay where they were.
    #[test]
    fn rounding_takes_clicks_off_the_corners_only() {
        let (w, h) = (100.0 * 3.0_f64.sqrt(), 200.0);
        for (roundness, outside, inside) in [(18, 2.0, 2.8), (100, 13.0, 13.8)] {
            assert!(!contains(w, h, roundness, w / 2.0, outside));
            assert!(contains(w, h, roundness, w / 2.0, inside));
            assert!(!contains(w, h, roundness, w / 2.0, h - outside));
            assert!(contains(w, h, roundness, w / 2.0, h - inside));
            assert!(contains(w, h, roundness, 0.5, h / 2.0));
            assert!(contains(w, h, roundness, w / 2.0, h / 2.0));
        }
    }
    #[test]
    fn uniform_perpendicular_gaps_and_narrow_windows() {
        for viewport in [1.0, 60.0, 200.0, 800.0, 1600.0] {
            let (columns, w, h, dx, dy) = metrics(viewport, 180.0, GAP);
            assert!(columns >= 1);
            assert!(w <= viewport);
            assert!((w / h - 3.0_f64.sqrt() / 2.0).abs() < 1e-8);
            assert!((dx - w - GAP.min(dx * 0.5)).abs() < 1e-8);
            assert!((dy * 2.0 / 3.0_f64.sqrt() - dx).abs() < 1e-8);
            assert!((columns as f64 * dx - viewport).abs() < 1e-8);
        }
    }
}
