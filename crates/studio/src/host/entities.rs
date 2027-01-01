use serde_json::{Value, json};

use super::{StudioHost, unknown_method};

impl StudioHost {
    pub(super) fn entities_invoke(&self, method: &str, _payload: &Value) -> Result<Value, String> {
        match method {
            "entities.picked" => Ok(self.picked_entity.borrow().clone().unwrap_or(Value::Null)),
            "entities.clearPick" => {
                self.note_picked_entity(None);
                Ok(Value::Null)
            }
            other => Err(unknown_method(other)),
        }
    }

    pub(super) fn note_picked_entity(&self, entity: Option<Value>) {
        let had = self.picked_entity.borrow().is_some();
        if entity.is_none() && !had {
            return;
        }
        *self.picked_entity.borrow_mut() = entity.clone();
        self.push(json!({ "kind": "entityPicked", "entity": entity.unwrap_or(Value::Null) }));
    }
}
