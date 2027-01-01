use std::sync::LazyLock;

use asterune_game_core::project_settings::{
    self as schema, Control, DefaultValue, SettingSpec, Shown, Wanted,
};
use asterune_game_core::world_api::{CoreSettingRequest, CoreSettingValue};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Setting(Control),
    Action(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub key: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    pub kind: Kind,
    pub shown: Shown,
    pub group: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: &'static str,
    pub hint: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub id: &'static str,
    pub rows: Vec<Row>,
    pub headset: bool,
}

pub static SECTIONS: LazyLock<Vec<Section>> =
    LazyLock::new(|| sections_for(cfg!(target_family = "wasm")));

pub fn sections_for(web_page: bool) -> Vec<Section> {
    schema::menu_pages(true)
        .map(|page| {
            let mut rows: Vec<Row> = schema::menu_rows(page)
                .into_iter()
                .filter(|(_, menu)| !(web_page && menu.desktop))
                .map(|(spec, menu)| Row {
                    key: spec.store,
                    title: menu.title,
                    hint: spec.docs,
                    kind: Kind::Setting(menu.control),
                    shown: menu.shown,
                    group: menu.group,
                })
                .collect();
            rows.extend(page.actions.iter().map(|action| Row {
                key: "",
                title: action.title,
                hint: action.hint,
                kind: Kind::Action(action.id),
                shown: Shown::Always,
                group: "",
            }));
            Section {
                id: page.name,
                rows,
                headset: page.headset,
            }
        })
        .collect()
}

pub fn section(id: &str) -> Option<&'static Section> {
    SECTIONS.iter().find(|section| section.id == id)
}

pub fn find(id: &str) -> Option<&'static Row> {
    SECTIONS
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.id() == id)
}

pub fn sections(headset: bool) -> impl Iterator<Item = &'static Section> {
    SECTIONS
        .iter()
        .filter(move |section| headset || !section.headset)
}

fn default_json(spec: &SettingSpec) -> Value {
    match spec.default {
        DefaultValue::Number(value) => Value::from(value),
        DefaultValue::Integer(value) => Value::from(value),
        DefaultValue::Bool(value) => Value::from(value),
        DefaultValue::Choice(value) => Value::from(value),
        DefaultValue::Vector3(value) => Value::from(value.to_vec()),
        DefaultValue::Names(names) => Value::from(names.to_vec()),
    }
}

pub fn value(settings: &Value, key: &str) -> Value {
    match &settings[key] {
        Value::Null => schema::by_store(key).map_or(Value::Null, |(_, spec)| default_json(spec)),
        value => value.clone(),
    }
}

pub fn restore(handheld: bool) -> impl Iterator<Item = CoreSettingRequest> {
    SECTIONS
        .iter()
        .flat_map(|section| &section.rows)
        .filter_map(move |row| {
            let (_, spec) = schema::by_store(row.key)?;
            let value = match spec.default {
                DefaultValue::Choice(_) if handheld && row.key == "quality" => {
                    CoreSettingValue::Text("medium".to_owned())
                }
                DefaultValue::Number(value) => CoreSettingValue::Number(value),
                DefaultValue::Integer(value) => CoreSettingValue::Number(value as f64),
                DefaultValue::Bool(value) => CoreSettingValue::Bool(value),
                DefaultValue::Choice(value) => CoreSettingValue::Text(value.to_owned()),
                DefaultValue::Vector3(_) | DefaultValue::Names(_) => return None,
            };
            Some(CoreSettingRequest {
                name: row.key.to_owned(),
                value,
            })
        })
}

fn matches(wanted: Wanted, value: &Value) -> bool {
    match wanted {
        Wanted::Text(text) => value.as_str() == Some(text),
        Wanted::Bool(flag) => value.as_bool() == Some(flag),
    }
}

fn nearest_step(steps: &[(f64, &'static str)], number: f64) -> usize {
    steps
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (a.0 - number).abs().total_cmp(&(b.0 - number).abs()))
        .map_or(0, |(at, _)| at)
}

impl Row {
    pub fn id(&self) -> &'static str {
        match self.kind {
            Kind::Action(action) => action,
            Kind::Setting(_) => self.key,
        }
    }

    pub fn choices(&self) -> Vec<Choice> {
        match self.kind {
            Kind::Setting(Control::Select(choices)) => choices
                .iter()
                .map(|choice| Choice {
                    id: choice.id.to_owned(),
                    label: choice.label,
                    hint: choice.hint,
                })
                .collect(),
            Kind::Setting(Control::Steps(steps)) => steps
                .iter()
                .map(|(value, label)| Choice {
                    id: value.to_string(),
                    label,
                    hint: "",
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn chosen(&self, settings: &Value) -> usize {
        let current = value(settings, self.key);
        match self.kind {
            Kind::Setting(Control::Select(choices)) => choices
                .iter()
                .position(|choice| Some(choice.id) == current.as_str())
                .unwrap_or(0),
            Kind::Setting(Control::Steps(steps)) => {
                nearest_step(steps, current.as_f64().unwrap_or(1.0))
            }
            _ => 0,
        }
    }

    pub fn choose(&self, at: usize) -> Option<CoreSettingRequest> {
        let value = match self.kind {
            Kind::Setting(Control::Select(choices)) => {
                CoreSettingValue::Text(choices.get(at)?.id.to_owned())
            }
            Kind::Setting(Control::Steps(steps)) => CoreSettingValue::Number(steps.get(at)?.0),
            _ => return None,
        };
        Some(self.request(value))
    }

    fn request(&self, value: CoreSettingValue) -> CoreSettingRequest {
        CoreSettingRequest {
            name: self.key.to_owned(),
            value,
        }
    }

    pub fn set_switch(&self, on: bool) -> CoreSettingRequest {
        self.request(CoreSettingValue::Bool(on))
    }

    pub fn set_number(&self, value: f64) -> CoreSettingRequest {
        self.request(CoreSettingValue::Number(value))
    }

    pub fn applies(&self, settings: &Value) -> bool {
        match self.shown {
            Shown::Always => true,
            Shown::When(key, wanted) => matches(wanted, &value(settings, key)),
            Shown::Unless(key, wanted) => !matches(wanted, &value(settings, key)),
        }
    }

    pub fn shows(&self, settings: &Value) -> String {
        let current = value(settings, self.key);
        match self.kind {
            Kind::Setting(Control::Select(choices)) => {
                let id = match &current {
                    Value::String(text) => text.clone(),
                    Value::Number(number) => number.to_string(),
                    _ => String::new(),
                };
                choices
                    .iter()
                    .find(|choice| choice.id == id)
                    .map_or(id, |choice| choice.label.to_owned())
            }
            Kind::Setting(Control::Steps(steps)) => steps
                [nearest_step(steps, current.as_f64().unwrap_or(1.0))]
            .1
            .to_owned(),
            Kind::Setting(Control::Switch) => (if current.as_bool().unwrap_or(false) {
                "On"
            } else {
                "Off"
            })
            .into(),
            Kind::Setting(Control::Slider { format, .. }) => {
                format.show(current.as_f64().unwrap_or(0.0))
            }
            Kind::Action(_) => String::new(),
        }
    }
}
