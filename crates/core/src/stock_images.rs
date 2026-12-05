//! The recreated pictures bundled for stock shapes, grains and materials.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Cursor;
use std::sync::{LazyLock, OnceLock};

use procraft_engine::brush::{Pixels, Source, StockImage};
use procraft_engine::brushfile::Texture;
use procraft_engine::textures::{SHARPEST, TEXTURE_SIZE, stock_key};

use crate::brush_files::{decode_picture, gray_square};

// The three pictures under assets/stock have the level or edge corrections.
const IMAGES: &[(&str, &[u8])] = &[
    ("acrylic-dab-2.png", include_bytes!("../../../assets/stock-sources/Acrylic-Dab-2.png")),
    ("acrylic-dab-3.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Dab-3.jpg")),
    ("acrylic-dab-4.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Dab-4.jpg")),
    ("acrylic-dab-5.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Dab-5.jpg")),
    ("acrylic-dab-6.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Dab-6.jpg")),
    ("acrylic-dab-7.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Dab-7.jpg")),
    ("acrylic-dab-rough-2.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Dab-Rough-2.jpg")),
    ("acrylic-dab-rough.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Dab-Rough.jpg")),
    ("acrylic-dab.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Dab.jpg")),
    ("acrylic-grit.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Grit.jpg")),
    ("acrylic-impress.png", include_bytes!("../../../assets/stock-sources/Acrylic-Impress.png")),
    ("acrylic-mix.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Mix.jpg")),
    ("acrylic-square.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Square.jpg")),
    ("acrylic-stamp-2.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Stamp-2.jpg")),
    ("acrylic-stamp-3.png", include_bytes!("../../../assets/stock-sources/Acrylic-Stamp-3.png")),
    ("acrylic-stamp-4.png", include_bytes!("../../../assets/stock-sources/Acrylic-Stamp-4.png")),
    ("acrylic-stamp-5.png", include_bytes!("../../../assets/stock-sources/Acrylic-Stamp-5.png")),
    ("acrylic-stamp-6.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Stamp-6.jpg")),
    ("acrylic-stamp.png", include_bytes!("../../../assets/stock-sources/Acrylic-Stamp.png")),
    ("acrylic-undercoat.jpg", include_bytes!("../../../assets/stock-sources/Acrylic-Undercoat.jpg")),
    ("bacteria.png", include_bytes!("../../../assets/stock-sources/Bacteria.png")),
    ("blank.png", include_bytes!("../../../assets/stock-sources/Blank.png")),
    ("brush-artery-70s-fever.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-70s-Fever.jpg")),
    ("brush-artery-aggate.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Aggate.jpg")),
    ("brush-artery-army.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Army.jpg")),
    ("brush-artery-badspray.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Badspray.jpg")),
    ("brush-artery-bark.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Bark.jpg")),
    ("brush-artery-blinds-glow.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Blinds-Glow.jpg")),
    ("brush-artery-blotch-1.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Blotch-1.jpg")),
    ("brush-artery-blotch-2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Blotch-2.jpg")),
    ("brush-artery-bokeh.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Bokeh.png")),
    ("brush-artery-brush-glow.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Brush-Glow.jpg")),
    ("brush-artery-burst.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Burst.jpg")),
    ("brush-artery-cage.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Cage.jpg")),
    ("brush-artery-canvas-1.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Canvas-1.jpg")),
    ("brush-artery-charcoal-6b.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-6B.jpg")),
    (
        "brush-artery-charcoal-block.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Block.jpg"),
    ),
    (
        "brush-artery-charcoal-burnt.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Burnt.jpg"),
    ),
    (
        "brush-artery-charcoal-corse.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Corse.jpg"),
    ),
    (
        "brush-artery-charcoal-macro.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Macro.jpg"),
    ),
    (
        "brush-artery-charcoal-rough.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Rough.jpg"),
    ),
    (
        "brush-artery-charcoal-shards.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Shards.jpg"),
    ),
    ("brush-artery-charcoal-soft.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Soft.jpg")),
    ("brush-artery-charcoal-vine.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Vine.jpg")),
    (
        "brush-artery-charcoal-whisp.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Charcoal-Whisp.jpg"),
    ),
    ("brush-artery-clay.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Clay.jpg")),
    ("brush-artery-cloud-shape.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Cloud-Shape.jpg")),
    ("brush-artery-clouds-2.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Clouds-2.png")),
    ("brush-artery-clouds.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Clouds.jpg")),
    ("brush-artery-concreate.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Concreate.jpg")),
    ("brush-artery-corrugated.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Corrugated.jpg")),
    ("brush-artery-crusty.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Crusty.jpg")),
    ("brush-artery-crystal-shape.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Crystal-Shape.jpg")),
    (
        "brush-artery-directional-rain.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Directional-Rain.jpg"),
    ),
    ("brush-artery-disco-ball.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Disco-Ball.png")),
    ("brush-artery-drip-2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Drip-2.jpg")),
    ("brush-artery-drip.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Drip.jpg")),
    ("brush-artery-fat.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Fat.jpg")),
    ("brush-artery-fine-hair.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Fine-Hair.jpg")),
    ("brush-artery-fine-spray.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Fine-Spray.jpg")),
    ("brush-artery-flakes.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Flakes.png")),
    ("brush-artery-flare.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Flare.jpg")),
    ("brush-artery-flicks.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Flicks.jpg")),
    ("brush-artery-flower.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Flower.jpg")),
    ("brush-artery-flowing.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Flowing.jpg")),
    ("brush-artery-gloop.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Gloop.jpg")),
    ("brush-artery-graphite.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Graphite.jpg")),
    ("brush-artery-hessian.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Hessian.png")),
    ("brush-artery-lattice.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Lattice.jpg")),
    ("brush-artery-leather.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Leather.jpg")),
    ("brush-artery-lightning.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Lightning.jpg")),
    ("brush-artery-lightpeaks.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Lightpeaks.jpg")),
    ("brush-artery-macro-paper.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Macro-Paper.jpg")),
    ("brush-artery-mess.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Mess.png")),
    ("brush-artery-neblua.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Neblua.jpg")),
    ("brush-artery-noise.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Noise.jpg")),
    ("brush-artery-ocean.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Ocean.jpg")),
    ("brush-artery-orange-peal.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Orange-Peal.jpg")),
    ("brush-artery-orbs.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Orbs.png")),
    ("brush-artery-pen-glow.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Pen-Glow.jpg")),
    ("brush-artery-recycled.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Recycled.jpg")),
    ("brush-artery-reed.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Reed.jpg")),
    ("brush-artery-refract.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Refract.png")),
    ("brush-artery-rust-1.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Rust-1.jpg")),
    ("brush-artery-rust-2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Rust-2.jpg")),
    ("brush-artery-rust-3.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Rust-3.jpg")),
    ("brush-artery-short-hair.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Short-Hair.jpg")),
    ("brush-artery-sparks.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Sparks.jpg")),
    ("brush-artery-splash-1.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Splash-1.jpg")),
    ("brush-artery-splash-2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Splash-2.jpg")),
    ("brush-artery-splatters.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Splatters.png")),
    ("brush-artery-spray1.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Spray1.jpg")),
    ("brush-artery-spray2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Spray2.jpg")),
    ("brush-artery-spray3.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Spray3.jpg")),
    ("brush-artery-sprial.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Sprial.jpg")),
    ("brush-artery-star.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Star.jpg")),
    ("brush-artery-stone-wall.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Stone-Wall.jpg")),
    ("brush-artery-stubble.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Stubble.jpg")),
    ("brush-artery-tendril.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Tendril.jpg")),
    ("brush-artery-tentacle.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Tentacle.jpg")),
    ("brush-artery-textured-ink.png", include_bytes!("../../../assets/stock-sources/Brush-Artery-Textured-Ink.png")),
    ("brush-artery-tire.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Tire.jpg")),
    ("brush-artery-torn.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Torn.jpg")),
    ("brush-artery-ultra-soft.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Ultra-Soft.jpg")),
    ("brush-artery-water-bleed.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Water-Bleed.jpg")),
    (
        "brush-artery-water-blotch-1.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Water-Blotch-1.jpg"),
    ),
    (
        "brush-artery-water-blotch-2.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Artery-Water-Blotch-2.jpg"),
    ),
    ("brush-artery-water-flicks.jpg", include_bytes!("../../../assets/stock/Brush-Artery-Water-Flicks.jpg")),
    ("brush-artery-wet-paper.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Wet-Paper.jpg")),
    ("brush-artery-willow-grain.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Willow-Grain.jpg")),
    ("brush-artery-willow.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Willow.jpg")),
    ("brush-artery-worn-dots.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Worn-Dots.jpg")),
    ("brush-artery-zombie.jpg", include_bytes!("../../../assets/stock-sources/Brush-Artery-Zombie.jpg")),
    ("brush-calligraphy-1.png", include_bytes!("../../../assets/stock-sources/Brush-Calligraphy-1.png")),
    ("brush-calligraphy-2.png", include_bytes!("../../../assets/stock-sources/Brush-Calligraphy-2.png")),
    ("brush-pocket-brick.png", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Brick.png")),
    ("brush-pocket-hard-ink.png", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Hard-Ink.png")),
    ("brush-pocket-intense-water.jpg", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Intense-Water.jpg")),
    ("brush-pocket-munched-paper.png", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Munched-Paper.png")),
    ("brush-pocket-oval.jpg", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Oval.jpg")),
    ("brush-pocket-paint-mess.png", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Paint-Mess.png")),
    (
        "brush-pocket-recycled-paper.png",
        include_bytes!("../../../assets/stock-sources/Brush-Pocket-Recycled-Paper.png"),
    ),
    ("brush-pocket-scribble.jpg", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Scribble.jpg")),
    ("brush-pocket-soft-wax.jpg", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Soft-Wax.jpg")),
    ("brush-pocket-spraypaint.png", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Spraypaint.png")),
    ("brush-pocket-thai-ink1.jpg", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Thai-Ink1.jpg")),
    ("brush-pocket-thai-ink2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Thai-Ink2.jpg")),
    ("brush-pocket-water-bleed.png", include_bytes!("../../../assets/stock-sources/Brush-Pocket-Water-Bleed.png")),
    ("brush-preset-bark.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Bark.png")),
    ("brush-preset-blank.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Blank.png")),
    ("brush-preset-bleed.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Bleed.jpg")),
    ("brush-preset-blotch.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Blotch.jpg")),
    ("brush-preset-bonobo.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Bonobo.png")),
    ("brush-preset-brick.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Brick.jpg")),
    ("brush-preset-canvas.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Canvas.jpg")),
    ("brush-preset-cardboard.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Cardboard.jpg")),
    ("brush-preset-chinese-ink.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Chinese-Ink.jpg")),
    ("brush-preset-crayon.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Crayon.jpg")),
    ("brush-preset-cube.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Cube.jpg")),
    ("brush-preset-cubes.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Cubes.png")),
    ("brush-preset-diagonal.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Diagonal.png")),
    ("brush-preset-dirty-paper.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Dirty-Paper.jpg")),
    ("brush-preset-flat-brush.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Flat-Brush.jpg")),
    ("brush-preset-flat-brush2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Flat-Brush2.jpg")),
    ("brush-preset-flat-ink.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Flat-Ink.jpg")),
    ("brush-preset-flat-marker.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Flat-Marker.jpg")),
    ("brush-preset-floral.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Floral.png")),
    ("brush-preset-grid.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Grid.png")),
    ("brush-preset-grunge.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Grunge.jpg")),
    ("brush-preset-halftone.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Halftone.png")),
    ("brush-preset-hard.png", include_bytes!("../../../assets/stock/Brush-Preset-Hard.png")),
    ("brush-preset-hex.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Hex.png")),
    ("brush-preset-hexagon.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Hexagon.png")),
    ("brush-preset-ink-dry.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Ink-Dry.png")),
    ("brush-preset-ink-mess.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Ink-Mess.jpg")),
    ("brush-preset-ink-sponge.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Ink-Sponge.png")),
    ("brush-preset-ink-sponge2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Ink-Sponge2.jpg")),
    ("brush-preset-ink.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Ink.jpg")),
    ("brush-preset-ink2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Ink2.jpg")),
    ("brush-preset-leaves.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Leaves.jpg")),
    ("brush-preset-medium-hard.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Medium-Hard.png")),
    ("brush-preset-medium.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Medium.png")),
    ("brush-preset-membrane.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Membrane.jpg")),
    ("brush-preset-mess.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Mess.jpg")),
    ("brush-preset-murray.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Murray.jpg")),
    ("brush-preset-oil-pastel.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Oil-Pastel.jpg")),
    ("brush-preset-oval.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Oval.png")),
    ("brush-preset-paint-dab-1.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Paint-Dab-1.jpg")),
    ("brush-preset-paint-dab-2.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Paint-Dab-2.jpg")),
    ("brush-preset-paper-macro.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Paper-Macro.png")),
    ("brush-preset-paper-mush.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Paper-Mush.jpg")),
    ("brush-preset-pastel-paper.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Pastel-Paper.jpg")),
    ("brush-preset-reticles.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Reticles.jpg")),
    ("brush-preset-roll-1.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Roll-1.jpg")),
    ("brush-preset-scribble.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Scribble.jpg")),
    ("brush-preset-shade.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Shade.jpg")),
    ("brush-preset-sketch-paper.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Sketch-Paper.jpg")),
    ("brush-preset-slim-oval.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Slim-Oval.png")),
    ("brush-preset-soft.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Soft.png")),
    ("brush-preset-spike.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Spike.png")),
    ("brush-preset-splash.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Splash.png")),
    ("brush-preset-square-dots.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Square-Dots.jpg")),
    (
        "brush-preset-stained-paper-1.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Preset-Stained-Paper-1.jpg"),
    ),
    (
        "brush-preset-stained-paper-2.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Preset-Stained-Paper-2.jpg"),
    ),
    ("brush-preset-streaky.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Streaky.jpg")),
    (
        "brush-preset-synthetic-round.jpg",
        include_bytes!("../../../assets/stock-sources/Brush-Preset-Synthetic-Round.jpg"),
    ),
    ("brush-preset-triangulum.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Triangulum.png")),
    ("brush-preset-ultra-soft.jpg", include_bytes!("../../../assets/stock-sources/Brush-Preset-Ultra-Soft.jpg")),
    ("brush-preset-waveform.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Waveform.png")),
    ("brush-preset-wood.png", include_bytes!("../../../assets/stock-sources/Brush-Preset-Wood.png")),
    ("brush-refined-round-dots.png", include_bytes!("../../../assets/stock-sources/Brush-Refined-Round-Dots.png")),
    ("brush-small-point.png", include_bytes!("../../../assets/stock-sources/Brush-Small-Point.png")),
    ("cicero-tree.jpg", include_bytes!("../../../assets/stock-sources/Cicero-Tree.jpg")),
    ("cliff-face.jpg", include_bytes!("../../../assets/stock-sources/Cliff-Face.jpg")),
    ("cotton-paper.jpg", include_bytes!("../../../assets/stock-sources/Cotton-Paper.jpg")),
    ("crackle.png", include_bytes!("../../../assets/stock-sources/Crackle.png")),
    ("crunchy-paper.jpg", include_bytes!("../../../assets/stock-sources/Crunchy-Paper.jpg")),
    ("distressed-canvas-2.jpg", include_bytes!("../../../assets/stock-sources/Distressed-Canvas-2.jpg")),
    ("distressed-canvas-3.jpg", include_bytes!("../../../assets/stock-sources/Distressed-Canvas-3.jpg")),
    ("distressed-canvas.jpg", include_bytes!("../../../assets/stock-sources/Distressed-Canvas.jpg")),
    ("distressed-stamp.jpg", include_bytes!("../../../assets/stock-sources/Distressed-Stamp.jpg")),
    ("dof-dots-light.png", include_bytes!("../../../assets/stock-sources/DOF-Dots-Light.png")),
    ("dof-dots.jpg", include_bytes!("../../../assets/stock-sources/DOF-Dots.jpg")),
    ("dry-acrylic-wash.png", include_bytes!("../../../assets/stock-sources/Dry-Acrylic-Wash.png")),
    ("european-paper-coarse.jpg", include_bytes!("../../../assets/stock-sources/European-Paper-Coarse.jpg")),
    ("european-paper.jpg", include_bytes!("../../../assets/stock-sources/European-Paper.jpg")),
    ("fine-thread.jpg", include_bytes!("../../../assets/stock-sources/Fine-Thread.jpg")),
    ("garden-bark.jpg", include_bytes!("../../../assets/stock-sources/Garden-Bark.jpg")),
    ("garden-bush.jpg", include_bytes!("../../../assets/stock-sources/Garden-Bush.jpg")),
    ("garden-grass.png", include_bytes!("../../../assets/stock-sources/Garden-Grass.png")),
    ("garden-gum.png", include_bytes!("../../../assets/stock-sources/Garden-Gum.png")),
    ("garden-leaf.png", include_bytes!("../../../assets/stock-sources/Garden-Leaf.png")),
    ("garden-pond.jpg", include_bytes!("../../../assets/stock-sources/Garden-Pond.jpg")),
    ("garden-rocks.jpg", include_bytes!("../../../assets/stock-sources/Garden-Rocks.jpg")),
    ("gl-earth-grain.png", include_bytes!("../../../assets/stock-sources/GL-Earth-Grain.png")),
    ("gl-earth-shape.png", include_bytes!("../../../assets/stock-sources/GL-Earth-Shape.png")),
    ("gl-limestone-grain.png", include_bytes!("../../../assets/stock-sources/GL-Limestone-Grain.png")),
    ("gl-limestone-shape.png", include_bytes!("../../../assets/stock-sources/GL-Limestone-Shape.png")),
    ("gl-marble-grain.png", include_bytes!("../../../assets/stock-sources/GL-Marble-Grain.png")),
    ("gl-marble-shape.png", include_bytes!("../../../assets/stock-sources/GL-Marble-Shape.png")),
    ("gl-palm-grain.png", include_bytes!("../../../assets/stock-sources/GL-Palm-Grain.png")),
    ("gl-palm-shape.png", include_bytes!("../../../assets/stock-sources/GL-Palm-Shape.png")),
    ("gl-sable-grain.png", include_bytes!("../../../assets/stock-sources/GL-Sable-Grain.png")),
    ("gl-sable-shape.png", include_bytes!("../../../assets/stock-sources/GL-Sable-Shape.png")),
    ("gl-sediment-grain.png", include_bytes!("../../../assets/stock-sources/GL-Sediment-Grain.png")),
    ("gl-sediment-shape.png", include_bytes!("../../../assets/stock-sources/GL-Sediment-Shape.png")),
    ("gl-summer-grain.png", include_bytes!("../../../assets/stock-sources/GL-Summer-Grain.png")),
    ("gl-summer-shape.png", include_bytes!("../../../assets/stock-sources/GL-Summer-Shape.png")),
    ("gl-volcanic-grain.png", include_bytes!("../../../assets/stock-sources/GL-Volcanic-Grain.png")),
    ("gl-volcanic-shape.png", include_bytes!("../../../assets/stock-sources/GL-Volcanic-Shape.png")),
    ("glitch-2.jpg", include_bytes!("../../../assets/stock-sources/Glitch-2.jpg")),
    ("glitch.png", include_bytes!("../../../assets/stock-sources/Glitch.png")),
    ("gouache-drop-2.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Drop-2.jpg")),
    ("gouache-drop-3.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Drop-3.jpg")),
    ("gouache-drop.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Drop.jpg")),
    ("gouache-splash.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Splash.jpg")),
    ("gouache-splatter-2.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Splatter-2.jpg")),
    ("gouache-splatter-3.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Splatter-3.jpg")),
    ("gouache-splatter-4.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Splatter-4.jpg")),
    ("gouache-splatter.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Splatter.jpg")),
    ("gouache-streak.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Streak.jpg")),
    ("gouache-wash-2.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Wash-2.jpg")),
    ("gouache-wash.jpg", include_bytes!("../../../assets/stock-sources/Gouache-Wash.jpg")),
    ("haggard-oval.png", include_bytes!("../../../assets/stock-sources/Haggard-Oval.png")),
    ("infrared-oil.jpg", include_bytes!("../../../assets/stock-sources/Infrared-Oil.jpg")),
    ("kingston-beach-2.jpg", include_bytes!("../../../assets/stock-sources/Kingston-Beach-2.jpg")),
    ("kingston-beach.jpg", include_bytes!("../../../assets/stock-sources/Kingston-Beach.jpg")),
    ("leopard-print.png", include_bytes!("../../../assets/stock-sources/Leopard-Print.png")),
    ("light-pastel-board.jpg", include_bytes!("../../../assets/stock-sources/Light-Pastel-Board.jpg")),
    ("liquid-lines.png", include_bytes!("../../../assets/stock-sources/Liquid-Lines.png")),
    ("macro-rock.jpg", include_bytes!("../../../assets/stock-sources/Macro-Rock.jpg")),
    ("memories.png", include_bytes!("../../../assets/stock-sources/Memories.png")),
    ("ocean-foam.jpg", include_bytes!("../../../assets/stock-sources/Ocean-Foam.jpg")),
    ("oil-board.jpg", include_bytes!("../../../assets/stock-sources/Oil-Board.jpg")),
    ("oil-canvas.jpg", include_bytes!("../../../assets/stock-sources/Oil-Canvas.jpg")),
    ("oil-dab.png", include_bytes!("../../../assets/stock-sources/Oil-Dab.png")),
    ("oil-dash-2.png", include_bytes!("../../../assets/stock-sources/Oil-Dash-2.png")),
    ("oil-dash-3.png", include_bytes!("../../../assets/stock-sources/Oil-Dash-3.png")),
    ("oil-dash.png", include_bytes!("../../../assets/stock-sources/Oil-Dash.png")),
    ("old-leather-2.jpg", include_bytes!("../../../assets/stock-sources/Old-Leather-2.jpg")),
    ("old-leather.jpg", include_bytes!("../../../assets/stock-sources/Old-Leather.jpg")),
    ("osb.jpg", include_bytes!("../../../assets/stock/OSB.jpg")),
    ("pastel-board-coarse.jpg", include_bytes!("../../../assets/stock-sources/Pastel-Board-Coarse.jpg")),
    ("pastel-board-fine.jpg", include_bytes!("../../../assets/stock-sources/Pastel-Board-Fine.jpg")),
    ("pastel-board-wash.jpg", include_bytes!("../../../assets/stock-sources/Pastel-Board-Wash.jpg")),
    ("pastel-board.jpg", include_bytes!("../../../assets/stock-sources/Pastel-Board.jpg")),
    ("procedural-noise.jpg", include_bytes!("../../../assets/stock-sources/Procedural-Noise.jpg")),
    ("quartz.png", include_bytes!("../../../assets/stock-sources/Quartz.png")),
    ("raggedy-gouache.jpg", include_bytes!("../../../assets/stock-sources/Raggedy-Gouache.jpg")),
    ("raw-canvas.jpg", include_bytes!("../../../assets/stock-sources/Raw-Canvas.jpg")),
    ("ridges.png", include_bytes!("../../../assets/stock-sources/Ridges.png")),
    ("scraped.png", include_bytes!("../../../assets/stock-sources/Scraped.png")),
    ("seashell.jpg", include_bytes!("../../../assets/stock-sources/Seashell.jpg")),
    ("simple-blotch.jpg", include_bytes!("../../../assets/stock-sources/Simple-Blotch.jpg")),
    ("simple-leaf.png", include_bytes!("../../../assets/stock-sources/Simple-Leaf.png")),
    ("solid-rectangles.png", include_bytes!("../../../assets/stock-sources/Solid-Rectangles.png")),
    ("stack.png", include_bytes!("../../../assets/stock-sources/Stack.png")),
    ("stone-wall-2.png", include_bytes!("../../../assets/stock-sources/Stone-Wall-2.png")),
    ("tessellated.png", include_bytes!("../../../assets/stock-sources/Tessellated.png")),
    ("undercoat.jpg", include_bytes!("../../../assets/stock-sources/Undercoat.jpg")),
    ("warby-canvas.jpg", include_bytes!("../../../assets/stock-sources/Warby-Canvas.jpg")),
    ("wax-crayon-paper-2.jpg", include_bytes!("../../../assets/stock-sources/Wax-Crayon-Paper-2.jpg")),
    ("wax-crayon-paper.jpg", include_bytes!("../../../assets/stock-sources/Wax-Crayon-Paper.jpg")),
    ("weary-dots.jpg", include_bytes!("../../../assets/stock-sources/Weary-Dots.jpg")),
    ("wildgrass.jpg", include_bytes!("../../../assets/stock-sources/Wildgrass.jpg")),
    ("wind.png", include_bytes!("../../../assets/stock-sources/Wind.png")),
    ("wood-2.png", include_bytes!("../../../assets/stock-sources/Wood-2.png")),
    ("x.png", include_bytes!("../../../assets/stock-sources/X.png")),
];

