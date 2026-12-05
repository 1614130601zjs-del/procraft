use super::*;
use procraft_engine::brushfile::Pick;

#[test]
fn the_bundled_artwork_decodes_and_resolves_by_stock_name() {
    assert_eq!(IMAGES.len(), 288);
    assert_eq!(BY_KEY.len(), IMAGES.len());
    for &(name, bytes) in IMAGES {
        let key = stock_key(&format!("Folder/{}", name.to_uppercase()));
        let (width, height, _, _) = decode_picture(bytes).unwrap_or_else(|| panic!("{name}"));
        let source = source(key, false).unwrap();
        assert_eq!(width_of(&source), Some(width as u32), "{name}");
        let side = width.max(height).next_power_of_two().clamp(TEXTURE_SIZE, SHARPEST);
        assert_eq!(source.pixels.most_side(), side, "{name}");
    }
    for (name, bytes) in [
        (
            "brush-artery-water-flicks.jpg",
            include_bytes!("../../../assets/stock/Brush-Artery-Water-Flicks.jpg").as_slice(),
        ),
        ("brush-preset-hard.png", include_bytes!("../../../assets/stock/Brush-Preset-Hard.png").as_slice()),
        ("osb.jpg", include_bytes!("../../../assets/stock/OSB.jpg").as_slice()),
    ] {
        assert_eq!(BY_KEY.get(&stock_key(name)).unwrap().bytes, bytes);
    }
}

#[test]
fn stock_brush_slots_resolve_as_the_catalog_names_them() {
    let shipped = crate::stock_library::shipped();
    let mut matched = [0; 4];
    for (set, kept) in shipped[crate::stock_library::LEGACY_SETS..].iter().zip(crate::stock_brushes::SETS) {
        for (brush, entry) in set.brushes.iter().zip(kept.brushes) {
            assert_eq!(brush.name, entry.name);
            for (brush, entry) in std::iter::once((brush, entry)).chain(brush.secondary.as_deref().zip(entry.second)) {
                let sources =
                    [&brush.shape.source, &brush.grain.source, &brush.metallic.source, &brush.roughness.source];
                for (i, (source, slot)) in
                    sources.into_iter().zip([entry.shape, entry.grain, entry.metallic, entry.roughness]).enumerate()
                {
                    let Some(slot) = slot else { continue };
                    if i == 1 && slot.pick == Pick::Blank {
                        assert!(source.as_ref().is_some_and(|s| width_of(s).is_none()));
                        continue;
                    }
                    let expected =
                        if i >= 2 { material(&Texture::Drawn(slot)) } else { super::source(slot.key, slot.inverted) };
                    if let Some(expected) = expected {
                        assert_eq!(source.as_ref().map(|s| s.id), Some(expected.id), "{}", brush.name);
                        assert!(
                            library(i != 0).iter().any(|entry| {
                                stock_key(&entry.stock.name) == image_key(slot.key)
                                    && entry.stock.inverted == slot.inverted
                            }),
                            "{} has a source missing from the picker",
                            brush.name
                        );
                        matched[i] += 1;
                    } else if let Some(source) = source {
                        assert!(width_of(source).is_none(), "{}", brush.name);
                    }
                }
            }
        }
    }
    assert!(matched.iter().all(|n| *n > 0), "{matched:?}");
    let alias = source(stock_key("Dry-Acrylic-Wash"), false).unwrap();
    let file = source(stock_key("Dry-Acrylic-Wash.png"), false).unwrap();
    assert!(Pixels::same(&alias.pixels, &file.pixels));
}

#[test]
fn studio_picker_uses_the_bundled_masks_and_keeps_them_by_name() {
    use crate::studio::{SourceKind, studio_library_image, studio_source_library};

    let files: std::collections::HashSet<_> =
        [false, true].into_iter().flat_map(library).map(|entry| entry.stock.name.as_str()).collect();
    assert!(IMAGES.iter().all(|&(name, _)| files.contains(name) || name == "blank.png"));

    let s = crate::CanvasSession::new(32, 32);
    let old = r#"[{"name":"Test","brushes":[{"name":"Older brush","shape_image":1,"grain_image":2}]}]"#;
    assert!(s.load_brush_library(old.to_owned()));
    assert!(s.select_brush(0, 0));
    s.studio_begin();
    assert_eq!(s.studio_source(SourceKind::Shape), procraft_engine::textures::shape_image(1).unwrap().pixels);
    assert_eq!(s.studio_source(SourceKind::Grain), procraft_engine::textures::grain_image(2).unwrap().pixels);

    let mut picked = Vec::new();
    for (kind, grain, file, inverted) in [
        (SourceKind::Shape, false, "brush-artery-water-flicks.jpg", false),
        (SourceKind::Grain, true, "brush-artery-graphite.jpg", true),
    ] {
        let entries = library(grain);
        let index = entries.iter().position(|e| e.stock.name == file && e.stock.inverted == inverted).unwrap();
        assert_eq!(studio_source_library(grain)[index], entries[index].name);
        let index = index as u32;
        let expected = source(stock_key(file), inverted).unwrap();
        let pixels = studio_library_image(grain, index, false);
        assert_eq!(pixels, expected.pixels.to_vec());
        assert_eq!(studio_library_image(grain, index, true).len(), expected.pixels.most_side().pow(2));
        assert!(s.set_studio_library_source(kind, index));
        assert!(!s.set_studio_library_source(kind, index));
        assert_eq!(s.studio_source(kind), pixels);
        picked.push((kind, pixels));
    }

    s.studio_end(true);
    let reopened = crate::CanvasSession::new(32, 32);
    assert!(reopened.load_brush_library(s.saved_brush_library()));
    assert!(reopened.select_brush(0, 0));
    reopened.studio_begin();
    for (kind, pixels) in picked {
        assert_eq!(reopened.studio_source(kind), pixels);
    }
}

