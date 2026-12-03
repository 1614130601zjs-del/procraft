//! Our stand-ins for the stock shapes and grains brush files name (and the stock brushes draw
//! with): how each is drawn, from our shapes and grains and the stock image's measurements. Kept
//! apart from the rest of reading brush files because the big pictures made from them are kept on
//! disk under a key made from this file (see `big_pictures.rs`): a change here draws them again.

use procraft_engine::brush::Source;
use procraft_engine::brushfile::{Pick, StandIn};
use procraft_engine::textures::{self, TEXTURE_SIZE, shape};

/// The shape a stand-in for a stock one draws (see [`shape_for`]), its image drawn the first time
/// it is wanted.
pub(crate) fn drawn_shape(s: &StandIn) -> (Option<u32>, Option<Source>, Option<f32>) {
    let (key, inverted) = (s.key, s.inverted);
    let i = match s.pick {
        // a hard tip: a disc of ours as its picture, its edge read through its levels as a stock
        // tip's is (a big picture too, as big as the stock tip, for a big stamp)
        Pick::Round(hardness) if hardness >= HARD_ROUND && crisp(key, inverted) => {
            let most = textures::stock_shape_side(key).map_or(HARD_ROUND_SIDE, |side| sharpest(Some(side)));
            let disc = drawn(SHAPE, s, most, |side| Some(textures::hard_round_at(side)));
            return (None, Some(disc), Some(hardness));
        }
        // a softer round tip, measured round: its own falloff as a picture, read through its levels
        // as the stock tip is (soft all through, so no big picture)
        Pick::Round(hardness) => {
            let tones =
                textures::stock_shape_tones_of(key, inverted).filter(|_| textures::stock_shape_is_round(key, inverted));
            let Some(tones) = tones else { return (None, None, Some(hardness)) };
            let round = drawn(SHAPE, s, TEXTURE_SIZE, move |side| {
                Some(emptied_border(textures::round_from_tones(&tones, side), side))
            });
            return (None, Some(round), Some(hardness));
        }
        // the small point: our soft dot, as big and as soft as the stock one measures (soft all
        // through, so no big picture)
        Pick::Point => {
            let dot = drawn(SHAPE, s, TEXTURE_SIZE, |side| Some(emptied_border(textures::point_at(side), side)));
            return (None, Some(dot), None);
        }
        // a plain image: the stamp's whole square (nothing, inverted)
        Pick::Blank => {
            let fill = if inverted { 0 } else { 255 };
            return (
                None,
                Some(drawn(SHAPE, s, TEXTURE_SIZE, move |_| Some(vec![fill; TEXTURE_SIZE * TEXTURE_SIZE]))),
                None,
            );
        }
        // a tip printed in dots: ours dotted on the same lattice, each dot as big as the stock
        // tip's ink there
        Pick::Halftone(lattice) => {
            let measured = (
                textures::stock_shape_rows_of(key, inverted),
                textures::stock_shape_cols_of(key, inverted),
                textures::stock_shape_tones_of(key, inverted),
            );
            let (Some(rows), Some(cols), Some(tones)) = measured else { return (Some(shape::STOCK_DOTS), None, None) };
            let most = sharpest(textures::stock_shape_side(key));
            let dots = drawn(SHAPE, s, most, move |side| {
                let cover = tones.iter().map(|&t| f32::from(t)).sum::<f32>() / (tones.len().max(1) as f32 * 255.0);
                Some(emptied_border(textures::halftone_shape_at(lattice, &rows, &cols, cover, side), side))
            });
            return (Some(shape::STOCK_DOTS), Some(dots), None);
        }
        Pick::Ours(None) => return (None, None, None),
        Pick::Ours(Some(i)) => i,
    };
    // our shape with the stock one's own lights and darks and its rows' share of the ink, where
    // they were measured: all of the stock one as its brush shows it (inverted, for one that
    // inverts it: most stock tips are drawn dark on white), our shape as it is
    let Some(tones) = textures::stock_shape_tones_of(key, inverted) else { return (Some(i), None, None) };
    if i >= textures::SHAPE_COUNT {
        return (Some(i), None, None);
    }
    // a big picture too, the size of the real tip's own, where ours shows more so, or takes marks
    // finer than its texels show
    let marked = textures::stock_shape_feature_of(key).flatten().is_some();
    let most =
        if textures::shape_sharpens(i) || marked { sharpest(textures::stock_shape_side(key)) } else { TEXTURE_SIZE };
    let retoned = drawn(SHAPE, s, most, move |side| {
        let mut pixels = textures::shape_at(i, side)?;
        // as wide and tall as the real tip, where it lies in its square (the grainy square,
        // standing in for a tip we know nothing else of, takes its outline across and down below)
        if i != shape::STOCK_GRAINY_SQUARE
            && let (Some(rows), Some(cols)) =
                (textures::stock_shape_rows_of(key, inverted), textures::stock_shape_cols_of(key, inverted))
            && let Some(fitted) = textures::fitted_to_box(&pixels, &rows, &cols)
        {
            pixels = fitted;
        }
        // its marks as fine as the real tip's: standing in for a tip we know nothing else of, the
        // grainy square (smooth for a solid one); any other shape of ours takes them over itself,
        // but one drawn to the picture, which has its own
        let drawn = textures::drawn_to_stock(i);
        if let Some(feature) = textures::stock_shape_feature_of(key).filter(|_| !drawn) {
            let cover = tones.iter().map(|&t| f32::from(t)).sum::<f32>() / (tones.len().max(1) as f32 * 255.0);
            if i == shape::STOCK_GRAINY_SQUARE {
                pixels = textures::grainy_square_at(feature, cover, side);
            } else if let Some(marked) = textures::textured_shape(&pixels, feature, cover) {
                pixels = marked;
            }
        }
        // its streaks and gaps across the stroke first (and, standing in for a tip we know
        // nothing else of, its outline across too)
        let rows = textures::stock_shape_rows_of(key, inverted).filter(|_| !drawn);
        let cols = textures::stock_shape_cols_of(key, inverted).filter(|_| i == shape::STOCK_GRAINY_SQUARE);
        let striped = match (rows, cols) {
            (Some(rows), Some(cols)) => Some(textures::shaped(&pixels, &rows, &cols)),
            (Some(rows), None) => Some(textures::striped(&pixels, &rows)),
            _ => None,
        };
        let pixels = striped.as_deref().unwrap_or(&pixels);
        Some(emptied_border(textures::retoned_shape(pixels, &tones, &textures::SHAPE_TONE_SHARES), side))
    });
    (Some(i), Some(retoned), None)
}

