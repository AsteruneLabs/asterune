use glam::Vec3;
use mlua::{Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value};

use crate::enums;
use crate::input::InputEvent;
use crate::instance::ClassId;
use crate::scripting::context::Ctx;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::input::enum_item_by_value;
use crate::scripting::instances::tree::fire_hub;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::LuaSignal;
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::identity::LuaEnumItem;

const TEST_FAILURES_KEPT: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub struct TestFailure {
    pub description: String,
    pub time: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestReport {
    pub checks: u32,
    pub failures: u32,
    pub finished: bool,
    pub failed: Vec<TestFailure>,
}

impl TestReport {
    pub fn passed(&self) -> bool {
        self.finished && self.failures == 0
    }
}

fn test_service_guard(this: &LuaServiceObject, member: &str) -> mlua::Result<()> {
    this.only(ClassId::Tests, member)?;
    Ok(())
}

impl Ctx {
    fn test_report(&self) -> TestReport {
        TestReport {
            checks: self.test_checks.get(),
            failures: self.test_failures.get(),
            finished: self.test_finished.get(),
            failed: self.test_failed.borrow().clone(),
        }
    }

    fn record_check(&self, lua: &Lua, ok: bool, description: &str) -> mlua::Result<()> {
        self.test_checks
            .set(self.test_checks.get().saturating_add(1));
        if !ok {
            self.test_failures
                .set(self.test_failures.get().saturating_add(1));
            let time = self.scheduler.borrow().time;
            let mut failed = self.test_failed.borrow_mut();
            if failed.len() < TEST_FAILURES_KEPT {
                failed.push(TestFailure {
                    description: description.to_owned(),
                    time,
                });
            }
            drop(failed);
            self.record_log(
                ScriptLogLevel::Error,
                format!("check failed: {description}"),
            );
        }
        let args = [
            Value::Boolean(ok),
            Value::String(lua.create_string(description)?),
        ];
        self.queue_parallel_listeners(&self.test_checked, &args);
        fire_hub(lua, self, &self.test_checked, &args);
        Ok(())
    }
}

fn report_table(lua: &Lua, report: &TestReport) -> mlua::Result<Value> {
    let table = lua.create_table()?;
    table.set("Checks", report.checks)?;
    table.set("Failures", report.failures)?;
    table.set("Finished", report.finished)?;
    table.set("Passed", report.passed())?;
    let failed = lua.create_table_with_capacity(report.failed.len(), 0)?;
    for failure in &report.failed {
        let entry = lua.create_table_with_capacity(0, 2)?;
        entry.set("Description", failure.description.as_str())?;
        entry.set("Time", failure.time)?;
        entry.set_readonly(true);
        failed.push(entry)?;
    }
    failed.set_readonly(true);
    table.set("Failed", failed)?;
    table.set_readonly(true);
    Ok(Value::Table(table))
}

pub(super) fn add_test_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    fields.add_field_method_get("Running", |_, this| {
        test_service_guard(this, "Running")?;
        Ok(!this.ctx.test_finished.get())
    });
    fields.add_field_method_get("Checks", |_, this| {
        test_service_guard(this, "Checks")?;
        Ok(this.ctx.test_checks.get())
    });
    fields.add_field_method_get("Failures", |_, this| {
        test_service_guard(this, "Failures")?;
        Ok(this.ctx.test_failures.get())
    });
    fields.add_field_method_get("Input", |_, this| {
        test_service_guard(this, "Input")?;
        Ok(LuaTestInput {
            ctx: this.ctx.clone(),
        })
    });
    fields.add_field_method_get("Checked", |_, this| {
        test_service_guard(this, "Checked")?;
        Ok(LuaSignal {
            hub: this.ctx.test_checked.clone(),
        })
    });
    fields.add_field_method_get("Finished", |_, this| {
        test_service_guard(this, "Finished")?;
        Ok(LuaSignal {
            hub: this.ctx.test_finished_hub.clone(),
        })
    });
}