#[test]
fn the_library_names_each_picture_its_own_way_once_per_tab() {
    // a text's words, lower case and spaced, so a file's stem can be found in a name
    let words = |text: &str| {
        let words: Vec<_> = text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
        format!(" {} ", words.join(" ").to_lowercase())
    };
    let stems: Vec<_> =
        IMAGES.iter().map(|&(file, _)| words(file.rsplit_once('.').map_or(file, |(stem, _)| stem))).collect();
    for grain in [false, true] {
        let mut names = HashSet::new();
        for entry in library(grain) {
            assert!(names.insert(entry.name.as_str()), "{} is in the tab twice", entry.name);
            if entry.name == "Blank" {
                continue; // our own word for the empty shape
            }
            let name = words(&entry.name);
            for stem in &stems {
                // a one-word stem can be an everyday word in one of our brush names
                let shown = if stem.trim().contains(' ') { name.contains(stem.as_str()) } else { name == *stem };
                assert!(!shown, "{} shows the file name {}", entry.name, stem.trim());
            }
        }
    }

    // named after the first brush that uses them, the unused ones numbered in order
    let (named, expected) = crate::stock_brushes::SETS
        .iter()
        .flat_map(|set| set.brushes)
        .flat_map(|brush| {
            std::iter::once((brush, ""))
                .chain(brush.second.map(|second| (second, " Dual")))
                .map(move |(part, dual)| (brush, part, dual))
        })
        .find_map(|(brush, part, dual)| {
            let shape = part.shape?;
            let named = library(false).iter().find(|e| {
                e.stock.name != "brush-preset-blank.png"
                    && stock_key(&e.stock.name) == image_key(shape.key)
                    && e.stock.inverted == shape.inverted
            })?;
            let inverted = if shape.inverted { " (Inverted)" } else { "" };
            Some((named, format!("{}{dual}{inverted}", brush.name)))
        })
        .unwrap();
    assert_eq!(named.name, expected);
    let papers: Vec<_> = library(true).iter().filter(|e| e.name.starts_with("Paper ")).collect();
    assert_eq!(papers.len(), EXTRA_GRAINS.len());
    assert!(papers.iter().enumerate().all(|(i, e)| e.name == format!("Paper {}", i + 1)));
    let shapes: Vec<_> =
        library(false).iter().filter_map(|e| e.name.strip_prefix("Shape ")?.parse::<u32>().ok()).collect();
    assert!(shapes.iter().enumerate().all(|(i, &n)| n == i as u32 + 1), "{shapes:?}");
    assert!(library(false).iter().chain(library(true)).any(|e| e.name == "Blank"));
}

#[test]
fn reopening_named_stock_images_replaces_stale_files_and_keeps_inversion() {
    let s = crate::CanvasSession::new(64, 64);
    let sets = crate::stock_library::shipped();
    let set =
        sets.iter().position(|set| set.name == "Textures" && set.brushes.iter().any(|b| b.name == "Mosaic")).unwrap();
    let index = sets[set].brushes.iter().position(|b| b.name == "Mosaic").unwrap();
    let library = serde_json::json!([{"name": "Test", "brushes": [
        {"name": "Inherited", "from": [set, index], "grain_file": {"width": 256, "full": [123, 512]}},
        {"name": "Named", "shape_stock": ["Folder/BRUSH-PRESET-HARD.PNG", true], "shape_full": [124, 512],
         "grain_stock": ["OSB.jpg", false], "grain_file": {"width": 256, "full": [125, 512]},
         "metallic_stock": ["OSB.jpg", false], "roughness_stock": ["OSB.jpg", true]}
    ]}]);
    assert!(s.load_brush_library(library.to_string()));
    let state = s.shared.lock();
    let brushes = &state.library[0].brushes;
    let grain = brushes[0].grain_file_now().unwrap();
    assert_eq!(grain.width, 2048);
    assert!(grain.full.is_none());
    let named = &brushes[1];
    let shape = source(stock_key("Brush-Preset-Hard.png"), true).unwrap();
    assert_eq!(named.shape.source.as_ref(), Some(&shape));
    assert!(named.shape_file_now().is_none());
    let grain = named.grain_file_now().unwrap();
    assert_eq!(grain.width, 2048);
    assert!(grain.full.is_none());
    let metal = source(stock_key("OSB.jpg"), false).unwrap();
    let rough = source(stock_key("OSB.jpg"), true).unwrap();
    assert_eq!(named.metallic.source.as_ref(), Some(&metal));
    assert_eq!(named.roughness.source.as_ref(), Some(&rough));
    assert_eq!(metal.pixels.most_side(), 2048);
    assert_eq!(rough.pixels.most_side(), 2048);
    let (a, b) = (metal.pixels.shared(), rough.pixels.shared());
    assert!(a.iter().zip(b.iter()).all(|(a, b)| u16::from(*a) + u16::from(*b) >= 255));
    assert!(a.iter().zip(b.iter()).all(|(a, b)| u16::from(*a) + u16::from(*b) <= 256));
}
