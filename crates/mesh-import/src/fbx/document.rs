use std::collections::HashMap;

use glam::DVec3;

use super::tree::{Node, Prop};

pub(crate) struct Object<'d, 'a> {
    pub id: i64,
    pub name: &'d str,
    pub class: &'d str,
    pub kind: &'d str,
    pub node: &'d Node<'a>,
}

#[derive(Clone, Copy)]
pub(crate) struct Link<'d> {
    pub other: i64,
    pub property: Option<&'d str>,
}

pub(crate) struct Document<'d, 'a> {
    pub objects: HashMap<i64, Object<'d, 'a>>,
    pub order: Vec<i64>,
    children: HashMap<i64, Vec<Link<'d>>>,
    parents: HashMap<i64, Vec<Link<'d>>>,
    templates: HashMap<&'d str, PropertyMap<'d, 'a>>,
    pub settings: PropertyMap<'d, 'a>,
}

#[derive(Default)]
pub(crate) struct PropertyMap<'d, 'a> {
    values: HashMap<&'d str, &'d [Prop<'a>]>,
}

impl<'d, 'a> PropertyMap<'d, 'a> {
    pub fn read(node: Option<&'d Node<'a>>) -> Self {
        let mut values = HashMap::new();
        let Some(node) = node else {
            return Self { values };
        };
        let (block, entry, skip) = match node.child("Properties70") {
            Some(block) => (block, "P", 4),
            None => match node.child("Properties60") {
                Some(block) => (block, "Property", 3),
                None => return Self { values },
            },
        };
        for p in block.children_named(entry) {
            if let Some(name) = p.props.first().and_then(Prop::as_str) {
                values.insert(name, p.props.get(skip..).unwrap_or(&[]));
            }
        }
        Self { values }
    }

    fn get(&self, name: &str) -> Option<&'d [Prop<'a>]> {
        self.values.get(name).copied()
    }
}

pub(crate) struct Properties<'p, 'd, 'a> {
    own: PropertyMap<'d, 'a>,
    template: Option<&'p PropertyMap<'d, 'a>>,
}

impl<'d, 'a> Properties<'_, 'd, 'a> {
    pub fn values(&self, name: &str) -> Option<&'d [Prop<'a>]> {
        self.own
            .get(name)
            .or_else(|| self.template.and_then(|template| template.get(name)))
    }

    pub fn f64(&self, name: &str) -> Option<f64> {
        self.values(name)?.first()?.as_f64()
    }

    pub fn f64_or(&self, name: &str, default: f64) -> f64 {
        self.f64(name).unwrap_or(default)
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        self.values(name)?.first()?.as_i64()
    }

    pub fn vec3(&self, name: &str) -> Option<DVec3> {
        let values = self.values(name)?;
        Some(DVec3::new(
            values.first()?.as_f64()?,
            values.get(1)?.as_f64()?,
            values.get(2)?.as_f64()?,
        ))
    }

    pub fn vec3_or(&self, name: &str, default: DVec3) -> DVec3 {
        self.vec3(name).unwrap_or(default)
    }

    pub fn text(&self, name: &str) -> Option<&'d str> {
        self.values(name)?.first()?.as_str()
    }
}

pub(crate) fn clean_name(raw: &str) -> &str {
    match raw.split_once('\0') {
        Some((name, _)) => name,
        None => raw.split_once("::").map_or(raw, |(_, name)| name),
    }
}

impl<'d, 'a> Document<'d, 'a> {
    pub fn new(nodes: &'d [Node<'a>]) -> Self {
        let find = |name: &str| nodes.iter().find(|node| node.name == name);
        let mut objects = HashMap::new();
        let mut order = Vec::new();
        if let Some(block) = find("Objects") {
            for node in &block.children {
                let Some(id) = node.prop(0).and_then(Prop::as_i64) else {
                    continue;
                };
                let raw = node.prop(1).and_then(Prop::as_str).unwrap_or("");
                order.push(id);
                objects.insert(
                    id,
                    Object {
                        id,
                        name: clean_name(raw),
                        class: &node.name,
                        kind: node.prop(2).and_then(Prop::as_str).unwrap_or(""),
                        node,
                    },
                );
            }
        }
        let mut children: HashMap<i64, Vec<Link<'d>>> = HashMap::new();
        let mut parents: HashMap<i64, Vec<Link<'d>>> = HashMap::new();
        if let Some(block) = find("Connections") {
            for connection in block.children_named("C") {
                let (Some(child), Some(parent)) = (
                    connection.prop(1).and_then(Prop::as_i64),
                    connection.prop(2).and_then(Prop::as_i64),
                ) else {
                    continue;
                };
                let property = connection.prop(3).and_then(Prop::as_str);
                children.entry(parent).or_default().push(Link {
                    other: child,
                    property,
                });
                parents.entry(child).or_default().push(Link {
                    other: parent,
                    property,
                });
            }
        }
        let mut templates = HashMap::new();
        if let Some(block) = find("Definitions") {
            for object_type in block.children_named("ObjectType") {
                let Some(name) = object_type.prop(0).and_then(Prop::as_str) else {
                    continue;
                };
                if let Some(template) = object_type.child("PropertyTemplate") {
                    templates.insert(name, PropertyMap::read(Some(template)));
                }
            }
        }
        let settings = PropertyMap::read(find("GlobalSettings"));
        Self {
            objects,
            order,
            children,
            parents,
            templates,
            settings,
        }
    }

    pub fn properties<'p>(&'p self, object: &Object<'d, 'a>) -> Properties<'p, 'd, 'a> {
        Properties {
            own: PropertyMap::read(Some(object.node)),
            template: self.templates.get(object.class),
        }
    }

    pub fn settings(&self) -> Properties<'_, 'd, 'a> {
        Properties {
            own: PropertyMap::default(),
            template: Some(&self.settings),
        }
    }

    pub fn object(&self, id: i64) -> Option<&Object<'d, 'a>> {
        self.objects.get(&id)
    }

    pub fn children_of(&self, id: i64) -> impl Iterator<Item = (Link<'d>, &Object<'d, 'a>)> {
        self.children
            .get(&id)
            .into_iter()
            .flatten()
            .filter_map(|link| Some((*link, self.objects.get(&link.other)?)))
    }

    pub fn parents_of(&self, id: i64) -> impl Iterator<Item = (Link<'d>, &Object<'d, 'a>)> {
        self.parents
            .get(&id)
            .into_iter()
            .flatten()
            .filter_map(|link| Some((*link, self.objects.get(&link.other)?)))
    }
}
