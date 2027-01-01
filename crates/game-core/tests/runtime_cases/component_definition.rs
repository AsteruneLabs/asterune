use crate::instance::ecs::definition::{evaluate, evaluate_with};
use crate::instance::{ClassId, InstanceComponent, ScriptComponent};

const SOURCE: &str = "return Component.define({ \
    Current = Component.number(100, { min = 0 }), \
    Max = Component.number(100), \
    Mode = Component.enum({ 'Idle', 'Angry' }, 'Idle'), \
    Target = Component.ref('Object'), \
    Tags = Component.list(Component.string(), {}) })";

#[test]
fn saved_entity_definition_preserves_cooked_schema() {
    let mut arena = crate::World::new().data_model.instances;
    let shared = arena
        .iter()
        .find(|node| node.class == ClassId::Shared)
        .unwrap()
        .id;
    let definition = arena.allocate(
        ClassId::ComponentDefinition,
        "Health",
        InstanceComponent::Script(ScriptComponent {
            source: SOURCE.into(),
            ..Default::default()
        }),
    );
    arena.set_parent(definition, Some(shared)).unwrap();
    evaluate(SOURCE).expect("the source evaluates");
    let bytes = crate::serialize::save_astx(&arena).unwrap();
    assert!(
        crate::instance::ecs::definition::cook(SOURCE, None).is_some(),
        "it cooks"
    );
    let loaded = crate::serialize::load_astx(&bytes).unwrap();
    let node = loaded
        .iter()
        .find(|node| node.class == ClassId::ComponentDefinition && node.name == "Health")
        .unwrap();
    let InstanceComponent::Script(script) = &node.component else {
        panic!("a definition is a script")
    };
    let cooked = script.cooked.as_deref().expect("saved cooked");
    assert_eq!(
        *evaluate_with(SOURCE, Some(cooked)).unwrap(),
        *evaluate(SOURCE).unwrap()
    );
    let hash = crate::instance::ecs::cooked::source_hash(SOURCE);
    let read = crate::instance::ecs::cooked::read(cooked, &hash)
        .expect("cooked from this source")
        .unwrap();
    assert_eq!(
        *read,
        *evaluate(SOURCE).unwrap(),
        "the same schema as the VM's"
    );
    assert!(evaluate_with("return 1", Some(cooked)).is_err());
}
