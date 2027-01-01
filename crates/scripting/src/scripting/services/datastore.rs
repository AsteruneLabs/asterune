use mlua::{Function, Lua, MetaMethod, MultiValue, UserData, UserDataMethods, Value};

use crate::scripting::context::{Ctx, PendingRequestKind, VmThread};

use crate::scripting::host::runtime::executor::outcome;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::services::json::{json_to_lua, lua_to_json};
use crate::scripting::services::types::LuaStore;
use crate::scripting::signals::VmFunction;
use crate::session::{DataStoreRequestKind, DataStoreRequestMessage, DataStoreResponse};

const STORE_NAME_LIMIT: usize = 50;
const STORE_VALUE_LIMIT: usize = 64 * 1024;
const STORE_UPDATE_RETRIES: u8 = 16;

#[derive(Clone)]
pub(crate) enum PendingDataStoreOperation {
    Get,
    Set,
    Increment,
    Delete,
    UpdateRead { transform: VmFunction, attempts: u8 },
    UpdateWrite { transform: VmFunction, attempts: u8 },
}

enum StoreAnswer {
    Nothing,
    Document(serde_json::Value),
}

impl crate::scripting::values::AstraOut for crate::world_api::Store {
    type Out = LuaStore;

    fn to_astra_out(self, _: &Lua, ctx: &Ctx) -> mlua::Result<LuaStore> {
        Ok(LuaStore {
            ctx: ctx.clone(),
            name: self.name,
            scope: self.scope,
        })
    }
}

fn validate_store_key(key: &str) -> mlua::Result<()> {
    if key.is_empty() {
        return Err(mlua::Error::runtime("a key can't be empty"));
    }
    if key.len() >= STORE_NAME_LIMIT {
        return Err(mlua::Error::runtime("a key is too long"));
    }
    Ok(())
}

fn store_value(value: Value) -> mlua::Result<serde_json::Value> {
    let value = lua_to_json(value, 0).map_err(|_| {
        mlua::Error::runtime("a stored value must be a string, number, boolean or table of them")
    })?;
    let size = serde_json::to_vec(&value)
        .map_err(|error| mlua::Error::runtime(error.to_string()))?
        .len();
    if size >= STORE_VALUE_LIMIT {
        return Err(mlua::Error::runtime("a stored value is too large"));
    }
    Ok(value)
}

fn store_from_value(value: &Value) -> mlua::Result<(Ctx, String, String)> {
    let Value::UserData(data) = value else {
        return Err(mlua::Error::runtime("expected a store"));
    };
    let store = data.borrow::<LuaStore>()?;
    Ok((store.ctx.clone(), store.name.clone(), store.scope.clone()))
}

fn enqueue_data_store(
    ctx: &Ctx,
    store_name: String,
    scope: String,
    key: String,
    kind: DataStoreRequestKind,
    operation: PendingDataStoreOperation,
) -> u64 {
    let mut world = ctx.world.borrow_mut();
    let call_id = world.request_data_store(&store_name, &scope, &key, kind.clone());
    let request = DataStoreRequestMessage {
        call_id,
        place_id: world.places().place_id(),
        store_name,
        scope,
        key,
        kind,
    };
    ctx.data_store_operations
        .borrow_mut()
        .insert(call_id, (operation, request));
    call_id
}

