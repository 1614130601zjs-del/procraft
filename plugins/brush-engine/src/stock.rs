//! Our stand-ins for the stock shapes and grains a brush file names without carrying them: the
//! same choices and drawings as ProCraft's own (its `stand_ins.rs`, and the name tables of its
//! `brush_files.rs`), drawn from ProCraft's engine's shapes, grains and the stock images'
//! measurements. ProCraft draws some of them from pictures of its own it comes with, which a plugin
//! doesn't carry: a brush naming one of those is drawn here with the stand-in ProCraft draws when it
//! hasn't that picture.
//!
//! Kept as ProCraft's code is, line for line, so that the two choose alike: change both together.

use procraft_engine::brush::Source;
use procraft_engine::brushfile::{Pick, StandIn};
use procraft_engine::textures::{self, TEXTURE_SIZE, grain, shape};

/// A preview (PNG) as RGBA (its alpha all [`preview_look`] reads), with its width and height.
fn thumbnail_pixels(png: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let rgba = crate::utilities::decode_image(png)?;
    Some((rgba.width, rgba.height, rgba.pixels))
}

// ---- ProCraft's brush_files.rs: the stand-in a stock image's name chooses ----

/// Our stand-in for the stock shape a brush file names `name`, chosen by what its name says: a tip
/// printed in dots (where it was measured) as ours dotted on the same lattice.
pub(crate) fn shape_stand_in(name: &str, inverted: bool) -> StandIn {
    let key = textures::stock_key(name);
    let measured = textures::stock_shape_rows_of(key, inverted).is_some()
        && textures::stock_shape_cols_of(key, inverted).is_some()
        && textures::stock_shape_tones_of(key, inverted).is_some();
    let pick = match halftone_lattice(name) {
        Some(lattice) if measured => Pick::Halftone(lattice),
        _ => stock_stand_in(name),
    };
    StandIn { pick, key, inverted }
}

/// The lattice a stock tip printed in dots has its dots on, as [`textures::halftone_shape`] takes it
/// (each set of rows as its cycles across and down the image), as measured; none for any other.
fn halftone_lattice(name: &str) -> Option<[(f32, f32); 2]> {
    let n = name.to_lowercase();
    // its dots about 47 to the side, on rows turned 17 degrees and their crossing ones 109
    n.contains("phoenix_secondary_shape").then_some([(-45.30, -13.85), (14.75, -42.60)])
}

/// Our stand-in for the stock shape `name`: our nearest shape, or the round tip at a hardness, or
/// a small soft dot, or (blank) the whole square.
fn stock_stand_in(name: &str) -> Pick {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| names(&n, w));
    // the round tip's words as whole words of the name ("shard" is no hard tip, nor "penguin" a pen;
    // a pen's glow is soft)
    let words: Vec<&str> = n.split(|c: char| !c.is_alphanumeric()).collect();
    let says = |these: &[&str]| these.iter().any(|w| words.contains(w));
    if has(&["blank"]) {
        Pick::Blank
    } else if has(&["dots"]) {
        // dots scattered over the stamp, whatever outline they fill
        Pick::Ours(Some(stock_shape(&n)))
    } else if has(&["oval"]) {
        // a flat oval, not the round tip (as wide as its tones say, where they were measured)
        Pick::Ours(Some(shape::SLIM_OVAL))
    } else if says(&["point"]) {
        // a small soft dot in the middle of the square, not a square of grain
        Pick::Point
    } else if has(&["medium-hard", "medium hard", "mediumhard"]) {
        Pick::Round(0.75)
    } else if says(&["hard", "pen", "solid", "round"]) && !has(&["soft", "ink", "rect", "glow"]) {
        Pick::Round(0.95)
    } else if has(&["medium"]) {
        Pick::Round(0.5)
    } else if has(&["ultra-soft", "ultra soft", "ultrasoft"]) {
        Pick::Ours(Some(shape::ULTRA_SOFT_ROUND))
    } else if has(&["soft", "air", "blur", "glow"]) {
        Pick::Ours(Some(shape::SOFT_ROUND))
    } else {
        Pick::Ours(Some(stock_shape(&n)))
    }
}

