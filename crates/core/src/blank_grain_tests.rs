//! A brush file's grain where it has no picture to show: the stock blank grain it names, none at
//! all, or a picture of its own that can't be read. Each is a plain white grain, painting as a file
//! carrying a white picture of its own does, under every grain blend mode, moving and texturized
//! (on a headless GPU; skipped without one), and stays so in the kept library and written out again.
//! The stock brushes on the blank grain or none at all draw their sample strokes so too.

use procraft_engine::keyed::Builder;
use procraft_engine::plist::Value;
use procraft_engine::zip::ZipWriter;

use crate::tests::{sample, session};
use crate::{CanvasSession, PenSample, PointerKind};

/// Where a brush file's grain comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grain {
    /// A plain white picture of its own (`Grain.png`): what each of the others paints as.
    White,
    /// The stock blank grain, by its name (not in the file).
    Blank,
    /// No grain named and none carried: no grain key at all.
    Missing,
    /// A picture of its own that isn't one.
    Unreadable,
}

/// The stock blank grain's name, as brush files give it.
const BLANK: &str = "Brush-Preset-Blank.png";

/// Every grain blend mode a brush file numbers: the layers' modes (0 to 26 but 18, an older Darken
/// at 19, and Darken at 34) and the grain's own two (27 and 28).
fn modes() -> impl Iterator<Item = i64> {
    (0..=28).filter(|&m| m != 18).chain([34])
}

/// A soft round shape, a cone from full in the middle to none at its rim: most of a stamp's
/// coverage partial, which the grain's blend mode raises, lowers or leaves.
fn soft_shape() -> Vec<u8> {
    let px: Vec<u8> = (0..64 * 64)
        .flat_map(|i| {
            let (x, y) = ((i % 64) as f32 - 31.5, (i / 64) as f32 - 31.5);
            let v = ((1.0 - (x * x + y * y).sqrt() / 30.0).clamp(0.0, 1.0) * 255.0).round() as u8;
            [v, v, v, 255]
        })
        .collect();
    crate::project::rgba_png(64, 64, &px)
}

/// A brush file on `grain`, its grain combined by blend mode `mode` (as files number it) at full
/// depth, texturized or moving, tiled at `scale`; its shape [`soft_shape`].
fn brush_file(grain: Grain, mode: i64, texturized: bool, scale: f64) -> Vec<u8> {
    let mut b = Builder::new();
    let root = b.reserve();
    let name = b.string(&format!("{grain:?} {mode} {texturized}"));
    // the older key stops at 19, Darken 19 in both (as a file of the time writes them)
    let older = match mode {
        34 => 19,
        m if m <= 19 => m,
        _ => 0,
    };
    let mut fields = vec![
        ("name", name),
        ("bundledShapePath", Builder::null()),
        ("grainBlendMode", Value::Int(older)),
        ("grainBlendModeExtended", Value::Int(mode)),
        ("textureApplication", Value::Int(i64::from(texturized))),
        ("grainDepth", Value::Real(1.0)),
        ("textureScale", Value::Real(scale)),
        ("textureInverted", Value::Bool(false)),
    ];
    match grain {
        Grain::Blank => {
            let named = b.string(BLANK);
            fields.push(("bundledGrainPath", named));
        }
        Grain::White | Grain::Unreadable => fields.push(("bundledGrainPath", Builder::null())),
        Grain::Missing => {}
    }
    b.fill(&root, &["SilicaBrush", "ValkyrieBrush", "NSObject"], fields);
    let mut zip = ZipWriter::new();
    zip.add("Brush.archive", &b.finish(root));
    zip.add("Shape.png", &soft_shape());
    match grain {
        Grain::White => zip.add("Grain.png", &crate::project::rgba_png(8, 8, &[255; 8 * 8 * 4])),
        Grain::Unreadable => zip.add("Grain.png", b"not a picture"),
        Grain::Blank | Grain::Missing => {}
    }
    zip.finish()
}

