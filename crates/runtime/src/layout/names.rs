pub use asterune_astra_project::names::*;

use crate::instance::ClassId;

pub fn class_of(kind: ScriptKind) -> ClassId {
    match kind {
        ScriptKind::Script(_) => ClassId::Script,
        ScriptKind::Module => ClassId::ModuleScript,
        ScriptKind::Component => ClassId::ComponentDefinition,
        ScriptKind::System => ClassId::System,
    }
}

pub fn kind_of(class: ClassId, runs_on: u8) -> Option<ScriptKind> {
    Some(match class {
        ClassId::Script => ScriptKind::Script(match runs_on {
            RUNS_ON_SERVER | RUNS_ON_CLIENT => runs_on,
            _ => RUNS_ON_AUTO,
        }),
        ClassId::ModuleScript => ScriptKind::Module,
        ClassId::ComponentDefinition => ScriptKind::Component,
        ClassId::System => ScriptKind::System,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_kinds_and_classes_agree() {
        for class in [
            ClassId::Script,
            ClassId::ModuleScript,
            ClassId::ComponentDefinition,
            ClassId::System,
        ] {
            let kind = kind_of(class, RUNS_ON_CLIENT).unwrap();
            assert_eq!(class_of(kind), class);
            assert_eq!(kind.class_name(), class.name());
        }
        assert_eq!(crate::side::RUNS_ON_SERVER, RUNS_ON_SERVER);
        assert_eq!(crate::side::RUNS_ON_CLIENT, RUNS_ON_CLIENT);
        assert_eq!(crate::side::RUNS_ON_AUTO, RUNS_ON_AUTO);
    }
}