struct Artwork {
    bytes: &'static [u8],
    picture: OnceLock<Option<Picture>>,
}

struct Picture {
    width: u32,
    sources: [Source; 2],
}

static BY_KEY: LazyLock<HashMap<u64, Artwork>> = LazyLock::new(|| {
    IMAGES.iter().map(|&(name, bytes)| (stock_key(name), Artwork { bytes, picture: OnceLock::new() })).collect()
});

fn picture(key: u64) -> Option<&'static Picture> {
    let key = image_key(key);
    let artwork = BY_KEY.get(&key)?;
    artwork.picture.get_or_init(|| Picture::read(key, artwork.bytes)).as_ref()
}

fn image_key(key: u64) -> u64 {
    // Kitehill's brush file names this grain without the extension.
    if key == stock_key("Dry-Acrylic-Wash") { stock_key("Dry-Acrylic-Wash.png") } else { key }
}

impl Picture {
    fn read(key: u64, bytes: &'static [u8]) -> Option<Self> {
        let (width, height) =
            image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
        let side = (width.max(height) as usize).next_power_of_two().clamp(TEXTURE_SIZE, SHARPEST);
        let id = crate::project::pixels_hash(bytes) ^ key.rotate_left(17);
        let sources = [false, true].map(|inverted| {
            let pixels = Pixels::later_at(side, move |n| {
                let (w, h, channels, buf) = decode_picture(bytes)?;
                Some(gray_square((w, h, channels), &buf, inverted, n))
            });
            Source::drawn_later(if inverted { !id } else { id }, pixels).standing_in_for(key)
        });
        Some(Self { width, sources })
    }
}

