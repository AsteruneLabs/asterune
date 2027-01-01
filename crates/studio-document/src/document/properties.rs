use asterune_game_core::reflection;

use super::*;
use crate::text::{Policy, tr};

impl<P: Policy> Document<P> {
    pub fn set_label(&self, property: &str, targets: &[InstanceId]) -> String {
        let field = property.rsplit(['.', '/']).next().unwrap_or(property);
        match targets {
            [] => tr!(P, "document.labels.set", property = field),
            [one] => tr!(
                P,
                "document.labels.set_on",
                property = field,
                target = self.name_of(*one)
            ),
            many => tr!(
                P,
                "document.labels.set_on_many",
                property = field,
                count = many.len()
            ),
        }
    }

    pub fn use_label(&self, path: &str, targets: &[InstanceId]) -> String {
        let file = path.rsplit('/').next().unwrap_or(path);
        let file = file.split(['#', '?']).next().unwrap_or(file);
        let asset = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        match targets {
            [] => tr!(P, "document.labels.use_asset", asset = asset),
            [one] => tr!(
                P,
                "document.labels.use_asset_on",
                asset = asset,
                target = self.name_of(*one)
            ),
            many => tr!(
                P,
                "document.labels.use_asset_on_many",
                asset = asset,
                count = many.len()
            ),
        }
    }

    fn name_of(&self, id: InstanceId) -> String {
        self.arena
            .get(id)
            .map(|node| node.name.clone())
            .unwrap_or_default()
    }

    pub fn set_script_property(&mut self, id: InstanceId, property: ScriptProperty) -> Result<()> {
        let (label, coalesce) = match property {
            ScriptProperty::Source(_) => ("Edit Script Source", true),
            ScriptProperty::Disabled(_) => ("Set Script Disabled", false),
        };
        let mutate = move |arena: &mut InstanceArena| {
            let node = arena.get_mut(id).ok_or_else(|| {
                anyhow!("{}", tr!(P, "properties.labels.script_no_longer_exists"))
            })?;
            let class = node.class;
            let InstanceComponent::Script(script) = &mut node.component else {
                return Err(anyhow!(
                    "{}",
                    tr!(P, "shell.errors.name_not_script", name = node.name)
                ));
            };
            match property {
                ScriptProperty::Source(value) => script.source = value,
                ScriptProperty::Disabled(value)
                    if !matches!(class, ClassId::ModuleScript | ClassId::ComponentDefinition) =>
                {
                    script.disabled = value
                }
                ScriptProperty::Disabled(_) => {
                    return Err(anyhow!(
                        "{}",
                        tr!(
                            P,
                            "properties.messages.class_not_expose_disabled",
                            class = class.name()
                        )
                    ));
                }
            }
            Ok(())
        };
        if coalesce {
            self.edit_coalesced_for(id, label, mutate)
        } else {
            self.edit(label, mutate)
        }
    }

    pub fn set_reflected_property(
        &mut self,
        id: InstanceId,
        name: &str,
        value: asterune_game_core::reflection::Variant,
    ) -> Result<()> {
        use asterune_game_core::reflection::Variant;
        check_reflected::<P>(name, &value)?;
        let discrete = matches!(
            value,
            Variant::Bool(_) | Variant::Enum(_) | Variant::Instance(_)
        );
        let label = self.set_label(name, &[id]);
        let key = name.to_owned();
        let name = name.to_owned();
        let write = move |arena: &mut InstanceArena| {
            reflection::write(arena, id, &name, value).map_err(|error| anyhow!("{error}"))
        };
        if discrete {
            self.edit(label, write)
        } else {
            self.edit_coalesced_on(id, &key, label, write)
        }
    }
}

impl<P: Policy> Document<P> {
    pub fn set_reflected_properties(
        &mut self,
        label: impl Into<String>,
        writes: Vec<(InstanceId, String, reflection::Variant)>,
    ) -> Vec<Result<()>> {
        let mut answers: Vec<Option<Result<()>>> = writes
            .iter()
            .map(|(_, name, value)| check_reflected::<P>(name, value).err().map(Err))
            .collect();
        let pending: Vec<(usize, InstanceId, String, reflection::Variant)> = writes
            .into_iter()
            .enumerate()
            .filter(|(at, _)| answers[*at].is_none())
            .map(|(at, (id, name, value))| (at, id, name, value))
            .collect();
        if !pending.is_empty() {
            let at: Vec<usize> = pending.iter().map(|(at, ..)| *at).collect();
            let landed = self.edit(label, move |arena| {
                Ok(pending
                    .into_iter()
                    .map(|(_, id, name, value)| {
                        reflection::write(arena, id, &name, value)
                            .map_err(|error| anyhow!("{error}"))
                    })
                    .collect::<Vec<_>>())
            });
            match landed {
                Ok(landed) => {
                    for (at, answer) in at.into_iter().zip(landed) {
                        answers[at] = Some(answer);
                    }
                }
                Err(error) => {
                    for at in at {
                        answers[at] = Some(Err(anyhow!("{error:#}")));
                    }
                }
            }
        }
        answers
            .into_iter()
            .map(|answer| answer.unwrap_or(Ok(())))
            .collect()
    }