/// The composite drawn, so that what was queued has gone to the GPU.
fn drawn(s: &CanvasSession) {
    let mut guard = s.shared.lock();
    let st = &mut *guard;
    let (canvas, gpu) = (st.canvas.as_mut().unwrap(), st.gpu.as_ref().unwrap());
    canvas.render(gpu, &mut st.doc, None);
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
}

/// The canvas's side, and the size slider the brushes are drawn at.
const SIDE: u32 = 96;
const SIZE: f32 = 0.12;

/// The brush in `file`, brought in and chosen, drawn in a line across the canvas at full pressure:
/// the layer's coverage (0..1 a pixel), the stroke undone and the brush's set let go after.
fn painted(s: &CanvasSession, file: Vec<u8>) -> Vec<f32> {
    painted_as(s, file, false)
}

/// [`painted`], its grain taken away first if `bare`: the brush as a grain left out altogether
/// would draw it, its shape alone.
fn painted_as(s: &CanvasSession, file: Vec<u8>, bare: bool) -> Vec<f32> {
    let set = s.import_brushes(file).expect("the brush file read");
    if bare {
        let mut st = s.shared.lock();
        let b = &mut st.library[set as usize].brushes[0];
        (b.grain.image, b.grain.source, b.grain_file) = (None, None, None);
    }
    assert!(s.select_brush(set, 0));
    s.set_brush_size(SIZE);
    let layer = s.layers()[0].id;
    let at = |e: usize| PenSample { pressure: 1.0, ..sample(16.0 + e as f32 * 2.0, 48.3, e as f64 * 8.0) };
    s.stroke_begin(PointerKind::Stylus, vec![at(0)]);
    for e in 1..32 {
        s.stroke_add(vec![at(e)]);
        if e % 8 == 0 {
            drawn(s);
        }
    }
    s.stroke_end(vec![at(32)]);
    drawn(s);
    let px = s.copy_layer_contents(layer).unwrap().rgba;
    s.undo();
    drawn(s);
    assert!(s.delete_brush_set(set));
    px.chunks(4).map(|c| f32::from(c[3]) / 255.0).collect()
}

/// How far apart two layers' coverage is at most, and the whole ink of each.
fn apart(a: &[f32], b: &[f32]) -> (f32, f32, f32) {
    let most = a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
    (most, a.iter().sum(), b.iter().sum())
}

/// The most two strokes painted the same way may come apart at a pixel (a level of rounding).
const SAME: f32 = 1.5 / 255.0;

#[test]
fn a_brush_file_on_the_stock_blank_grain_paints_as_one_carrying_a_white_grain() {
    let Some(s) = session(SIDE, SIDE) else { return };
    // a brush file as it was sent (the stock blank grain, dodging the coverage, texturized, at
    // full depth) and as fixed by hand (a white grain of its own, tiled smaller)
    let blank = painted(&s, brush_file(Grain::Blank, 9, true, 1.1058));
    let white = painted(&s, brush_file(Grain::White, 9, true, 0.3718));
    let (most, blank_ink, white_ink) = apart(&blank, &white);
    assert!(most <= SAME, "{most} apart at most: ink {blank_ink} on the blank grain, {white_ink} on white");
    // dodged by white, the soft shape's partial coverage rises to full: the line's middle is
    // solid, and it holds far more ink than its shape alone lays
    let row = |a: &[f32]| (24..72).map(|x| a[(48 * SIDE + x) as usize]).fold(1.0, f32::min);
    assert!(row(&blank) >= 0.99, "the middle of the line at {} at the least", row(&blank));
    let plain = painted_as(&s, brush_file(Grain::Blank, 9, true, 1.1058), true);
    let plain_ink: f32 = plain.iter().sum();
    assert!(blank_ink > 1.3 * plain_ink, "ink {blank_ink} on the blank grain, {plain_ink} by the shape alone");
}

