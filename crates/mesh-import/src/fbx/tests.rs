use glam::Vec3;

use super::read;
use crate::scene::LightKind;

const SCENE: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
}
GlobalSettings:  {
	Version: 1000
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",2
		P: "UpAxisSign", "int", "Integer", "",1
		P: "FrontAxis", "int", "Integer", "",1
		P: "FrontAxisSign", "int", "Integer", "",-1
		P: "CoordAxis", "int", "Integer", "",0
		P: "CoordAxisSign", "int", "Integer", "",1
		P: "UnitScaleFactor", "double", "Number", "",1
	}
}
Objects:  {
	Geometry: 10, "Geometry::Shape", "Mesh" {
		Vertices: *15 {
			a: 0,0,0,100,0,0,100,100,0,0,100,0,50,50,100
		}
		PolygonVertexIndex: *7 {
			a: 0,1,2,-4,0,1,-5
		}
		LayerElementMaterial: 0 {
			MappingInformationType: "ByPolygon"
			ReferenceInformationType: "IndexToDirect"
			Materials: *2 {
				a: 0,1
			}
		}
	}
	Model: 20, "Model::Parent", "Null" {
		Properties70:  {
			P: "RotationActive", "bool", "", "",1
			P: "PreRotation", "Vector3D", "Vector", "",0,0,90
			P: "Lcl Translation", "Lcl Translation", "", "A",200,0,0
		}
	}
	Model: 21, "Model::Shape", "Mesh" {
	}
	Model: 22, "Model::Lamp", "Light" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A",0,0,300
		}
	}
	Model: 23, "Model::View", "Camera" {
	}
	NodeAttribute: 30, "NodeAttribute::", "Light" {
		Properties70:  {
			P: "LightType", "enum", "", "",2
			P: "Color", "Color", "", "A",1,0.5,0.5
			P: "Intensity", "Number", "", "A",200
			P: "OuterAngle", "Number", "", "A",60
		}
	}
	NodeAttribute: 31, "NodeAttribute::", "Camera" {
		Properties70:  {
			P: "FocalLength", "Number", "", "A",35
			P: "FilmHeight", "Number", "", "A",0.945
		}
	}
	Material: 40, "Material::Red", "" {
		ShadingModel: "phong"
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A",1,0,0
			P: "Shininess", "double", "Number", "",48
		}
	}
	Material: 41, "Material::Leaves.DoubleSided", "" {
		ShadingModel: "lambert"
		Properties70:  {
			P: "DiffuseColor", "Color", "", "A",0,1,0
			P: "EmissiveColor", "Color", "", "A",0.5,0.5,0
		}
	}
}
Connections:  {
	C: "OO",20,0
	C: "OO",21,20
	C: "OO",10,21
	C: "OO",40,21
	C: "OO",41,21
	C: "OO",22,0
	C: "OO",30,22
	C: "OO",23,0
	C: "OO",31,23
}
"#;

#[test]
fn reads_ascii_scene_with_axes_units_and_hierarchy() {
    let scene = read(SCENE.as_bytes(), None, "shape").expect("reads");
    assert!((scene.unit_scale - 0.01).abs() < 1e-6, "centimetres");
    assert_eq!(scene.meshes.len(), 1);
    let mesh = &scene.meshes[0];
    assert_eq!(mesh.primitives.len(), 2, "split by material");
    assert_eq!(mesh.triangle_count(), 3, "a quad and a triangle");
    assert_eq!(mesh.primitives[0].material, Some(0));
    assert_eq!(mesh.primitives[1].material, Some(1));

    let world = scene.world_transforms();
    let shape = scene
        .nodes
        .iter()
        .position(|node| node.mesh.is_some())
        .expect("a mesh node");
    let apex = world[shape].transform_point3(Vec3::new(50.0, 50.0, 100.0));
    assert!((apex.y - 100.0).abs() < 1e-3, "up is up: {apex}");
    let origin = world[shape].transform_point3(Vec3::ZERO);
    assert!(
        (origin - Vec3::new(200.0, 0.0, 0.0)).length() < 1e-3,
        "{origin}"
    );
    let x = world[shape].transform_vector3(Vec3::X);
    assert!((x - Vec3::NEG_Z).length() < 1e-4, "{x}");

    let red = &scene.materials[0];
    assert_eq!(&red.base_color[..3], &[1.0, 0.0, 0.0]);
    assert!((red.roughness - (2.0f32 / 50.0).sqrt()).abs() < 1e-4);
    let leaves = &scene.materials[1];
    assert!(leaves.double_sided, "the name says two-sided");
    assert_eq!(leaves.emissive, [0.5, 0.5, 0.0]);

    assert_eq!(scene.lights.len(), 1);
    let lamp = &scene.lights[0];
    assert_eq!(
        lamp.kind,
        LightKind::Spot {
            inner: 0.0,
            outer: 60.0
        }
    );
    assert_eq!(lamp.color, [1.0, 0.5, 0.5]);
    assert!((lamp.intensity - 2.0).abs() < 1e-6);
    let shine = world[lamp.node]
        .transform_vector3(lamp.direction)
        .normalize();
    assert!((shine - Vec3::Z).length() < 1e-4, "{shine}");

    assert_eq!(scene.cameras.len(), 1);
    let fov = scene.cameras[0].fov;
    assert!((fov - 37.85).abs() < 0.1, "{fov}");
}

