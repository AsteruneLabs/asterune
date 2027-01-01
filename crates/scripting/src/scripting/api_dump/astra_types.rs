#[derive(Clone, Debug, PartialEq)]
enum RustType {
    Named { name: String, args: Vec<RustType> },
    Tuple(Vec<RustType>),
    Ref(Box<RustType>),
}

fn split_top_level(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, byte) in input.bytes().enumerate() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' | b')' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(&input[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    if start < input.len() {
        parts.push(&input[start..]);
    }
    parts
        .into_iter()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

fn parse_rust_type(input: &str) -> RustType {
    let input = input.trim();

    if let Some(rest) = input.strip_prefix('&') {
        let rest = rest.trim_start();
        let rest = match rest.strip_prefix('\'') {
            Some(lifetime) => lifetime.split_once(' ').map(|(_, t)| t).unwrap_or(""),
            None => rest,
        };
        return RustType::Ref(Box::new(parse_rust_type(rest)));
    }

    if let Some(inner) = input.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        return RustType::Tuple(
            split_top_level(inner)
                .into_iter()
                .map(parse_rust_type)
                .collect(),
        );
    }

    let (head, args) = match input.find('<') {
        Some(open) if input.ends_with('>') => {
            let inner = &input[open + 1..input.len() - 1];
            (
                &input[..open],
                split_top_level(inner)
                    .into_iter()
                    .map(parse_rust_type)
                    .collect(),
            )
        }
        _ => (input, Vec::new()),
    };

    let name = head.rsplit("::").next().unwrap_or(head).trim().to_owned();
    RustType::Named { name, args }
}

fn render(node: &RustType) -> Result<String, String> {
    match node {
        RustType::Ref(inner) => render(inner),
        RustType::Tuple(items) if items.is_empty() => Ok(String::new()),
        RustType::Tuple(items) => {
            let rendered: Result<Vec<_>, _> = items.iter().map(render).collect();
            Ok(rendered?.join(", "))
        }
        RustType::Named { name, args } => render_named(name, args),
    }
}

