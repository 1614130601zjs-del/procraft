//! Stock brushes against their own thumbnails: the round pens' soft rims, Dry Brush's streaks, and
//! the big pictures of the grains of noise their stand-ins draw with (on a headless GPU where they
//! draw; skipped without one).

use crate::tests::{sample, session};
use crate::{CanvasSession, PenSample, PointerKind};

/// The library's set `set`'s brush `name`: its place.
fn find(s: &CanvasSession, set: &str, name: &str) -> (u32, u32) {
    let st = s.shared.lock();
    let (i, l) = st.library.iter().enumerate().find(|(_, l)| l.name == set).unwrap();
    let j = l.brushes.iter().position(|b| b.name == name).unwrap();
    (i as u32, j as u32)
}

/// The composite drawn, so that what was queued has gone to the GPU.
fn drawn(s: &CanvasSession) {
    let mut guard = s.shared.lock();
    let st = &mut *guard;
    let (canvas, gpu) = (st.canvas.as_mut().unwrap(), st.gpu.as_ref().unwrap());
    canvas.render(gpu, &mut st.doc, None);
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
}

/// A straight line across a `side` square canvas, a little off its pixel rows, by the brush chosen
/// at `size` at full pressure, as a 60 Hz screen draws it: the layer's coverage (0..1), the stroke
/// undone after.
fn line(s: &CanvasSession, size: f32, side: usize) -> Vec<f32> {
    let layer = s.layers()[0].id;
    s.set_brush_size(size);
    let at = |e: usize| PenSample {
        pressure: 1.0,
        ..sample(30.0 + e as f32 * 2.6, side as f32 / 2.0 + 0.3, e as f64 * 4.0)
    };
    s.stroke_begin(PointerKind::Stylus, vec![at(0)]);
    for e in 1..=160 {
        s.stroke_add(vec![at(e)]);
        if e % 4 == 0 {
            drawn(s);
        }
    }
    s.stroke_end(vec![]);
    drawn(s);
    let px = s.copy_layer_contents(layer).unwrap().rgba;
    s.undo();
    drawn(s);
    px.chunks(4).map(|c| f32::from(c[3]) / 255.0).collect()
}

