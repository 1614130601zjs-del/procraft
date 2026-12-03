//! Every layer's pixels exactly as they were through each way they leave the GPU and come back
//! (#485): saved and opened (the desktop's way and the tablet's), kept compressed off the GPU at
//! opening and while painting and brought back, undo steps kept compressed and undone, the
//! autosave's reads ahead, the composite made around pictures of the layers, wet paint and
//! smudges, new textures on GPU memory used before or left stale, and a canvas larger than the GPU
//! holds; and a save's check of the layer files it writes. Canvases of awkward sizes: widths whose
//! rows the GPU pads (not a multiple of 64 pixels), portrait, and tall enough that a layer comes
//! back from the GPU in strips.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use procraft_engine::document::LayerId;
use procraft_gpu::Gpu;

use crate::CanvasSession;

/// Widths the GPU pads (1000, 1078, 2049 pixels: not multiples of 64), portrait, and tall: 640 ×
/// 7000 comes back from the GPU in two strips (16 MB of padded rows a strip).
const SIZES: [(u32, u32); 4] = [(1000, 1361), (1078, 1470), (2049, 2790), (640, 7000)];

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(gpu) => {
            let info = gpu.adapter.get_info();
            eprintln!("on {} ({:?})", info.name, info.backend);
            Some(gpu)
        }
        Err(e) => {
            eprintln!("skipped: {e}");
            None
        }
    }
}

/// A folder of the test's own, empty.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("procraft-round-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn text(dir: &Path) -> String {
    dir.to_string_lossy().into_owned()
}

/// A cheap well-mixed number for pixel `i` of picture `seed`.
fn mix(seed: u32, i: u32) -> u32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ i.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

/// The layers' pictures (premultiplied RGBA8, `w` × `h`), each telling where its pixels belong if
/// one turns up elsewhere:
/// - opaque, each pixel its own column and row (low bytes) and their high bits;
/// - noise of every alpha, colours within it;
/// - painted only in a box at the top left (its file leaves out the clear rest);
/// - painted only in a band down the middle, clear at its sides.
fn pictures(w: u32, h: u32) -> Vec<Vec<u8>> {
    let n = w as usize * h as usize;
    let coords: Vec<u8> = (0..n)
        .flat_map(|i| {
            let (x, y) = (i as u32 % w, i as u32 / w);
            [x as u8, y as u8, (((x >> 8) & 15) | ((y >> 8) << 4)) as u8, 255]
        })
        .collect();
    let noise: Vec<u8> = (0..n as u32)
        .flat_map(|i| {
            let v = mix(7, i);
            let a = (v >> 24) as u8;
            let c = |s: u32| ((((v >> s) & 255) * u32::from(a)) / 255) as u8;
            [c(0), c(8), c(16), a]
        })
        .collect();
    let boxed = |x1: u32, y1: u32, seed: u32| -> Vec<u8> {
        (0..n as u32)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                if x < x1 && y < y1 {
                    let v = mix(seed, i);
                    let a = 1 + (v >> 24) as u8 % 255;
                    let c = |s: u32| ((((v >> s) & 255) * u32::from(a)) / 255) as u8;
                    [c(0), c(8), c(16), a]
                } else {
                    [0; 4]
                }
            })
            .collect()
    };
    let band: Vec<u8> = (0..n as u32)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            if x >= w / 3 && x < w * 2 / 3 + 1 { [(x % 200) as u8, (y % 200) as u8, 40, 200] } else { [0; 4] }
        })
        .collect();
    vec![coords, noise, boxed(w * 3 / 5 + 3, h / 2 + 5, 11), band]
}

/// Where the first difference between `got` and `want` (layer `what`, `w` wide) is, how many
/// pixels differ, and, from the opaque picture's coordinates, where the pixel there came from.
fn differences(got: &[u8], want: &[u8], w: u32) -> Option<String> {
    if got.len() != want.len() {
        return Some(format!("{} bytes, {} wanted", got.len(), want.len()));
    }
    let px = |p: &[u8], i: usize| [p[4 * i], p[4 * i + 1], p[4 * i + 2], p[4 * i + 3]];
    let n = want.len() / 4;
    let first = (0..n).find(|&i| px(got, i) != px(want, i))?;
    let count = (0..n).filter(|&i| px(got, i) != px(want, i)).count();
    let at = |i: usize| (i as u32 % w, i as u32 / w);
    let [r, g, b, a] = px(got, first);
    let from = (u32::from(r) | ((u32::from(b) & 15) << 8), u32::from(g) | ((u32::from(b) >> 4) << 8));
    let rows: Vec<u32> = (0..n).filter(|&i| px(got, i) != px(want, i)).map(|i| at(i).1).fold(Vec::new(), |mut v, y| {
        if v.last() != Some(&y) {
            v.push(y);
        }
        v
    });
    Some(format!(
        "{count} pixels differ, rows {:?}..{:?} ({} rows); the first at {:?}: {:?}, {:?} wanted (as the opaque \
         picture: from {from:?})",
        rows.first(),
        rows.last(),
        rows.len(),
        at(first),
        [r, g, b, a],
        px(want, first)
    ))
}