    pub fn write_gui_drag(
        &mut self,
        writes: Vec<(InstanceId, String, reflection::Variant)>,
    ) -> Result<()> {
        if writes.is_empty() {
            return Ok(());
        }
        let (key, label) = self
            .transform_gesture
            .clone()
            .unwrap_or_else(|| ("gui-drag".to_owned(), "Edit GUI".to_owned()));
        self.edit_internal(label, Some(key), move |arena| {
            for (id, name, value) in &writes {
                reflection::write(arena, *id, name, value.clone())
                    .map_err(|error| anyhow!("{error}"))?;
            }
            Ok(())
        })
    }

    pub fn collider_focus(&self, ids: impl IntoIterator<Item = InstanceId>) -> Vec<InstanceId> {
        let focused: std::collections::BTreeSet<InstanceId> = self
            .component_focus()
            .iter()
            .filter(|(_, name)| name == "Collider")
            .map(|(id, _)| *id)
            .collect();
        ids.into_iter()
            .filter(|id| {
                focused.contains(id)
                    && self
                        .arena
                        .has_builtin(*id, instance::object::ComponentKind::Collider)
            })
            .collect()
    }

    pub fn transform_with_colliders(
        &mut self,
        property: super::TransformProperty,
        shapes: &[(InstanceId, [f32; 3])],
        colliders: &[(InstanceId, [f32; 3])],
    ) -> Result<()> {
        if colliders.is_empty() {
            return self.transform(property, shapes);
        }
        if shapes.is_empty() {
            return self.resize_colliders(colliders);
        }
        if colliders
            .iter()
            .any(|(_, size)| size.iter().any(|axis| !axis.is_finite() || *axis <= 0.0))
        {
            return Err(anyhow!(
                "a collider's size must be above zero on every axis"
            ));
        }
        let key = match &self.transform_gesture {
            Some((key, _)) => key.clone(),
            None => {
                self.batch_serial += 1;
                format!("batch:{}:Resize", self.batch_serial)
            }
        };
        let previous = self.batch.replace(key.clone());
        let result = self
            .transform(property, shapes)
            .and_then(|()| self.resize_colliders(colliders));
        self.batch = previous;
        self.end_batch(&key);
        result
    }

    pub fn resize_colliders(&mut self, edits: &[(InstanceId, [f32; 3])]) -> Result<()> {
        let key = self
            .transform_gesture
            .as_ref()
            .map(|(key, _)| key.clone())
            .unwrap_or_else(|| "Resize collider".to_owned());
        let edits = edits.to_vec();
        self.edit_coalesced(key, move |arena| {
            for (id, size) in &edits {
                reflection::write(
                    arena,
                    *id,
                    "Collider.Size",
                    reflection::Variant::Vector3(*size),
                )
                .map_err(|error| anyhow!("{error}"))?;
            }
            Ok(())
        })
    }
}

fn check_reflected<P: Policy>(
    name: &str,
    value: &asterune_game_core::reflection::Variant,
) -> Result<()> {
    use asterune_game_core::reflection::Variant;
    let finite = match value {
        Variant::Float(value) => !value.is_nan(),
        Variant::Vector2(value) => value.iter().all(|axis| axis.is_finite()),
        Variant::Vector3(value) | Variant::Color(value) => {
            value.iter().all(|axis| axis.is_finite())
        }
        Variant::Transform(frame) => {
            frame.position.iter().all(|axis| axis.is_finite())
                && frame.rotation.iter().all(|axis| axis.is_finite())
        }
        _ => true,
    };
    if matches!(name, "Geometry.Size" | "Collider.Size")
        && let Variant::Vector3(size) = value
        && size.iter().any(|axis| *axis < 0.0)
    {
        return Err(anyhow!(
            "{}",
            tr!(P, "document.errors.size_axes_must_greater_than_zero")
        ));
    }
    if !finite {
        return Err(anyhow!(
            "{}",
            tr!(P, "document.errors.name_must_finite", name = name)
        ));
    }
    Ok(())
}
