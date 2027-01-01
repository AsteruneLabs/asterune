use anyhow::{Result, anyhow};

use asterune_game_core::instance::{ClassId, InstanceArena, InstanceId};

use serde_json::{Value, json};

use super::{
    is_class,
    request::{AddClip, NewGraph},
};

use crate::document::StudioDocument;
use crate::i18n::tr;

fn copy_stock_clip(
    arena: &mut InstanceArena,
    parent: InstanceId,
    name: &str,
    stock: &str,
) -> Result<InstanceId> {
    let not_found = || {
        anyhow!(
            "{}",
            tr!("animgraph.errors.built_clip_stock_not_found", stock = stock)
        )
    };
    let clips = asterune_core_scripts::native::character_clips::shipped().ok_or_else(not_found)?;
    let source = &clips.arena;
    let root = source
        .find_first_child(clips.root, stock, false)
        .filter(|id| {
            source
                .get(*id)
                .is_some_and(|node| node.class == ClassId::KeyframeSequence)
        })
        .ok_or_else(not_found)?;
    let id = arena.graft_subtree(source, root, parent).map_err(|error| {
        anyhow!(
            "{}",
            tr!(
                "animgraph.errors.failed_copy_stock_error",
                stock = stock,
                error = format!("{:?}", error)
            )
        )
    })?;
    arena.set_name(id, name.to_owned()).map_err(|error| {
        anyhow!(
            "{}",
            tr!(
                "animgraph.errors.failed_name_name_error",
                name = name,
                error = format!("{:?}", error)
            )
        )
    })?;
    Ok(id)
}

pub(super) fn create_graph(document: &mut StudioDocument, request: NewGraph) -> Result<InstanceId> {
    let (graph, clips) = request.template.build();
    let parent = request.parent;
    let name = request.name;
    document.batched("New Animation Graph", |document| -> Result<InstanceId> {
        let id = document.create_graph(parent, &name, graph)?;
        if !clips.is_empty() {
            document.edit("Add Clips", move |arena| -> Result<()> {
                for (name, stock) in &clips {
                    copy_stock_clip(arena, id, name, stock)?;
                }
                Ok(())
            })?;
        }
        document.set_selection([id]);
        Ok(id)
    })
}

pub(super) fn add_clip(
    document: &mut StudioDocument,
    graph: InstanceId,
    request: AddClip,
) -> Result<Value> {
    let sequence = match request {
        AddClip::Stock { stock, name } => {
            let id = document.edit(format!("Add Clip {name}"), move |arena| {
                copy_stock_clip(arena, graph, &name, &stock)
            })?;
            return Ok(json!({ "sequence": id }));
        }
        AddClip::Sequence { sequence } => sequence,
    };
    if !is_class(document.arena(), sequence, ClassId::KeyframeSequence) {
        return Err(anyhow!(
            "{}",
            tr!("animgraph.labels.expected_keyframe_sequence")
        ));
    }
    let name = document
        .arena()
        .get(sequence)
        .map(|node| node.name.clone())
        .unwrap_or_default();
    let id = document.edit(format!("Add Clip {name}"), move |arena| {
        let copy = arena.clone_subtree(sequence).map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    "animgraph.errors.failed_copy_clip_error",
                    error = format!("{:?}", error)
                )
            )
        })?;
        arena.set_parent(copy, Some(graph)).map_err(|error| {
            anyhow!(
                "{}",
                tr!(
                    "animgraph.errors.failed_move_clip_graph_error",
                    error = format!("{:?}", error)
                )
            )
        })?;
        Ok(copy)
    })?;
    Ok(json!({ "sequence": id }))
}
