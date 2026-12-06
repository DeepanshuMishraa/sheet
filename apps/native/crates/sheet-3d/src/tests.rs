use std::io::Cursor;

use crate::{Asset, Kind, Scene};

fn splat_bytes(bytes: &mut Vec<u8>, position: [f32; 3], scale: f32, rgba: [u8; 4]) {
    bytes.extend(
        position
            .into_iter()
            .chain([scale; 3])
            .flat_map(f32::to_le_bytes),
    );
    bytes.extend(rgba);
    bytes.extend([255, 128, 128, 128]);
}

fn gpu() -> Option<rune::render::Gpu> {
    use rune::render::Gpu;
    match Gpu::try_new(Gpu::instance(), None) {
        Ok(gpu) => Some(gpu),
        Err(_) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => None,
        Err(error) => panic!("GPU: {error}"),
    }
}

fn rgba_at(frame: &rune::Pixels, x: usize, y: usize) -> [u8; 4] {
    let index = (y * frame.size().0 as usize + x) * 4;
    frame.rgba()[index..index + 4]
        .try_into()
        .expect("test pixel")
}

#[test]
fn splat_radix_sort_composites_front_to_back_consistently_across_partitions() {
    let Some(gpu) = gpu() else { return };
    let mut bytes = Vec::new();
    splat_bytes(&mut bytes, [0.0, 0.0, 0.5], 0.25, [0, 0, 255, 220]);
    for i in 0..255 {
        let z = (i as f32 - 127.0) / 250.0;
        splat_bytes(&mut bytes, [0.0, 0.6, z], 0.001, [0, 255, 0, 255]);
    }
    splat_bytes(&mut bytes, [0.0, 0.0, -0.5], 0.25, [255, 0, 0, 220]);
    let mut asset = Asset {
        id: "splat-depth-test".into(),
        kind: Kind::Splat,
        params: Default::default(),
    };
    let mut renderer = crate::Renderer::new(&gpu);
    let mut draw = |yaw| {
        asset.params.camera.orbit = [yaw, 0.0];
        renderer
            .render(&asset, (128.0, 128.0), 1.0, 0.0, &|_| Some(bytes.clone()))
            .expect("render depth")
    };
    let first = draw(0.0);
    let turned = draw(180.0);
    let restart = draw(0.0);
    let [r, _, b, _] = rgba_at(&first, 64, 94);
    assert!(
        i16::from(b) - i16::from(r) > 20,
        "blue is near the camera: {r}, {b}"
    );
    let [r, _, b, _] = rgba_at(&turned, 64, 94);
    assert!(
        i16::from(r) - i16::from(b) > 20,
        "red is near the reversed camera: {r}, {b}"
    );
    assert_eq!(first.rgba(), restart.rgba());
}

#[test]
fn ply_spherical_harmonics_contribute_directional_color() {
    let Some(gpu) = gpu() else { return };
    let content = format!(
        "ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\n{}end_header\n0 0 0 0.8 0 0 0 0 0 0 0 0\n",
        (0..9)
            .map(|i| format!("property float f_rest_{i}\n"))
            .collect::<String>()
    );
    let mut asset = Asset {
        id: "splat-color-test".into(),
        kind: Kind::Splat,
        params: Default::default(),
    };
    let mut renderer = crate::Renderer::new(&gpu);
    let mut draw = |elevation, degree| {
        asset.params.camera.orbit = [0.0, elevation];
        asset.params.sh_degree = degree;
        let pixels = renderer
            .render(&asset, (96.0, 96.0), 1.0, 0.0, &|_| {
                Some(content.as_bytes().to_vec())
            })
            .expect("render directional color");
        rgba_at(&pixels, 48, 48)
    };
    let from_above = draw(35.0, 3);
    let from_below = draw(-35.0, 3);
    assert!(from_above[0] > from_below[0] + 20);
    assert_eq!(draw(35.0, 0)[0], draw(-35.0, 0)[0]);
}