/// Across the middle of a line drawn by [`line`]: its width at half its strength and how far its
/// edges take to rise from a tenth to nine tenths of it (each column's, averaged).
fn edge_of(a: &[f32], side: usize) -> (f32, f32) {
    let (mut widths, mut edges) = (Vec::new(), Vec::new());
    for x in side / 3..side * 2 / 3 {
        let col: Vec<f32> = (0..side).map(|y| a[y * side + x]).collect();
        let peak = col.iter().copied().fold(0.0, f32::max);
        if peak < 0.5 {
            continue;
        }
        let first = |t: f32| {
            let k = col.iter().position(|&v| v >= t)?;
            let (lo, hi) = (col[k.checked_sub(1)?], col[k]);
            Some(k as f32 - 1.0 + (t - lo) / (hi - lo).max(1e-6))
        };
        let last = |t: f32| {
            let k = col.iter().rposition(|&v| v >= t)?;
            let (hi, lo) = (col[k], *col.get(k + 1)?);
            Some(k as f32 + (hi - t) / (hi - lo).max(1e-6))
        };
        let (Some(t10), Some(t50), Some(t90), Some(b90), Some(b50), Some(b10)) = (
            first(0.1 * peak),
            first(0.5 * peak),
            first(0.9 * peak),
            last(0.9 * peak),
            last(0.5 * peak),
            last(0.1 * peak),
        ) else {
            continue;
        };
        widths.push(b50 - t50);
        edges.extend([t90 - t10, b10 - b90]);
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    (mean(&widths), mean(&edges))
}

/// Of a preview's coverage (`w` wide): how far its edges take from a tenth to nine tenths, as the
/// pixels between over the length of its outline at half (counted across and down, times pi / 4).
fn preview_edge(a: &[u8], w: usize) -> f32 {
    let h = a.len() / w;
    let between = a.iter().filter(|&&v| v > 25 && v < 230).count() as f32;
    let mut crossings = 0usize;
    for y in 0..h {
        for x in 0..w {
            let v = a[y * w + x] >= 128;
            crossings += usize::from(x + 1 < w && (a[y * w + x + 1] >= 128) != v);
            crossings += usize::from(y + 1 < h && (a[(y + 1) * w + x] >= 128) != v);
        }
    }
    between / (crossings as f32 * std::f32::consts::FRAC_PI_4).max(1.0)
}

/// The coverage of set `set`'s brush `name`'s preview, 1060 x 324 as its thumbnail is.
fn preview_of(s: &CanvasSession, set: &str, name: &str) -> Vec<u8> {
    let (i, j) = find(s, set, name);
    s.brush_preview(i, j, 1060, 324).unwrap().rgba.chunks(4).map(|c| c[3]).collect()
}

/// Studio Pen and Gel Pen (the medium-hard stock tip) fade over their rims as their thumbnails do:
/// their previews' edges from a tenth to nine tenths within a fifth of the thumbnails' (1.55 and
/// 1.39 pixels; the round tip drawn by its hardness gave 1.00 and 0.96, now 1.68 and 1.52), and a
/// line's softer at the bigger sizes.
#[test]
fn the_round_pens_rims_fade_as_their_stock_tips_do() {
    let Some(s) = session(480, 480) else { return };
    for (name, thumbnail) in [("Studio Pen", 1.55), ("Gel Pen", 1.39)] {
        let edge = preview_edge(&preview_of(&s, "Inking", name), 1060);
        eprintln!("{name}: the preview's edge {edge:.2} px, its thumbnail's {thumbnail}");
        assert!((edge / thumbnail - 1.0).abs() < 0.2, "{name}: {edge}");
    }
    let (i, j) = find(&s, "Inking", "Studio Pen");
    assert!(s.select_brush(i, j));
    s.set_color(0.0, 0.0, 0.0);
    let (_, small_edge) = edge_of(&line(&s, 0.3, 480), 480);
    assert!(small_edge > 0.0);
    for size in [0.7, 0.85, 1.0] {
        let (width, edge) = edge_of(&line(&s, size, 480), 480);
        eprintln!("Studio Pen at {size}: {width:.1} px wide, its edge {edge:.2} px");
        assert!(edge > small_edge * 1.4, "{size}: {edge}, compared with {small_edge} at 0.3");
    }
}

/// A finger line drawn up and right at 30 degrees on the session's canvas (window pixels its own),
/// from (300, 700) to (560, 550), 56 samples 8 ms apart (as a finger drags it): the layer's
/// coverage (0..1), the stroke undone after.
fn slant_line(s: &CanvasSession) -> Vec<f32> {
    let layer = s.layers()[0].id;
    let at = |e: usize| {
        let t = e as f32 / 56.0;
        PenSample { pressure: 1.0, ..sample(300.0 + 260.0 * t, 700.0 - 150.0 * t, e as f64 * 8.0) }
    };
    s.stroke_begin(PointerKind::Finger, vec![at(0)]);
    for e in 1..=56 {
        s.stroke_add(vec![at(e)]);
        if e % 4 == 0 {
            drawn(s);
        }
    }
    s.stroke_end(vec![]);
    drawn(s);
    let px = s.copy_layer_contents(layer).unwrap().rgba;
    s.undo();
    drawn(s);
    px.chunks(4).map(|c| f32::from(c[3]) / 255.0).collect()
}

/// Across the middle of a line drawn by [`slant_line`] (its middle two fifths): its width at half
/// its strength and how far its edges take to fall from nine tenths of it to a tenth, from every
/// pixel's coverage by its distance from the line (the median in each tenth of a pixel, the line's
/// middle found as the coverage's own), so that every place a pixel's middle falls on the edge
/// counts, not only those a row of pixels holds.
fn slant_edge(a: &[f32], side: usize) -> (f32, f32) {
    let (ux, uy) = (260.0 / 300.0f32, -150.0 / 300.0f32);
    let (nx, ny) = (-uy, ux);
    // the line's own middle across: the coverage's weighted mean distance from the drawn path
    let near = |x: usize, y: usize| {
        let (px, py) = (x as f32 + 0.5 - 300.0, y as f32 + 0.5 - 700.0);
        let along = px * ux + py * uy;
        (along > 0.3 * 300.0 && along < 0.7 * 300.0).then_some(px * nx + py * ny)
    };
    let (mut sum, mut weight) = (0.0, 0.0);
    for y in 0..side {
        for x in 0..side {
            if let Some(d) = near(x, y).filter(|d| d.abs() < 40.0) {
                sum += d * a[y * side + x];
                weight += a[y * side + x];
            }
        }
    }
    let middle = sum / weight.max(1e-6);
    let mut bins = vec![Vec::new(); 800];
    for y in 0..side {
        for x in 0..side {
            if let Some(d) = near(x, y).map(|d| d - middle).filter(|d| d.abs() < 40.0) {
                bins[((d + 40.0) * 10.0) as usize].push(a[y * side + x]);
            }
        }
    }
    let profile: Vec<(f32, f32)> = bins
        .iter_mut()
        .enumerate()
        .filter(|(_, b)| !b.is_empty())
        .map(|(k, b)| {
            b.sort_by(f32::total_cmp);
            (k as f32 / 10.0 - 40.0 + 0.05, b[b.len() / 2])
        })
        .collect();
    let peak = profile.iter().map(|p| p.1).fold(0.0, f32::max);
    // going out from the middle on one side: where it first falls below `t` of the peak
    let fall = |out: &[(f32, f32)], t: f32| {
        let k = out.iter().position(|p| p.1 < t * peak)?;
        let (inner, outer) = (out[k.checked_sub(1)?], out[k]);
        Some(inner.0.abs() + (inner.1 - t * peak) / (inner.1 - outer.1).max(1e-6) * (outer.0.abs() - inner.0.abs()))
    };
    let (mut widths, mut edges) = (0.0, Vec::new());
    let ahead: Vec<(f32, f32)> = profile.iter().copied().filter(|p| p.0 >= 0.0).collect();
    let behind: Vec<(f32, f32)> = profile.iter().rev().copied().filter(|p| p.0 < 0.0).collect();
    for side in [&ahead, &behind] {
        let (Some(nine), Some(half), Some(tenth)) = (fall(side, 0.9), fall(side, 0.5), fall(side, 0.1)) else {
            return (0.0, 0.0);
        };
        widths += half;
        edges.push(tenth - nine);
    }
    (widths, edges.iter().sum::<f32>() / edges.len() as f32)
}

/// A round tip drawn by its formula (no picture: our earlier brushes, a new brush, a brush file's
/// computed round tip) shows the edge a disc picture does read through its levels, as every tip of
/// the reference's is read: a line of it no harder at its edge than Monoline's (the stock hard
/// round, our disc picture, whose lines match the reference's: 0.91 px from nine tenths to a tenth
/// across a 30-degree line at its least, the reference's 0.86 to 0.88), and as wide as it was.
/// Measured: the formula's one-pixel rim, laid over itself stamp by stamp, built up to 0.52 to 0.55
/// px against the disc picture's 0.89 to 1.08 (a stair of whole pixels zoomed in); now within a
/// fifth of it.
#[test]
fn a_round_tip_drawn_by_its_formula_edges_as_the_disc_picture_does() {
    let Some(s) = session(1100, 1100) else { return };
    let (i, j) = find(&s, "Calligraphy", "Monoline");
    let kept = s.shared.lock().library[i as usize].brushes[j as usize].clone();
    for size in [0.02, 0.1, 0.4] {
        let mut st = s.shared.lock();
        st.library[i as usize].brushes[j as usize] = kept.clone();
        drop(st);
        assert!(s.select_brush(i, j));
        s.set_color(0.0, 0.0, 0.0);
        s.set_brush_size(size);
        let (disc_width, disc_edge) = slant_edge(&slant_line(&s), 1100);
        // the same brush drawn by the formula, its disc as wide as the picture's (which fills
        // 0.797 of its stamp)
        {
            let mut st = s.shared.lock();
            let b = &mut st.library[i as usize].brushes[j as usize];
            b.shape.image = None;
            b.shape.source = None;
            b.hardness = 1.0;
            b.max_size *= procraft_engine::textures::HARD_ROUND_SHARE;
            b.min_size *= procraft_engine::textures::HARD_ROUND_SHARE;
        }
        assert!(s.select_brush(i, j));
        s.set_color(0.0, 0.0, 0.0);
        s.set_brush_size(size);
        let (width, edge) = slant_edge(&slant_line(&s), 1100);
        eprintln!("size {size}: disc picture {disc_width:.2} px, edge {disc_edge:.2}; formula {width:.2}, {edge:.2}");
        assert!(edge / disc_edge > 0.8 && edge / disc_edge < 1.25, "{size}: {edge} against {disc_edge}");
        assert!((width - disc_width).abs() < 0.08 * disc_width + 0.4, "{size}: {width} against {disc_width}");
    }
    s.shared.lock().library[i as usize].brushes[j as usize] = kept;
}

/// Our earlier ink brushes, all drawn by the round tip's formula, ink lines with an edge as soft as
/// the reference's hard round's (0.86 to 1.03 px from nine tenths to a tenth across a 30-degree
/// line, 7 to 17 px wide): they built up to about half a pixel, a stair of whole pixels zoomed in.
/// Each at its first size of these giving a line 6 px wide or more (a thinner line's edge is
/// crisper, as the reference's thin lines are: its Studio Pen 3.2 px wide, 0.45). Pixel Round, read
/// texel by texel, keeps its crisp rim.
#[test]
fn the_earlier_ink_brushes_edge_their_lines_as_the_reference_s_hard_round() {
    let Some(s) = session(1100, 1100) else { return };
    let line_at = |set: &str, name: &str, size: f32| {
        let (i, j) = find(&s, set, name);
        assert!(s.select_brush(i, j));
        s.set_color(0.0, 0.0, 0.0);
        s.set_brush_size(size);
        slant_edge(&slant_line(&s), 1100)
    };
    for name in ["Studio Ink", "Comic Ink", "Round Pen", "Fine Liner"] {
        let wide = [0.3, 0.5, 0.8, 1.0]
            .into_iter()
            .map(|size| (size, line_at(crate::stock_library::LEGACY_SET, name, size)))
            .find(|(_, (width, _))| *width >= 6.0);
        let Some((size, (width, edge))) = wide else { panic!("{name}: no line 6 px wide") };
        eprintln!("{name} at {size}: {width:.2} px wide, its edge {edge:.2} px");
        assert!(edge > 0.75 && edge < 1.6, "{name}: {edge}");
    }
    let (width, edge) = line_at(crate::stock_library::LEGACY_SET, "Pixel Round", 0.5);
    eprintln!("Pixel Round: {width:.2} px wide, its edge {edge:.2} px");
    assert!(width > 3.0 && edge < 1.0, "{width} {edge}");
}

#[test]
fn stock_grains_use_the_dimensions_of_the_recreated_artwork() {
    let s = CanvasSession::new(32, 32);
    let side = |set: &str, name: &str| {
        let (i, j) = find(&s, set, name);
        let st = s.shared.lock();
        let b = &st.library[i as usize].brushes[j as usize];
        b.grain.source.as_ref().map_or(0, |g| g.pixels.most_side())
    };
    assert_eq!(side("Oils", "Lestrade"), 2048);
    assert_eq!(side("Inking", "Quicksilver"), 2048);
    assert_eq!(side("Sketching", "HB Pencil"), 1024);
}

fn stock_entry(set: &str, name: &str) -> &'static crate::stock_library::StockBrush {
    crate::stock_brushes::SETS
        .iter()
        .find(|row| row.name == set)
        .unwrap()
        .brushes
        .iter()
        .find(|b| b.name == name)
        .unwrap()
}