/// A new artwork `w` × `h` on `gpu` with a layer for each of `pictures` (bottom first).
fn artwork(gpu: &Gpu, w: u32, h: u32, pictures: &[Vec<u8>]) -> (Arc<CanvasSession>, Vec<u64>) {
    let s = CanvasSession::new(w, h);
    s.use_gpu(gpu.clone());
    s.show_in(800, 800);
    let mut ids = vec![s.layers()[0].id];
    while ids.len() < pictures.len() {
        ids.push(s.add_layer());
    }
    {
        let mut guard = s.shared.lock();
        let st = &mut *guard;
        let (canvas, gpu) = (st.canvas.as_mut().expect("a canvas"), st.gpu.as_ref().expect("a GPU"));
        for (id, px) in ids.iter().zip(pictures) {
            canvas.upload_layer(gpu, LayerId(*id), px).expect("uploaded");
        }
        canvas.render(gpu, &mut st.doc, None);
    }
    (s, ids)
}

/// The artwork in `dir` opened on `gpu` as the desktop opens it (its canvas made between holds) or
/// as the tablet does (`tablet`: made under the hold), its textures' budget `budget` bytes as it
/// opens (0: none, every layer on the GPU).
fn opened(dir: &Path, gpu: &Gpu, budget: u64, tablet: bool) -> Arc<CanvasSession> {
    let o = CanvasSession::open(text(dir)).expect("opens");
    crate::layers::TEST_RESIDENT_BUDGET.with(|b| b.set(Some(budget)));
    if tablet {
        let mut st = o.shared.lock();
        st.gpu = Some(gpu.clone());
        st.window_size = (800, 800);
        st.place_view();
        st.ensure_canvas();
    } else {
        o.use_gpu(gpu.clone());
        o.show_in(800, 800);
    }
    crate::layers::TEST_RESIDENT_BUDGET.with(|b| b.set(None));
    assert!(o.shared.lock().canvas.is_some(), "opened, its canvas made: {:?}", o.shared.lock().error);
    o
}

/// Each layer's pixels as the canvas has them (parked or on the GPU).
fn layers_now(s: &CanvasSession, ids: &[u64]) -> Vec<Vec<u8>> {
    let mut guard = s.shared.lock();
    let st = &mut *guard;
    let (canvas, gpu) = (st.canvas.as_mut().expect("a canvas"), st.gpu.as_ref().expect("a GPU"));
    canvas.render(gpu, &mut st.doc, None);
    ids.iter().map(|id| canvas.read_layer(gpu, LayerId(*id)).expect("read")).collect()
}

/// Every layer of `s` as `want` has them, or what differs (`what` saying how it got there).
fn same(s: &CanvasSession, ids: &[u64], want: &[Vec<u8>], w: u32, what: &str) -> Vec<String> {
    layers_now(s, ids)
        .iter()
        .zip(want)
        .enumerate()
        .filter_map(|(k, (got, want))| differences(got, want, w).map(|d| format!("{what}, layer {k}: {d}")))
        .collect()
}

/// Brings every parked layer of `s` back to the GPU, as painting on it would (from its compressed
/// copy), changing nothing.
fn bring_back(s: &CanvasSession, ids: &[u64]) {
    let mut guard = s.shared.lock();
    let st = &mut *guard;
    let (canvas, gpu) = (st.canvas.as_mut().expect("a canvas"), st.gpu.as_ref().expect("a GPU"));
    for id in ids {
        canvas.hold_layer(LayerId(*id));
        canvas.render(gpu, &mut st.doc, None);
        canvas.release_layer(false, None);
        canvas.render(gpu, &mut st.doc, None);
    }
}