#[test]
#[ignore = "requires a public Gaussian input via SHEET_TEST_SPLAT and a GPU"]
fn public_splat_scene_orbits() {
    let gpu = gpu().expect("GPU");
    let bytes =
        std::fs::read(std::env::var_os("SHEET_TEST_SPLAT").expect("sample PLY")).expect("read PLY");
    let mut asset = Asset {
        id: "public-splat".into(),
        kind: Kind::Splat,
        params: Default::default(),
    };
    let mut renderer = crate::Renderer::new(&gpu);
    let mut draw = |yaw| {
        asset.params.camera.orbit = [yaw, 12.0];
        renderer
            .render(&asset, (256.0, 256.0), 1.0, 0.0, &|_| Some(bytes.clone()))
            .expect("render public scene")
    };
    let first = draw(0.0);
    assert!(
        first
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 16)
            .count()
            > 300
    );
    assert_ne!(first.rgba(), draw(30.0).rgba());
    assert_eq!(first.rgba(), draw(0.0).rgba());
}

#[test]
#[ignore = "GPU benchmark with a generated 2 million point cloud"]
fn bench_two_million_splats() {
    use std::time::Instant;
    let gpu = gpu().expect("GPU");
    let mut bytes = Vec::with_capacity(64_000_000);
    for index in 0..2_000_000_u32 {
        let sample =
            |factor: u32| (index.wrapping_mul(factor) >> 9) as f32 / 8_388_608.0 * 2.0 - 1.0;
        splat_bytes(
            &mut bytes,
            [
                sample(0x9e37_79b9),
                sample(0x94d0_49bb),
                sample(0xbf58_476d),
            ],
            0.003,
            [125, 180, 255, 110],
        );
    }
    let mut asset = Asset {
        id: "benchmark-2m-splats".into(),
        kind: Kind::Splat,
        params: Default::default(),
    };
    let mut renderer = crate::Renderer::new(&gpu);
    let mut draw = |asset: &Asset| {
        renderer
            .render(asset, (512.0, 320.0), 1.0, 0.0, &|_| Some(bytes.clone()))
            .expect("render splats")
    };
    draw(&asset);
    for (label, budget, orbit) in [
        ("unchanged camera, full detail", 2_000_000, false),
        ("moving camera, full detail", 2_000_000, true),
        ("moving camera, drag budget", 350_000, true),
    ] {
        asset.params.point_budget = budget;
        let mut samples = Vec::new();
        for sample in 0..12 {
            if orbit {
                asset.params.camera.orbit[0] += 3.0;
            }
            let start = Instant::now();
            std::hint::black_box(draw(&asset));
            let elapsed = start.elapsed().as_secs_f64() * 1e3;
            if sample >= 2 {
                samples.push(elapsed);
            }
        }
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "{label}: {:.2} ms median, {:.2} ms max, n={}",
            (samples[4] + samples[5]) * 0.5,
            samples[9],
            samples.len()
        );
    }
}

