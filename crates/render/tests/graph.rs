use asterune_render::render::graph::{
    Access, AppRender, Contract, Extracted, GraphError, PassContext, RenderGraph,
    RenderGraphBuilder, RenderPass, Resource, Stage, Transient, TransientKind,
};

struct Named(&'static str);

impl RenderPass for Named {
    fn name(&self) -> &str {
        self.0
    }

    fn record(&mut self, _context: &mut PassContext<'_>) {}
}

fn plan(builder: RenderGraphBuilder) -> Vec<String> {
    builder.compile().expect("a valid graph").plan()
}

fn position(plan: &[String], name: &str) -> usize {
    plan.iter()
        .position(|pass| pass == name)
        .unwrap_or_else(|| panic!("{name} is not in {plan:?}"))
}

#[test]
fn default_plan_builds_in_frame() {
    let builtin: Vec<String> = asterune_render::render::schedule::frame_passes()
        .iter()
        .map(|pass| pass.id.to_owned())
        .collect();
    assert_eq!(plan(RenderGraphBuilder::new()), builtin);
    assert!(RenderGraph::default().is_builtin());
}

#[test]
fn display_pass_runs_between_effects_and_ui() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(Named("outline"), Contract::modifies(Resource::Display))
        .unwrap();
    let plan = plan(graph);
    let outline = position(&plan, "outline");
    assert_eq!(outline, position(&plan, "custom_effects") + 1);
    assert!(outline < position(&plan, "interface"));
}

#[test]
fn after_inserts_pass_immediately_after_target() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(
            Named("sharpen"),
            Contract::modifies(Resource::Display).after("tonemap"),
        )
        .unwrap();
    let plan = plan(graph);
    assert_eq!(position(&plan, "sharpen"), position(&plan, "tonemap") + 1);
    assert!(position(&plan, "sharpen") < position(&plan, "edge_smoothing"));
}

#[test]
fn shared_insertion_point_preserves_pass_order() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(Named("outline"), Contract::modifies(Resource::Display))
        .unwrap()
        .add(
            Named("grain"),
            Contract::modifies(Resource::Display).reads(Resource::SceneDepth),
        )
        .unwrap();
    let plan = plan(graph);
    assert_eq!(position(&plan, "grain"), position(&plan, "outline") + 1);
}

#[test]
fn lens_and_scene_passes_precede_consumers() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(Named("chromatic"), Contract::modifies(Resource::LensColor))
        .unwrap()
        .add(Named("tint"), Contract::modifies(Resource::SceneColor))
        .unwrap();
    let plan = plan(graph);
    let chromatic = position(&plan, "chromatic");
    assert!(chromatic < position(&plan, "tonemap"));
    #[cfg(feature = "render-post")]
    assert_eq!(chromatic, position(&plan, "hdr_effects") + 1);
    let tint = position(&plan, "tint");
    assert_eq!(tint, position(&plan, "glow") + 1);
    assert!(tint < position(&plan, "temporal_resolve"));
    assert!(tint < position(&plan, "exposure"));
}

#[test]
fn replacement_inherits_builtin_position_and_contract() {
    let mut graph = RenderGraphBuilder::new();
    graph.replace("tonemap", Named("filmic")).unwrap();
    let builtin = plan(RenderGraphBuilder::new());
    let replaced = plan(graph);
    assert_eq!(position(&replaced, "filmic"), position(&builtin, "tonemap"));
    assert!(!replaced.iter().any(|pass| pass == "tonemap"));

    let mut graph = RenderGraphBuilder::new();
    graph.replace("tonemap", Named("filmic")).unwrap();
    assert_eq!(
        graph.replace("tonemap", Named("another")).unwrap_err(),
        GraphError::AlreadyChanged("tonemap".into())
    );
    assert_eq!(
        graph.replace("opaque", Named("mine")).unwrap_err(),
        GraphError::NotReplaceable("opaque".into())
    );
    assert_eq!(
        graph.replace("interface", Named("mine")).unwrap_err(),
        GraphError::NotReplaceable("interface".into())
    );
    assert_eq!(
        graph.replace("nonsense", Named("mine")).unwrap_err(),
        GraphError::UnknownPass("nonsense".into())
    );
}