pub(crate) fn install_storage_service(lua: &Lua, _ctx: &Ctx) -> mlua::Result<()> {
    let get = lua.create_function(|_, (store, key): (Value, String)| {
        let (ctx, name, scope) = store_from_value(&store)?;
        validate_store_key(&key)?;
        Ok(enqueue_data_store(
            &ctx,
            name,
            scope,
            key,
            DataStoreRequestKind::Get,
            PendingDataStoreOperation::Get,
        ))
    })?;
    let set = lua.create_function(|_, (store, key, value): (Value, String, Value)| {
        let (ctx, name, scope) = store_from_value(&store)?;
        validate_store_key(&key)?;
        let value = store_value(value)?;
        Ok(enqueue_data_store(
            &ctx,
            name,
            scope,
            key,
            DataStoreRequestKind::Set { value },
            PendingDataStoreOperation::Set,
        ))
    })?;
    let update =
        lua.create_function(|lua, (store, key, transform): (Value, String, Function)| {
            let (ctx, name, scope) = store_from_value(&store)?;
            validate_store_key(&key)?;
            let transform = VmFunction::from_caller(lua, transform);
            Ok(enqueue_data_store(
                &ctx,
                name,
                scope,
                key,
                DataStoreRequestKind::Get,
                PendingDataStoreOperation::UpdateRead {
                    transform,
                    attempts: 0,
                },
            ))
        })?;
    let increment =
        lua.create_function(|_, (store, key, delta): (Value, String, Option<i64>)| {
            let (ctx, name, scope) = store_from_value(&store)?;
            validate_store_key(&key)?;
            Ok(enqueue_data_store(
                &ctx,
                name,
                scope,
                key,
                DataStoreRequestKind::Increment {
                    delta: delta.unwrap_or(1),
                },
                PendingDataStoreOperation::Increment,
            ))
        })?;
    let delete = lua.create_function(|_, (store, key): (Value, String)| {
        let (ctx, name, scope) = store_from_value(&store)?;
        validate_store_key(&key)?;
        Ok(enqueue_data_store(
            &ctx,
            name,
            scope,
            key,
            DataStoreRequestKind::Delete,
            PendingDataStoreOperation::Delete,
        ))
    })?;

    let template = r#"
        local enqueue = ...
        return function(...)
            local callId = enqueue(...)
            local reply = table.pack(coroutine.yield("__asterune_data_store", callId))
            if reply[1] then return reply[2] end
            error(reply[2] or "the storage request failed", 0)
        end
    "#;
    for (key, enqueue) in [
        ("asterune_store_get", get),
        ("asterune_store_set", set),
        ("asterune_store_update", update),
        ("asterune_store_increment", increment),
        ("asterune_store_delete", delete),
    ] {
        let function: Function = lua
            .load(template)
            .set_name(format!("={key}"))
            .into_function()?
            .call(enqueue)?;
        lua.set_named_registry_value(key, function)?;
    }
    Ok(())
}

impl UserData for LuaStore {
    fn add_fields<F: mlua::UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Store");
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Index, |lua, _, key: String| {
            match key.as_str() {
                "Get" => lua.named_registry_value::<Value>("asterune_store_get"),
                "Set" => lua.named_registry_value::<Value>("asterune_store_set"),
                "Update" => lua.named_registry_value::<Value>("asterune_store_update"),
                "Increment" => lua.named_registry_value::<Value>("asterune_store_increment"),
                "Delete" => lua.named_registry_value::<Value>("asterune_store_delete"),
                _ => Err(mlua::Error::runtime(format!(
                    "attempt to get an unknown field '{key}'"
                ))),
            }
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.name.clone()));
    }
}

impl ScriptHost {
    pub fn resume_data_stores(&self) {
        let answers: Vec<crate::world::DataStoreResult> = {
            let world = self.ctx.world.borrow();
            let log = world.data_store_results();
            let answers = log
                .since(self.ctx.data_store_cursor.get())
                .cloned()
                .collect();
            self.ctx.data_store_cursor.set(log.end());
            answers
        };
        for answer in answers {
            self.complete_data_store_request(answer.call, answer.result);
        }
    }

    pub fn resume_answers(&self) {
        self.resume_data_stores();
        self.resume_content_preloads();
        self.resume_http_requests();
        self.dispatch_http_events();
        self.resume_system_calls();
        self.dispatch_system_events();
    }

    fn resume_data_store(
        &self,
        thread: VmThread,
        result: std::result::Result<StoreAnswer, String>,
    ) {
        self.resume_in(thread, |vm| {
            outcome(
                vm,
                result.and_then(|answer| match answer {
                    StoreAnswer::Nothing => Ok(Value::Nil),
                    StoreAnswer::Document(value) => {
                        json_to_lua(vm, value).map_err(|error| error.to_string())
                    }
                }),
            )
        });
    }