/// Whether the name `n` (lower case) says `word`: a word as the start of one of the name's words, or
/// (five letters or more) as the end of one, so that "blotch" says blot and "wildgrass" grass but
/// "fairy" doesn't say air nor "minke" ink; a phrase anywhere in it.
fn names(n: &str, word: &str) -> bool {
    if !word.chars().all(|c| c.is_ascii_alphabetic()) {
        return n.contains(word);
    }
    n.split(|c: char| !c.is_alphanumeric()).any(|t| t.starts_with(word) || (word.len() >= 5 && t.ends_with(word)))
}

/// Our shape nearest a stock shape's name.
fn stock_shape(n: &str) -> u32 {
    // a tip named for a brush of its own ("Name_Shape", "Name_Secondary_Shape": a bird, a plant, a
    // place) says nothing of what it is: the grainy square, taking its measured outline
    let base = n.rsplit('/').next().unwrap_or(n);
    let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
    if stem.ends_with("_shape") && stem.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
        return shape::STOCK_GRAINY_SQUARE;
    }
    let table: &[(&[&str], u32)] = &[
        // drawn things of their own
        (&["scribble"], shape::SCRIBBLE),
        // pictures drawn to as they are: splashes of water, a fine line across, hairs
        (&["water-flicks"], shape::FLICKS),
        (&["preset-spike"], shape::SPINDLE),
        (&["artery-stubble"], shape::STUBBLE),
        (&["lightning", "bolt"], shape::BOLT),
        // a daisy's long narrow petals; any other flower's rounder ones
        (&["artery-flower"], shape::DAISY),
        (&["flower", "petal", "blossom"], shape::FLOWER),
        (&["diamond", "crystal"], shape::DIAMOND),
        (&["reticle"], shape::RING),
        (&["spike"], shape::STOCK_LINE),
        (&["tendril", "tentacle"], shape::STOCK_HOOK),
        (&["pebble", "rocks", "limestone"], shape::STONE),
        (&["square-dots", "square dots", "squaredots"], shape::STOCK_SQUARE_DOTS),
        (&["dots"], shape::STOCK_DOTS),
        (&["brick"], shape::BLOCK),
        (&["spray", "mist", "aero", "speckle"], shape::SPRAY),
        // a blob with paint running down from it
        (&["drip"], shape::DRIP),
        (&["splat", "flick", "spatter"], shape::SPLATTER),
        (&["bristle", "fan", "hair", "fur"], shape::BRISTLES),
        // a flat brush's whole stroke, its bristles' streaks in it
        (&["flat-brush", "flat brush", "flatbrush"], shape::STOCK_FLAT_STROKE),
        (&["flat", "chisel", "square brush"], shape::FLAT),
        (&["dry", "streak", "scrape"], shape::DRY),
        (&["chalk", "pastel", "crayon", "charcoal", "conte", "graphite", "pencil"], shape::STOCK_PASTEL),
        (&["stamp", "dash", "impress"], shape::STOCK_DAB),
        (&["dab", "paint", "acrylic", "oil", "gouache", "chunk", "rough"], shape::STOCK_CHUNK),
        // a dried drop, its edge darker; a thick smear; a dab full of holes
        (&["bleed"], shape::STOCK_BLEED),
        (&["mess"], shape::STOCK_MESS),
        (&["sponge"], shape::SPONGE),
        (&["blot", "blob", "water", "wash", "stain", "ink"], shape::STOCK_BLOT),
        (&["leaf", "foliage", "tree"], shape::LEAF),
        (&["grass", "reed"], shape::GRASS),
        (&["cloud", "fog", "smoke"], shape::CLOUD),
        // one curved calligraphic stroke
        (&["wind", "hook"], shape::STOCK_HOOK),
        (&["wisp"], shape::WISP),
        (&["star", "sparkle", "glint", "flare", "twinkle"], shape::SPARKLE),
        (&["ring", "bokeh", "circle", "bubble"], shape::RING),
        (&["square", "pixel", "block", "box", "rect"], shape::SQUARE),
        (&["hatch", "line", "stripe"], shape::HATCH),
        (&["noise", "grain", "grit", "sand", "texture"], shape::STOCK_GRAINY_DISC),
    ];
    // one we have no word for: grain filling the square, taking its outline from how its ink lies
    table.iter().find(|(words, _)| words.iter().any(|w| names(n, w))).map_or(shape::STOCK_GRAINY_SQUARE, |(_, s)| *s)
}

