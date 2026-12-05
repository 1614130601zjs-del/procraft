//! Where the brush cursor's light edge runs: just outside its line, on the side away from the
//! brush's shape, so the two read as one line on any colour (dark on light paint, light on dark).
//! An edge drawn on both sides of the line showed as two light lines over dark paint, with the
//! dark line between them lost in it.

/// Most a corner's edge reaches out, in edge widths: a sharper corner is cut off there.
const MOST_MITER: f32 = 2.0;

/// For each of `loops` (x, y pairs, as [`crate::CanvasSession::brush_outline`] gives them), a
/// vector per point (x, y pairs in the same order) pointing away from the shape the loops bound:
/// out of an outer loop, into a hole. Moved along it by d, a point's loop runs d outside the
/// loop's sides (corners mitred, cut off at twice d). A loop of under three points has none (0, 0).
#[uniffi::export]
pub fn outline_edges(loops: Vec<Vec<f32>>) -> Vec<Vec<f32>> {
    edges(&loops)
}

pub(crate) fn edges(loops: &[Vec<f32>]) -> Vec<Vec<f32>> {
    loops
        .iter()
        .enumerate()
        .map(|(i, ring)| {
            let points: Vec<(f32, f32)> = ring.as_chunks::<2>().0.iter().map(|&[x, y]| (x, y)).collect();
            let mut out = vec![0.0; ring.len()];
            let n = points.len();
            if n < 3 {
                return out;
            }
            // out of the loop's own inside, unless it bounds a hole (inside an odd number of
            // the others)
            let first = points.first().copied().unwrap_or_default();
            let holes = loops.iter().enumerate().filter(|&(j, other)| j != i && inside(other, first)).count();
            let side = if (area(&points) > 0.0) == (holes % 2 == 0) { 1.0 } else { -1.0 };
            // each side's normal, outward (a side of no length takes the one before)
            let mut normals = Vec::with_capacity(n);
            let mut last = (0.0, 0.0);
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let len = (dx * dx + dy * dy).sqrt();
                if len > 1e-9 {
                    last = (side * dy / len, -side * dx / len);
                }
                normals.push(last);
            }
            // each point between the side before it and the side after
            let befores = normals.iter().cycle().skip(n - 1);
            for ((before, after), slot) in befores.zip(&normals).zip(out.as_chunks_mut::<2>().0) {
                let (sx, sy) = (before.0 + after.0, before.1 + after.1);
                let len = (sx * sx + sy * sy).sqrt();
                let (mx, my) = if len > 1e-6 {
                    let (ux, uy) = (sx / len, sy / len);
                    // as far along the middle as keeps it d from both sides
                    let reach = (ux * after.0 + uy * after.1).max(1.0 / MOST_MITER);
                    (ux / reach, uy / reach)
                } else {
                    *after
                };
                slot.copy_from_slice(&[mx, my]);
            }
            out
        })
        .collect()
}

/// Twice the loop's signed area (positive turning from x to y).
fn area(points: &[(f32, f32)]) -> f32 {
    points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum()
}