fn render_named(name: &str, args: &[RustType]) -> Result<String, String> {
    match name {
        "Option" => {
            let inner = render(args.first().ok_or("Option without argument")?)?;
            return Ok(if inner.is_empty() || inner.starts_with("...") {
                inner
            } else {
                format!("{inner}?")
            });
        }
        "Variadic" => {
            let inner = render(args.first().ok_or("Variadic without argument")?)?;
            return Ok(format!(
                "...{}",
                if inner.is_empty() {
                    "any".to_owned()
                } else {
                    inner
                }
            ));
        }
        "Vec" | "VecDeque" => {
            let inner = render(args.first().ok_or("Vec without argument")?)?;
            return Ok(format!("{{{inner}}}"));
        }
        "HashMap" | "BTreeMap" => {
            let key = render(args.first().ok_or("map without key")?)?;
            let value = render(args.get(1).ok_or("map without value")?)?;
            return Ok(format!("{{[{key}]: {value}}}"));
        }
        "Result" => return render(args.first().ok_or("Result without argument")?),
        _ => {}
    }

    Ok(match name {
        "f32" | "f64" | "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32"
        | "u64" | "u128" | "usize" | "Integer" | "Number" | "LuaWhole32" => "number",
        "bool" => "boolean",
        "Buffer" => "buffer",
        "String" | "str" | "BString" | "LuaString" | "OsString" => "string",
        "char" => "string",

        "Value" | "AnyUserData" | "MultiValue" | "LuaShaderParameter" => "any",
        "Table" => "table",
        "Function" => "function",
        "Thread" => "thread",
        "Nil" => "nil",

        "LuaVec2" => "Vector2",
        "LuaVec3" => "Vector3",
        "LuaVec3int16" => "Vector3int16",
        "LuaUDim" | "LuaSpacing" => "UDim",
        "LuaUDim2" => "UDim2",
        "LuaGradientStops" => "{ ColorSequenceKeypoint }",
        "LuaHeldInput" => "EnumItem",
        "LuaRectArg" => "Rect",
        "LuaHeightRows" => "{ { number } }",
        "LuaGroundMaterial" => "EnumItem | string",
        "LuaTerrainLayer" => "TerrainLayer",
        "LuaTerrainRules" => "{ TerrainRule }",
        "LuaSculptOptions" => "table?",
        "LuaGenerateSettings" => "{ [string]: any }?",
        "LuaTraceSettings" => "{ SeaLevel: number?, Rivers: number?, LeastLand: number? }?",
        "LuaColor" => "Color",
        "LuaTransform" => "Transform",
        "LuaRay" => "Ray",
        "LuaRegion2" => "Region2",
        "LuaRegion3" => "Region3",
        "LuaRegion3int16" => "Region3int16",
        "LuaFaces" => "Faces",
        "LuaAxes" => "Axes",
        "LuaPhysicalProperties" | "PhysicalProperties" => "PhysicalProperties",
        "LuaOptionalPhysicalProperties" => "PhysicalProperties?",
        "LuaNumberRange" => "NumberRange",
        "LuaCornerRadii" => "{ number }",
        "LuaFontFace" => "Font",
        "LuaNumberSequence" => "NumberSequence",
        "LuaNumberSequenceKeypoint" => "NumberSequenceKeypoint",
        "LuaColorSequence" => "ColorSequence",
        "LuaColorSequenceKeypoint" => "ColorSequenceKeypoint",
        "LuaEnumItem"
        | "LuaAnimationPriority"
        | "LuaMaterial"
        | "LuaShape"
        | "LuaCharacterState"
        | "LuaEngineEnum" => "EnumItem",
        "LuaTweenInfo" => "TweenInfo",
        "LuaPathWaypoint" => "PathWaypoint",
        "LuaFont" => "Font",

        "LuaSignal" => "AstScriptSignal",
        "LuaConnection" => "AstScriptConnection",

        "LuaTreeInstance" => "Instance",
        "LuaObject" => "Object",
        "LuaCapability" => "Component",
        "LuaPlayer" => "Player",
        "LuaMouse" => "PlayerMouse",
        "LuaMovement" => "Movement",
        "LuaMovementGoal" => "MovementGoal",
        "LuaPathfindingLink" => "PathfindingLink",
        "LuaAnimationTrack" => "AnimationTrack",
        "LuaAnimationGraph" => "AnimationGraphPlayer",
        "LuaAnimationGraphLayer" => "AnimationGraphLayer",
        "LuaInputObject" => "InputObject",
        "LuaVrController" => "VRController",
        "LuaTween" => "Tween",
        "LuaPath" => "Path",
        "LuaPathRequest" => "PathRequest",
        "LuaTerrainJob" => "TerrainJob",
        "LuaScene" => "Scene",
        "LuaSceneHandle" => "SceneHandle",
        "LuaSettingsCategory" => "SettingsCategory",
        "LuaInputAction" => "InputActionObject",
        "LuaHttpStream" => "HttpStream",
        "LuaWebSocket" => "WebSocket",
        "LuaAudioStream" => "AudioStream",
        "LuaEditableImage" => "EditableImage",
        "LuaShaderEffect" => "ShaderEffect",
        "LuaSurfaceShader" => "SurfaceShader",
        "LuaParticleOperator" => "ParticleOperator",
        "LuaGuiShader" => "GuiShader",
        "LuaStore" => "Store",
        "LuaFilePath" => "FilePath",
        "LuaFileHandle" => "FileHandle",
        "LuaFileWatch" => "FileWatch",
        "LuaUdpSocket" => "UdpSocket",
        "LuaTcpSocket" => "TcpSocket",
        "LuaComponentDef" => "Component",
        "LuaComponentHandle" => "ComponentHandle",
        "LuaQuery" => "Query",
        "LuaSystemDefinition" => "SystemDefinition",
        "LuaEntityComponent" => "EntityComponent",
        "LuaEntityQuery" => "EntityQuery",
        "LuaSystemBuilder" => "EntitySystem",
        "LuaEventStream" => "EntityEvents",
        "LuaRecipe" => "EntityRecipe",
        "LuaRaycastParams" => "RaycastParams",
        "LuaOverlapParams" => "OverlapParams",
        "LuaRaycastResult" => "RaycastResult",
        "LuaRenderBinding" => "RenderBinding",
        "LuaRandom" => "Random",
        "LuaMesh" => "Mesh",
        "LuaDateTime" => "DateTime",
        "LuaRect" => "Rect",
        "LuaVec2int16" => "Vector2int16",
        "LuaTerrainRegion" => "TerrainRegion",

        "LuaGame" => "DataModel",
        "LuaWorld" => "World",
        "LuaPlayers" => "Players",
        "LuaTime" => "Time",
        "LuaAudio" => "Audio",
        "LuaTranslator" => "Translator",
        "LuaTestInput" => "TestInput",
        "LuaServiceObject" => "Instance",

        "InstanceId" => "Instance",
        "Vec3" => "Vector3",
        "Vec2" => "Vector2",

        unknown => return Err(unknown.to_owned()),
    }
    .to_owned())
}

pub fn astra_type(rust_type_name: &str) -> Result<String, String> {
    render(&parse_rust_type(rust_type_name))
}

pub fn astra_parameter_types(rust_type_name: &str) -> Result<Vec<String>, String> {
    match parse_rust_type(rust_type_name) {
        RustType::Tuple(items) => items.iter().map(render).collect(),
        other => {
            let rendered = render(&other)?;
            Ok(if rendered.is_empty() {
                Vec::new()
            } else {
                vec![rendered]
            })
        }
    }
}

pub fn astra_return_type(rust_type_name: &str) -> Result<Option<String>, String> {
    let rendered = astra_type(rust_type_name)?;
    Ok(if rendered.is_empty() {
        None
    } else {
        Some(rendered)
    })
}