/// The least hardness a round tip standing in for a stock one is drawn as a picture at (see
/// [`drawn_shape`]): the hard tip's (a medium one keeps its falloff by its hardness).
const HARD_ROUND: f32 = 0.9;

/// The side of the big picture of a hard tip whose stock image's side isn't known: the stock hard
/// tip's.
const HARD_ROUND_SIDE: usize = 1024;

/// Whether the stock tip under `key` is crisp, as the stock hard tip is: its measured tones go
/// from none to full with one between, or weren't measured (a tip whose name says it is hard, and
/// nothing else known of it). A softer one, a photo of a round with a blurred rim, keeps the round
/// tip drawn by its hardness.
fn crisp(key: u64, inverted: bool) -> bool {
    textures::stock_shape_tones_of(key, inverted)
        .is_none_or(|tones| tones.iter().filter(|&&v| v > 0 && v < 255).count() <= 1)
}

/// How far in from its edges (a share of its side) a stand-in shape holds no faint ink: a stock
/// tip's outer rows and columns are empty, and a faint one there (a level or two, where its tones
/// put the faintest of it) adds up under the many stamps a wet stroke lays into a line beside it.
const EMPTY_MARGIN: usize = 32;

/// The most a texel near the edges of a stand-in shape may hold and still be taken for faint
/// (out of 255).
const FAINT: u8 = 3;

