struct Camera {
    view: mat4x4<f32>,
    projection: mat4x4<f32>,
    light: vec4<f32>,
    viewport: vec4<f32>,
    eye: vec4<f32>,
}

@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var base_color: texture_2d<f32>;
@group(1) @binding(1) var base_sampler: sampler;
@group(1) @binding(2) var<uniform> material: vec4<f32>;
@group(1) @binding(3) var<storage, read> splat_geometry: array<f32>;
@group(1) @binding(4) var<storage, read> splat_order: array<vec2<u32>>;
@group(1) @binding(5) var<storage, read> splat_harmonics: array<u32>;

struct Pose {
    world: mat4x4<f32>,
    normal: mat4x4<f32>,
}
@group(2) @binding(0) var<storage, read> poses: array<Pose>;

struct Surface {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) view_direction: vec3<f32>,
}

@vertex
fn mesh_vertex(@location(0) position: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) color: vec4<f32>, @location(3) uv: vec2<f32>, @builtin(instance_index) node: u32) -> Surface {
    var out: Surface;
    let view_position = camera.view * poses[node].world * vec4(position, 1.0);
    out.position = camera.projection * view_position;
    out.normal = (poses[node].normal * vec4(normal, 0.0)).xyz;
    out.color = color;
    out.uv = uv;
    out.view_direction = -view_position.xyz;
    return out;
}

@fragment
fn mesh_fragment(input: Surface, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let albedo = input.color * textureSample(base_color, base_sampler, input.uv);
    if material.w == 1.0 && albedo.a < material.z {
        discard;
    }
    let world_normal = normalize(input.normal + vec3(0.00001, 0.0, 0.0));
    let normal = (camera.view * vec4(world_normal, 0.0)).xyz * select(-1.0, 1.0, front);
    let light = normalize((camera.view * vec4(camera.light.xyz, 0.0)).xyz);
    let directional = max(dot(normal, light), 0.0);
    let diffuse = albedo.rgb * (camera.light.w + directional * (1.1 - camera.light.w)) * (1.0 - 0.35 * material.y);
    let half_dir = normalize(light + normalize(input.view_direction));
    let sharpness = mix(96.0, 5.0, material.x);
    let fresnel = mix(vec3(0.04), albedo.rgb, material.y);
    let specular = fresnel * pow(max(dot(normal, half_dir), 0.0), sharpness) * directional;
    let srgb = pow(max(diffuse + specular, vec3(0.0)), vec3(1.0 / 2.2));
    return vec4(srgb, select(1.0, albedo.a, material.w == 2.0));
}

struct Gaussian {
    @builtin(position) position: vec4<f32>,
    @location(0) coordinate: vec2<f32>,
    @location(1) color: vec4<f32>,
}

fn rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
}

fn project_axis(axis: vec3<f32>, center: vec4<f32>) -> vec2<f32> {
    let delta = camera.projection * camera.view * vec4(axis, 0.0);
    return (delta.xy - center.xy * delta.w / center.w) / center.w;
}

fn directional_light(point: u32, position: vec3<f32>) -> vec3<f32> {
    let degree = u32(camera.eye.w);
    if degree == 0u {
        return vec3(0.0);
    }
    let row = point * u32(camera.viewport.z);
    let quantization = bitcast<f32>(splat_harmonics[row]);
    let d = normalize(position - camera.eye.xyz);
    let x = d.x;
    let y = d.y;
    let z = d.z;
    let xx = x * x;
    let yy = y * y;
    let zz = z * z;
    // Real spherical harmonics in ascending degree and order, with the DC term
    // already present in the base color. SPZ and training PLY share this basis.
    let basis = array(
        -0.488603 * y, 0.488603 * z, -0.488603 * x,
        1.092548 * x * y, -1.092548 * y * z, 0.315392 * (3.0 * zz - 1.0),
        -1.092548 * z * x, 0.546274 * (xx - yy),
        -0.590044 * y * (3.0 * xx - yy), 2.890611 * x * y * z,
        -0.457046 * y * (5.0 * zz - 1.0), 0.373176 * z * (5.0 * zz - 3.0),
        -0.457046 * x * (5.0 * zz - 1.0), 1.445306 * z * (xx - yy),
        -0.590044 * x * (xx - 3.0 * yy),
    );
    let count = degree * (degree + 2u);
    var color = vec3(0.0);
    for (var i = 0u; i < count; i++) {
        let encoded = unpack4x8unorm(splat_harmonics[row + i + 1u]).xyz;
        color += (encoded * 255.0 - 128.0) * (basis[i] * quantization);
    }
    return color;
}

@vertex
fn splat_vertex(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) instance: u32,
) -> Gaussian {
    let point = splat_order[instance].y;
    let at = point * 14u;
    let position = vec3(splat_geometry[at], splat_geometry[at + 1u], splat_geometry[at + 2u]);
    let scale = vec3(splat_geometry[at + 3u], splat_geometry[at + 4u], splat_geometry[at + 5u]);
    let rotation = vec4(splat_geometry[at + 6u], splat_geometry[at + 7u], splat_geometry[at + 8u], splat_geometry[at + 9u]);
    let color = vec4(splat_geometry[at + 10u], splat_geometry[at + 11u], splat_geometry[at + 12u], splat_geometry[at + 13u]);
    let corners = array(
        vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0),
        vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(1.0, 1.0),
    );
    let xy = corners[index] * 3.0;
    let p = camera.projection * camera.view * vec4(position, 1.0);
    var out: Gaussian;
    out.coordinate = xy;
    out.color = vec4(clamp(color.rgb + directional_light(point, position), vec3(0.0), vec3(1.0)), color.a);
    if p.w <= 0.03 {
        out.position = vec4(3.0, 3.0, 2.0, 1.0);
        return out;
    }
    let x = project_axis(rotate(rotation, vec3(scale.x, 0.0, 0.0)), p);
    let y = project_axis(rotate(rotation, vec3(0.0, scale.y, 0.0)), p);
    let z = project_axis(rotate(rotation, vec3(0.0, 0.0, scale.z)), p);
    // Factor the projected 2D covariance to map the unit Gaussian onto the viewport.
    let xx = x.x * x.x + y.x * y.x + z.x * z.x + camera.viewport.x;
    let yy = x.y * x.y + y.y * y.y + z.y * z.y + camera.viewport.y;
    let covariance = x.x * x.y + y.x * y.y + z.x * z.y;
    let diag = sqrt(xx);
    let cross_term = covariance / diag;
    let offset = vec2(diag * xy.x, cross_term * xy.x + sqrt(max(yy - cross_term * cross_term, 0.0)) * xy.y);
    out.position = vec4(p.xy + p.w * offset, p.zw);
    return out;
}

@fragment
fn splat_fragment(input: Gaussian) -> @location(0) vec4<f32> {
    let radius = dot(input.coordinate, input.coordinate);
    if radius > 9.0 {
        discard;
    }
    return vec4(input.color.rgb, input.color.a * exp(-0.5 * radius));
}