/// Whether `p` is inside the loop `ring` (x, y pairs), by the crossings of a ray from it.
fn inside(ring: &[f32], p: (f32, f32)) -> bool {
    let points = ring.as_chunks::<2>().0;
    let mut odd = false;
    for (&[ax, ay], &[bx, by]) in points.iter().zip(points.iter().cycle().skip(1)) {
        if (ay > p.1) != (by > p.1) && p.0 < ax + (p.1 - ay) / (by - ay) * (bx - ax) {
            odd = !odd;
        }
    }
    odd
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square loop of side 2 about the middle, one way round or the other.
    fn square(half: f32, reversed: bool) -> Vec<f32> {
        let mut p = vec![(-half, -half), (half, -half), (half, half), (-half, half)];
        if reversed {
            p.reverse();
        }
        p.into_iter().flat_map(|(x, y)| [x, y]).collect()
    }

    /// The loop moved `d` along its edges.
    fn moved(ring: &[f32], edge: &[f32], d: f32) -> Vec<f32> {
        ring.iter().zip(edge).map(|(p, m)| p + m * d).collect()
    }

    /// How far `p` is from the loop's nearest side.
    fn distance(ring: &[f32], p: (f32, f32)) -> f32 {
        let points = ring.as_chunks::<2>().0;
        let n = points.len();
        (0..n)
            .map(|k| {
                let [ax, ay] = points[k];
                let [bx, by] = points[(k + 1) % n];
                let (dx, dy) = (bx - ax, by - ay);
                let t = (((p.0 - ax) * dx + (p.1 - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                let (x, y) = (ax + t * dx - p.0, ay + t * dy - p.1);
                (x * x + y * y).sqrt()
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// The light runs seen along the ray from `from` to `to` (screen pixels, stepped finely) over
    /// black paint: where the light edge (`edge_width` wide along `edge`) shows and the dark line
    /// (`line_width` wide along `line`, drawn over it) doesn't.
    fn light_runs(
        lines: &[(Vec<f32>, Vec<f32>)],
        line_width: f32,
        edge_width: f32,
        from: (f32, f32),
        to: (f32, f32),
    ) -> usize {
        let mut runs = 0;
        let mut was = false;
        for s in 0..=4000 {
            let t = s as f32 / 4000.0;
            let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            let dark = lines.iter().any(|(line, _)| distance(line, p) <= line_width / 2.0);
            let light = lines.iter().any(|(_, edge)| distance(edge, p) <= edge_width / 2.0);
            let lit = light && !dark;
            if lit && !was {
                runs += 1;
            }
            was = lit;
        }
        runs
    }

    #[test]
    fn a_square_s_edge_runs_outside_it_either_way_round() {
        for reversed in [false, true] {
            let ring = square(20.0, reversed);
            let edge = edges(std::slice::from_ref(&ring));
            assert_eq!(edge.len(), 1);
            let out = moved(&ring, &edge[0], 1.0);
            for (k, p) in out.as_chunks::<2>().0.iter().enumerate() {
                // each corner moved out along its diagonal, 1 from both sides
                assert!((p[0].abs() - 21.0).abs() < 1e-4 && (p[1].abs() - 21.0).abs() < 1e-4, "{reversed} {k}: {p:?}");
            }
            // the moved sides are 1 out from the square's all along
            for t in [0.0, 0.3, 0.5, 1.0] {
                let p = (-20.0 + 40.0 * t, 21.0);
                assert!((distance(&ring, p) - 1.0).abs() < 1e-4, "{reversed} {t}");
            }
        }
    }

    #[test]
    fn a_hole_s_edge_runs_into_the_hole() {
        // a ring: an outer square and a hole, both traced the same way round
        let loops = vec![square(20.0, false), square(8.0, false)];
        let edge = edges(&loops);
        let outer = moved(&loops[0], &edge[0], 1.0);
        let hole = moved(&loops[1], &edge[1], 1.0);
        assert!(outer.iter().all(|v| (v.abs() - 21.0).abs() < 1e-4), "{outer:?}");
        assert!(hole.iter().all(|v| (v.abs() - 7.0).abs() < 1e-4), "{hole:?}");
    }

    #[test]
    fn a_sharp_corner_is_cut_off_and_few_points_have_no_edge() {
        // a thin spike: its tip reaches out at most twice the edge's distance
        let spike = vec![0.0, 0.0, 40.0, 1.0, 0.0, 2.0];
        let edge = edges(std::slice::from_ref(&spike));
        let tip = (edge[0][2], edge[0][3]);
        assert!((tip.0 * tip.0 + tip.1 * tip.1).sqrt() <= MOST_MITER + 1e-4, "{tip:?}");
        assert!(tip.0 > 0.0);
        assert_eq!(edges(&[vec![1.0, 2.0, 3.0, 4.0]]), vec![vec![0.0; 4]]);
        assert!(edges(&[]).is_empty());
    }

    #[test]
    fn over_dark_paint_the_outline_shows_one_light_line_not_two() {
        // a square brush's outline, 40 px across, a 1 px dark line with a 1 px light edge, as the
        // apps draw it; seen across a side and across a corner
        let ring = square(20.0, true);
        let edge = moved(&ring, &edges(std::slice::from_ref(&ring))[0], 1.0);
        let rays = [((0.0, 0.0), (30.0, 0.0)), ((0.0, 0.0), (30.0, 30.0)), ((0.0, 0.0), (0.0, -30.0))];
        for (from, to) in rays {
            assert_eq!(light_runs(&[(ring.clone(), edge.clone())], 1.0, 1.0, from, to), 1, "{to:?}");
            // as it was: a 3 px light edge under the line, on both its sides
            assert_eq!(light_runs(&[(ring.clone(), ring.clone())], 1.0, 3.0, from, to), 2, "{to:?}");
        }
        // a ring brush: one light line at its outside and one at its hole's edge, none doubled
        let loops = vec![square(20.0, false), square(8.0, false)];
        let edge = edges(&loops);
        let lines: Vec<_> = loops.iter().zip(&edge).map(|(l, e)| (l.clone(), moved(l, e, 1.0))).collect();
        assert_eq!(light_runs(&lines, 1.0, 1.0, (0.0, 0.0), (30.0, 0.0)), 2);
        assert_eq!(light_runs(&lines, 1.0, 1.0, (0.0, 0.0), (5.0, 0.0)), 0);
    }
}