/// `pixels` (a shape `side` square) with its edges empty, as a stock tip's are: its outer texels
/// (as many as one at [`TEXTURE_SIZE`]) taken to none, and anything faint (up to [`FAINT`]) within
/// a [`EMPTY_MARGIN`]th of its side of them, so that no level of it holds any there either.
fn emptied_border(mut pixels: Vec<u8>, side: usize) -> Vec<u8> {
    let outer = (side / TEXTURE_SIZE).max(1);
    let margin = (side / EMPTY_MARGIN).max(outer);
    for (k, v) in pixels.iter_mut().enumerate() {
        let (x, y) = (k % side.max(1), k / side.max(1));
        let edge = x.min(y).min(side.saturating_sub(1 + x)).min(side.saturating_sub(1 + y));
        if edge < outer || (edge < margin && *v <= FAINT) {
            *v = 0;
        }
    }
    pixels
}

/// The stock blank grain's name, as brush files give it.
pub(crate) const BLANK_GRAIN: &str = "Brush-Preset-Blank.png";

/// The grain of a brush file that has none to show (it names none and carries none, or carries a
/// picture that can't be read): the stock blank grain, white all over (black, inverted), as brush
/// files take such a brush's grain to be.
pub(crate) fn blank_grain(inverted: bool) -> (Option<u32>, Option<Source>) {
    drawn_grain(&StandIn { pick: Pick::Blank, key: textures::stock_key(BLANK_GRAIN), inverted })
}

/// What [`drawn`] draws: a shape or a grain.
const SHAPE: u8 = 0;
const GRAIN: u8 = 1;

/// A stand-in drawn, as what it is drawn from tells it apart from any other.
type DrawnKey = (u8, u64, bool, [u32; 4]);

/// The stand-ins made already, while a brush holds them: brushes standing in for the same stock
/// image share its pixels, drawn once, rather than each drawing and holding its own.
static DRAWN: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<DrawnKey, procraft_engine::brush::WeakPixels>>,
> = std::sync::LazyLock::new(Default::default);

