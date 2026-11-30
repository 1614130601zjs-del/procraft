//! Whether a GPU reads back what a pass draws into its float textures (see
//! [`Gpu::reads_floats_back`]).
//!
//! wgpu's OpenGL ES backend takes 32-bit float textures for ones it can filter wherever the driver
//! can draw into floats (`EXT_color_buffer_float`), and so leaves them the linear filtering every
//! texture starts with. A driver that can't filter them (no `OES_texture_float_linear`) then holds
//! such a texture incomplete, and every read of it gives (0, 0, 0, 1), `textureLoad` and the
//! copies drawn on PowerVR alike: Liquify's field, two such floats a pixel, would read as no
//! offset anywhere and the brush move nothing, as it did on a PowerVR Rogue GE8320's OpenGL ES
//! (#444). So on OpenGL (ES) the format Liquify's field would take is checked once on each device,
//! before the canvases' pipelines are made, as Liquify uses it: drawn into by one pass and read by
//! the next. Where it doesn't read back as drawn, the field is kept in integers holding the
//! floats' bits, as where the GPU can't draw into floats at all. 3D painting's distances to the
//! nearest surface, one such float a pixel, are checked the same way (one channel read), before
//! its pipelines are made: where they don't read back, they are kept in a float's bytes, 8 bits a
//! channel, else every stroke on a model would find something nearer and lay nothing. Elsewhere
//! wgpu tells which formats filter, and a read never depends on it. (Mesa's OpenGL ES can't show
//! it: it draws into no 32-bit floats for wgpu, and holds such a texture complete whatever its
//! filter.)

use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use crate::{Gpu, GpuError};

/// A device's findings (see the module's note), shared with its clones: each format checked, and
/// whether it read back as drawn.
#[derive(Default)]
pub(crate) struct FloatReads {
    found: Mutex<Vec<(wgpu::TextureFormat, bool)>>,
}

impl Gpu {
    /// Whether this device reads back what a pass draws into a texture of float `format`, as the
    /// next pass reads it (see the module's note): checked the first time it is asked on OpenGL
    /// (ES), once a run for each format; taken as so elsewhere (unless a test settled it).
    pub fn reads_floats_back(&self, format: wgpu::TextureFormat) -> bool {
        let mut found = self.float_reads.found.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&(_, reads)) = found.iter().find(|(f, _)| *f == format) {
            return reads;
        }
        if self.backend() != wgpu::Backend::Gl {
            return true;
        }
        let reads = checked(self, format);
        found.push((format, reads));
        reads
    }

    /// Checks now, on any backend, whether this device reads back what is drawn into float `format`
    /// (see [`Gpu::reads_floats_back`]), without keeping what it finds. For tests.
    #[doc(hidden)]
    pub fn check_float_reads(&self, format: wgpu::TextureFormat) -> bool {
        checked(self, format)
    }

    /// Takes this device to read back what is drawn into float `format` (`reads`) or not, without
    /// checking, unless that has been found already: before its canvases' pipelines are made (the
    /// first canvas makes them), for a test on any GPU of one whose 32-bit floats read as nothing.
    #[doc(hidden)]
    pub fn settle_float_reads(&self, format: wgpu::TextureFormat, reads: bool) {
        let mut found = self.float_reads.found.lock().unwrap_or_else(PoisonError::into_inner);
        if !found.iter().any(|(f, _)| *f == format) {
            found.push((format, reads));
        }
    }
}

/// The check's texture, a side.
const SIDE: u32 = 4;

/// The check's passes: a triangle over the target, the first drawing the floats `wanted` gives into
/// each texel of the format checked, the second each pixel red where the texel under it reads as
/// drawn, green where it reads as (0, 0), as an incomplete texture does (`fs_read_one` for a
/// format of one channel: its first float only). (The floats are held exactly by half floats as
/// well as full ones.)
pub(crate) const CHECK: &str = r"
@group(0) @binding(0) var drawn: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = array(vec2(-1.0, -3.0), vec2(-1.0, 1.0), vec2(3.0, 1.0));
    return vec4(p[i], 0.0, 1.0);
}

fn wanted(q: vec2<i32>) -> vec2<f32> {
    return vec2<f32>(100.25 + f32(q.x), -200.5 - 3.0 * f32(q.y));
}

@fragment
fn fs_draw(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(wanted(vec2<i32>(pos.xy)), 0.0, 1.0);
}

@fragment
fn fs_read(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = vec2<i32>(pos.xy);
    let read = textureLoad(drawn, q, 0).xy;
    return vec4<f32>(select(0.0, 1.0, all(read == wanted(q))), select(0.0, 1.0, all(read == vec2<f32>(0.0))), 0.0, 1.0);
}

@fragment
fn fs_read_one(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let q = vec2<i32>(pos.xy);
    let read = textureLoad(drawn, q, 0).x;
    return vec4<f32>(select(0.0, 1.0, read == wanted(q).x), select(0.0, 1.0, read == 0.0), 0.0, 1.0);
}
";