#[test]
fn spz_v4_streams_decode_with_bounded_point_count() {
    let streams = [
        vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![255; 2],
        vec![128; 6],
        vec![120; 6],
        [0xc0000000u32.to_le_bytes(); 2].concat(),
        [vec![192], vec![128; 17]].concat(),
    ];
    let packed: Vec<_> = streams
        .iter()
        .map(|s| zstd::stream::encode_all(Cursor::new(s), 1).expect("compress"))
        .collect();
    let mut bytes = vec![0; 32];
    bytes[..4].copy_from_slice(b"NGSP");
    bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
    bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
    bytes[12] = 1;
    bytes[13] = 12;
    bytes[15] = streams.len() as u8;
    bytes[16..20].copy_from_slice(&32u32.to_le_bytes());
    for (entry, plain) in packed.iter().zip(&streams) {
        bytes.extend(&(entry.len() as u64).to_le_bytes());
        bytes.extend(&(plain.len() as u64).to_le_bytes());
    }
    for entry in packed {
        bytes.extend(entry);
    }
    let Scene::Splats(cloud) = Scene::read(Kind::Splat, &bytes).expect("SPZ scene") else {
        panic!("splat scene")
    };
    let points = &cloud.points;
    assert_eq!(points.len(), 2);
    assert_eq!(points[0].position, [-1.0, 0.0, 0.0]);
    assert_eq!(points[1].position, [1.0, 0.0, 0.0]);
    assert_eq!(points[0].rotation, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(cloud.degree, 1);
    assert_eq!(cloud.harmonics[1].to_le_bytes(), [192, 128, 128, 0]);
    bytes.pop();
    assert!(Scene::read(Kind::Splat, &bytes).is_err());
}

#[test]
#[ignore = "requires a Khronos sample GLB via SHEET_TEST_GLTF"]
fn gltf_reference_model_renders_textured_pixels() {
    use rune::render::Gpu;
    let path = std::env::var_os("SHEET_TEST_GLTF").expect("set SHEET_TEST_GLTF");
    let bytes = std::fs::read(path).expect("read sample model");
    let Scene::Mesh(mesh) = Scene::read(Kind::Model, &bytes).expect("decode GLB") else {
        panic!("mesh")
    };
    assert!(
        mesh.primitives.iter().any(|p| p.texture.is_some()),
        "sample has an embedded texture"
    );
    let gpu = Gpu::try_new(Gpu::instance(), None).expect("GPU");
    let asset = Asset {
        id: "sample".into(),
        kind: Kind::Model,
        params: Default::default(),
    };
    let mut renderer = crate::Renderer::new(&gpu);
    let frame = renderer
        .render(&asset, (256.0, 256.0), 1.0, 0.0, &|_| Some(bytes.clone()))
        .expect("render texture");
    let pixels = frame.rgba();
    let visible: Vec<_> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 0)
        .collect();
    assert!(visible.len() > 100);
    assert!(
        visible.iter().any(|p| p[0].abs_diff(p[2]) > 25),
        "sample texture contributes color"
    );
}

/// One triangle under an animated parent. Independent channels exercise linear
/// translation, step scale and cubic quaternion interpolation through the same pose.
fn animated_triangle() -> Vec<u8> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;
    let positions: [f32; 9] = [-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0];
    let buffer = [
        positions.as_slice(),
        &[0.0, 2.0],
        &[0.0, 1.0],
        &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0],
        &[1.0, 1.0, 1.0, 0.5, 0.5, 0.5],
        &[
            0.0, 0.0, 0.0, 0.0, // first incoming tangent
            0.0, 0.0, 0.0, 1.0, // identity
            0.0, 0.0, 0.0, 0.0, // first outgoing tangent
            0.0, 0.0, 0.0, 0.0, // second incoming tangent
            0.0, 0.0, 1.0, 0.0, // 180 degrees around Z
            0.0, 0.0, 0.0, 0.0, // second outgoing tangent
        ],
    ];
    let mut data = Vec::new();
    let views: Vec<_> = buffer
        .iter()
        .map(|floats| {
            let offset = data.len();
            data.extend(floats.iter().flat_map(|n| n.to_le_bytes()));
            json!({"buffer":0,"byteOffset":offset,"byteLength":data.len()-offset})
        })
        .collect();
    serde_json::to_vec(&json!({
        "asset":{"version":"2.0"}, "scene":0, "scenes":[{"nodes":[0]}],
        "nodes":[{"children":[1]},{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
        "buffers":[{"byteLength":data.len(),"uri":format!("data:application/octet-stream;base64,{}",STANDARD.encode(data))}],
        "bufferViews":views,
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-1,-1,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[2]},
            {"bufferView":2,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]},
            {"bufferView":3,"componentType":5126,"count":2,"type":"VEC3"},
            {"bufferView":4,"componentType":5126,"count":2,"type":"VEC3"},
            {"bufferView":5,"componentType":5126,"count":6,"type":"VEC4"}
        ],
        "animations":[{"channels":[
            {"sampler":0,"target":{"node":0,"path":"translation"}},
            {"sampler":1,"target":{"node":0,"path":"scale"}},
            {"sampler":2,"target":{"node":1,"path":"rotation"}}
        ],"samplers":[
            {"input":1,"output":3,"interpolation":"LINEAR"},
            {"input":2,"output":4,"interpolation":"STEP"},
            {"input":1,"output":5,"interpolation":"CUBICSPLINE"}
        ]}]
    })).expect("encode fixture")
}