#[test]
fn every_grain_blend_mode_moving_and_texturized_paints_no_grain_as_a_white_one() {
    let Some(s) = session(SIDE, SIDE) else { return };
    let mut rows = Vec::new();
    let mut wrong = Vec::new();
    let mut raised = 0;
    for mode in modes() {
        for texturized in [false, true] {
            let white = painted(&s, brush_file(Grain::White, mode, texturized, 1.0));
            let plain: f32 = painted_as(&s, brush_file(Grain::White, mode, texturized, 1.0), true).iter().sum();
            let white_ink: f32 = white.iter().sum();
            if (white_ink - plain).abs() > 0.05 * plain {
                raised += 1;
            }
            let mut row = format!(
                "mode {mode:2} {}: white {white_ink:7.1}",
                if texturized { "texturized" } else { "moving    " }
            );
            for grain in [Grain::Blank, Grain::Missing, Grain::Unreadable] {
                let other = painted(&s, brush_file(grain, mode, texturized, 1.0));
                let (most, ink, _) = apart(&other, &white);
                row += &format!(", {grain:?} {ink:7.1} ({most:.3})");
                if most > SAME {
                    wrong.push(format!(
                        "mode {mode}, texturized {texturized}, {grain:?}: {most} apart, ink {ink} not {white_ink}"
                    ));
                }
            }
            rows.push(row);
        }
    }
    eprintln!("{}", rows.join("\n"));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // the table tells them apart: under most modes a white grain paints otherwise than no grain
    assert!(raised >= 20, "only {raised} of the modes and applications changed by a white grain");
}

#[test]
fn a_brush_with_no_grain_to_show_keeps_a_white_one_kept_and_written_out() {
    let s = CanvasSession::new(64, 64);
    let white = |s: &CanvasSession, name: &str| {
        let st = s.shared.lock();
        let b = st.library.iter().flat_map(|set| &set.brushes).find(|b| b.name == name).expect(name);
        let source = b.grain.source.as_ref().expect("a grain");
        b.grain.image.is_none() && source.pixels.iter().all(|&v| v == 255)
    };
    let mut names = Vec::new();
    for grain in [Grain::Blank, Grain::Missing, Grain::Unreadable] {
        for texturized in [false, true] {
            assert!(s.import_brushes(brush_file(grain, 9, texturized, 1.0)).is_some());
            let name = format!("{grain:?} 9 {texturized}");
            assert!(white(&s, &name), "{name} brought in");
            names.push(name);
        }
    }
    // kept with the library and read again
    let t = CanvasSession::new(64, 64);
    assert!(t.load_brush_library(s.saved_brush_library()));
    for name in &names {
        assert!(white(&t, name), "{name} kept");
    }
    // written out and brought in again
    let u = CanvasSession::new(64, 64);
    for (set, l) in t.brush_library().into_iter().enumerate() {
        for b in l.brushes.iter().filter(|b| names.contains(&b.name)) {
            assert!(u.import_brushes(t.brush_as_file(set as u32, b.index).unwrap()).is_some());
            assert!(white(&u, &b.name), "{} written out", b.name);
        }
    }
}

/// Whether a stock brush kept with `grain` has no grain to show: none at all, or the blank one.
fn blank_or_none(grain: Option<procraft_engine::brushfile::StandIn>) -> bool {
    grain.is_none_or(|g| g.pick == procraft_engine::brushfile::Pick::Blank)
}

/// The size the libraries ask for their rows' sample strokes.
const ROW: (u32, u32) = (530, 162);

/// Brush `index` of `set`'s sample stroke as the library draws it, drawn as `brush` instead (the
/// brush put back after): its coverage, a byte a pixel.
fn stroke_as(s: &CanvasSession, set: u32, index: u32, brush: &procraft_engine::brush::Brush) -> Vec<u8> {
    let kept = std::mem::replace(&mut s.shared.lock().library[set as usize].brushes[index as usize], brush.clone());
    let px = s.brush_preview(set, index, ROW.0, ROW.1).expect("a sample stroke").rgba;
    s.shared.lock().library[set as usize].brushes[index as usize] = kept;
    px.chunks(4).map(|c| c[3]).collect()
}