pub(crate) fn source(key: u64, inverted: bool) -> Option<Source> {
    picture(key)?.sources.get(usize::from(inverted)).cloned()
}

pub(crate) fn material(texture: &Texture) -> Option<Source> {
    let (key, inverted) = match texture {
        Texture::Stock { name, inverted } => (stock_key(name), *inverted),
        Texture::Drawn(s) => (s.key, s.inverted),
        _ => return None,
    };
    if key == stock_key(crate::stand_ins::BLANK_GRAIN) || key == stock_key("Blank.png") {
        return None;
    }
    source(key, inverted)
}

pub(crate) fn width_of(source: &Source) -> Option<u32> {
    let picture = picture(source.stand_in_for?)?;
    picture.sources.iter().any(|s| s.id == source.id).then_some(picture.width)
}

pub(crate) struct LibraryImage {
    pub(crate) name: String,
    pub(crate) stock: StockImage,
}

// These grains ship with the artwork but aren't assigned to a preset.
const EXTRA_GRAINS: &[&str] = &[
    "brush-artery-macro-paper.jpg",
    "brush-artery-recycled.jpg",
    "brush-artery-tire.jpg",
    "brush-preset-murray.jpg",
    "brush-preset-paper-macro.png",
    "brush-preset-roll-1.jpg",
    "garden-pond.jpg",
    "gl-volcanic-grain.png",
    "wax-crayon-paper-2.jpg",
];

