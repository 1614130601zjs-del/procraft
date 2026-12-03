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
