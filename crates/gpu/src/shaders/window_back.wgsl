// A smudge window's buffer put back into a texture by drawing it there (see `smudge.rs`): each
// fragment of the box drawn (scissored to it) takes its pixel's word, packed premultiplied RGBA8
// as the window's passes keep it, and writes it as it is. On OpenGL a copy from a buffer that a
// compute pass has just written waits, on the CPU, for the GPU to get through that pass.

struct Back {
    // where the box starts in the texture, and its size
    at: vec2<i32>,
    size: vec2<i32>,
    // the buffer's word at the box's first pixel, and its words a row
    start: u32,
    stride: u32,
    room: vec2<u32>,
}

@group(0) @binding(0) var<uniform> back: Back;
@group(0) @binding(1) var<storage, read> words: array<u32>;

@vertex
fn vs_window_back(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_window_back(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy) - back.at;
    if (any(p < vec2<i32>(0)) || any(p >= back.size)) {
        discard;
    }
    let i = back.start + u32(p.y) * back.stride + u32(p.x);
    // (a read past the end gives nothing, as Vulkan's do: OpenGL ES's aren't checked)
    if (i >= arrayLength(&words)) {
        return vec4<f32>(0.0);
    }
    return unpack4x8unorm(words[i]);
}
