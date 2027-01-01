use asterune_platform::time::SystemTime;
use std::fmt::Write as _;

use tracing::Level;
use tracing::field::{Field, Visit};

use crate::filter::{self, SCRIPT};
use crate::time::Civil;

#[derive(Clone, Debug)]
pub struct Record {
    pub time: SystemTime,
    pub level: Level,
    pub target: String,
    pub area: String,
    pub message: String,
    pub fields: Vec<(String, String)>,
    pub source: Option<String>,
}

impl Record {
    pub fn new(level: Level, target: &str, message: impl Into<String>) -> Self {
        Self {
            time: SystemTime::now(),
            level,
            target: target.to_owned(),
            area: filter::area(target),
            message: message.into(),
            fields: Vec::new(),
            source: None,
        }
    }

    pub fn is_script(&self) -> bool {
        self.target == SCRIPT
    }

    pub fn text(&self) -> String {
        let mut text = self.message.clone();
        for (name, value) in &self.fields {
            let _ = write!(text, " {name}={}", quoted(value));
        }
        text
    }

    pub fn level_label(&self) -> &'static str {
        label(self.level)
    }

    pub fn file_line(&self) -> String {
        self.line(&Civil::local(self.time).date_time(), &self.area)
    }

    pub fn report_line(&self) -> String {
        match self.source.as_deref().filter(|_| !self.is_script()) {
            Some(source) => self.line(
                &Civil::local(self.time).date_time(),
                &format!("{} [{source}]", self.area),
            ),
            None => self.file_line(),
        }
    }

    pub fn console_line(&self) -> String {
        self.line(&Civil::local(self.time).clock(), &self.area)
    }

    fn line(&self, stamp: &str, area: &str) -> String {
        let text = self.text();
        let mut line = format!("{stamp} {} {area}: ", self.level_label());
        let indent = " ".repeat(4);
        for (index, part) in text.trim_end().split('\n').enumerate() {
            if index > 0 {
                line.push('\n');
                line.push_str(&indent);
            }
            line.push_str(part.trim_end_matches('\r'));
        }
        line
    }

    pub fn json(&self) -> serde_json::Value {
        let mut object = serde_json::Map::new();
        object.insert("time".into(), Civil::utc(self.time).iso().into());
        object.insert("level".into(), level_name(self.level).into());
        object.insert("area".into(), self.area.clone().into());
        object.insert("target".into(), self.target.clone().into());
        object.insert("message".into(), self.message.clone().into());
        for (name, value) in &self.fields {
            object
                .entry(name.clone())
                .or_insert_with(|| value.clone().into());
        }
        serde_json::Value::Object(object)
    }
}

pub(crate) fn label(level: Level) -> &'static str {
    match level {
        Level::ERROR => "ERROR",
        Level::WARN => " WARN",
        Level::INFO => " INFO",
        Level::DEBUG => "DEBUG",
        Level::TRACE => "TRACE",
    }
}

pub(crate) fn level_name(level: Level) -> &'static str {
    match level {
        Level::ERROR => "error",
        Level::WARN => "warn",
        Level::INFO => "info",
        Level::DEBUG => "debug",
        Level::TRACE => "trace",
    }
}

fn quoted(value: &str) -> String {
    if value.is_empty() || value.contains(char::is_whitespace) || value.contains('"') {
        format!("{value:?}")
    } else {
        value.to_owned()
    }
}

#[derive(Default)]
pub(crate) struct Fields {
    pub message: String,
    pub fields: Vec<(String, String)>,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_owned();
        } else if !field.name().starts_with("log.") {
            self.fields
                .push((field.name().to_owned(), value.to_owned()));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else if !field.name().starts_with("log.") {
            self.fields
                .push((field.name().to_owned(), format!("{value:?}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_quotes_fields_with_spaces() {
        let mut record = Record::new(Level::INFO, "asterune_engine::app", "Place loaded");
        record.fields.push(("place".into(), "Obby".into()));
        record.fields.push(("name".into(), "My Game".into()));
        record.fields.push(("note".into(), String::new()));
        assert_eq!(
            record.text(),
            "Place loaded place=Obby name=\"My Game\" note=\"\""
        );
    }

    #[test]
    fn lines_show_level_area_and_indent_continuations() {
        let record = Record::new(
            Level::WARN,
            "asterune_engine::render::gfx::device",
            "GPU error: Validation\n  in pass 3\r\n",
        );
        let line = record.console_line();
        let (_, rest) = line.split_once(' ').unwrap();
        assert_eq!(
            rest,
            " WARN engine.render.gfx: GPU error: Validation\n      in pass 3"
        );
    }

    #[test]
    fn report_line_names_engine_source_only() {
        let mut record = Record::new(Level::WARN, "asterune_engine::app", "Place loaded");
        record.source = Some("crates/engine/src/app.rs:12".into());
        assert!(
            record
                .report_line()
                .ends_with(" WARN engine.app [crates/engine/src/app.rs:12]: Place loaded")
        );
        assert!(!record.file_line().contains("app.rs"));
        let mut script = Record::new(Level::WARN, SCRIPT, "hello");
        script.source = Some("crates/runtime/src/native.rs:55".into());
        assert!(script.report_line().ends_with(" WARN script: hello"));
    }

    #[test]
    fn json_has_fields() {
        let mut record = Record::new(Level::ERROR, "asterune_server", "Session failed");
        record.fields.push(("players".into(), "3".into()));
        let json = record.json();
        assert_eq!(json["level"], "error");
        assert_eq!(json["area"], "server");
        assert_eq!(json["players"], "3");
        assert!(json["time"].as_str().unwrap().ends_with('Z'));
    }
}