#[test]
fn gltf_rigid_clips_inherit_parent_motion_and_loop() {
    use glam::Vec3;
    let Scene::Mesh(mesh) = Scene::read(Kind::Model, &animated_triangle()).expect("model") else {
        panic!("mesh");
    };
    assert!(mesh.motion.animated());
    let child = mesh.primitives[0].node;
    let at = |time| mesh.motion.pose(time).worlds[child];
    assert_eq!(at(0.0).transform_point3(Vec3::ZERO), Vec3::ZERO);
    assert_eq!(at(2.0), at(0.0));
    assert_eq!(at(2.5), at(0.5));
    assert_eq!(
        at(0.5).transform_point3(Vec3::ZERO),
        Vec3::new(0.5, 0.0, 0.0)
    );
    assert!((at(0.5).transform_vector3(Vec3::X).length() - 1.0).abs() < 1e-5);
    assert!(
        at(1.0)
            .transform_vector3(Vec3::X)
            .abs_diff_eq(Vec3::Y * 0.5, 1e-5)
    );
    assert_eq!(at(1.0).transform_point3(Vec3::ZERO), Vec3::X);
}

#[test]
fn gltf_morph_deltas_are_applied_before_skinning() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use glam::Vec3;
    use serde_json::{Value, json};

    let mut gltf: Value = serde_json::from_slice(&animated_triangle()).expect("triangle fixture");
    let uri = gltf["buffers"][0]["uri"].as_str().expect("embedded buffer");
    let mut bytes = STANDARD
        .decode(uri.split_once(',').expect("base64 prefix").1)
        .expect("data");
    let mut append = |data: &[u8], component: u32, count: u32, kind: &str| {
        let views = gltf["bufferViews"].as_array_mut().expect("buffer views");
        let view = views.len();
        views.push(json!({"buffer":0,"byteOffset":bytes.len(),"byteLength":data.len()}));
        bytes.extend(data);
        let accessors = gltf["accessors"].as_array_mut().expect("accessors");
        let accessor = accessors.len();
        accessors
            .push(json!({"bufferView":view,"componentType":component,"count":count,"type":kind}));
        accessor
    };
    let joints = append(&[0; 12], 5121, 3, "VEC4");
    let weights = append(
        bytemuck::cast_slice(&[[1.0_f32, 0.0, 0.0, 0.0]; 3]),
        5126,
        3,
        "VEC4",
    );
    let morph = append(
        bytemuck::cast_slice(&[[0.0_f32, 1.0, 0.0]; 3]),
        5126,
        3,
        "VEC3",
    );
    let factors = append(bytemuck::cast_slice(&[0.0_f32, 1.0]), 5126, 2, "SCALAR");
    gltf["accessors"][morph]["min"] = json!([0, 1, 0]);
    gltf["accessors"][morph]["max"] = json!([0, 1, 0]);
    gltf["buffers"][0] = json!({"byteLength":bytes.len(),"uri":format!("data:application/octet-stream;base64,{}",STANDARD.encode(bytes))});
    gltf["nodes"] = json!([{"translation":[4,0,0],"mesh":0,"skin":0}, {"name":"Joint"}]);
    gltf["scenes"] = json!([{"nodes":[0,1]}]);
    gltf["skins"] = json!([{"joints":[1]}]);
    gltf["meshes"][0]["primitives"] = json!([{
        "attributes":{"POSITION":0,"JOINTS_0":joints,"WEIGHTS_0":weights},
        "targets":[{"POSITION":morph}]
    }]);
    gltf["animations"] = json!([{
        "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}},{"sampler":1,"target":{"node":0,"path":"weights"}}],
        "samplers":[{"input":1,"output":3},{"input":1,"output":factors}]
    }]);
    let source = serde_json::to_vec(&gltf).expect("fixture");
    let Scene::Mesh(mesh) = Scene::read(Kind::Model, &source).expect("deformable mesh") else {
        panic!("mesh");
    };
    let primitive = &mesh.primitives[0];
    let deformation = primitive.deform.as_ref().expect("morph and skin");
    let at = |time| {
        let pose = mesh.motion.pose(time);
        let projected = mesh.motion.render_node(primitive.node, Some(deformation));
        assert_eq!(pose.worlds[projected], glam::Mat4::IDENTITY);
        let vertices = mesh
            .motion
            .deform(&pose, primitive.node, deformation, &mesh.vertices);
        Vec3::from(vertices[0].position)
    };
    assert_eq!(at(0.0), Vec3::new(-1.0, -1.0, 0.0));
    assert_eq!(at(1.0), Vec3::new(0.0, -0.5, 0.0));
    assert_eq!(at(2.0), at(0.0));
}