pub(super) fn add_test_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    methods.add_method("Check", |lua, this, (ok, description): (bool, String)| {
        test_service_guard(this, "Check")?;
        this.ctx.record_check(lua, ok, &description)?;
        Ok(ok)
    });
    methods.add_method("Fail", |lua, this, description: String| {
        test_service_guard(this, "Fail")?;
        this.ctx.record_check(lua, false, &description)?;
        Ok(())
    });
    methods.add_method("Finish", |lua, this, ()| {
        test_service_guard(this, "Finish")?;
        if this.ctx.test_finished.get() {
            return Err(mlua::Error::runtime("this run has already finished"));
        }
        this.ctx.test_finished.set(true);
        let report = this.ctx.test_report();
        this.ctx.record_log(
            ScriptLogLevel::Output,
            format!(
                "checks finished: {} passed, {} failed",
                report.checks - report.failures,
                report.failures
            ),
        );
        let report = report_table(lua, &report)?;
        let args = [report.clone()];
        this.ctx
            .queue_parallel_listeners(&this.ctx.test_finished_hub, &args);
        fire_hub(lua, &this.ctx, &this.ctx.test_finished_hub, &args);
        Ok(report)
    });
    methods.add_method("Summary", |lua, this, ()| {
        test_service_guard(this, "Summary")?;
        report_table(lua, &this.ctx.test_report())
    });
}

#[derive(Clone)]
pub(crate) struct LuaTestInput {
    ctx: Ctx,
}

fn test_key_code(value: &Value, member: &str) -> mlua::Result<u32> {
    match value {
        Value::UserData(data) => {
            if let Ok(item) = data.borrow::<LuaEnumItem>()
                && item.enum_type == "KeyCode"
            {
                return Ok(item.value);
            }
            Err(mlua::Error::runtime(format!(
                "{member} takes an Enum.KeyCode or a key name"
            )))
        }
        Value::String(text) => {
            let text = text.to_str()?;
            if let Some((_, code)) = enums::KEY_CODES
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&text))
            {
                return Ok(*code);
            }
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(one), None) if one.is_ascii() => {
                    Ok(u32::from(one.to_ascii_lowercase() as u8))
                }
                _ => Err(mlua::Error::runtime(format!(
                    "{member}: '{text}' is not a key; Enum.KeyCode names them"
                ))),
            }
        }
        _ => Err(mlua::Error::runtime(format!(
            "{member} takes an Enum.KeyCode or a key name"
        ))),
    }
}

fn test_mouse_button(value: Option<Value>, member: &str) -> mlua::Result<u32> {
    match value {
        None | Some(Value::Nil) => Ok(0),
        Some(Value::UserData(data)) => {
            if let Ok(item) = data.borrow::<LuaEnumItem>()
                && item.enum_type == "UserInputType"
                && enums::USER_INPUT_TYPE_MOUSE_BUTTONS.contains(&item.value)
            {
                return Ok(item.value);
            }
            Err(mlua::Error::runtime(format!(
                "{member} takes Enum.UserInputType.MouseButton1, 2 or 3"
            )))
        }
        Some(_) => Err(mlua::Error::runtime(format!(
            "{member} takes Enum.UserInputType.MouseButton1, 2 or 3"
        ))),
    }
}

fn test_position(value: &Value, member: &str) -> mlua::Result<Vec3> {
    match value {
        Value::Vector(point) => Ok(Vec3::new(point.x(), point.y(), point.z())),
        Value::UserData(data) => {
            if let Ok(point) = data.borrow::<LuaVec2>() {
                return Ok(Vec3::new(point.0.x, point.0.y, 0.0));
            }
            Err(mlua::Error::runtime(format!(
                "{member} takes a Vector2 or a Vector3"
            )))
        }
        _ => Err(mlua::Error::runtime(format!(
            "{member} takes a Vector2 or a Vector3"
        ))),
    }
}

impl LuaTestInput {
    fn key(&self, lua: &Lua, code: u32, state: u32) -> bool {
        self.ctx.dispatch_input_from(
            lua,
            InputEvent {
                input_type: 8,
                state,
                key_code: code,
                position: Vec3::ZERO,
                delta: Vec3::ZERO,
            },
            false,
        )
    }

    fn button(&self, lua: &Lua, button: u32, state: u32) -> bool {
        let position = self.pointer();
        self.ctx.dispatch_input_from(
            lua,
            InputEvent {
                input_type: button,
                state,
                key_code: 0,
                position,
                delta: Vec3::ZERO,
            },
            false,
        )
    }