#[test]
fn fbx_accepts_binary_and_ascii_and_rejects_garbage() {
    assert!(read(b"not an fbx", None, "x").is_err());
    assert!(super::is_fbx(b"Kaydara FBX Binary  \0\x1a\0"));
    assert!(super::is_fbx(SCENE.as_bytes()));
}

#[test]
fn light_enable_exposure_and_shadow_aliases_are_applied() {
    let text = SCENE.replace(
        "P: \"Intensity\", \"Number\", \"\", \"A\",200",
        "P: \"Intensity\", \"Number\", \"\", \"A\",200\nP: \"Exposure\", \"Number\", \"\", \"\",2\nP: \"CastShadow\", \"bool\", \"\", \"\",0",
    );
    let scene = read(text.as_bytes(), None, "Light").unwrap();
    assert_eq!(scene.lights[0].intensity, 8.0);
    assert!(!scene.lights[0].shadows);
    let text = text.replace(
        "P: \"Exposure\"",
        "P: \"CastLight\", \"bool\", \"\", \"\",0\nP: \"Exposure\"",
    );
    let scene = read(text.as_bytes(), None, "Disabled").unwrap();
    assert_eq!(scene.lights[0].intensity, 0.0);
}

#[test]
fn unkeyed_channels_preserve_model_defaults() {
    let text = SCENE
        .replace(
            "Objects:  {",
            r#"Objects: {
        AnimationCurveNode: 100, "AnimCurveNode::Scale", "" { }
        AnimationCurve: 101, "AnimCurve::ScaleX", "" {
            KeyTime: *1 { a: 0 }
            KeyValueFloat: *1 { a: 2 }
        }
    "#,
        )
        .replace(
            "Connections:  {",
            r#"Connections: {
        C: "OP",100,21,"Lcl Scaling"
        C: "OP",101,100,"d|X"
    "#,
        );
    let scene = read(text.as_bytes(), None, "animated").unwrap();
    let shape = scene.nodes.iter().find(|n| n.name == "Shape").unwrap();
    assert_eq!(shape.transform.x_axis.truncate().length(), 2.0);
    assert_eq!(shape.transform.y_axis.truncate().length(), 1.0);
    assert_eq!(shape.transform.z_axis.truncate().length(), 1.0);
}

