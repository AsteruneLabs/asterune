use mlua::{IntoLua, UserDataFields, UserDataMethods, Value};

use crate::enums;
use crate::instance::ClassId;
use crate::scripting::console::EntryKind;
use crate::scripting::context::Ctx;
use crate::scripting::host::setup::{LogRecord, ScriptHost, ScriptLog, ScriptLogLevel};
use crate::scripting::input::enum_item_by_value;
use crate::scripting::instances::tree::fire_hub;
use crate::scripting::services::object::LuaServiceObject;
use crate::scripting::signals::LuaSignal;

pub(crate) const LOG_HISTORY_LINES: usize = 1000;

impl Ctx {
    pub(crate) fn record_log(&self, level: ScriptLogLevel, message: String) {
        self.record_log_from(level, message, None);
    }

    pub(crate) fn record_log_from(
        &self,
        level: ScriptLogLevel,
        message: String,
        source: Option<(String, u32)>,
    ) {
        log_script_line(level, &message, source.as_ref());
        self.console_line(
            match level {
                ScriptLogLevel::Output => EntryKind::Output,
                ScriptLogLevel::Warning => EntryKind::Warning,
                ScriptLogLevel::Error => EntryKind::Error,
            },
            &message,
            source,
        );
        {
            let mut logs = self.logs.borrow_mut();
            if logs.len() == LOG_HISTORY_LINES {
                logs.pop_front();
            }
            logs.push_back(ScriptLog {
                level,
                message: message.clone(),
            });
        }
        let time = self.scheduler.borrow().time;
        {
            let mut history = self.log_history.borrow_mut();
            if history.len() == LOG_HISTORY_LINES {
                history.pop_front();
            }
            history.push_back(LogRecord {
                level,
                message: message.clone(),
                time,
            });
        }
        if self.log_message_firing.get() || self.log_message.borrow().listeners.is_empty() {
            return;
        }
        let Some(lua) = self.prompt_lua() else { return };
        let Ok(text) = lua.create_string(&message) else {
            return;
        };
        let Ok(level) = enum_item_by_value("LogLevel", enums::LOG_LEVELS, level.wire(), "Output")
            .into_lua(&lua)
        else {
            return;
        };
        let args = [Value::String(text), level, Value::Number(time)];
        self.log_message_firing.set(true);
        self.queue_parallel_listeners(&self.log_message, &args);
        fire_hub(&lua, self, &self.log_message, &args);
        self.log_message_firing.set(false);
    }
}

fn log_script_line(level: ScriptLogLevel, message: &str, source: Option<&(String, u32)>) {
    let at = source.map(|(chunk, line)| format!("{chunk}:{line}"));
    match (level, at) {
        (ScriptLogLevel::Output, Some(at)) => {
            tracing::info!(target: asterune_log::SCRIPT, source = %at, "{message}")
        }
        (ScriptLogLevel::Output, None) => tracing::info!(target: asterune_log::SCRIPT, "{message}"),
        (ScriptLogLevel::Warning, Some(at)) => {
            tracing::warn!(target: asterune_log::SCRIPT, source = %at, "{message}")
        }
        (ScriptLogLevel::Warning, None) => {
            tracing::warn!(target: asterune_log::SCRIPT, "{message}")
        }
        (ScriptLogLevel::Error, _) => tracing::error!(target: asterune_log::SCRIPT, "{message}"),
    }
}

fn log_service_guard(this: &LuaServiceObject, member: &str) -> mlua::Result<()> {
    this.only(ClassId::Log, member)?;
    Ok(())
}

pub(super) fn add_log_service_fields<F: UserDataFields<LuaServiceObject>>(fields: &mut F) {
    fields.add_field_method_get("Message", |_, this| {
        log_service_guard(this, "Message")?;
        Ok(LuaSignal {
            hub: this.ctx.log_message.clone(),
        })
    });
}

pub(super) fn add_log_service_methods<M: UserDataMethods<LuaServiceObject>>(methods: &mut M) {
    methods.add_method("History", |lua, this, ()| {
        log_service_guard(this, "History")?;
        let lines = this.ctx.log_history.borrow().clone();
        let list = lua.create_table_with_capacity(lines.len(), 0)?;
        for line in &lines {
            let entry = lua.create_table_with_capacity(0, 3)?;
            entry.set("Text", line.message.as_str())?;
            entry.set(
                "Level",
                enum_item_by_value("LogLevel", enums::LOG_LEVELS, line.level.wire(), "Output"),
            )?;
            entry.set("Time", line.time)?;
            list.push(entry)?;
        }
        Ok(list)
    });
    methods.add_method("Clear", |_, this, ()| {
        log_service_guard(this, "Clear")?;
        this.ctx.log_history.borrow_mut().clear();
        Ok(())
    });
}

impl ScriptHost {
    pub fn console_engine_line(&self, level: tracing::Level, text: &str) {
        let kind = match level {
            tracing::Level::ERROR => EntryKind::Error,
            tracing::Level::WARN => EntryKind::Warning,
            _ => EntryKind::Info,
        };
        self.ctx.console_engine_line(kind, text);
    }

    pub fn log_history(&self) -> Vec<LogRecord> {
        self.ctx.log_history.borrow().iter().cloned().collect()
    }
}
