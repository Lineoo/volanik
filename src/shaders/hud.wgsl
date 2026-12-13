struct VertexInput {
    @location(0) position: vec3f,
    @location(1) alpha: f32,
}

struct VertexOutput {
    @builtin(position) clip: vec4f,
    @location(0) alpha: f32,
}

@group(0) @binding(0) var<uniform> world: World;

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip = world.local_to_ndc * world.world_to_local * vec4f(in.position, 1.0);
    out.alpha = in.alpha;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4f {
    return vec4f(1.0, 1.0, 1.0, in.alpha);
}