#[test]
fn textured_fbx_keeps_tint_emission_factors_and_pbr_values() {
    let dir = asterune_testkit::scratch("fbx-material-factors");
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 255, 255]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(dir.join("white.png"), bytes.into_inner()).unwrap();
    let text = SCENE
        .replace(
            "Objects:  {",
            r#"Objects: {
        Texture: 90, "Texture::Colour", "" { RelativeFilename: "white.png" }
    "#,
        )
        .replace(
            "ShadingModel: \"phong\"\n\t\tProperties70:  {",
            r#"ShadingModel: "phong"
        Properties70: {
            P: "Roughness", "double", "", "",0.7
            P: "Metalness", "double", "", "",0.8
            P: "EmissiveColor", "Color", "", "",0.5,0.25,0.125
            P: "EmissiveFactor", "double", "", "",2
        "#,
        )
        .replace(
            "Connections:  {",
            r#"Connections: {
        C: "OP",90,40,"DiffuseColor"
        C: "OP",90,40,"EmissiveColor"
    "#,
        );
    let scene = read(text.as_bytes(), Some(&dir), "factors").unwrap();
    let material = &scene.materials[0];
    assert_eq!(material.base_color, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(material.emissive, [1.0, 0.5, 0.25]);
    assert_eq!(material.emissive_average, Some([1.0, 0.5, 0.25]));
    assert_eq!((material.roughness, material.metallic), (0.7, 0.8));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn vertex_colors_follow_corners() {
    let painted = |colors: &str, opacity: &str| {
        let text = SCENE
            .replace(
                "LayerElementMaterial: 0 {",
                &format!("{colors}\n\t\tLayerElementMaterial: 0 {{"),
            )
            .replace(
                "P: \"Shininess\", \"double\", \"Number\", \"\",48",
                &format!("P: \"Opacity\", \"double\", \"Number\", \"\",{opacity}"),
            );
        let scene = read(text.as_bytes(), None, "painted").unwrap();
        assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
        let mesh = scene.meshes.into_iter().next().unwrap();
        let corners = |primitive: crate::scene::Primitive| -> Vec<[f32; 4]> {
            let hundredths = |channel: f32| (channel * 100.0).round() / 100.0;
            let color = |at: &u32| primitive.colors[*at as usize].map(hundredths);
            if primitive.colors.is_empty() {
                return Vec::new();
            }
            primitive.indices.iter().map(color).collect()
        };
        mesh.primitives.into_iter().map(corners).collect::<Vec<_>>()
    };
    let layer = |mapping: &str, values: &str| {
        format!(
            r#"LayerElementColor: 0 {{
                MappingInformationType: "{mapping}"
                ReferenceInformationType: "IndexToDirect"
                Colors: *16 {{ a: 1,0,0,1, 0,0.5,0,1, 0,0,1,0.5, 1,1,1,1 }}
                ColorIndex: *{} {{ a: {values} }}
            }}"#,
            values.split(',').count()
        )
    };
    let (red, green, white) = ([1.0, 0.0, 0.0, 1.0], [0.0, 0.21, 0.0, 1.0], [1.0; 4]);
    let blue = |alpha: f32| [0.0, 0.0, 1.0, alpha];
    let quad = |alpha: f32| vec![red, green, blue(alpha), red, blue(alpha), white];

    let by_corner = layer("ByPolygonVertex", "0,1,2,3,3,3,3");
    assert_eq!(painted(&by_corner, "0.5"), [quad(0.5), vec![]]);
    assert_eq!(
        painted(&by_corner, "1")[0],
        quad(1.0),
        "opaque has no alpha"
    );
    let by_point = layer("ByVertice", "0,1,2,3,3");
    assert_eq!(
        painted(&by_point, "1"),
        [quad(1.0), vec![red, green, white]]
    );
    let all_white = layer("ByPolygonVertex", "3,3,3,3,3,3,3");
    assert!(painted(&all_white, "1").iter().all(Vec::is_empty));
}

const RIG: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
}
Objects:  {
	Geometry: 10, "Geometry::Strip", "Mesh" {
		Vertices: *18 {
			a: 0,0,0, 10,0,0, 0,100,0, 10,100,0, 0,200,0, 10,200,0
		}
		PolygonVertexIndex: *8 {
			a: 0,1,3,-3,2,3,5,-5
		}
	}
	Geometry: 11, "Geometry::Wide", "Shape" {
		Indexes: *2 {
			a: 4,5
		}
		Vertices: *6 {
			a: -20,0,0, 20,0,0
		}
	}
	Model: 20, "Model::Strip", "Mesh" {
	}
	Model: 21, "Model::Low", "LimbNode" {
	}
	Model: 22, "Model::High", "LimbNode" {
		Properties70:  {
			P: "Lcl Translation", "Lcl Translation", "", "A",0,100,0
			P: "Lcl Rotation", "Lcl Rotation", "", "A",0,0,90
		}
	}
	Deformer: 30, "Deformer::Skin", "Skin" {
	}
	Deformer: 31, "SubDeformer::Low", "Cluster" {
		Indexes: *4 {
			a: 0,1,2,3
		}
		Weights: *4 {
			a: 1,1,0.25,0.25
		}
		Transform: *16 {
			a: 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1
		}
		TransformLink: *16 {
			a: 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1
		}
	}
	Deformer: 32, "SubDeformer::High", "Cluster" {
		Indexes: *4 {
			a: 2,3,4,5
		}
		Weights: *4 {
			a: 0.75,0.75,1,1
		}
		Transform: *16 {
			a: 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,-100,0,1
		}
		TransformLink: *16 {
			a: 1,0,0,0, 0,1,0,0, 0,0,1,0, 0,100,0,1
		}
	}
	Deformer: 40, "Deformer::Shapes", "BlendShape" {
	}
	Deformer: 41, "SubDeformer::Wide", "BlendShapeChannel" {
		DeformPercent: 40
	}
	AnimationStack: 50, "AnimStack::Rig|Bend", "" {
	}
	AnimationLayer: 51, "AnimLayer::Base", "" {
	}
	AnimationCurveNode: 52, "AnimCurveNode::R", "" {
		Properties70:  {
			P: "d|X", "Number", "", "A",0
			P: "d|Y", "Number", "", "A",0
			P: "d|Z", "Number", "", "A",0
		}
	}
	AnimationCurve: 53, "AnimCurve::", "" {
		KeyTime: *2 {
			a: 0,46186158000
		}
		KeyValueFloat: *2 {
			a: 0,90
		}
		KeyAttrFlags: *1 {
			a: 4
		}
		KeyAttrDataFloat: *4 {
			a: 0,0,0,0
		}
		KeyAttrRefCount: *1 {
			a: 2
		}
	}
}
Connections:  {
	C: "OO",20,0
	C: "OO",21,0
	C: "OO",22,21
	C: "OO",10,20
	C: "OO",30,10
	C: "OO",31,30
	C: "OO",21,31
	C: "OO",32,30
	C: "OO",22,32
	C: "OO",40,10
	C: "OO",41,40
	C: "OO",11,41
	C: "OO",51,50
	C: "OO",52,51
	C: "OP",52,22,"Lcl Rotation"
	C: "OP",53,52,"d|Z"
}
"#;