/// Whether this GPU reads back what is drawn into float `format`, said in the log with what it
/// took; a check that can't be made is taken as not.
fn checked(gpu: &Gpu, format: wgpu::TextureFormat) -> bool {
    let started = Instant::now();
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read_back(gpu, format)));
    let ms = started.elapsed().as_secs_f64() * 1e3;
    let all = (SIDE * SIDE) as usize;
    match read {
        Ok(Ok((right, _))) if right == all => {
            log::info!("{format:?} textures read back as drawn here (checked in {ms:.1} ms)");
            true
        }
        Ok(Ok((right, nothing))) => {
            log::warn!(
                "{format:?} textures read back wrong here: {right} of {all} texels as drawn, {nothing} as nothing \
                 (checked in {ms:.1} ms)"
            );
            false
        }
        Ok(Err(e)) => {
            log::warn!("{format:?} textures couldn't be checked here: {e} (in {ms:.1} ms)");
            false
        }
        Err(panic) => {
            log::warn!(
                "{format:?} textures couldn't be checked here: it panicked: {} (in {ms:.1} ms)",
                crate::panic_message(panic.as_ref())
            );
            false
        }
    }
}

/// A texture of `format`, made as the canvas makes Liquify's field (and 3D painting its distances),
/// drawn into by one pass and read by the next: how many of its texels read as drawn, and how many
/// as nothing (all its channels, or the one a format of one channel has).
fn read_back(gpu: &Gpu, format: wgpu::TextureFormat) -> Result<(usize, usize), GpuError> {
    let device = &gpu.device;
    let needed = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
    if !gpu.adapter.get_texture_format_features(format).allowed_usages.contains(needed) {
        return Err(GpuError::Failed("the GPU can't draw into them".to_owned()));
    }
    let invalid = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let made = |label, format, usage| {
        gpu.texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    // (with the uses `texture` in canvas.rs gives Liquify's field)
    let floats = made(
        "float reads check",
        format,
        wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
    );
    let out = made(
        "float reads checked",
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("float reads check"),
        source: wgpu::ShaderSource::Wgsl(CHECK.into()),
    });
    let binds = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("float reads check"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    });
    let pipeline = |fs, groups: &[Option<&wgpu::BindGroupLayout>], format| {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("float reads check"),
            bind_group_layouts: groups,
            immediate_size: 0,
        });
        crate::render_pipeline(
            device,
            &wgpu::RenderPipelineDescriptor {
                label: Some("float reads check"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            },
        )
    };
    let draw = pipeline("fs_draw", &[], format);
    let read_one = format.components() == 1;
    let read =
        pipeline(if read_one { "fs_read_one" } else { "fs_read" }, &[Some(&binds)], wgpu::TextureFormat::Rgba8Unorm);
    let view = floats.create_view(&wgpu::TextureViewDescriptor::default());
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("float reads check"),
        layout: &binds,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
    });
    let target = out.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("float reads check") });
    for (into, pipeline, bound) in [(&view, &draw, None), (&target, &read, Some(&bind))] {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("float reads check"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: into,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        if let Some(bind) = bound {
            pass.set_bind_group(0, bind, &[]);
        }
        pass.draw(0..3, 0..1);
    }
    gpu.queue.submit([encoder.finish()]);
    let internal = pollster::block_on(internal.pop());
    let invalid = pollster::block_on(invalid.pop());
    if let Some(e) = internal.or(invalid) {
        return Err(GpuError::Failed(e.to_string()));
    }
    let pixels = crate::read_texture(gpu, &out, SIDE, SIDE)?;
    let texels = pixels.as_chunks::<4>().0;
    let right = texels.iter().filter(|[red, ..]| *red > 127).count();
    let nothing = texels.iter().filter(|[_, green, ..]| *green > 127).count();
    Ok((right, nothing))
}

#[cfg(test)]
mod tests {
    use crate::Gpu;

    /// This GPU reads back what is drawn into each float format Liquify's field can take that it
    /// draws into, and 3D painting's distances (one channel, its only float read), the check finds
    /// (on every backend the PC has: OpenGL there filters 32-bit floats, as wgpu takes it to), and
    /// quickly; a finding settled before the check stays.
    #[test]
    fn the_check_finds_floats_drawn_read_back_here() {
        let Ok(gpu) = Gpu::headless() else { return eprintln!("skipped: no GPU") };
        let backend = gpu.adapter.get_info().backend;
        let needed = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let drawn = |f| gpu.adapter.get_texture_format_features(f).allowed_usages.contains(needed);
        for format in [wgpu::TextureFormat::Rg32Float, wgpu::TextureFormat::Rg16Float, wgpu::TextureFormat::R32Float] {
            if !drawn(format) {
                eprintln!("{format:?}: not drawn into on {backend:?}");
                assert!(!gpu.check_float_reads(format));
                continue;
            }
            let started = std::time::Instant::now();
            assert!(gpu.check_float_reads(format), "{format:?} on {backend:?}");
            let ms = started.elapsed().as_secs_f64() * 1e3;
            eprintln!("{format:?}: checked in {ms:.1} ms on {backend:?}");
            assert!(ms < 2000.0, "{ms}");
        }
        assert_eq!(gpu.errors(), 0);
        let settled = Gpu::headless().unwrap();
        settled.settle_float_reads(wgpu::TextureFormat::Rg32Float, false);
        assert!(!settled.reads_floats_back(wgpu::TextureFormat::Rg32Float));
        assert!(settled.reads_floats_back(wgpu::TextureFormat::Rg16Float));
        settled.settle_float_reads(wgpu::TextureFormat::R32Float, false);
        assert!(!settled.reads_floats_back(wgpu::TextureFormat::R32Float));
    }
}
