struct Options {
    eye_axis: vec4<f32>,
    count: u32,
    step: u32,
    partitions: u32,
    shift: u32,
}

@group(0) @binding(0) var<uniform> opt: Options;
@group(0) @binding(1) var<storage, read> vertices: array<f32>;
@group(0) @binding(2) var<storage, read> input: array<vec2<u32>>;
@group(0) @binding(3) var<storage, read_write> output: array<vec2<u32>>;
@group(0) @binding(4) var<storage, read_write> prefix: array<u32>;
@group(0) @binding(5) var<storage, read_write> chunks: array<u32>;
@group(0) @binding(6) var<storage, read_write> totals: array<u32>;

const LANES = 128u;
const BINS = 16u;
const WORDS = LANES / 32u;

@compute @workgroup_size(128)
fn seed(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x < opt.count {
        let source = id.x * opt.step;
        let at = source * 14u;
        let position = vec3(vertices[at], vertices[at + 1u], vertices[at + 2u]);
        let depth = bitcast<u32>(dot(position, opt.eye_axis.xyz));
        let flip = select(0x80000000u, 0xffffffffu, (depth & 0x80000000u) != 0u);
        output[id.x] = vec2(depth ^ flip, source);
    }
}

// A 128-bit ballot per digit lets each lane count earlier matching keys. This
// keeps the radix pass stable on adapters with any subgroup width.
var<workgroup> ballots: array<atomic<u32>, 64>;
var<workgroup> bin_bases: array<u32, 16>;
var<workgroup> lane_totals: array<u32, 128>;

fn vote(lane: u32, index: u32) -> u32 {
    if lane < BINS * WORDS {
        atomicStore(&ballots[lane], 0u);
    }
    workgroupBarrier();
    var bin = 0u;
    if index < opt.count {
        bin = (input[index].x >> opt.shift) & 15u;
        atomicOr(&ballots[bin * WORDS + lane / 32u], 1u << (lane % 32u));
    }
    workgroupBarrier();
    return bin;
}

@compute @workgroup_size(128)
fn histogram(@builtin(local_invocation_index) lane: u32, @builtin(workgroup_id) group: vec3<u32>) {
    _ = vote(lane, group.x * LANES + lane);
    if lane < BINS {
        var count = 0u;
        for (var word = 0u; word < WORDS; word++) {
            count += countOneBits(atomicLoad(&ballots[lane * WORDS + word]));
        }
        prefix[lane * opt.partitions + group.x] = count;
    }
}

fn chunk_length() -> u32 {
    return (opt.partitions + LANES - 1u) / LANES;
}

@compute @workgroup_size(128)
fn scan(@builtin(local_invocation_index) lane: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let length = chunk_length();
    let first = lane * length;
    let end = min(first + length, opt.partitions);
    var sum = 0u;
    for (var p = first; p < end; p++) {
        let i = group.x * opt.partitions + p;
        let n = prefix[i];
        prefix[i] = sum;
        sum += n;
    }
    lane_totals[lane] = sum;
    workgroupBarrier();
    if lane == 0u {
        var total = 0u;
        for (var j = 0u; j < LANES; j++) {
            chunks[group.x * LANES + j] = total;
            total += lane_totals[j];
        }
        totals[group.x] = total;
    }
}

@compute @workgroup_size(128)
fn scatter(@builtin(local_invocation_index) lane: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let index = group.x * LANES + lane;
    let bin = vote(lane, index);
    if lane < BINS {
        var base = 0u;
        for (var b = 0u; b < lane; b++) {
            base += totals[b];
        }
        bin_bases[lane] = base;
    }
    workgroupBarrier();
    if index < opt.count {
        var earlier = 0u;
        let word = lane / 32u;
        for (var j = 0u; j < word; j++) {
            earlier += countOneBits(atomicLoad(&ballots[bin * WORDS + j]));
        }
        let mask = (1u << (lane % 32u)) - 1u;
        earlier += countOneBits(atomicLoad(&ballots[bin * WORDS + word]) & mask);
        let dst = bin_bases[bin] + chunks[bin * LANES + group.x / chunk_length()]
            + prefix[bin * opt.partitions + group.x] + earlier;
        output[dst] = input[index];
    }
}