/// Stand-in `s` (a shape or a grain, `kind`), its image what `draw` draws at a side (`TEXTURE_SIZE`
/// square the first time it is wanted, and `most` a side for its big picture), or
/// another brush's for the same; known by what it is drawn from, and as standing in for the stock
/// image `s` is for.
fn drawn(
    kind: u8,
    s: &StandIn,
    most: usize,
    draw: impl Fn(usize) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> Source {
    let pick = match s.pick {
        Pick::Round(h) => [1, h.to_bits(), 0, 0],
        Pick::Blank => [2, 0, 0, 0],
        Pick::Ours(i) => [3, i.unwrap_or(u32::MAX), 0, 0],
        Pick::Halftone([(a, b), (c, d)]) => [a.to_bits(), b.to_bits(), c.to_bits(), d.to_bits()],
        Pick::Point => [4, 0, 0, 0],
    };
    let key: DrawnKey = (kind, s.key, s.inverted, pick);
    // its id: FNV-1a of what it is drawn from
    let words = [u64::from(kind), s.key, u64::from(s.inverted)].into_iter().chain(pick.map(u64::from));
    let id = words
        .flat_map(u64::to_le_bytes)
        .fold(0x6c62_272e_07bb_0142u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    let mut map = DRAWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let pixels = match map.get(&key).and_then(procraft_engine::brush::WeakPixels::upgrade) {
        Some(pixels) => pixels,
        None => {
            if map.len() >= 1024 {
                map.retain(|_, pixels| pixels.upgrade().is_some());
            }
            let pixels = procraft_engine::brush::Pixels::later_at(most, draw);
            map.insert(key, pixels.downgrade());
            pixels
        }
    };
    Source::drawn_later(id, pixels).standing_in_for(s.key)
}

/// The side of the big picture a stand-in for a stock image `side` pixels across (if it is known)
/// has, for a big stamp or tile (see `big_pictures.rs`): the power of two nearest the image's own
/// side, as near in the ratio either way (1448 is 1024, 1449 is 2048), up to [`textures::SHARPEST`];
/// [`TEXTURE_SIZE`] (none bigger than brushes hold) for one nearer that; the most, for one not
/// known.
fn sharpest(side: Option<usize>) -> usize {
    match side {
        Some(side) if side >= TEXTURE_SIZE => {
            let below = 1usize << side.ilog2();
            // from below times root two the next is nearer
            let nearer = (side as u64).pow(2) >= 2 * (below as u64).pow(2);
            (if nearer { below * 2 } else { below }).min(textures::SHARPEST)
        }
        Some(_) => TEXTURE_SIZE,
        None => textures::SHARPEST,
    }
}

/// The grain a stand-in for a stock one draws (see [`grain_for`]), its image drawn the first time
/// it is wanted: our pattern with the stock grain's own lights and darks, where they were measured;
/// one drawn to the stock image's proportions as it is drawn (measured smaller, the stock image's
/// fine lines and dots go grey, which would take the pattern's contrast); the blank one plain.
pub(crate) fn drawn_grain(s: &StandIn) -> (Option<u32>, Option<Source>) {
    let i = match s.pick {
        // a plain image: white all over (black, inverted), which the grain's blend mode combines
        // with the shape as it does any grain's (white dodged is full, white subtracted none), so
        // never left out
        Pick::Blank => {
            let fill = if s.inverted { 0 } else { 255 };
            return (None, Some(drawn(GRAIN, s, TEXTURE_SIZE, move |side| Some(vec![fill; side * side]))));
        }
        Pick::Ours(Some(i)) => i,
        _ => return (None, None),
    };
    let (key, inverted) = (s.key, s.inverted);
    let invert = move |mut pixels: Vec<u8>| {
        if inverted {
            pixels.iter_mut().for_each(|v| *v = 255 - *v);
        }
        pixels
    };
    let tones = textures::stock_grain_tones_of(key);
    let source = if let Some(marks) = textures::stock_grain_marks_of(key) {
        // a grain of separate marks: marks of ours, as many, as big, as soft and as evenly spaced
        // as the stock image's, tiled at its own proportions (a big picture too, as big as it)
        let most = sharpest(Some(marks.width.round() as usize));
        Some(drawn(GRAIN, s, most, move |side| Some(invert(textures::marks_grain_at(&marks, side)))))
    } else if let (Some(spectrum), Some(tones)) = (textures::spectral_stand_in(key), tones) {
        // a grain whose spectrum was measured: noise of ours as strong at each size and way as the
        // stock image is, with its tones, tiled at that image's own proportions (a big picture too,
        // as big as the image, as far as it was measured)
        let most = sharpest(Some(spectrum.width.round() as usize)).min(spectrum.side.max(TEXTURE_SIZE));
        Some(drawn(GRAIN, s, most, move |side| Some(invert(textures::spectral_grain_at(&spectrum, &tones, side)))))
    } else if textures::drawn_by_octaves(i)
        && let (Some((width, octaves)), Some(tones)) = (textures::stock_grain_octaves_of(key), tones)
    {
        // a paper or a wash: noise as strong at each size as the stock image is, with its tones
        // (tiled as a share of that image is, its texels that image's pixels at a thousand a side;
        // a big picture too, its texels the image's own pixels, for one that has more)
        let most = sharpest(Some((width * textures::OCTAVE_SHARE).round() as usize));
        Some(drawn(GRAIN, s, most, move |side| Some(invert(textures::octave_grain_at(&octaves, &tones, side)))))
    } else if i < textures::GRAIN_COUNT && (textures::drawn_to_stock_size(i) || tones.is_some()) {
        // a big picture too, the size of the stock image's own, where ours shows more so
        let most = if textures::grain_sharpens(i) { sharpest(textures::stock_grain_side(key)) } else { TEXTURE_SIZE };
        Some(drawn(GRAIN, s, most, move |side| {
            let pattern = textures::grain_at(i, side)?;
            let pixels = match tones.filter(|_| !textures::drawn_to_stock_size(i)) {
                Some(tones) => textures::retoned(&pattern, &tones, &textures::TONE_SHARES),
                None => pattern,
            };
            Some(invert(pixels))
        }))
    } else {
        None
    };
    (Some(i), source)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of `pixels` (a shape `side` square): how far in from its edges the first texel holding any
    /// ink is, how many texels within `margin` of them are faint (1 to [`FAINT`]), and whether any
    /// there holds more.
    fn border(pixels: &[u8], side: usize, margin: usize) -> (usize, usize, bool) {
        let (mut nearest, mut faint, mut inked) = (side, 0, false);
        for (k, &v) in pixels.iter().enumerate() {
            let (x, y) = (k % side, k / side);
            let edge = x.min(y).min(side - 1 - x).min(side - 1 - y);
            if v > 0 {
                nearest = nearest.min(edge);
            }
            if edge < margin {
                faint += usize::from(v > 0 && v <= FAINT);
                inked |= v > FAINT;
            }
        }
        (nearest, faint, inked)
    }

    /// The stock shapes' stand-ins, drawn (all but the blank square, the stamp's whole square).
    fn stock_shapes() -> Vec<(u64, Source)> {
        let mut seen = std::collections::HashSet::new();
        crate::stock_brushes::SETS
            .iter()
            .flat_map(|set| set.brushes)
            .flat_map(|b| [Some(b), b.second].into_iter().flatten())
            .filter_map(|b| b.shape)
            .filter(|s| s.pick != Pick::Blank && seen.insert((s.key, s.inverted, format!("{:?}", s.pick))))
            .filter_map(|s| Some((s.key, drawn_shape(&s).1?)))
            .collect()
    }

    /// `pixels` (a shape `side` square) has empty edges: none of its outer texels (as many as one
    /// at [`TEXTURE_SIZE`]) holds any ink, nothing faint lies near them, and, unless it has ink
    /// near them itself, its smaller levels down to 32 texels have none at their edges.
    fn assert_empty_edges(pixels: &[u8], side: usize, what: &str) {
        let (nearest, faint, inked) = border(pixels, side, side / EMPTY_MARGIN);
        assert!(nearest >= (side / TEXTURE_SIZE).max(1) && faint == 0, "{what}: ink {nearest} in, {faint} faint");
        if inked {
            return;
        }
        let levels = procraft_gpu::grey_levels(pixels, side as u32).unwrap();
        let (mut at, mut n) = (0, side);
        while n >= 32 {
            let (nearest, ..) = border(&levels[at..at + n * n], n, 1);
            assert!(nearest >= 1, "{what}: ink at the edge of its level {n} across");
            at += n * n;
            n /= 2;
        }
    }

    /// Every stock shape's stand-in has empty edges, as the stock tips have (so that a wet stroke's
    /// many stamps lay no line beside it): at the size brushes hold, and big for a few of them
    /// (all: `every_stock_shape_s_big_picture_has_empty_edges`).
    #[test]
    fn every_stock_shape_has_empty_edges() {
        let shapes = stock_shapes();
        assert!(shapes.len() > 200, "{} shapes", shapes.len());
        let mut checked_big = 0;
        for (n, (key, source)) in shapes.iter().enumerate() {
            assert_empty_edges(&source.pixels.shared(), TEXTURE_SIZE, &format!("{key:016x}"));
            let side = source.pixels.most_side();
            if n % 40 == 0 && side > TEXTURE_SIZE {
                assert_empty_edges(&source.pixels.sharper(side).unwrap(), side, &format!("{key:016x} big"));
                checked_big += 1;
            }
        }
        assert!(checked_big >= 3, "{checked_big}");
    }

    /// [`every_stock_shape_has_empty_edges`] for every stock shape's big picture (minutes: run with
    /// `--ignored`).
    #[test]
    #[ignore]
    fn every_stock_shape_s_big_picture_has_empty_edges() {
        for (key, source) in stock_shapes() {
            let side = source.pixels.most_side();
            if side > TEXTURE_SIZE {
                assert_empty_edges(&source.pixels.sharper(side).unwrap(), side, &format!("{key:016x} big"));
            }
        }
    }

    /// A stock grain whose spectrum or marks were measured stands in as noise or marks drawn from
    /// them, tiled at the stock image's own proportions: fixed to the canvas, as wide as the image
    /// times the file's scale over root two (as a brush file's own image is); moving, read as the
    /// image is, stamp by stamp. Its big picture is as big as the image (as far as its spectrum was
    /// measured), and it is the grain the engine draws, inverted for a brush that inverts it.
    ///
    /// The stock brushes draw with the recreated stock picture where one ships (`stock_images`),
    /// so each is given its stand-in here, as a brush file naming its picture got it before: the
    /// stand-in is what a file naming a stock picture we don't ship draws with.
    #[test]
    fn a_grain_with_measured_spectrum_or_marks_stands_in_at_the_stock_image_s_proportions() {
        use procraft_engine::brush::GrainMode;
        let sets = crate::stock_library::shipped();
        let stood_in: Vec<procraft_engine::brush::Brush> = sets[crate::stock_library::LEGACY_SETS..]
            .iter()
            .zip(crate::stock_brushes::SETS)
            .flat_map(|(set, kept)| set.brushes.iter().zip(kept.brushes))
            .map(|(b, entry)| {
                assert_eq!(b.name, entry.name);
                let mut b = b.clone();
                if let Some(slot) = entry.grain.filter(|slot| slot.pick != Pick::Blank) {
                    (b.grain.image, b.grain.source) = drawn_grain(&slot);
                    b.grain_file = None;
                }
                b
            })
            .collect();
        let (mut fixed, mut moving, mut marked) = (0, 0, 0);
        for b in &stood_in {
            let Some(source) = &b.grain.source else { continue };
            let Some(key) = source.stand_in_for else { continue };
            let Some(width) = textures::measured_stand_in_width(key) else { continue };
            assert!(b.grain.image.is_some(), "{}", b.name);
            if b.grain.mode == GrainMode::Moving {
                assert!((b.grain_tile() - b.grain.scale).abs() <= 1e-3 * b.grain.scale.max(1.0), "{}", b.name);
                moving += 1;
            } else {
                let tile = width * b.grain.file_scale() / std::f32::consts::SQRT_2;
                assert!(
                    (b.grain_tile() - tile).abs() <= 1e-3 * tile.max(1.0),
                    "{}: {} against {tile}",
                    b.name,
                    b.grain_tile()
                );
                fixed += 1;
            }
            let most = match textures::stock_grain_marks_of(key) {
                Some(_) => {
                    marked += 1;
                    sharpest(Some(width.round() as usize))
                }
                None => {
                    let side = textures::spectral_stand_in(key).map_or(TEXTURE_SIZE, |s| s.side);
                    sharpest(Some(width.round() as usize)).min(side.max(TEXTURE_SIZE))
                }
            };
            assert_eq!(source.pixels.most_side(), most, "{}", b.name);
        }
        assert!(fixed > 20 && moving > 20 && marked > 0, "{fixed} fixed, {moving} moving, {marked} as marks");
        // drawn as the engine draws it, inverted for a brush that inverts it
        let first = |marks: bool| {
            crate::stock_brushes::SETS
                .iter()
                .flat_map(|set| set.brushes)
                .filter_map(|b| b.grain)
                .find(|s| {
                    matches!(s.pick, Pick::Ours(Some(_)))
                        && textures::stock_grain_marks_of(s.key).is_some() == marks
                        && textures::measured_stand_in_width(s.key).is_some()
                })
                .unwrap()
                .key
        };
        let key = first(false);
        let (spectrum, tones) =
            (textures::spectral_stand_in(key).unwrap(), textures::stock_grain_tones_of(key).unwrap());
        let spectral = textures::spectral_grain_at(&spectrum, &tones, TEXTURE_SIZE);
        let key_of_marks = first(true);
        let marks = textures::marks_grain_at(&textures::stock_grain_marks_of(key_of_marks).unwrap(), TEXTURE_SIZE);
        for (key, want) in [(key, spectral), (key_of_marks, marks)] {
            for inverted in [false, true] {
                let s = StandIn { pick: Pick::Ours(Some(textures::grain::MOTTLED)), key, inverted };
                let (_, source) = drawn_grain(&s);
                let got = source.unwrap().pixels.shared();
                let flipped: Vec<u8> = want.iter().map(|&v| if inverted { 255 - v } else { v }).collect();
                assert!(*got == flipped, "{key:016x} inverted {inverted}");
            }
        }
    }

    /// A stand-in's big picture is the power of two nearest the stock image's side: as near to it
    /// as can be, a little bigger or a little smaller.
    #[test]
    fn a_stand_in_s_big_picture_is_the_power_of_two_nearest_the_stock_image() {
        let at = |side| sharpest(Some(side));
        assert_eq!([at(2048), at(1925), at(1449), at(1448), at(1024)], [2048, 2048, 2048, 1024, 1024]);
        assert_eq!([at(800), at(648), at(400), at(300), at(64)], [1024, 512, 512, 256, 256]);
        // no bigger than ours are drawn, and the most for one not known
        assert_eq!(at(4096), textures::SHARPEST);
        assert_eq!(sharpest(None), textures::SHARPEST);
    }

    /// Every stock stand-in's picture, for looking at them beside what they stand in for:
    /// `<shape|grain>-<id>.png` at the size brushes hold and `<...>-big.png` at its big picture's side
    /// (at most `DUMP_BIG`, 1024 unless given), and `stand_ins.tsv`, a line for each brush (and
    /// second) with each picture it draws, the stock image it stands in for and, for a grain, its
    /// tile. `PROCRAFT_DUMP=dir cargo test -p procraft-core dump_stand_ins -- --ignored`
    #[test]
    #[ignore]
    fn dump_stand_ins() {
        let Ok(dir) = std::env::var("PROCRAFT_DUMP") else { return };
        let big: usize = std::env::var("DUMP_BIG").ok().and_then(|v| v.parse().ok()).unwrap_or(1024);
        let grey = |pixels: &[u8], side: usize| {
            let rgba: Vec<u8> = pixels.iter().flat_map(|&v| [v, v, v, 255]).collect();
            crate::project::rgba_png(side as u32, side as u32, &rgba)
        };
        let mut written = std::collections::HashSet::new();
        let mut rows =
            String::from("brush\tpart\tkind\tid\tstock\tindex\tmode\tscale\ttile\tfile_scale\tbig\tinverted\n");
        let sets = crate::stock_library::shipped();
        for (set, stock) in sets[crate::stock_library::LEGACY_SETS..].iter().zip(crate::stock_brushes::SETS) {
            for (first, kept) in set.brushes.iter().zip(stock.brushes) {
                let parts = std::iter::once(("first", first, kept));
                let seconds = first.secondary.as_deref().zip(kept.second).map(|(s, k)| ("second", s, k));
                for (part, b, k) in parts.chain(seconds) {
                    let looks = [
                        ("shape", &b.shape.source, b.shape.image, k.shape),
                        ("grain", &b.grain.source, b.grain.image, k.grain),
                    ];
                    for (kind, source, index, stand_in) in looks {
                        let Some(source) = source else { continue };
                        let side = source.pixels.most_side().min(big);
                        if written.insert((kind, source.id)) {
                            let pixels = source.pixels.shared();
                            std::fs::write(format!("{dir}/{kind}-{:016x}.png", source.id), grey(&pixels, 256)).unwrap();
                            if side > 256
                                && let Some(sharper) = source.pixels.sharper(side)
                            {
                                std::fs::write(
                                    format!("{dir}/{kind}-{:016x}-big.png", source.id),
                                    grey(&sharper, side),
                                )
                                .unwrap();
                            }
                        }
                        let (mode, scale, tile, file_scale) = if kind == "grain" {
                            (format!("{:?}", b.grain.mode), b.grain.scale, b.grain_tile(), b.grain.file_scale())
                        } else {
                            (String::new(), 0.0, 0.0, 0.0)
                        };
                        rows += &format!(
                            "{}\t{part}\t{kind}\t{:016x}\t{:016x}\t{}\t{mode}\t{scale}\t{tile}\t{file_scale}\t{side}\t{}\n",
                            b.name,
                            source.id,
                            source.stand_in_for.unwrap_or(0),
                            index.map_or(-1, i64::from),
                            stand_in.is_some_and(|s| s.inverted),
                        );
                    }
                }
            }
        }
        std::fs::write(format!("{dir}/stand_ins.tsv"), rows).unwrap();
    }
}