#[test]
#[ignore = "requires Khronos samples and a GPU; see SHEET_TEST_GLTF_SKIN and SHEET_TEST_GLTF_MORPH"]
fn gltf_reference_skin_and_morph_move_in_native_frames() {
    use rune::render::Gpu;
    let gpu = Gpu::try_new(Gpu::instance(), None).expect("GPU");
    let mut renderer = crate::Renderer::new(&gpu);
    for key in ["SHEET_TEST_GLTF_SKIN", "SHEET_TEST_GLTF_MORPH"] {
        let bytes =
            std::fs::read(std::env::var_os(key).expect("sample file")).expect("read sample");
        let asset = Asset {
            id: key.into(),
            kind: Kind::Model,
            params: Default::default(),
        };
        let mut draw = |time| {
            renderer
                .render_with_clip_time(&asset, (160.0, 160.0), 1.0, 0.0, time, &|_| {
                    Some(bytes.clone())
                })
                .expect("native frame")
        };
        let before = draw(0.0);
        let other = draw(0.73);
        let restart = draw(0.0);
        let changed = before
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(other.rgba().as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
            .count();
        assert!(
            changed > 100,
            "{key} should deform, changed {changed} pixels"
        );
        assert_eq!(before.rgba(), restart.rgba());
    }
}

#[test]
#[ignore = "requires a GPU for native rendering"]
fn gltf_embedded_animation_moves_rendered_pixels() {
    use rune::render::Gpu;
    let gpu = Gpu::try_new(Gpu::instance(), None).expect("GPU");
    let asset = Asset {
        id: "animated-triangle".into(),
        kind: Kind::Model,
        params: crate::Params {
            camera: crate::Camera {
                orbit: [0.0, 0.0],
                ..Default::default()
            },
            ..Default::default()
        },
    };
    let bytes = animated_triangle();
    let mut renderer = crate::Renderer::new(&gpu);
    let mut draw = |time| {
        renderer
            .render_with_clip_time(&asset, (128.0, 128.0), 1.0, 0.0, time, &|_| {
                Some(bytes.clone())
            })
            .expect("frame")
    };
    let before = draw(0.0);
    let during = draw(1.0);
    let restart = draw(0.0);
    let centroid = |frame: rune::Pixels| {
        let (width, _) = frame.size();
        let (sum, count) = frame
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, pixel)| pixel[3] > 0)
            .fold((0, 0), |(sum, count), (i, _)| {
                (sum + i % width as usize, count + 1)
            });
        assert!(count > 50);
        sum / count
    };
    assert_eq!(before.rgba(), restart.rgba());
    assert!(centroid(during) > centroid(before) + 20);
}