/// How far sample stroke `b` is from `a`: the most a pixel's coverage moves (levels), and the
/// coverage moved over all of `a`'s.
fn moved(a: &[u8], b: &[u8]) -> (u8, f32) {
    let most = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
    let moved: u64 = a.iter().zip(b).map(|(x, y)| u64::from(x.abs_diff(*y))).sum();
    let ink: u64 = a.iter().map(|&x| u64::from(x)).sum();
    (most, moved as f32 / ink.max(1) as f32)
}

/// The most a sample stroke drawn twice the same way comes apart at a pixel (levels), as the GPU
/// lays the same work: any further and it looks otherwise.
const SAME_LEVELS: u8 = 2;

/// The stock brushes on the blank grain, or none, that a white grain changes: those that darken it
/// or take its contrast down (Belvedere, Cobalt by -0.25 brightness, Shannon, Longstone, Crossley by
/// less contrast), height (Caslon, Treacle), a texturized second darkened (Laurel) and a second
/// subtracting it (Toscana, which lays its halftone dots instead of a solid band). The others
/// multiply it as it is, brighten it past white, or take none of it.
const CHANGED: [&str; 9] =
    ["Belvedere", "Caslon", "Cobalt", "Crossley", "Laurel", "Longstone", "Shannon", "Toscana", "Treacle"];

/// Every stock brush on the blank grain or none at all (or whose second is) draws its sample stroke
/// as it does on a white picture of its file's own in the grain's place (a plain white PNG), within
/// a GPU's rounding; those a white grain changes look otherwise than with no grain (as they drew
/// before), each of the others as with none.
#[test]
fn stock_brushes_on_the_blank_grain_or_none_draw_as_on_a_white_one() {
    let Some(s) = crate::tests::session(64, 64) else { return };
    let white_png = crate::project::rgba_png(8, 8, &[255; 8 * 8 * 4]);
    let white = || procraft_engine::brushfile::Texture::Image { bytes: white_png.clone(), inverted: false };
    let bare =
        |b: &mut procraft_engine::brush::Brush| (b.grain.image, b.grain.source, b.grain_file) = (None, None, None);
    let (mut rows, mut wrong, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    for (i, set) in crate::stock_brushes::SETS.iter().enumerate() {
        for (j, kept) in set.brushes.iter().enumerate() {
            let second = kept.second.is_some_and(|k| blank_or_none(k.grain));
            if !blank_or_none(kept.grain) && !second {
                continue;
            }
            let (set, index) = (i as u32, j as u32);
            let shipped = s.shared.lock().library[i].brushes[j].clone();
            assert_eq!(shipped.name, kept.name);
            // the grain (and the second's) a white picture of the file's own, or none at all
            let mut file = kept.file();
            let mut none = shipped.clone();
            if blank_or_none(kept.grain) {
                file.grain = white();
                bare(&mut none);
            }
            if second && let (Some(f), Some(b)) = (file.secondary.as_mut(), none.secondary.as_mut()) {
                f.grain = white();
                bare(b);
            }
            let as_it_is = stroke_as(&s, set, index, &shipped);
            let on_white = stroke_as(&s, set, index, &crate::brush_files::brush_from(&file));
            let ((to_white, white_share), (to_none, none_share)) =
                (moved(&as_it_is, &on_white), moved(&as_it_is, &stroke_as(&s, set, index, &none)));
            rows.push(format!(
                "{:20} white {to_white:3} ({white_share:.4}), none {to_none:3} ({none_share:.4})",
                kept.name
            ));
            if to_white > SAME_LEVELS {
                wrong.push(format!("{}: {to_white} levels from a white grain's", kept.name));
            }
            if to_none > SAME_LEVELS {
                changed.push(kept.name);
            }
        }
    }
    eprintln!("{}", rows.join("\n"));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    changed.sort_unstable();
    assert_eq!(changed, CHANGED, "the sample strokes a white grain changes");
    // 64 brushes and seconds on the blank grain, 30 on none; four of those dual brushes both
    assert_eq!(rows.len(), 90, "the stock brushes on the blank grain or none");
}