#[test]
fn skin_weights_follow_control_points() {
    let scene = read(RIG.as_bytes(), None, "rig").expect("reads");
    let names: Vec<&str> = scene.skins[0]
        .joints
        .iter()
        .map(|joint| scene.nodes[*joint].name.as_str())
        .collect();
    assert_eq!(names, ["Low", "High"]);
    let strip = &scene.meshes[0].primitives[0];
    assert_eq!(strip.positions.len(), strip.weights.len());
    for (at, position) in strip.positions.iter().enumerate() {
        let share = |bone: u16| -> f32 {
            (0..4)
                .filter(|lane| strip.joints[at][*lane] == bone)
                .map(|lane| strip.weights[at][lane])
                .sum()
        };
        let high = match position.y {
            y if y < 50.0 => 0.0,
            y if y < 150.0 => 0.75,
            _ => 1.0,
        };
        assert_eq!((share(0), share(1)), (1.0 - high, high), "{position}");
    }
}

#[test]
fn bones_preserve_bind_pose() {
    let scene = read(RIG.as_bytes(), None, "rig").expect("reads");
    let world = scene.world_transforms();
    let skin = &scene.skins[0];
    for (joint, inverse_bind) in skin.joints.iter().zip(&skin.inverse_bind) {
        let moved = world[*joint] * *inverse_bind;
        assert!(
            moved.abs_diff_eq(glam::Mat4::IDENTITY, 1e-4),
            "{} bends the mesh at rest: {moved}",
            scene.nodes[*joint].name
        );
    }
}

#[test]
fn animation_take_rotates_bone() {
    let scene = read(RIG.as_bytes(), None, "rig").expect("reads");
    let plan = crate::plan::plan(&scene, &crate::ImportOptions::default()).expect("plans");
    let clip = &plan.clips[0];
    assert_eq!((clip.name.as_str(), clip.length), ("Bend", 1.0));
    assert_eq!(clip.tracks.len(), 1, "only High moves");
    let track = &clip.tracks[0];
    assert_eq!(plan.skeleton.unwrap().bones[track.bone].name, "High");
    for (time, (_, rotation)) in clip.times.iter().zip(&track.keys) {
        let wanted = glam::Quat::from_rotation_z(time * std::f32::consts::FRAC_PI_2);
        assert!(rotation.angle_between(wanted) < 2e-3, "{time}: {rotation}");
    }
}

#[test]
fn curves_ease_and_hold_between_keys() {
    for (flags, out, into, wanted) in [
        (0x2, 0, 0, 0.0),
        (0x102, 0, 0, 90.0),
        (0x4, 0, 0, 22.5),
        (0x408, 0, 0, 14.0625),
        (0x408, 90, 180, 18.28125),
    ] {
        let text = RIG
            .replace("a: 4\n", &format!("a: {flags}\n"))
            .replace("a: 0,0,0,0\n", &format!("a: {out},{into},0,0\n"));
        let tree = super::tree::parse_ascii(&text).expect("parses");
        let document = super::document::Document::new(&tree);
        let takes = super::animation::takes(&document).expect("reads").takes;
        let turned = takes[0].values(22, 0.25)["Lcl Rotation"].z;
        assert!((turned - wanted).abs() < 1e-6, "{flags:#x}: {turned}");
    }
}

#[test]
fn blend_shapes_become_morph_targets() {
    let scene = read(RIG.as_bytes(), None, "rig").expect("reads");
    let strip = &scene.meshes[0].primitives[0];
    let [wide] = &strip.morphs[..] else {
        panic!("one shape: {}", strip.morphs.len());
    };
    assert_eq!((wide.name.as_str(), wide.weight), ("Wide", 0.4));
    for (position, delta) in strip.positions.iter().zip(&wide.deltas) {
        let wanted = match (position.x, position.y) {
            (x, y) if y > 150.0 && x > 5.0 => Vec3::X * 20.0,
            (_, y) if y > 150.0 => Vec3::X * -20.0,
            _ => Vec3::ZERO,
        };
        assert_eq!(*delta, wanted, "{position}");
    }
}
