//! What an artwork of a few strokes takes on the storage: its folder in the gallery (what Canvas
//! information's "Total file size" adds up) and the package Share writes, each listed file by file
//! with its size, and held to a bound. The package opens again pixel for pixel.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use procraft_engine::zip::ZipReader;

use crate::tests::sample;
use crate::{CanvasSession, PointerKind, TimeLapse};

/// A large tablet's screen, the size a new canvas takes there by default.
const WIDTH: u32 = 2732;
const HEIGHT: u32 = 2048;

/// A session on a headless GPU with a canvas `width` × `height` fitted to a window as large, or
/// `None` without a GPU.
fn session(width: u32, height: u32) -> Option<Arc<CanvasSession>> {
    let gpu = match procraft_gpu::Gpu::headless() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: {e}");
            return None;
        }
    };
    let s = CanvasSession::new(width, height);
    {
        let mut st = s.shared.lock();
        st.window_size = (width, height);
        st.view = Some(procraft_engine::view::View::fit((width, height), (width, height)));
        st.gpu = Some(gpu);
        st.ensure_canvas();
    }
    Some(s)
}

/// An empty folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("procraft-size-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Every file under `dir`, by its path there, with its size; largest first.
fn listing(dir: &Path) -> Vec<(String, u64)> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<(String, u64)>) {
        for entry in std::fs::read_dir(at).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.push((name, entry.metadata().unwrap().len()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// A package's entries with what each takes in it and comes out as, grouped: the tiles of each
/// layer together (`<uuid>/*.lz4`, with how many); largest first.
fn package_listing(bytes: &[u8]) -> Vec<(String, usize, usize, usize)> {
    let zip = ZipReader::new(bytes).unwrap();
    let mut out: Vec<(String, usize, usize, usize)> = Vec::new();
    for f in zip.facts() {
        let key = match f.name.split_once('/') {
            Some((folder, file)) if file.ends_with(".lz4") => format!("{folder}/*.lz4"),
            _ => f.name.to_owned(),
        };
        match out.iter_mut().find(|e| e.0 == key) {
            Some(e) => {
                e.1 += f.compressed;
                e.2 += f.size;
                e.3 += 1;
            }
            None => out.push((key, f.compressed, f.size, 1)),
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// A few strokes as a person makes them trying the app: long, crossing much of the canvas, in two
/// colours, at the brush's size as it starts and larger; the time-lapse recording each, as the apps
/// have it by default.
fn few_strokes(s: &CanvasSession, lapse: Option<&Arc<TimeLapse>>) {
    let (w, h) = (WIDTH as f32, HEIGHT as f32);
    for k in 0..5 {
        if k == 3 {
            s.set_brush_size(0.6);
            s.set_color(0.8, 0.2, 0.1);
        }
        let y = h * (0.2 + 0.15 * k as f32);
        s.stroke_begin(PointerKind::Stylus, vec![sample(w * 0.1, y, 0.0)]);
        s.stroke_add(
            (1..80)
                .map(|i| {
                    let t = i as f32 / 80.0;
                    let mut p = sample(w * (0.1 + 0.8 * t), y + (t * 9.0).sin() * h * 0.08, f64::from(i) * 8.0);
                    p.pressure = 0.4 + 0.6 * (t * 3.0).sin().abs();
                    p
                })
                .collect(),
        );
        s.stroke_end(vec![]);
        if let Some(lapse) = lapse {
            assert!(s.record_time_lapse(Arc::clone(lapse)), "stroke {k}'s time-lapse frame");
        }
    }
}

/// The sizes, printed for the report: the folder and the package, file by file.
fn print(what: &str, files: &[(String, u64)]) {
    let total: u64 = files.iter().map(|f| f.1).sum();
    println!("{what}: {} files, {total} bytes", files.len());
    for (name, size) in files {
        println!("  {size:>10}  {name}");
    }
}

fn print_package(bytes: &[u8]) {
    println!("package: {} bytes", bytes.len());
    println!("  {:>10}  {:>10}  {:>5}  entry", "stored", "unpacked", "count");
    for (name, stored, size, count) in package_listing(bytes) {
        println!("  {stored:>10}  {size:>10}  {count:>5}  {name}");
    }
}

/// The most an artwork of a few strokes with the brush a canvas starts with (and an empty layer)
/// may take: its folder (the layers, the time-lapse's pictures, the thumbnail and the document;
/// 556 KB as measured, 693 KB before a layer's file left its clear part out) and the package Share
/// writes (each layer's tiles that hold anything and the flattened picture's, the preview and the
/// document; 335 KB).
const FEW_STROKES_FOLDER_MOST: u64 = 1 << 20;
const FEW_STROKES_PACKAGE_MOST: usize = 512 << 10;

/// An artwork of a few strokes on a large default canvas, saved in the gallery and shared as a
/// package: both listed file by file with their sizes (`--nocapture` shows them), each within its
/// bound; only tiles that hold anything are in the package (none of an empty layer's), its preview
/// opaque RGB and smaller than as it was written before; and the layer comes back pixel for pixel
/// from the folder and from the package.
#[test]
fn a_few_strokes_take_little_room_saved_and_shared() {
    let Some(s) = session(WIDTH, HEIGHT) else { return };
    let dir = folder("artwork");
    let path = dir.to_string_lossy().into_owned();
    let lapse = TimeLapse::new(path.clone());
    few_strokes(&s, Some(&lapse));
    // an empty layer above, as a person adds one and leaves it
    let empty = s.add_layer();
    s.save(path.clone()).unwrap();
    let files = listing(&dir);
    print("artwork folder", &files);
    let total: u64 = files.iter().map(|f| f.1).sum();
    assert!(total <= FEW_STROKES_FOLDER_MOST, "the folder takes {total} bytes");

    let out = folder("package").join("a.procraft");
    let out_path = out.to_string_lossy().into_owned();
    s.export_package(out_path.clone(), 7, Some(lapse.for_package())).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    print_package(&bytes);
    assert!(bytes.len() <= FEW_STROKES_PACKAGE_MOST, "the package takes {} bytes", bytes.len());
    // the flattened picture's tiles (every one: the background) and the painted layer's (only
    // those it paints): the empty layer has none
    let tiles: Vec<usize> = package_listing(&bytes).iter().filter(|e| e.0.ends_with("/*.lz4")).map(|e| e.3).collect();
    let all = (WIDTH.div_ceil(256) * HEIGHT.div_ceil(256)) as usize;
    assert_eq!(tiles.len(), 2, "tile folders: {tiles:?}");
    assert!(tiles.contains(&all) && tiles.iter().any(|&n| n < all), "tiles: {tiles:?} of {all}");

    // the preview: opaque, so without alpha, and smaller than the RGBA PNG a save writes of it
    let zip = ZipReader::new(&bytes).unwrap();
    let preview = zip.read("QuickLook/Thumbnail.png").unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(&preview)).read_info().unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut rgb).unwrap();
    assert_eq!(frame.color_type, png::ColorType::Rgb);
    assert_eq!(frame.width.max(frame.height), 1024);
    let rgba: Vec<u8> = rgb.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect();
    let before = crate::project::png_of(frame.width, frame.height, &rgba).unwrap().len();
    println!("preview: {} bytes, {before} as an RGBA PNG a save writes", preview.len());
    assert!(preview.len() < before, "the preview takes {} bytes, {before} before", preview.len());

    // the layer, pixel for pixel, from the folder and from the package
    let layers = s.layers();
    let painted = layers.iter().find(|l| l.id != empty).unwrap().id;
    let drawn = s.shared.lock().layer_pixels(procraft_engine::document::LayerId(painted)).unwrap();
    assert!(drawn.as_chunks::<4>().0.iter().any(|p| p[3] > 0), "nothing drawn");
    let file = |id: u64| std::fs::read(dir.join("layers").join(format!("{id}.png"))).unwrap();
    let kept = crate::project::layer_png(&file(painted), WIDTH, HEIGHT).unwrap();
    assert!(kept == drawn, "the folder's layer differs");
    // its clear part left out: smaller than the whole layer's PNG
    let whole = crate::project::png_of(WIDTH, HEIGHT, &drawn).unwrap().len();
    println!("the painted layer's file: {} bytes, {whole} whole", file(painted).len());
    assert!(file(painted).len() < whole, "the painted layer's file takes {} bytes, {whole} whole", file(painted).len());
    // the empty layer's file: one clear pixel (114 KB whole), opened as the whole clear layer
    let clear = file(empty);
    assert!(clear.len() <= 128, "the empty layer's file takes {} bytes", clear.len());
    assert!(crate::project::layer_png(&clear, WIDTH, HEIGHT).unwrap().iter().all(|&v| v == 0));
    let opened = procraft_engine::native::read(&bytes).unwrap();
    let back: Vec<&Vec<u8>> = opened.pixels.iter().map(|(_, px)| px).collect();
    assert_eq!(back.len(), 2, "two layers");
    assert!(back.iter().any(|px| **px == drawn), "the package's layer differs");
    assert!(back.iter().any(|px| px.iter().all(|&v| v == 0)), "the empty layer isn't empty");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// A layer's file leaves out the clear rows at its bottom and the clear columns at its right (a
/// clear layer: one clear pixel; a mask, never clear, whole) and opens as the layer was, pixel
/// for pixel.
#[test]
fn a_layer_s_file_leaves_out_its_clear_bottom_and_right_and_opens_the_same() {
    let dir = folder("layer-file");
    let (w, h) = (7u32, 5u32);
    let at = |x: u32, y: u32| ((y * w + x) * 4) as usize;
    let mut painted = vec![0u8; (w * h * 4) as usize];
    painted[at(1, 1)..at(1, 1) + 4].copy_from_slice(&[10, 20, 30, 40]);
    painted[at(3, 2)..at(3, 2) + 4].copy_from_slice(&[0, 0, 0, 1]);
    let mask = vec![255u8; (w * h * 4) as usize];
    let mut corner = vec![0u8; (w * h * 4) as usize];
    corner[at(6, 4) + 3] = 9;
    let clear = vec![0u8; (w * h * 4) as usize];
    for (name, rgba, extent) in
        [("painted", &painted, (4, 3)), ("mask", &mask, (w, h)), ("corner", &corner, (w, h)), ("clear", &clear, (1, 1))]
    {
        assert_eq!(crate::project::painted_extent(rgba, w, h), extent, "{name}");
        let path = dir.join(format!("{name}.png"));
        crate::project::write_layer_file(&path, w, h, rgba).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let info = png::Decoder::new(std::io::Cursor::new(&bytes)).read_info().unwrap().info().size();
        assert_eq!(info, extent, "{name}'s file");
        assert!(crate::project::layer_png(&bytes, w, h).unwrap() == *rgba, "{name} opened");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A PNG of straight RGBA `rgba` (`w` × `h`) made with `deflate`, and how long it took.
fn png_with(w: u32, h: u32, rgba: &[u8], deflate: png::DeflateCompression) -> (usize, f64) {
    let t = std::time::Instant::now();
    let mut out = Vec::new();
    {
        let mut info = png::Info::with_size(w, h);
        info.color_type = png::ColorType::Rgba;
        info.bit_depth = png::BitDepth::Eight;
        let mut encoder = png::Encoder::with_info(&mut out, info).unwrap();
        encoder.set_deflate_compression(deflate);
        encoder.set_filter(png::Filter::Adaptive);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(rgba).unwrap();
        writer.finish().unwrap();
    }
    (out.len(), t.elapsed().as_secs_f64() * 1000.0)
}

/// For the brushes whose few strokes take the most room, the layer's file and the package as they
/// are written now, beside other ways of packing the same pixels: the layer's PNG deflated at
/// levels 1 and 6 (with the same adaptive filters), and the package's tiles each deflated (level
/// 1 or 6) whether or not LZ4 shrank them. Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn few_strokes_room_by_encoding() {
    let Some(s) = session(WIDTH, HEIGHT) else { return };
    let root = folder("by-encoding");
    let wanted = ["Round Pen", "Artist Crayon", "Lightleak", "Glimmer", "Soft Pastel", "Bougainville", "Oil Pastel"];
    for (k, name) in wanted.iter().enumerate() {
        let found = {
            let st = s.shared.lock();
            st.library
                .iter()
                .enumerate()
                .find_map(|(set, e)| e.brushes.iter().position(|b| b.name == *name).map(|i| (set as u32, i as u32)))
        };
        let Some((set, index)) = found else {
            println!("{name}: no such brush");
            continue;
        };
        s.clear_layer();
        assert!(s.select_brush(set, index));
        few_strokes(&s, None);
        let dir = root.join(format!("{k}"));
        s.save(dir.to_string_lossy().into_owned()).unwrap();
        let png_path = std::fs::read_dir(dir.join("layers")).unwrap().flatten().map(|e| e.path()).next().unwrap();
        let saved = std::fs::metadata(&png_path).unwrap().len();
        // (the file as saved: as far as anything is painted)
        let (pw, ph, straight) = {
            let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&png_path).unwrap()));
            let mut reader = decoder.read_info().unwrap();
            let mut buf = vec![0; reader.output_buffer_size().unwrap()];
            let frame = reader.next_frame(&mut buf).unwrap();
            (frame.width, frame.height, buf)
        };
        let (fast, fast_ms) = png_with(pw, ph, &straight, png::DeflateCompression::FdeflateUltraFast);
        let (l1, l1_ms) = png_with(pw, ph, &straight, png::DeflateCompression::Level(1));
        let (l6, l6_ms) = png_with(pw, ph, &straight, png::DeflateCompression::Level(6));
        let out = root.join(format!("{k}.procraft"));
        s.export_package(out.to_string_lossy().into_owned(), 7, None).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        let zip = ZipReader::new(&bytes).unwrap();
        let (mut tiles_now, mut tiles_d1, mut tiles_d6, mut d1_ms, mut d6_ms) = (0usize, 0usize, 0usize, 0.0, 0.0);
        let names: Vec<String> = zip.names().filter(|n| n.ends_with(".lz4")).map(str::to_owned).collect();
        for f in zip.facts().filter(|f| f.name.ends_with(".lz4")) {
            tiles_now += f.compressed;
        }
        for n in &names {
            let lz4 = zip.read(n).unwrap();
            let t = std::time::Instant::now();
            tiles_d1 += miniz_oxide::deflate::compress_to_vec(&lz4, 1).len().min(lz4.len());
            d1_ms += t.elapsed().as_secs_f64() * 1000.0;
            let t = std::time::Instant::now();
            tiles_d6 += miniz_oxide::deflate::compress_to_vec(&lz4, 6).len().min(lz4.len());
            d6_ms += t.elapsed().as_secs_f64() * 1000.0;
        }
        let rest = bytes.len() - tiles_now;
        println!("{name}:");
        println!(
            "  layer PNG: saved {saved}; fdeflate {fast} ({fast_ms:.0} ms), level 1 {l1} ({l1_ms:.0} ms), level 6 {l6} ({l6_ms:.0} ms)"
        );
        println!(
            "  package {}: tiles {tiles_now} as now, {tiles_d1} each deflated at 1 ({d1_ms:.0} ms), {tiles_d6} at 6 ({d6_ms:.0} ms); the rest {rest}",
            bytes.len()
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&out);
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The same few strokes with each stock brush (three at the size it starts at, two at 60%): the
/// folder's size, the layer's file in it, and the package's, largest first. Run with `--ignored
/// --nocapture`.
#[test]
#[ignore]
fn few_strokes_room_by_brush() {
    let Some(s) = session(WIDTH, HEIGHT) else { return };
    let brushes: Vec<(u32, u32, String)> = {
        let st = s.shared.lock();
        st.library
            .iter()
            .enumerate()
            .flat_map(|(set, e)| e.brushes.iter().enumerate().map(move |(i, b)| (set as u32, i as u32, b.name.clone())))
            .collect()
    };
    let root = folder("by-brush");
    let mut rows = Vec::new();
    for (k, (set, index, name)) in brushes.iter().enumerate() {
        s.clear_layer();
        assert!(s.select_brush(*set, *index));
        let dir = root.join(format!("{k}"));
        few_strokes(&s, None);
        s.save(dir.to_string_lossy().into_owned()).unwrap();
        let files = listing(&dir);
        let total: u64 = files.iter().map(|f| f.1).sum();
        let layer: u64 = files.iter().filter(|f| f.0.starts_with("layers/")).map(|f| f.1).sum();
        let out = root.join(format!("{k}.procraft"));
        s.export_package(out.to_string_lossy().into_owned(), 7, None).unwrap();
        let package = std::fs::metadata(&out).unwrap().len();
        rows.push((total, layer, package, name.clone()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&out);
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    println!("{:>10}  {:>10}  {:>10}  brush", "folder", "layers", "package");
    for (total, layer, package, name) in &rows {
        println!("{total:>10}  {layer:>10}  {package:>10}  {name}");
    }
    let _ = std::fs::remove_dir_all(&root);
}
