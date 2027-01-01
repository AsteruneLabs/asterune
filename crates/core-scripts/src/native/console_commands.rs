use asterune_game_core::instance::ClassId;
use asterune_game_core::reflection::{EnumValue, UDimValue, Variant};
use asterune_game_core::world_api::{Handle, Instance, Object, WorldEdit, WorldRead};

const LISTED: usize = 40;

pub fn resolve(read: &WorldRead, path: &str) -> Option<Handle<Instance>> {
    let mut segments = path.split('.').filter(|segment| !segment.is_empty());
    let first = segments.next()?;
    let mut at = ClassId::from_name(first).and_then(|class| read.service(class))?;
    for segment in segments {
        at = read
            .find_first_child::<Instance>(at, segment)
            .ok()
            .flatten()?;
    }
    Some(at)
}

fn number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value:.4}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

fn numbers(values: &[f32]) -> String {
    values
        .iter()
        .map(|value| number(f64::from(*value)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn describe(read: &WorldRead, value: &Variant) -> String {
    match value {
        Variant::Nil => "nil".into(),
        Variant::Bool(value) => value.to_string(),
        Variant::Int(value) => value.to_string(),
        Variant::Float(value) => number(*value),
        Variant::String(value) | Variant::ContentId(value) => format!("{value:?}"),
        Variant::Vector2(value) => numbers(value),
        Variant::Vector3(value) | Variant::Color(value) => numbers(value),
        Variant::Transform(transform) => format!("Transform at {}", numbers(&transform.position)),
        Variant::UDim(udim) => format!("{{{}, {}}}", number(f64::from(udim.scale)), udim.offset),
        Variant::UDim2([x, y]) => format!(
            "{{{}, {}}}, {{{}, {}}}",
            number(f64::from(x.scale)),
            x.offset,
            number(f64::from(y.scale)),
            y.offset
        ),
        Variant::Enum(value) => {
            asterune_game_core::enums::enum_item_name(value.enum_name, value.value).map_or_else(
                || format!("Enum.{}.{}", value.enum_name, value.value),
                |item| format!("Enum.{}.{item}", value.enum_name),
            )
        }
        Variant::Instance(None) => "nil".into(),
        Variant::Instance(Some(id)) => read.path_of_id(*id),
        other => format!("{other:?}"),
    }
}

fn floats<const N: usize>(text: &str) -> Option<[f32; N]> {
    let parts: Vec<f32> = text
        .split(',')
        .map(|part| part.trim().parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

pub fn parse(text: &str, current: &Variant) -> Option<Variant> {
    Some(match current {
        Variant::Bool(_) => Variant::Bool(match text {
            "true" | "on" | "yes" => true,
            "false" | "off" | "no" => false,
            _ => return None,
        }),
        Variant::Int(_) => Variant::Int(text.parse().ok()?),
        Variant::Float(_) => Variant::Float(text.parse().ok()?),
        Variant::String(_) => Variant::String(text.trim_matches('"').to_owned()),
        Variant::ContentId(_) => Variant::ContentId(text.trim_matches('"').to_owned()),
        Variant::Vector2(_) => Variant::Vector2(floats(text)?),
        Variant::Vector3(_) => Variant::Vector3(floats(text)?),
        Variant::Color(_) => Variant::Color(floats(text)?),
        Variant::UDim(_) => {
            let [scale, offset] = floats::<2>(text)?;
            Variant::UDim(UDimValue {
                scale,
                offset: offset as i32,
            })
        }
        Variant::Enum(value) => {
            let item = text.rsplit('.').next().unwrap_or(text);
            let picked = asterune_game_core::enums::enum_item_value(value.enum_name, item)
                .or_else(|| item.parse().ok())?;
            Variant::Enum(EnumValue {
                enum_name: value.enum_name,
                value: picked,
            })
        }
        _ => return None,
    })
}

const HELP: &[&str] = &[
    "help: these commands, and the game's own",
    "tree <path>: an instance's children (tree World.Arena)",
    "find <name>: every instance called that",
    "get <path> <Property>: a property's value",
    "set <path> <Property> <value>: changes it (numbers, true/false, x,y,z, an enum item)",
    "stats: how many instances, parts, players and entities",
];

pub fn run(scene: &mut WorldEdit, line: &str) -> Vec<String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let Some((&name, arguments)) = words.split_first() else {
        return Vec::new();
    };
    let found = |read: &WorldRead, path: &str| {
        resolve(read, path).ok_or_else(|| format!("nothing is at {path}"))
    };
    let result: Result<Vec<String>, String> = (|| match (name, arguments) {
        ("help", _) => {
            let mut lines: Vec<String> = HELP.iter().map(|line| (*line).to_owned()).collect();
            lines.extend(
                scene
                    .console_commands()
                    .iter()
                    .map(|command| command.help.to_owned()),
            );
            Ok(lines)
        }
        ("tree", [path]) => {
            let read = scene.read();
            let at = found(&read, path)?;
            let children = read.get_children(at);
            let mut lines: Vec<String> = children
                .iter()
                .take(LISTED)
                .map(|child| {
                    let class = read
                        .class_of(*child)
                        .map_or("Instance", |class| class.name());
                    let name = read.name(*child).unwrap_or_default();
                    let count = read.get_children(*child).len();
                    if count > 0 {
                        format!("  {name} ({class}, {count} children)")
                    } else {
                        format!("  {name} ({class})")
                    }
                })
                .collect();
            if children.len() > LISTED {
                lines.push(format!("  … and {} more", children.len() - LISTED));
            }
            if lines.is_empty() {
                lines.push(format!("{path} has no children"));
            }
            Ok(lines)
        }
        ("find", [wanted]) => {
            let read = scene.read();
            let matches: Vec<_> = read
                .get_descendants(read.game())
                .into_iter()
                .filter(|found| read.name(*found).is_ok_and(|name| name == *wanted))
                .collect();
            let mut lines: Vec<String> = matches
                .iter()
                .take(LISTED)
                .map(|found| format!("  {}", read.path_of(*found)))
                .collect();
            if matches.len() > LISTED {
                lines.push(format!("  … and {} more", matches.len() - LISTED));
            }
            if lines.is_empty() {
                lines.push(format!("nothing is called {wanted}"));
            }
            Ok(lines)
        }
        ("get", [path, property]) => {
            let read = scene.read();
            let at = found(&read, path)?;
            let value = read
                .property(at, property)
                .map_err(|error| error.to_string())?;
            Ok(vec![format!(
                "{path}.{property} = {}",
                describe(&read, &value)
            )])
        }
        ("set", [path, property, value @ ..]) if !value.is_empty() => {
            let text = value.join(" ");
            let (at, current) = {
                let read = scene.read();
                let at = found(&read, path)?;
                let current = read
                    .property(at, property)
                    .map_err(|error| error.to_string())?;
                (at, current)
            };
            let parsed = parse(&text, &current)
                .ok_or_else(|| format!("{property} does not take {text:?}"))?;
            scene
                .set_property(at, property, parsed)
                .map_err(|error| error.to_string())?;
            let now = scene
                .read()
                .property(at, property)
                .map_err(|error| error.to_string())?;
            Ok(vec![format!(
                "{path}.{property} = {}",
                describe(&scene.read(), &now)
            )])
        }
        ("stats", []) => {
            let read = scene.read();
            Ok(vec![format!(
                "{} instances, {} objects, {} players, {} entities",
                read.instance_count(),
                read.get_descendants(read.world_root()).of::<Object>().len(),
                read.players().len(),
                read.entities().len()
            )])
        }
        _ => {
            if let Some(command) = scene
                .console_commands()
                .into_iter()
                .find(|command| command.name == name)
            {
                return asterune_game_core::native::guarded(|| (command.run)(scene, arguments))
                    .map(|out| out.lines().map(str::to_owned).collect())
                    .map_err(|error| error.located());
            }
            Err(format!("{line:?} is not a command (help lists them)"))
        }
    })();
    let mut out = vec![format!("> {line}")];
    match result {
        Ok(lines) => out.extend(lines),
        Err(error) => out.push(format!("error: {error}")),
    }
    out
}