#[test]
fn removed_modifier_skips_execution() {
    let mut graph = RenderGraphBuilder::new();
    graph.remove("edge_smoothing").unwrap();
    assert!(!plan(graph).iter().any(|pass| pass == "edge_smoothing"));
}

#[test]
fn producer_removal_invalidates_readers() {
    let mut graph = RenderGraphBuilder::new();
    graph.remove("temporal_resolve").unwrap();
    assert!(matches!(
        graph.compile().unwrap_err(),
        GraphError::MissingInput {
            resource: Resource::LensColor,
            ..
        }
    ));
}

#[test]
fn game_passes_respect_access_permissions() {
    let mut graph = RenderGraphBuilder::new();
    assert_eq!(
        graph
            .add(
                Named("peek"),
                Contract::modifies(Resource::Display).reads(Resource::Visibility)
            )
            .unwrap_err(),
        GraphError::NotAllowed {
            pass: "peek".into(),
            resource: Resource::Visibility,
            access: Access::None
        }
    );
    assert_eq!(
        graph
            .add(Named("depth"), Contract::produces(Resource::SceneDepth))
            .unwrap_err(),
        GraphError::NotAllowed {
            pass: "depth".into(),
            resource: Resource::SceneDepth,
            access: Access::Read
        }
    );
    assert_eq!(
        graph
            .add(Named("idle"), Contract::default().reads(Resource::Display))
            .unwrap_err(),
        GraphError::WritesNothing("idle".into())
    );
    assert_eq!(
        graph
            .add(Named("tonemap"), Contract::modifies(Resource::Display))
            .unwrap_err(),
        GraphError::DuplicateName("tonemap".into())
    );
}

#[test]
fn game_pass_cannot_follow_interface() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(
            Named("late"),
            Contract::modifies(Resource::Display).after("interface"),
        )
        .unwrap();
    assert!(matches!(
        graph.compile().unwrap_err(),
        GraphError::AfterInterface(name) if name == "late"
    ));
}

#[test]
fn graph_rejects_unordered_writers() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(
            Named("loose"),
            Contract::modifies(Resource::Display)
                .after("edge_smoothing")
                .before("interface"),
        )
        .unwrap();
    assert!(matches!(
        graph.compile().unwrap_err(),
        GraphError::AmbiguousWrites {
            resource: Resource::Display,
            ..
        }
    ));
}

#[test]
fn graph_rejects_ordering_cycles() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(
            Named("knot"),
            Contract::modifies(Resource::SceneColor)
                .after("glow")
                .before("opaque"),
        )
        .unwrap();
    assert!(matches!(graph.compile().unwrap_err(), GraphError::Cycle(_)));
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(
            Named("lost"),
            Contract::modifies(Resource::Display).after("nowhere"),
        )
        .unwrap();
    assert_eq!(
        graph.compile().unwrap_err(),
        GraphError::UnknownPass("nowhere".into())
    );
}

#[test]
fn graph_rejects_duplicate_producers() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(Named("mine"), Contract::produces(Resource::SceneColor))
        .unwrap();
    assert!(matches!(
        graph.compile().unwrap_err(),
        GraphError::MultipleProducers {
            resource: Resource::SceneColor,
            ..
        }
    ));
}

#[test]
fn game_supplies_world_pass() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .remove_stage(Stage::Shadows)
        .remove_stage(Stage::World)
        .remove("custom_effects")
        .unwrap();
    #[cfg(feature = "render-post")]
    graph
        .remove("fog_diffusion")
        .unwrap()
        .remove("depth_of_field")
        .unwrap();
    graph
        .add(
            Named("raymarcher"),
            Contract::produces(Resource::SceneColor),
        )
        .unwrap();
    let plan = plan(graph);
    assert!(
        !plan
            .iter()
            .any(|pass| pass == "opaque" || pass == "sun_shadows")
    );
    let renderer = position(&plan, "raymarcher");
    assert!(renderer < position(&plan, "temporal_resolve"));
    assert!(renderer < position(&plan, "exposure"));
    assert!(position(&plan, "tonemap") < position(&plan, "interface"));

    let mut graph = RenderGraphBuilder::new();
    graph
        .remove_stage(Stage::Shadows)
        .remove_stage(Stage::World);
    graph
        .add(
            Named("raymarcher"),
            Contract::produces(Resource::SceneColor),
        )
        .unwrap();
    assert!(matches!(
        graph.compile().unwrap_err(),
        GraphError::MissingInput {
            resource: Resource::SceneDepth,
            ..
        }
    ));
}