pub(crate) fn library(grain: bool) -> &'static [LibraryImage] {
    static TABS: LazyLock<[Vec<LibraryImage>; 2]> = LazyLock::new(|| {
        // The file names are only keys, never shown: a picture takes the name of the first stock
        // brush that uses it in the tab (shapes, or grains with the materials).
        let mut uses = HashMap::<u64, [(Option<String>, BTreeSet<bool>); 2]>::new();
        for brush in crate::stock_brushes::SETS.iter().flat_map(|set| set.brushes) {
            for (part, dual) in std::iter::once((brush, "")).chain(brush.second.map(|second| (second, " Dual"))) {
                for (grain, slot, role) in [
                    (false, part.shape, ""),
                    (true, part.grain, ""),
                    (true, part.metallic, " Metallic"),
                    (true, part.roughness, " Roughness"),
                ] {
                    if let Some(slot) = slot {
                        let [shapes, grains] = uses.entry(image_key(slot.key)).or_default();
                        let (name, variants) = if grain { grains } else { shapes };
                        if name.is_none() {
                            *name = Some(format!("{}{dual}{role}", brush.name));
                        }
                        variants.insert(slot.inverted);
                    }
                }
            }
        }

        // each tab's word for the pictures no brush uses, how many it has, the names taken
        let mut tabs = [("Shape", 0u32, HashSet::new(), Vec::new()), ("Paper", 0u32, HashSet::new(), Vec::new())];
        for &(file, _) in IMAGES {
            if file == "blank.png" {
                continue; // the presets use Brush-Preset-Blank
            }
            let sides = uses.remove(&stock_key(file)).unwrap_or_else(|| {
                let side = |shown: bool| (None, if shown { BTreeSet::from([false]) } else { BTreeSet::new() });
                let grain = EXTRA_GRAINS.contains(&file);
                [side(!grain), side(grain)]
            });
            for ((word, unused, taken, images), (name, variants)) in tabs.iter_mut().zip(sides) {
                if variants.is_empty() {
                    continue;
                }
                let base = match name {
                    _ if file == "brush-preset-blank.png" => "Blank".to_owned(),
                    Some(name) => name,
                    None => {
                        *unused += 1;
                        format!("{word} {unused}")
                    }
                };
                // brushes in different sets can share a name
                let mut own = base.clone();
                let mut n = 2;
                while !taken.insert(own.clone()) {
                    own = format!("{base} {n}");
                    n += 1;
                }
                for inverted in variants {
                    let name = if inverted { format!("{own} (Inverted)") } else { own.clone() };
                    images.push(LibraryImage { name, stock: StockImage { name: file.to_owned(), inverted } });
                }
            }
        }
        tabs.map(|(_, _, _, mut images)| {
            images.sort_by_cached_key(|entry| sort_key(&entry.name));
            images
        })
    });
    let [shapes, grains] = &*TABS;
    if grain { grains } else { shapes }
}

/// `name` with its numbers zero-padded, so that "Shape 2" sorts before "Shape 10".
fn sort_key(name: &str) -> String {
    let mut key = String::with_capacity(name.len() + 8);
    let mut digits = String::new();
    for c in name.chars().map(Some).chain([None]) {
        if let Some(digit) = c.filter(char::is_ascii_digit) {
            digits.push(digit);
            continue;
        }
        if !digits.is_empty() {
            key.push_str(&format!("{digits:0>8}"));
            digits.clear();
        }
        key.extend(c);
    }
    key
}

#[cfg(test)]
#[path = "stock_images_tests.rs"]
mod tests;