/// Dry Brush's stand-in preview lays as much as its thumbnail, in streaks as strong: its bark-chip grain
/// stood in as the noise of the stock image's own octaves (as our trunk's furrows, the preview's
/// paint came to 42 637 pixels, at most 129 and 41 on average, against the thumbnail's 69 559, 255
/// and 124; now 73 237, 250 and 105).
#[test]
fn dry_brush_streaks_as_its_thumbnail_does() {
    let Some(s) = session(64, 64) else { return };
    let at = find(&s, "Painting", "Dry Brush");
    let entry = stock_entry("Painting", "Dry Brush");
    let (shape, tip, _) = crate::stand_ins::drawn_shape(&entry.shape.unwrap());
    let (grain, tooth) = crate::stand_ins::drawn_grain(&entry.grain.unwrap());
    {
        let mut st = s.shared.lock();
        let b = &mut st.library[at.0 as usize].brushes[at.1 as usize];
        b.shape.image = shape;
        b.shape.source = tip;
        b.grain.image = grain;
        b.grain.source = tooth;
        b.grain_file = None;
    }
    let a = preview_of(&s, "Painting", "Dry Brush");
    let mut painted: Vec<u8> = a.iter().copied().filter(|&v| v > 0).collect();
    painted.sort_unstable();
    let mean = painted.iter().map(|&v| f32::from(v)).sum::<f32>() / painted.len().max(1) as f32;
    let strongest = painted.get(painted.len().saturating_sub(1) * 99 / 100).copied().unwrap_or(0);
    eprintln!("Dry Brush: {} pixels painted, at most {strongest} (99th), {mean:.1} on average", painted.len());
    assert!((painted.len() as f32 / 69_559.0 - 1.0).abs() < 0.15, "{}", painted.len());
    assert!(strongest >= 240 && (mean / 124.4 - 1.0).abs() < 0.25, "{strongest} {mean}");
}