#[test]
fn extraction_passes_typed_values() {
    #[derive(Debug, PartialEq)]
    struct Torches(u32);
    let mut extracted = Extracted::default();
    extracted.insert(Torches(3));
    extracted.insert(Torches(4));
    assert_eq!(extracted.get::<Torches>(), Some(&Torches(4)));
    assert_eq!(extracted.remove::<Torches>(), Some(Torches(4)));
    assert_eq!(extracted.get::<Torches>(), None);
}

#[test]
fn game_registers_graph_on_app() {
    let mut app = asterune_runtime::native::App::new(asterune_runtime::native::Role::Solo);
    app.render_graph()
        .add(Named("outline"), Contract::modifies(Resource::Display))
        .unwrap();
    app.render_graph()
        .replace("tonemap", Named("filmic"))
        .unwrap();
    let builder = std::mem::take(
        app.resource_mut::<RenderGraphBuilder>()
            .expect("the app holds it"),
    );
    let plan = plan(builder);
    assert!(position(&plan, "filmic") < position(&plan, "outline"));
}

#[test]
fn graph_prunes_unused_passes() {
    assert!(
        RenderGraphBuilder::new()
            .compile()
            .unwrap()
            .omitted()
            .is_empty()
    );
    let mut graph = RenderGraphBuilder::new();
    graph.remove("translucent").unwrap();
    let graph = graph.compile().unwrap();
    #[cfg(feature = "particles")]
    {
        assert_eq!(graph.omitted(), ["particles"]);
        assert!(!graph.plan().iter().any(|pass| pass == "particles"));
    }
    assert!(graph.plan().iter().any(|pass| pass == "tonemap"));
}

#[test]
fn lens_passes_ping_pong_and_scene_modifiers_share_target() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(Named("first lens"), Contract::modifies(Resource::LensColor))
        .unwrap()
        .add(
            Named("second lens"),
            Contract::modifies(Resource::LensColor),
        )
        .unwrap()
        .add(Named("third lens"), Contract::modifies(Resource::LensColor))
        .unwrap()
        .add(
            Named("first tint"),
            Contract::modifies(Resource::SceneColor),
        )
        .unwrap()
        .add(
            Named("second tint"),
            Contract::modifies(Resource::SceneColor),
        )
        .unwrap();
    let graph = graph.compile().expect("a valid graph");
    let plan = graph.plan();
    let lens: Vec<Transient> = graph
        .transients()
        .iter()
        .copied()
        .filter(|transient| transient.kind == TransientKind::Lens)
        .collect();
    assert_eq!(lens.len(), 3);
    assert_eq!(lens[0].last, lens[1].first);
    assert_eq!(lens[1].last, lens[2].first);
    assert!(
        lens[2].last >= position(&plan, "tonemap"),
        "the last is read by the tonemap"
    );
    assert_eq!(
        lens.iter()
            .map(|transient| transient.slot)
            .collect::<Vec<_>>(),
        [0, 1, 0]
    );
    assert_eq!(graph.transient_slots(TransientKind::Lens), 2);
    assert_eq!(graph.transient_slots(TransientKind::Scene), 1);
}

#[test]
fn side_effect_pass_uses_exclusive_target() {
    let mut graph = RenderGraphBuilder::new();
    graph
        .add(
            Named("keeper"),
            Contract::modifies(Resource::SceneColor).side_effects(),
        )
        .unwrap()
        .add(Named("tint"), Contract::modifies(Resource::SceneColor))
        .unwrap();
    let graph = graph.compile().expect("a valid graph");
    assert_eq!(graph.transient_slots(TransientKind::Scene), 2);
}

#[test]
fn frame_without_game_passes_allocates_no_targets() {
    let graph = RenderGraphBuilder::new()
        .compile()
        .expect("the built-in frame");
    assert!(graph.transients().is_empty());
}