    fn continue_data_store_update(
        &self,
        thread: VmThread,
        request: &DataStoreRequestMessage,
        transform: VmFunction,
        attempts: u8,
        current: serde_json::Value,
        version: u64,
    ) {
        if attempts >= STORE_UPDATE_RETRIES {
            self.resume_data_store(
                thread,
                Err("Store:Update gave up after too many conflicting writes".into()),
            );
            return;
        }
        let proposed: Value = match self.ctx.call_callback(&transform, |vm| {
            Ok(MultiValue::from_iter([json_to_lua(vm, current)?]))
        }) {
            Ok(value) => value,
            Err(error) => {
                self.resume_data_store(thread, Err(error.to_string()));
                return;
            }
        };
        if proposed == Value::Nil {
            self.resume_data_store(thread, Ok(StoreAnswer::Nothing));
            return;
        }
        let proposed = match store_value(proposed) {
            Ok(value) => value,
            Err(error) => {
                self.resume_data_store(thread, Err(error.to_string()));
                return;
            }
        };
        let kind = DataStoreRequestKind::CompareAndSwap {
            expected_version: version,
            value: proposed,
        };
        let call_id = self.ctx.world.borrow_mut().request_data_store(
            &request.store_name,
            &request.scope,
            &request.key,
            kind.clone(),
        );
        self.ctx
            .pending_data_stores
            .borrow_mut()
            .insert(call_id, thread);
        self.ctx.data_store_operations.borrow_mut().insert(
            call_id,
            (
                PendingDataStoreOperation::UpdateWrite {
                    transform,
                    attempts: attempts + 1,
                },
                DataStoreRequestMessage {
                    call_id,
                    kind,
                    ..request.clone()
                },
            ),
        );
        self.ctx
            .scheduler
            .borrow_mut()
            .expect_answer(PendingRequestKind::DataStore, call_id);
    }

    fn complete_data_store_request(
        &self,
        call_id: u64,
        result: std::result::Result<DataStoreResponse, String>,
    ) {
        let Some(thread) = self.ctx.pending_data_stores.borrow_mut().remove(&call_id) else {
            return;
        };
        let Some((operation, request)) =
            self.ctx.data_store_operations.borrow_mut().remove(&call_id)
        else {
            self.resume_data_store(thread, Err("the storage request state was lost".into()));
            return;
        };
        let response = match result {
            Ok(response) => response,
            Err(error) => {
                self.resume_data_store(thread, Err(error));
                return;
            }
        };
        match (operation, response) {
            (PendingDataStoreOperation::Get, DataStoreResponse::Value { value, .. })
            | (PendingDataStoreOperation::Increment, DataStoreResponse::Value { value, .. }) => {
                self.resume_data_store(thread, Ok(StoreAnswer::Document(value)));
            }
            (PendingDataStoreOperation::Set, DataStoreResponse::Value { .. })
            | (PendingDataStoreOperation::Delete, DataStoreResponse::Value { .. }) => {
                self.resume_data_store(thread, Ok(StoreAnswer::Nothing));
            }
            (
                PendingDataStoreOperation::UpdateRead {
                    transform,
                    attempts,
                },
                DataStoreResponse::Value { value, version },
            )
            | (
                PendingDataStoreOperation::UpdateWrite {
                    transform,
                    attempts,
                },
                DataStoreResponse::Conflict { value, version },
            ) => self
                .continue_data_store_update(thread, &request, transform, attempts, value, version),
            (
                PendingDataStoreOperation::UpdateWrite { .. },
                DataStoreResponse::Value { value, .. },
            ) => {
                self.resume_data_store(thread, Ok(StoreAnswer::Document(value)));
            }
            _ => self.resume_data_store(thread, Err("invalid storage adapter response".into())),
        }
    }
}