/// The pixels of `a` (`side` square) with any paint (3 of 255 or more) in pieces of their own (each
/// touching the next, corners too): how many pieces, and how many of them are specks (three pixels
/// or fewer).
fn pieces(a: &[u8], side: usize) -> (usize, usize) {
    let mut seen = vec![false; a.len()];
    let (mut all, mut specks) = (0, 0);
    for start in 0..a.len() {
        if seen[start] || a[start] < 3 {
            continue;
        }
        let (mut stack, mut size) = (vec![start], 0);
        seen[start] = true;
        while let Some(i) = stack.pop() {
            size += 1;
            let (x, y) = ((i % side) as i64, (i / side) as i64);
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= side as i64 || ny >= side as i64 {
                    continue;
                }
                let j = (ny * side as i64 + nx) as usize;
                if !seen[j] && a[j] >= 3 {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        all += 1;
        if size <= 3 {
            specks += 1;
        }
    }
    (all, specks)
}

/// A brush of thin strands squashed far by its roundness (a tester's fur, its shape's strands
/// squashed to a twentieth of their width, read with improved or classic filtering), from the
/// brush file `PROCRAFT_FUR_BRUSH` names (skipped without one, or without a GPU): a stamp of it
/// lies in no more pieces, and shows no more specks, than the stamp worked out exactly (each
/// pixel's share of the image, at 16 × 16 points a pixel), at a few sizes and turns. Read
/// unfiltered its strands break into dots, as they should. Printed: pieces of paint and specks
/// among them, laid and exact. (Read at the level its width needs, the stamps lay in 6, 9, 56 and
/// 38 pieces, 51 and 31 specks turned; exactly, one piece each and no specks.)
#[test]
fn a_squashed_fur_shape_shows_no_more_specks_than_it_has() {
    use procraft_engine::brushfile::{self, Texture};
    use procraft_engine::document::Document;
    use procraft_engine::geom::Vec2;
    use procraft_engine::stroke::Stamp;
    use procraft_gpu::{Canvas, Gpu, StrokeStyle, StrokeTool};
    const QUAD_REACH: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let Some(path) = std::env::var_os("PROCRAFT_FUR_BRUSH") else { return };
    let Ok(bytes) = std::fs::read(path) else { return };
    let Ok(gpu) = Gpu::headless() else { return };
    let file = brushfile::read(&bytes).expect("a brush file");
    let Texture::Image { bytes: picture, inverted } = &file.shape else { panic!("no picture for its shape") };
    let (w, h, channels, buf) = crate::brush_files::decode_picture(picture).expect("its shape");
    let n = crate::brush_files::image_side(w.max(h));
    let image = crate::brush_files::gray_square((w, h, channels), &buf, *inverted, n);
    let roundness = file.settings.iter().find(|(k, _)| k == "roundness").map_or(1.0, |&(_, v)| v);
    println!("its shape {w} x {h} read at {n}, roundness {roundness}");
    let side = 900usize;
    let mut wrong = Vec::new();
    for (radius, angle) in [(150.0, 0.0), (400.0, 0.0), (300.0, 0.6), (250.0, 1.4)] {
        let stamp =
            Stamp { angle, roundness, ..Stamp::round(Vec2::new(side as f32 * 0.5, side as f32 * 0.5), radius, 1.0) };
        let half = Vec2::new(radius + QUAD_REACH, radius * roundness + QUAD_REACH);
        let (c, s) = (angle.cos(), angle.sin());
        // the stamp worked out exactly: each pixel's share of the image under it
        let texel = |p: Vec2| -> Option<f32> {
            let d = p - stamp.center;
            let local = Vec2::new(d.x * c + d.y * s, -d.x * s + d.y * c);
            let (u, v) = (local.x / (2.0 * half.x) + 0.5, local.y / (2.0 * half.y) + 0.5);
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                return None;
            }
            let (x, y) = ((u * n as f32) as usize, (v * n as f32) as usize);
            Some(f32::from(image[y.min(n - 1) * n + x.min(n - 1)]))
        };
        let exact: Vec<u8> = (0..side * side)
            .map(|i| {
                let corner = Vec2::new((i % side) as f32, (i / side) as f32);
                // (pixels well clear of the quad have none)
                let d = corner + Vec2::new(0.5, 0.5) - stamp.center;
                let local = Vec2::new(d.x * c + d.y * s, -d.x * s + d.y * c);
                if local.x.abs() > half.x + 1.0 || local.y.abs() > half.y + 1.0 {
                    return 0;
                }
                let sum: f32 = (0..256)
                    .filter_map(|k| {
                        let at = Vec2::new(((k % 16) as f32 + 0.5) / 16.0, ((k / 16) as f32 + 0.5) / 16.0);
                        texel(corner + at)
                    })
                    .sum();
                (sum / 256.0).round() as u8
            })
            .collect();
        let (exact_pieces, exact_specks) = pieces(&exact, side);
        for (filtering, sharp, cap) in [("improved", false, 5.0), ("classic", false, 4.0), ("none", true, 5.0)] {
            let mut doc = Document::new(side as u32, side as u32);
            let mut canvas = Canvas::new(&gpu, &doc).unwrap();
            let mut style = StrokeStyle {
                shape_sharp: sharp,
                shape_lod_cap: cap,
                ..StrokeStyle::new(StrokeTool::Paint, [0.0; 3], 1.0)
            };
            canvas.use_full_shape(&gpu, &mut style, 11, n as u32, &image);
            canvas.begin_stroke(doc.current(), style);
            canvas.add_stamps(&[stamp]);
            canvas.end_stroke();
            canvas.render(&gpu, &mut doc, None);
            let laid: Vec<u8> =
                canvas.read_layer(&gpu, doc.current()).unwrap().as_chunks::<4>().0.iter().map(|p| p[3]).collect();
            let (all, specks) = pieces(&laid, side);
            println!(
                "radius {radius:5.0} turned {angle:.1} {filtering:>8}: {all:6} pieces, {specks:6} specks; exactly {exact_pieces:6} and {exact_specks:6}"
            );
            if !sharp && (specks > exact_specks + (exact_specks / 10).max(10) || all > exact_pieces + 3) {
                wrong.push(format!(
                    "radius {radius} turned {angle} {filtering}: {all} pieces and {specks} specks, exactly {exact_pieces} and {exact_specks}"
                ));
            }
        }
        assert_eq!(gpu.errors(), 0, "GPU validation errors");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