/// Saved, then opened every way (the desktop's and the tablet's, with every layer on the GPU and
/// with all but one kept compressed), each layer comes back exactly; then brought back to the GPU,
/// saved again into a new folder and into its own (every layer written), and opened, still.
#[test]
fn every_layer_comes_back_exactly_saved_and_opened() {
    let Some(gpu) = gpu() else { return };
    let mut wrong = Vec::new();
    for (w, h) in SIZES {
        let want = pictures(w, h);
        let (s, ids) = artwork(&gpu, w, h, &want);
        wrong.extend(same(&s, &ids, &want, w, &format!("{w}×{h} as uploaded")));
        let dir = folder(&format!("saved-{w}x{h}"));
        s.save(text(&dir)).expect("saved");
        drop(s);
        let per = u64::from(w) * u64::from(h) * 4;
        for (budget, tablet) in [(0, false), (0, true), (per, false), (per, true)] {
            let how = format!(
                "{w}×{h} opened ({}, budget {} layers)",
                if tablet { "tablet" } else { "desktop" },
                budget / per
            );
            let o = opened(&dir, &gpu, budget, tablet);
            if budget > 0 {
                let parked = o.shared.lock().canvas.as_ref().map_or(0, |c| c.parked_layers());
                assert!(parked >= 2, "{how}: {parked} layers parked");
            }
            wrong.extend(same(&o, &ids, &want, w, &how));
            bring_back(&o, &ids);
            wrong.extend(same(&o, &ids, &want, w, &format!("{how}, brought back")));
            let again = folder(&format!("again-{w}x{h}"));
            o.save(text(&again)).expect("saved again");
            // and into its own folder, every layer written again
            {
                let mut st = o.shared.lock();
                if let Some(c) = st.canvas.as_mut() {
                    c.mark_changed(ids.iter().map(|id| LayerId(*id)));
                }
            }
            o.save(text(&dir)).expect("saved over");
            drop(o);
            for (into, said) in [(&again, "saved into a new folder"), (&dir, "saved over")] {
                let reopened = opened(into, &gpu, 0, false);
                wrong.extend(same(&reopened, &ids, &want, w, &format!("{how}, {said}, opened")));
            }
            let _ = std::fs::remove_dir_all(&again);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Layers parked while the artwork is painted (read back from the GPU, in strips on a tall canvas)
/// and brought back come back exactly, and save and open so.
#[test]
fn layers_parked_while_painting_come_back_exactly() {
    let Some(gpu) = gpu() else { return };
    let mut wrong = Vec::new();
    for (w, h) in SIZES {
        let want = pictures(w, h);
        let (s, ids) = artwork(&gpu, w, h, &want);
        let per = u64::from(w) * u64::from(h) * 4;
        {
            let mut guard = s.shared.lock();
            let st = &mut *guard;
            let (canvas, gpu) = (st.canvas.as_mut().expect("a canvas"), st.gpu.as_ref().expect("a GPU"));
            canvas.set_resident_budget(per);
            for _ in 0..40 {
                canvas.render(gpu, &mut st.doc, None);
                if canvas.parked_layers() + 1 >= ids.len() {
                    break;
                }
            }
            assert!(canvas.parked_layers() + 1 >= ids.len(), "{w}×{h}: {} parked", canvas.parked_layers());
        }
        wrong.extend(same(&s, &ids, &want, w, &format!("{w}×{h} parked")));
        let dir = folder(&format!("parked-{w}x{h}"));
        s.save(text(&dir)).expect("saved");
        bring_back(&s, &ids);
        wrong.extend(same(&s, &ids, &want, w, &format!("{w}×{h} parked, brought back")));
        drop(s);
        let o = opened(&dir, &gpu, 0, false);
        wrong.extend(same(&o, &ids, &want, w, &format!("{w}×{h} parked, saved, opened")));
        drop(o);
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Undo steps whose pixels were kept compressed off the GPU put each layer back exactly, a whole
/// layer's step and a part's.
#[test]
fn undo_steps_kept_compressed_put_layers_back_exactly() {
    let Some(gpu) = gpu() else { return };
    let mut wrong = Vec::new();
    for (w, h) in SIZES {
        let want = pictures(w, h);
        let (s, ids) = artwork(&gpu, w, h, &want);
        let per = u64::from(w) * u64::from(h) * 4;
        {
            let mut guard = s.shared.lock();
            let st = &mut *guard;
            let (canvas, gpu) = (st.canvas.as_mut().expect("a canvas"), st.gpu.as_ref().expect("a GPU"));
            canvas.set_resident_budget(per * 16);
            canvas.keep_recent_history(Some(0));
            // each layer written over whole, then a part of the first
            for (k, id) in ids.iter().enumerate() {
                let other = &want[(k + 1) % want.len()];
                canvas.write_layer(LayerId(*id), other.clone());
                canvas.render(gpu, &mut st.doc, None);
            }
            let part = procraft_engine::geom::IRect::new(13, 7, (w as i32) - 29, (h as i32) * 2 / 3);
            let n = part.width() as usize * part.height() as usize * 4;
            let doc = st.doc.clone();
            canvas.write_layer_parts_and_document(vec![(LayerId(ids[0]), part, vec![90; n])], doc);
            canvas.render(gpu, &mut st.doc, None);
            // and two small steps after, so those above are old enough to be kept compressed
            for _ in 0..2 {
                let doc = st.doc.clone();
                let dot = procraft_engine::geom::IRect::new(0, 0, 1, 1);
                canvas.write_layer_parts_and_document(vec![(LayerId(ids[3]), dot, vec![5; 4])], doc);
                canvas.render(gpu, &mut st.doc, None);
            }
            canvas.pack_history_now(gpu);
            canvas.render(gpu, &mut st.doc, None);
            for _ in 0..ids.len() + 3 {
                canvas.undo();
                canvas.render(gpu, &mut st.doc, None);
            }
        }
        wrong.extend(same(&s, &ids, &want, w, &format!("{w}×{h} undone from compressed steps")));
    }
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The autosave's way (layers read ahead outside the hold, the rest after it) writes every layer
/// exactly, parked or not.
#[test]
fn the_autosave_writes_every_layer_exactly() {
    let Some(gpu) = gpu() else { return };
    let mut wrong = Vec::new();
    for (w, h) in SIZES {
        let want = pictures(w, h);
        let (s, ids) = artwork(&gpu, w, h, &want);
        let per = u64::from(w) * u64::from(h) * 4;
        let dir = folder(&format!("autosave-{w}x{h}"));
        assert!(s.save_if_idle(text(&dir)).expect("autosaved"), "{w}×{h}: autosaved");
        let o = opened(&dir, &gpu, 0, false);
        wrong.extend(same(&o, &ids, &want, w, &format!("{w}×{h} autosaved, opened")));
        // parked, and autosaved over again
        {
            let mut guard = o.shared.lock();
            let st = &mut *guard;
            let (canvas, gpu) = (st.canvas.as_mut().expect("a canvas"), st.gpu.as_ref().expect("a GPU"));
            canvas.set_resident_budget(per);
            for _ in 0..40 {
                canvas.render(gpu, &mut st.doc, None);
            }
            canvas.mark_changed(ids.iter().map(|id| LayerId(*id)));
        }
        assert!(o.save_if_idle(text(&dir)).expect("autosaved again"), "{w}×{h}: autosaved again");
        drop(o);
        let again = opened(&dir, &gpu, 0, false);
        wrong.extend(same(&again, &ids, &want, w, &format!("{w}×{h} parked, autosaved, opened")));
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The GPU's memory used before and let go: textures `w` × `h` filled with a colour and buffers of
/// another picture's rows, as an artwork opened before (or its preview) leaves it.
fn memory_used_before(gpu: &Gpu, w: u32, h: u32) {
    use procraft_gpu::wgpu;
    let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("used") });
    let textures: Vec<wgpu::Texture> = (0..6)
        .map(|k| {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("used before"),
                size: wgpu::Extent3d { width: w + 64 * k, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = t.create_view(&wgpu::TextureViewDescriptor::default());
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("used before"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: 1.0, g: 0.0, b: 0.3, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }));
            t
        })
        .collect();
    let rows: Vec<u8> = (0..(w as usize + 100) * h as usize * 4).map(|i| (i % 251) as u8 | 1).collect();
    let buffers: Vec<wgpu::Buffer> = (0..4)
        .map(|_| {
            let b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("used before"),
                size: rows.len() as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            gpu.queue.write_buffer(&b, 0, &rows);
            b
        })
        .collect();
    gpu.queue.submit([encoder.finish()]);
    let _ = gpu.wait();
    drop(textures);
    drop(buffers);
    let _ = gpu.wait();
}

/// A layer painted only along its edges and in a few dots (its painted box the whole canvas, the
/// rest clear), opened on GPU memory used before, comes back clear inside: as the picture written
/// whole goes up, a GPU that leaves out the blocks it would write all clear (as #386's did) would
/// show what the memory held there.
#[test]
fn a_layer_clear_inside_its_painted_box_opens_clear_on_memory_used_before() {
    let Some(gpu) = gpu() else { return };
    let mut wrong = Vec::new();
    for (w, h) in SIZES {
        let n = w as usize * h as usize;
        let edges: Vec<u8> = (0..n as u32)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let edge = x < 3 || y < 3 || x + 3 >= w || y + 3 >= h || (x % 97 == 5 && y % 89 == 7);
                if edge { [20, 40, 60, 255] } else { [0; 4] }
            })
            .collect();
        let want = vec![edges, pictures(w, h).swap_remove(1)];
        let (s, ids) = artwork(&gpu, w, h, &want);
        let dir = folder(&format!("used-{w}x{h}"));
        s.save(text(&dir)).expect("saved");
        drop(s);
        for (budget, tablet) in [(0, false), (0, true)] {
            memory_used_before(&gpu, w, h);
            let o = opened(&dir, &gpu, budget, tablet);
            wrong.extend(same(&o, &ids, &want, w, &format!("{w}×{h} opened on memory used before (tablet {tablet})")));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The picture as each frame composites it (the layers not worked on kept in pictures of their
/// own, some layers parked) is the picture composited whole, at each size, the current layer the
/// second from the top: a part of what is below the current layer composited wrong would show
/// there, under the layer worked on.
#[test]
fn the_composite_made_around_pictures_of_the_other_layers_is_the_whole_one() {
    let Some(gpu) = gpu() else { return };
    let mut wrong = Vec::new();
    for (w, h) in SIZES {
        let want = pictures(w, h);
        let (s, ids) = artwork(&gpu, w, h, &want);
        let dir = folder(&format!("composite-{w}x{h}"));
        s.save(text(&dir)).expect("saved");
        drop(s);
        let per = u64::from(w) * u64::from(h) * 4;
        let composite = |o: &CanvasSession| {
            assert!(o.select_layer(ids[2]));
            let mut guard = o.shared.lock();
            let st = &mut *guard;
            let (canvas, gpu) = (st.canvas.as_mut().expect("a canvas"), st.gpu.as_ref().expect("a GPU"));
            for _ in 0..12 {
                canvas.render_finished(gpu, &mut st.doc);
            }
            (canvas.read_composite(gpu).expect("read"), canvas.composites_cached())
        };
        let (whole, cached) = composite(&opened(&dir, &gpu, 0, false));
        assert!(!cached, "{w}×{h}: composited whole without a budget");
        for budget in [per * 2, per * 16] {
            let (made, cached) = composite(&opened(&dir, &gpu, budget, false));
            assert!(cached, "{w}×{h}: composited around pictures with a budget");
            let off = whole.iter().zip(&made).filter(|(a, b)| a.abs_diff(**b) > 2).count();
            if off > 0 {
                let first = whole.iter().zip(&made).position(|(a, b)| a.abs_diff(*b) > 2).unwrap_or(0) / 4;
                wrong.push(format!(
                    "{w}×{h}, budget {} layers: {off} channels differ, the first at {:?}",
                    budget / per,
                    (first as u32 % w, first as u32 / w)
                ));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A layer painted to its edges with clear parts inside (its painted box the whole canvas, as a
/// painting's layer often is), so that opening sends it up whole into a new texture.
fn painted_to_its_edges(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let edge = x < 3 || y < 3 || x + 3 >= w || y + 3 >= h;
            // soft strokes across it, clear between them (blocks of 4 by 4 all clear among them)
            let stroke = (x / 9 + y / 13) % 5 == 0;
            if edge || stroke { [((x * 7) % 200) as u8, ((y * 5) % 200) as u8, 90, 220] } else { [0; 4] }
        })
        .collect()
}

/// #485: on a GPU whose new textures start stale (the Direct3D 12 driver of Intel's integrated
/// GPUs, named "Iris Xe" or not), opening an artwork sends each layer up into a new texture, a
/// layer painted to its edges whole: left stale, the blocks of 4 by 4 it writes all clear kept what
/// the GPU's memory held (other textures' pixels: the artwork's own, from the canvas let go
/// before, scrambled), and the next save wrote them into the layer's file for good. With each
/// texture cleared as it is made, the layer comes back and saves exactly.
#[test]
fn an_artwork_opened_where_new_textures_start_stale_comes_back_and_saves_exactly() {
    use procraft_gpu::{STALE, StaleTextures};
    let Some(gpu) = gpu() else { return };
    gpu.draw_copies(false);
    let mut wrong = Vec::new();
    for (w, h) in [(1078, 1470), (2049, 2790)] {
        let want = vec![painted_to_its_edges(w, h), pictures(w, h).swap_remove(0)];
        gpu.emulate_stale_textures(StaleTextures::Fresh);
        let (s, ids) = artwork(&gpu, w, h, &want);
        let dir = folder(&format!("stale-{w}x{h}"));
        s.save(text(&dir)).expect("saved");
        drop(s);
        // left stale (as the app left them on such a GPU but Iris Xe): the clear blocks show what the
        // memory held, and a save after a change writes that into the file
        gpu.emulate_stale_textures(StaleTextures::Left);
        let o = opened(&dir, &gpu, 0, false);
        let got = layers_now(&o, &ids);
        let stale = got[0].chunks(4).filter(|p| *p == STALE).count();
        assert!(stale > 0, "{w}×{h}: left stale, the layer shows what the memory held");
        let ruined = folder(&format!("stale-ruined-{w}x{h}"));
        o.save(text(&ruined)).expect("saved");
        drop(o);
        gpu.emulate_stale_textures(StaleTextures::Fresh);
        let reopened = opened(&ruined, &gpu, 0, false);
        let kept = layers_now(&reopened, &ids)[0].chunks(4).filter(|p| *p == STALE).count();
        assert_eq!(kept, stale, "{w}×{h}: saved so, the file keeps it");
        drop(reopened);
        // each texture cleared as it is made: exact, opened and saved
        gpu.emulate_stale_textures(StaleTextures::Fresh);
        gpu.emulate_stale_textures(StaleTextures::Cleared);
        let o = opened(&dir, &gpu, 0, false);
        wrong.extend(same(&o, &ids, &want, w, &format!("{w}×{h} opened, textures cleared as made")));
        let again = folder(&format!("stale-again-{w}x{h}"));
        o.save(text(&again)).expect("saved");
        drop(o);
        gpu.emulate_stale_textures(StaleTextures::Fresh);
        let reopened = opened(&again, &gpu, 0, false);
        wrong.extend(same(&reopened, &ids, &want, w, &format!("{w}×{h} saved so, opened")));
        drop(reopened);
        for d in [&dir, &ruined, &again] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
    gpu.emulate_stale_textures(StaleTextures::Fresh);
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Discord (12-02, a GeForce GT 710 under Vulkan): after a Crop & Resize, the artwork opened again
/// had its layers' clear parts in blocks of what the GPU's memory last held (the canvas let go
/// before, and in one layer rows of the interface's own lettering), and the next save wrote them
/// into its files. Its new textures came stale as Intel's do under Direct3D 12 (#485), the only
/// GPUs they were cleared on. Each way a crop takes the layers across (moved by whole pixels past
/// the old canvas's edges, turned, resized; with every layer on the GPU, and past the budget
/// worked out on the CPU, kept compressed and brought back), then saved and opened: left stale,
/// the memory's blocks show; with each texture cleared as it is made, as every GPU of a computer
/// now has them, each layer is as the CPU works the crop out (clear past the old canvas), before
/// saving and after opening, on whichever backend runs the test (`WGPU_BACKEND`).
#[test]
fn a_crop_saved_and_opened_where_new_textures_come_stale_keeps_nothing_the_memory_held() {
    use procraft_gpu::{STALE, StaleTextures};
    let Some(gpu) = gpu() else { return };
    if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        assert_eq!(gpu.stale_textures(), StaleTextures::Cleared, "a computer's GPU clears its new textures");
    }
    gpu.draw_copies(false);
    let (w, h) = (1078, 1470);
    let want = vec![painted_to_its_edges(w, h), pictures(w, h).swap_remove(2)];
    // what was cropped, the rectangle kept (x, y, width, height), its turn and the size it is resized to
    type Crop = (&'static str, [f32; 4], f32, Option<(u32, u32)>);
    let crops: [Crop; 3] = [
        ("moved by whole pixels past the edges", [84.0, -131.0, 940.0, 1640.0], 0.0, None),
        ("turned", [40.5, 30.0, 900.0, 1300.0], 0.2, None),
        ("resized", [0.0, 0.0, w as f32, h as f32], 0.0, Some((940, 1241))),
    ];
    let (mut wrong, mut stale_seen) = (Vec::new(), Vec::new());
    for (k, (what, [x, y, cw, ch], angle, size)) in crops.into_iter().enumerate() {
        let c = procraft_engine::crop::crop([x, y, cw, ch], angle, size);
        let expected: Vec<Vec<u8>> = want.iter().map(|p| procraft_engine::crop::resample(p, w, h, &c)).collect();
        // moved by whole pixels every pixel comes across as it was; resampled on the GPU, its float
        // sums may round a level apart from the CPU's
        let most = if c.whole_pixels().is_some() { 0 } else { 1 };
        for parked in [false, true] {
            for how in [StaleTextures::Left, StaleTextures::Cleared] {
                gpu.emulate_stale_textures(StaleTextures::Fresh);
                let (s, ids) = artwork(&gpu, w, h, &want);
                gpu.emulate_stale_textures(how);
                if parked && let Some(canvas) = s.shared.lock().canvas.as_mut() {
                    // room for one layer of the new size: the other goes across on the CPU, compressed
                    canvas.set_resident_budget(u64::from(c.width) * u64::from(c.height) * 4);
                }
                let (rw, rh) = size.unwrap_or((0, 0));
                assert!(s.crop_canvas(x, y, cw, ch, angle, size.is_some(), rw, rh), "{what}");
                assert_eq!(s.take_failure(), None, "{what}");
                let says = format!("{what}{}, {how:?}", if parked { ", one layer compressed" } else { "" });
                // brought back to the GPU as painting would, then saved and opened again
                bring_back(&s, &ids);
                let cropped = layers_now(&s, &ids);
                let dir = folder(&format!("crop-stale-{k}-{parked}-{how:?}"));
                s.save(text(&dir)).expect("saved");
                drop(s);
                let o = opened(&dir, &gpu, 0, false);
                let reopened = layers_now(&o, &ids);
                drop(o);
                let _ = std::fs::remove_dir_all(&dir);
                for (when, got) in [("cropped", &cropped), ("saved and opened", &reopened)] {
                    let stale: usize = got.iter().map(|l| l.chunks(4).filter(|p| *p == STALE).count()).sum();
                    if how == StaleTextures::Left {
                        if stale > 0 {
                            stale_seen.push(format!("{says}, {when}: {stale} pixels"));
                        }
                        continue;
                    }
                    for (n, (g, e)) in got.iter().zip(&expected).enumerate() {
                        let off = if g.len() == e.len() {
                            g.iter().zip(e).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
                        } else {
                            u8::MAX
                        };
                        if off > most || stale > 0 {
                            wrong.push(format!("{says}, {when}, layer {n}: {off} levels off, {stale} stale pixels"));
                        }
                    }
                }
            }
        }
    }
    gpu.emulate_stale_textures(StaleTextures::Fresh);
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    // the test sees what it guards against: left stale, the memory's blocks show
    assert!(!stale_seen.is_empty(), "left stale, no way showed what the memory held");
    eprintln!("left stale:\n{}", stale_seen.join("\n"));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The version an artwork's folder held kept as a run's first save writes over it and as the first
/// after a Crop & Resize does (see `previous.rs`), the gallery able to put it back: a save that
/// wrote garbage (the Discord report above) or a crop regretted after its undo is gone. A new
/// artwork's first save keeps nothing; opened and changed, the version as opened is kept; cropped,
/// the version before the crop; restored, the artwork opens as that version, every layer exactly,
/// and restoring again brings back the version it replaced.
#[test]
fn the_version_before_a_run_and_before_a_crop_is_kept_and_comes_back_exactly() {
    use crate::gallery::ArtworkStore;
    let Some(gpu) = gpu() else { return };
    let (w, h) = (640, 480);
    let mut want = pictures(w, h);
    want.truncate(2);
    let root = folder("previous-gallery");
    let store = ArtworkStore::open(text(&root));
    let dir = PathBuf::from(store.new_folder(None));
    let (s, ids) = artwork(&gpu, w, h, &want);
    s.save(text(&dir)).expect("saved");
    assert_eq!(store.previous_version_at(text(&dir)), None, "a new artwork's first save keeps nothing");
    s.save(text(&dir)).expect("saved");
    assert_eq!(store.previous_version_at(text(&dir)), None, "kept once a run, not at every save");
    drop(s);
    // opened, a layer added and saved: the version as opened kept
    let o = opened(&dir, &gpu, 0, false);
    let added = o.add_layer();
    o.save(text(&dir)).expect("saved");
    assert!(store.previous_version_at(text(&dir)).is_some(), "the version as opened kept");
    // cropped and saved: the version before the crop (with the layer added) kept in its place
    assert!(o.crop_canvas(10.0, 20.0, 300.0, 200.0, 0.0, false, 0, 0));
    o.save(text(&dir)).expect("saved");
    drop(o);
    // restored: as it was before the crop, every layer exactly
    assert!(store.restore_previous_version(text(&dir)));
    let restored = opened(&dir, &gpu, 0, false);
    assert_eq!((restored.info().width, restored.info().height), (w, h), "the size before the crop");
    assert!(restored.layers().iter().any(|l| l.id == added), "the layer added before the crop");
    let wrong = same(&restored, &ids, &want, w, "restored");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    drop(restored);
    // restored again: the cropped version it replaced
    assert!(store.restore_previous_version(text(&dir)));
    let again = opened(&dir, &gpu, 0, false);
    assert_eq!((again.info().width, again.info().height), (300, 200), "the cropped version back");
    drop(again);
    // the gallery shows the one artwork, its kept version no artwork of its own
    assert_eq!(store.recover_lost_artworks(), 0);
    assert_eq!(store.list(None).len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

/// What clearing each new texture as it is made costs, now that every GPU of a computer does (see
/// `procraft_gpu::stale`), on the canvas of the Discord report above (2048 × 2220, six layers): how
/// many textures strokes, undo, a crop and opening make, and what a layer-sized texture's clear
/// takes on this GPU beside making one wgpu clears itself (printed). Bounds: the clear under 15 ms
/// a texture (a GT 710 writes the 18 MB in about 1.5), and a stroke making no more than two.
#[test]
fn clearing_each_new_texture_as_it_is_made_costs_little_beside_what_makes_them() {
    use crate::tests::sample;
    use crate::{PointerKind, ToolKind};
    use procraft_gpu::{StaleTextures, wgpu};
    let Some(gpu) = gpu() else { return };
    let (w, h) = (2048, 2220);
    let mut kinds = pictures(w, h);
    let edges = painted_to_its_edges(w, h);
    let pics: Vec<Vec<u8>> = (0..6).map(|i| if i % 2 == 0 { edges.clone() } else { kinds[i % 4].clone() }).collect();
    kinds.clear();
    let (s, ids) = artwork(&gpu, w, h, &pics);
    let dir = folder("clear-cost");
    s.save(text(&dir)).expect("saved");
    let made = || gpu.textures_made();
    s.set_tool(ToolKind::Paint);
    let at = made();
    for k in 0..10 {
        let y = 100.0 + k as f32 * 180.0;
        s.stroke_begin(PointerKind::Finger, vec![sample(100.0, y, 0.0)]);
        s.stroke_add((1..20).map(|i| sample(100.0 + i as f32 * 90.0, y, f64::from(i) * 8.0)).collect());
        s.stroke_end(vec![]);
        let _ = layers_now(&s, &ids[..1]);
    }
    let strokes = made() - at;
    let at = made();
    for _ in 0..3 {
        assert!(s.undo().is_some());
        let _ = layers_now(&s, &ids[..1]);
    }
    let undos = made() - at;
    let at = made();
    assert!(s.crop_canvas(0.0, 0.0, w as f32, h as f32, 0.0, true, 1880, 2482));
    let _ = layers_now(&s, &ids);
    let crop = made() - at;
    drop(s);
    let at = made();
    let o = opened(&dir, &gpu, 0, false);
    let opening = made() - at;
    drop(o);
    let _ = std::fs::remove_dir_all(&dir);
    // a layer-sized texture made, wgpu clearing it at its first use (a pass loading it) or cleared
    // by drawing as it is made, waited for
    let desc = wgpu::TextureDescriptor {
        label: Some("cost"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    };
    let each = |how| {
        gpu.emulate_stale_textures(how);
        gpu.wait().expect("waited");
        let started = std::time::Instant::now();
        for _ in 0..8 {
            let texture = gpu.texture(&desc);
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cost"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }));
            gpu.queue.submit([encoder.finish()]);
        }
        gpu.wait().expect("waited");
        started.elapsed().as_secs_f64() * 1000.0 / 8.0
    };
    let (own, cleared) = (each(StaleTextures::Fresh), each(StaleTextures::Cleared));
    gpu.emulate_stale_textures(StaleTextures::Fresh);
    let info = gpu.adapter.get_info();
    eprintln!(
        "{} ({:?}), {w}×{h}: textures made by 10 strokes {strokes}, 3 undos {undos}, a crop of 6 layers {crop}, \
         opening 6 layers {opening}; a texture made and first loaded {own:.2} ms, cleared as it is made {cleared:.2} ms \
         ({:+.2} ms a texture)",
        info.name,
        info.backend,
        cleared - own
    );
    assert!(cleared - own < 15.0, "a clear took {:.2} ms more", cleared - own);
    assert!(strokes <= 20, "10 strokes made {strokes} textures");
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
}

/// An artwork taller than a GPU's textures can be (made on another), opened on it: no canvas can be
/// made, and saving it (as the autosave would) leaves every layer's file as it was, so on a GPU
/// that holds it every layer comes back exactly.
#[test]
fn an_artwork_past_what_the_gpu_holds_keeps_its_files_as_they_were() {
    use procraft_gpu::wgpu;
    let Some(gpu) = gpu() else { return };
    let small = match Gpu::headless_limited(wgpu::Limits {
        max_texture_dimension_2d: 4096,
        ..wgpu::Limits::downlevel_defaults()
    }) {
        Ok(g) => g,
        Err(e) => return eprintln!("skipped: {e}"),
    };
    let (w, h) = (1078, 5000);
    let want = pictures(w, h);
    let (s, ids) = artwork(&gpu, w, h, &want);
    let dir = folder("past-the-gpu");
    s.save(text(&dir)).expect("saved");
    drop(s);
    let layer_files = |dir: &Path| -> Vec<Vec<u8>> {
        ids.iter().map(|id| std::fs::read(dir.join("layers").join(format!("{id}.png"))).unwrap_or_default()).collect()
    };
    let before = layer_files(&dir);
    let o = CanvasSession::open(text(&dir)).expect("opens");
    o.use_gpu(small.clone());
    o.show_in(800, 800);
    assert!(o.shared.lock().canvas.is_none(), "no canvas past what the GPU holds");
    o.save(text(&dir)).expect("saved as it is");
    assert!(layer_files(&dir) == before, "every layer's file as it was");
    let elsewhere = folder("past-the-gpu-copy");
    o.save(text(&elsewhere)).expect("saved into another folder");
    drop(o);
    for d in [&dir, &elsewhere] {
        let again = opened(d, &gpu, 0, false);
        let wrong = same(&again, &ids, &want, w, &format!("opened again from {}", d.display()));
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
    for d in [&dir, &elsewhere] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// Wet paint and smudges laid across a layer at each size (in windows and tiles of their own, the
/// layer kept in the GPU's memory as a store's planes are), and the stroke's undo, save and open
/// as the canvas shows them: pixel for pixel, each layer as it was before saving.
#[test]
fn layers_wet_painted_and_smudged_save_and_open_as_they_show() {
    use crate::tests::sample;
    use crate::{PenSample, PointerKind, ToolKind};
    let Some(gpu) = gpu() else { return };
    let mut wrong = Vec::new();
    for (w, h) in SIZES {
        let want = pictures(w, h);
        let (s, ids) = artwork(&gpu, w, h, &want);
        // the window the canvas's size, a pixel of the one a pixel of the other
        {
            let mut st = s.shared.lock();
            st.window_size = (w, h);
            st.view = Some(procraft_engine::view::View::fit((w, h), (w, h)));
        }
        let wet = {
            let st = s.shared.lock();
            st.library.iter().enumerate().find_map(|(set, entry)| {
                let at = entry.brushes.iter().position(|b| b.mixes_wet())?;
                Some((set as u32, at as u32))
            })
        };
        let Some((set, index)) = wet else { panic!("no wet brush in the library") };
        // across the top half, down the left, and a smudge back over them, on the noisy layer
        assert!(s.select_layer(ids[1]));
        let stroke = |from: (f32, f32), to: (f32, f32)| {
            let at = |k: usize| PenSample {
                pressure: 0.4 + 0.5 * (k as f32 * 0.3).sin().abs(),
                ..sample(
                    from.0 + (to.0 - from.0) * k as f32 / 40.0,
                    from.1 + (to.1 - from.1) * k as f32 / 40.0,
                    k as f64 * 8.0,
                )
            };
            s.stroke_begin(PointerKind::Stylus, vec![at(0)]);
            for k in 1..=40 {
                s.stroke_add(vec![at(k)]);
            }
            s.stroke_end(vec![]);
            let _ = layers_now(&s, &ids);
        };
        let (fw, fh) = (w as f32, h as f32);
        assert!(s.select_brush(set, index));
        s.set_brush_size(1.0);
        s.set_color(0.8, 0.3, 0.2);
        stroke((fw * 0.02, fh * 0.2), (fw * 0.98, fh * 0.25));
        stroke((fw * 0.1, fh * 0.05), (fw * 0.15, fh * 0.95));
        s.set_tool(ToolKind::Smudge);
        stroke((fw * 0.9, fh * 0.3), (fw * 0.05, fh * 0.15));
        assert!(s.undo().is_some(), "the smudge undone");
        stroke((fw * 0.95, fh * 0.1), (fw * 0.2, fh * 0.4));
        let shown = layers_now(&s, &ids);
        assert!(shown[1] != want[1], "{w}×{h}: painted");
        let dir = folder(&format!("wet-{w}x{h}"));
        s.save(text(&dir)).expect("saved");
        drop(s);
        let o = opened(&dir, &gpu, 0, false);
        wrong.extend(same(&o, &ids, &shown, w, &format!("{w}×{h} wet painted and smudged, saved, opened")));
        drop(o);
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A save reads each layer file it writes back and checks its pixels: one the storage wrote wrong
/// fails the save, which puts none of its files in place, so the layer's file and the document
/// stay as the last save left them, and opens so; the layer counts as changed still, and the next
/// save (the storage well again) writes it.
#[test]
fn a_layer_file_written_wrong_fails_the_save_and_the_last_one_stays() {
    let Some(gpu) = gpu() else { return };
    let (w, h) = (1078, 1470);
    let first = pictures(w, h);
    let (s, ids) = artwork(&gpu, w, h, &first);
    let dir = folder("damaged-write");
    s.save(text(&dir)).expect("saved");
    let files = |dir: &Path| -> Vec<(String, Vec<u8>)> {
        let mut all: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir.join("layers"))
            .unwrap()
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
            .collect();
        all.push(("artwork.json".into(), std::fs::read(dir.join("artwork.json")).unwrap()));
        all.sort();
        all
    };
    let before = files(&dir);
    // the second layer painted over, saved with the storage writing wrong
    let second: Vec<Vec<u8>> = vec![first[0].clone(), first[2].clone(), first[2].clone(), first[3].clone()];
    {
        let mut guard = s.shared.lock();
        let st = &mut *guard;
        let (canvas, gpu) = (st.canvas.as_mut().unwrap(), st.gpu.as_ref().unwrap());
        canvas.write_layer(LayerId(ids[1]), second[1].clone());
        canvas.render(gpu, &mut st.doc, None);
    }
    crate::project::damaged_writes::in_folder(Some(&dir));
    let failed = s.save(text(&dir));
    crate::project::damaged_writes::in_folder(None);
    assert!(failed.is_err(), "a layer file written wrong fails the save");
    assert!(files(&dir) == before, "the last save's files stay as they were, nothing left beside");
    let o = opened(&dir, &gpu, 0, false);
    let wrong = same(&o, &ids, &first, w, "the last save, opened");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    drop(o);
    // the next save, written well, has the layer as painted
    s.save(text(&dir)).expect("saved again");
    let o = opened(&dir, &gpu, 0, false);
    let wrong = same(&o, &ids, &second, w, "saved again, opened");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Reading each layer file back to check it costs a save little: for a layer of a 2049 × 2790
/// canvas, the time to write its file and to write and check it, printed, the check at most as
/// long again as the write (and a tenth of a second) on this computer.
#[test]
fn checking_a_layer_file_costs_a_save_little() {
    let (w, h) = (2049, 2790);
    let dir = folder("check-cost");
    std::fs::create_dir_all(&dir).unwrap();
    for (k, rgba) in pictures(w, h).iter().enumerate() {
        let hash = crate::project::pixels_hash(rgba);
        let path = dir.join(format!("{k}.png"));
        let best = |check: bool| {
            (0..3)
                .map(|_| {
                    let t = std::time::Instant::now();
                    if check {
                        crate::project::write_layer_checked(&path, w, h, rgba, hash).unwrap();
                    } else {
                        crate::project::write_layer_file(&path, w, h, rgba).unwrap();
                    }
                    t.elapsed()
                })
                .min()
                .unwrap()
        };
        let (written, checked) = (best(false), best(true));
        eprintln!(
            "layer {k}: written in {} ms, written and checked in {} ms",
            written.as_millis(),
            checked.as_millis()
        );
        assert!(
            checked <= written * 2 + std::time::Duration::from_millis(100),
            "layer {k}: checking took {} ms over a {} ms write",
            (checked - written.min(checked)).as_millis(),
            written.as_millis()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