/// What a brush's own preview (PNG) says of a stock grain we don't have.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PreviewLook {
    /// The stroke drawn faintly: its pixels on average under [`FAINT_PREVIEW`] of the way to
    /// full, as a stroke worn through by a dark grain is.
    Faint,
    /// The stroke's middle even, its pixels on average within [`EVEN_PREVIEW`] of its fullest
    /// (the preview not wholly opaque): the grain about white.
    Even,
    Plain,
}

fn preview_look(png: &[u8]) -> Option<PreviewLook> {
    let (w, h, rgba) = thumbnail_pixels(png)?;
    let (w, h) = (w as usize, h as usize);
    let (pixels, _) = rgba.as_chunks::<4>();
    let alpha: Vec<f32> = pixels.iter().map(|&[_, _, _, a]| f32::from(a) / 255.0).collect();
    let inked: Vec<f32> = alpha.iter().copied().filter(|&a| a > 13.0 / 255.0).collect();
    if inked.len() < 100 {
        return None;
    }
    let mean = inked.iter().sum::<f32>() / inked.len() as f32;
    if mean < FAINT_PREVIEW {
        return Some(PreviewLook::Faint);
    }
    if mean >= OPAQUE_PREVIEW {
        return Some(PreviewLook::Plain);
    }
    // the stroke's middle: pixels with ink at every pixel up to 3 steps away
    let inked_at = |x: isize, y: isize| {
        x >= 0
            && y >= 0
            && (x as usize) < w
            && (y as usize) < h
            && alpha.get(y as usize * w + x as usize).is_some_and(|&a| a > 0.05)
    };
    let mut middle = Vec::new();
    for y in 0..h as isize {
        for x in 0..w as isize {
            let all = (-3..=3isize).all(|dy| {
                let reach = 3 - dy.abs();
                (-reach..=reach).all(|dx| inked_at(x + dx, y + dy))
            });
            if all && let Some(&a) = alpha.get(y as usize * w + x as usize) {
                middle.push(a);
            }
        }
    }
    if middle.len() < 200 {
        return Some(PreviewLook::Plain);
    }
    middle.sort_by(f32::total_cmp);
    let fullest = middle.get(middle.len() * 95 / 100).copied().unwrap_or(1.0).max(1e-3);
    let even = middle.iter().sum::<f32>() / middle.len() as f32 / fullest >= EVEN_PREVIEW;
    Some(if even { PreviewLook::Even } else { PreviewLook::Plain })
}

/// The share of full under which a preview's stroke is faint (see [`preview_look`]): measured,
/// a brush on a dark speckled grain draws its preview at 0.26 on average, those on lighter grains
/// at 0.40 and up (soft brushes with no grain at all at 0.65).
const FAINT_PREVIEW: f32 = 0.35;

/// How even a preview's middle is, its mean over its 95th percentile, at and above which the
/// grain is taken as about white: the stock brushes' previews this even are mostly on grains of
/// 0.84-0.91 (ink and cloud textures), those less even on 0.06-0.84.
const EVEN_PREVIEW: f32 = 0.95;

/// The share of full at and above which a preview is wholly opaque (drawn as a flat stamp), which
/// says nothing of its grain.
const OPAQUE_PREVIEW: f32 = 0.99;

/// Our stand-in for the stock grain a brush file names `name`, chosen by what its name says (the
/// blank grain for a blank one); one whose name says nothing we know by the brush's own preview
/// (`preview`, a PNG): a dark speckle if it draws faintly, the blank grain if its middle draws
/// evenly, else a light mottle.
pub(crate) fn grain_stand_in(name: &str, inverted: bool, preview: Option<&[u8]>) -> StandIn {
    let n = name.to_lowercase();
    let unknown = || match preview.and_then(preview_look) {
        Some(PreviewLook::Faint) => Pick::Ours(Some(grain::SPECKLED)),
        // about white
        Some(PreviewLook::Even) => Pick::Blank,
        _ => Pick::Ours(Some(grain::MOTTLED)),
    };
    let pick =
        if n.contains("blank") { Pick::Blank } else { named_grain(&n).map_or_else(unknown, |g| Pick::Ours(Some(g))) };
    StandIn { pick, key: textures::stock_key(name), inverted }
}

