use anyhow::Result;
use asterune_game_core::instance::{InstanceComponent, InstanceId};

use crate::document::Document;
use crate::text::Policy;

pub const TEMPLATE: &str = "\
local spinning = Query.new():with(\"Spinning\"):isA(\"Object\")

return System.define({ phase = \"Update\" }, function(dt)
\tfor part in spinning do
\t\tpart.Transform *= Transform.Angles(0, dt, 0)
\tend
end)
";

impl<P: Policy> Document<P> {
    pub fn prepare_new_system(&mut self, id: InstanceId) -> Result<()> {
        let empty = self.arena().get(id).is_some_and(|node| {
            matches!(&node.component, InstanceComponent::Script(script) if script.source.is_empty())
        });
        if !empty {
            return Ok(());
        }
        self.edit("System template", move |arena| {
            if let Some(node) = arena.get_mut(id)
                && let InstanceComponent::Script(script) = &mut node.component
            {
                script.source = TEMPLATE.to_owned();
            }
            Ok(())
        })
    }
}