    fn pointer(&self) -> Vec3 {
        let Some(player) = self.ctx.resolve_local_player_id() else {
            return Vec3::ZERO;
        };
        let state = self.ctx.world.borrow().mouse(player);
        Vec3::new(state.x, state.y, 0.0)
    }
}

impl UserData for LuaTestInput {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "TestInput");
        fields.add_field_method_get("ClassName", |_, _| Ok("TestInput"));
        fields.add_field_method_get("KeysDown", |lua, this| {
            let down = this.ctx.world.borrow().input().keys_down().to_vec();
            let list = lua.create_table_with_capacity(down.len(), 0)?;
            for code in down {
                list.push(enum_item_by_value(
                    "KeyCode",
                    enums::KEY_CODES,
                    code,
                    "Unknown",
                ))?;
            }
            Ok(list)
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("Press", |lua, this, key: Value| {
            Ok(this.key(lua, test_key_code(&key, "Press")?, 0))
        });
        methods.add_method("Release", |lua, this, key: Value| {
            Ok(this.key(lua, test_key_code(&key, "Release")?, 2))
        });
        methods.add_method("Tap", |lua, this, key: Value| {
            let code = test_key_code(&key, "Tap")?;
            let sunk = this.key(lua, code, 0);
            this.key(lua, code, 2);
            Ok(sunk)
        });
        methods.add_method("Type", |lua, this, text: String| {
            for character in text.chars() {
                if !character.is_ascii() {
                    return Err(mlua::Error::runtime(format!(
                        "Type: '{character}' has no key; type what a keyboard can send"
                    )));
                }
                let code = u32::from(character.to_ascii_lowercase() as u8);
                this.key(lua, code, 0);
                this.key(lua, code, 2);
            }
            Ok(())
        });
        methods.add_method("MouseDown", |lua, this, button: Option<Value>| {
            Ok(this.button(lua, test_mouse_button(button, "MouseDown")?, 0))
        });
        methods.add_method("MouseUp", |lua, this, button: Option<Value>| {
            Ok(this.button(lua, test_mouse_button(button, "MouseUp")?, 2))
        });
        methods.add_method("Click", |lua, this, button: Option<Value>| {
            let button = test_mouse_button(button, "Click")?;
            let sunk = this.button(lua, button, 0);
            this.button(lua, button, 2);
            Ok(sunk)
        });
        methods.add_method(
            "Move",
            |lua, this, (position, delta): (Value, Option<Value>)| {
                let position = test_position(&position, "Move")?;
                let delta = match delta {
                    None | Some(Value::Nil) => position - this.pointer(),
                    Some(value) => test_position(&value, "Move")?,
                };
                this.ctx.dispatch_input_from(
                    lua,
                    InputEvent {
                        input_type: enums::USER_INPUT_TYPE_MOUSE_MOVEMENT,
                        state: enums::USER_INPUT_STATE_CHANGE,
                        key_code: 0,
                        position,
                        delta,
                    },
                    false,
                );
                Ok(())
            },
        );
        methods.add_method("Scroll", |lua, this, amount: f32| {
            let position = this.pointer();
            this.ctx.dispatch_input_from(
                lua,
                InputEvent {
                    input_type: 3,
                    state: enums::USER_INPUT_STATE_CHANGE,
                    key_code: 0,
                    position: Vec3::new(position.x, position.y, amount),
                    delta: Vec3::new(0.0, 0.0, amount),
                },
                false,
            );
            Ok(())
        });
        methods.add_method("ReleaseAll", |lua, this, ()| {
            let keys = this.ctx.world.borrow().input().keys_down().to_vec();
            for code in keys {
                this.key(lua, code, 2);
            }
            let buttons = this.ctx.world.borrow().input().buttons_down().to_vec();
            for button in buttons {
                this.button(lua, button, 2);
            }
            this.ctx.world.borrow_mut().clear_control_intent();
            Ok(())
        });
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("TestInput".to_owned()));
    }
}

impl ScriptHost {
    pub fn test_report(&self) -> TestReport {
        self.ctx.test_report()
    }
}