/// The source a file's metalness or roughness is painted through: its image, or our nearest grain
/// to a stock image it names, or none (the amount all over) for one it can't show or names in
/// words we don't know.

/// Our grain nearest to a stock image named `n` (lower case), if its name says what it is.
fn named_grain(n: &str) -> Option<u32> {
    let table: &[(&[&str], u32)] = &[
        // patterns named for the brushes that draw them (one of them has "stone" in its name):
        // ours drawn to the same proportions
        (&["homestead_grain"], grain::GRAPH_PAPER),
        (&["ironstone_grain"], grain::DOT_GRID),
        (&["snow_daisy_grain"], grain::DOTTED_STAR),
        (&["brush-preset-diagonal"], grain::DIAGONAL_STRIPES),
        (&["tessellated"], grain::LABYRINTH),
        (&["brush-preset-grid"], grain::FINE_GRID),
        (&["dof-dots-light"], grain::SOFT_DOTS),
        (&["recycled"], grain::RECYCLED),
        (&["brush-preset-cubes"], grain::CUBES),
        (&["brush-preset-floral"], grain::SCROLLS),
        (&["leopard"], grain::SPOTS),
        // a round tip read as a grain: a disc a tile
        (&["brush-preset-hard"], grain::DISC),
        // a canvas painted over with oil, its weave hidden: smooth streaks and blotches, stood in
        // as the noise of the stock image's own octaves
        (&["oil-canvas"], grain::WASH),
        // a canvas painted on: rough, its weave showing through patches of paint
        (&["canvas"], grain::ROUGH_CANVAS),
        (&["weave", "burlap", "cloth", "fabric"], grain::WEAVE),
        (&["linen"], grain::LINEN),
        (&["denim", "twill"], grain::TWILL),
        (&["wood"], grain::WOOD),
        // a wall's rough, pitted face (no joints between bricks, which would cut a stroke into
        // pieces along them)
        (&["concrete", "stone", "rock", "wall", "asphalt", "brick"], grain::CONCRETE),
        (&["halftone", "dot"], grain::HALFTONE),
        (&["hatch"], grain::HATCHING),
        (&["crumple", "crease", "fold"], grain::CRUMPLED),
        (&["stipple"], grain::STIPPLE),
        // water lit from above: light refracted into a web of bright lines on the dark
        (&["refract", "caustic"], grain::CAUSTICS),
        // a sea's face: long bright ripples running across, as our wood's rings do (not its foam)
        (&["artery-ocean", "ripple"], grain::WOOD),
        (&["wash", "water", "wet"], grain::WASH),
        // ink dried in patches, most of it bare
        (&["dry"], grain::DRY_PATCHES),
        // light, flecked with fine spray
        (&["spray"], grain::SPRAYED),
        (&["marble"], grain::MARBLE),
        (&["cell", "organic"], grain::CELLS),
        (&["scale"], grain::SCALES),
        (&["hex", "honeycomb"], grain::HEXAGONS),
        (&["leather", "skin"], grain::LEATHER),
        // bark chips heaped every way, of every size (not a trunk's furrows): stood in as the
        // noise of the stock image's own octaves
        (&["brush-preset-bark"], grain::WASH),
        (&["bark"], grain::BARK),
        (&["rust"], grain::RUST),
        (&["scratch"], grain::SCRATCHES),
        // a sheet of paper: a worn, light one, or crumpled
        (&["dirty-paper", "dirty paper", "worn-paper", "worn paper"], grain::WORN),
        // cardboard as it is pressed in (turned over, its ridges dark): as fine and as dark as
        // the sheet
        (&["paper", "cardboard"], grain::SHEET),
        (&["grunge", "dirt", "dust", "dirty"], grain::GRUNGE),
        (&["fibre", "fiber", "hair", "straw"], grain::FIBRE),
        (&["sand", "grit"], grain::SAND),
        (&["noise", "static"], grain::FINE_NOISE),
        (&["charcoal", "willow", "chalk", "pastel", "rough", "coarse", "corse"], grain::CHARCOAL),
    ];
    table.iter().find(|(words, _)| words.iter().any(|w| n.contains(w))).map(|(_, g)| *g)
}
// ---- ProCraft's stand_ins.rs: how each stand-in is drawn ----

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
