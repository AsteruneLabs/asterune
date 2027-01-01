use std::collections::BTreeMap;

use anyhow::Result;

use crate::WorldRef;
use crate::scripting::api_dump::types::{
    ApiAttribution, ApiClass, ApiMember, ApiMemberKind, ApiSource,
};
use crate::scripting::host::setup::ScriptHost;
use crate::world::World;

pub(super) fn drop_refused_guesses(classes: &mut BTreeMap<String, ApiClass>) -> Result<()> {
    let world: WorldRef = WorldRef::new(World::new());
    let host = ScriptHost::new(world, "ApiDumpVerify")?;
    let refused_by: mlua::Function = host
        .lua
        .load(
            r#"
            return function(class, names)
                local ok, subject = pcall(Instance.new, class)
                if not ok or subject == nil then
                    return {}
                end
                local refused = {}
                for _, name in names do
                    local read, message = pcall(function()
                        return subject[name]
                    end)
                    if not read then
                        message = tostring(message)
                        if string.find(message, name, 1, true)
                            and (string.find(message, "not a valid member", 1, true)
                                or string.find(message, "not valid on", 1, true)
                                or string.find(message, "only valid on", 1, true))
                        then
                            table.insert(refused, name)
                        end
                    end
                end
                subject:Destroy()
                return refused
            end
            "#,
        )
        .set_name("api_dump_verify")
        .eval()?;

    for class in classes.values_mut() {
        if !class.creatable || class.service {
            continue;
        }
        let guesses: Vec<String> = class
            .members
            .iter()
            .filter(|member| {
                member.kind == ApiMemberKind::Property
                    && member.attribution == Some(ApiAttribution::Guard)
                    && !member.sources.contains(&ApiSource::Reflection)
            })
            .map(|member| member.name.clone())
            .collect();
        if guesses.is_empty() {
            continue;
        }
        let refused: Vec<String> = refused_by.call((class.name.clone(), guesses))?;
        if !refused.is_empty() {
            class.members.retain(|member| {
                member.kind != ApiMemberKind::Property || !refused.contains(&member.name)
            });
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Answer {
    Writable,
    ReadOnly,
    Reads,
    Refused,
}

pub(super) fn file_where_answered(classes: &mut BTreeMap<String, ApiClass>) -> Result<Vec<String>> {
    let world: WorldRef = WorldRef::new(World::new());
    let host = ScriptHost::new(world, "ApiDumpVerify")?;
    let answers: mlua::Function = host
        .lua
        .load(
            r#"
            local SKIP_WRITE = { Parent = true, Name = true }
            return function(class, service, names)
                local ok, subject = pcall(function()
                    if service then
                        return game:GetService(class)
                    end
                    return Instance.new(class)
                end)
                if not ok or subject == nil then
                    return nil
                end
                local out = {}
                for _, name in names do
                    local read, value = pcall(function()
                        return subject[name]
                    end)
                    if not read then
                        local message = tostring(value)
                        if string.find(message, name .. " is not a valid member", 1, true)
                            or string.find(message, name .. " is not valid on", 1, true)
                            or string.find(message, name .. " is only valid on %u")
                            or string.find(message, "only valid on MaterialVariant and SurfaceAppearance", 1, true)
                        then
                            out[name] = "refused"
                        else
                            out[name] = "reads"
                        end
                    elseif SKIP_WRITE[name] or typeof(value) == "AstScriptSignal" or type(value) == "function"
                    then
                        out[name] = "reads"
                    else
                        local wrote, message = pcall(function()
                            subject[name] = value
                        end)
                        if wrote then
                            out[name] = "writable"
                        elseif string.find(tostring(message), "read-only", 1, true)
                            or string.find(tostring(message), "read only", 1, true)
                            -- A getter with no setter at all.
                            or string.find(tostring(message), "attempt to set an unknown field", 1, true)
                        then
                            out[name] = "readonly"
                        else
                            out[name] = "reads"
                        end
                    end
                end
                if not service then
                    pcall(function() subject:Destroy() end)
                end
                return out
            end
            "#,
        )
        .set_name("api_dump_file_where_answered")
        .eval()?;

    let parents: BTreeMap<String, Option<String>> = classes
        .values()
        .map(|class| (class.name.clone(), class.superclass.clone()))
        .collect();
    let children = |name: &str| -> Vec<String> {
        parents
            .iter()
            .filter(|(_, parent)| parent.as_deref() == Some(name))
            .map(|(child, _)| child.clone())
            .collect()
    };
    let askable = |class: &ApiClass| class.creatable || class.service;
    let subtree = |root: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_owned()];
        while let Some(name) = stack.pop() {
            stack.extend(children(&name));
            out.push(name);
        }
        out
    };

    let mut asked: BTreeMap<(String, String), Answer> = BTreeMap::new();
    for class in classes.values().filter(|class| askable(class)) {
        let mut names = Vec::new();
        let mut cursor = Some(class.name.clone());
        while let Some(name) = cursor {
            let Some(owner) = classes.get(&name) else {
                break;
            };
            names.extend(
                owner
                    .members
                    .iter()
                    .filter(|member| member.kind == ApiMemberKind::Property)
                    .map(|member| member.name.clone()),
            );
            cursor = owner.superclass.clone();
        }
        names.sort();
        names.dedup();
        let result: Option<mlua::Table> =
            answers.call((class.name.clone(), class.service, names))?;
        let Some(result) = result else {
            continue;
        };
        for pair in result.pairs::<String, String>() {
            let (name, answer) = pair?;
            let answer = match answer.as_str() {
                "writable" => Answer::Writable,
                "readonly" => Answer::ReadOnly,
                "refused" => Answer::Refused,
                _ => Answer::Reads,
            };
            asked.insert((class.name.clone(), name), answer);
        }
    }

    let mut report = Vec::new();
    let owners: Vec<String> = classes.keys().cloned().collect();
    for owner in owners {
        let properties: Vec<ApiMember> = classes[&owner]
            .members
            .iter()
            .filter(|member| member.kind == ApiMemberKind::Property)
            .cloned()
            .collect();
        for member in properties {
            let mut heirs = Vec::new();
            let mut stack = vec![owner.clone()];
            while let Some(name) = stack.pop() {
                if name != owner
                    && classes[&name]
                        .members
                        .iter()
                        .any(|other| other.name == member.name)
                {
                    continue;
                }
                stack.extend(children(&name));
                heirs.push(name);
            }
            let answers: Vec<(String, Answer)> = heirs
                .iter()
                .filter_map(|heir| {
                    asked
                        .get(&(heir.clone(), member.name.clone()))
                        .map(|answer| (heir.clone(), *answer))
                })
                .collect();
            if answers.is_empty() {
                continue;
            }
            let refused: Vec<&str> = answers
                .iter()
                .filter(|(_, answer)| *answer == Answer::Refused)
                .map(|(name, _)| name.as_str())
                .collect();
            let read_only = answers
                .iter()
                .any(|(_, answer)| *answer == Answer::ReadOnly)
                && !answers
                    .iter()
                    .any(|(_, answer)| *answer == Answer::Writable);
            let mark = |classes: &mut BTreeMap<String, ApiClass>, class: &str| {
                if let Some(entry) = classes
                    .get_mut(class)
                    .and_then(|class| class.members.iter_mut().find(|m| m.name == member.name))
                    && read_only
                    && !entry.read_only
                {
                    entry.read_only = true;
                }
            };
            if refused.is_empty() {
                if read_only && !member.read_only {
                    report.push(format!("read-only: {owner}.{}", member.name));
                }
                mark(classes, &owner);
                continue;
            }
            let answering: Vec<&str> = answers
                .iter()
                .filter(|(_, answer)| *answer != Answer::Refused)
                .map(|(name, _)| name.as_str())
                .collect();
            if answering.contains(&owner.as_str()) {
                report.push(format!(
                    "partial: {owner}.{} refused by {}",
                    member.name,
                    refused.join(", ")
                ));
                continue;
            }
            classes
                .get_mut(&owner)
                .expect("owner")
                .members
                .retain(|other| other.name != member.name || other.kind != member.kind);
            if answering.is_empty() {
                report.push(format!("dropped: {owner}.{}", member.name));
                continue;
            }
            let mut placed = Vec::new();
            let mut stack = children(&owner);
            while let Some(name) = stack.pop() {
                let below: Vec<String> = subtree(&name)
                    .into_iter()
                    .filter(|class| asked.contains_key(&(class.clone(), member.name.clone())))
                    .collect();
                if below.is_empty() {
                    continue;
                }
                if below
                    .iter()
                    .all(|class| answering.contains(&class.as_str()))
                {
                    let entry = classes.get_mut(&name).expect("class");
                    if !entry.members.iter().any(|other| other.name == member.name) {
                        let mut moved = member.clone();
                        moved.read_only |= read_only;
                        entry.members.push(moved);
                        entry.members.sort_by(|a, b| a.name.cmp(&b.name));
                    }
                    placed.push(name);
                } else {
                    stack.extend(children(&name));
                }
            }
            placed.sort();
            report.push(format!(
                "moved: {owner}.{} -> {}",
                member.name,
                placed.join(", ")
            ));
        }
    }
    let _ = askable;
    Ok(report)
}
