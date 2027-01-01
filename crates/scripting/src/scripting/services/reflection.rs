use mlua::{Lua, UserDataMethods, Value};

use crate::api;
use crate::api::{ClassSpec, Family};
use crate::enums::THREAD_SAFETIES;
use crate::instance::ClassId;
use crate::scripting::context::Ctx;
use crate::scripting::instances::tree::enum_item;
use crate::scripting::services::json::service_instance_arg;
use crate::scripting::services::object::{LuaServiceObject, string_list_table};

fn member_kind(ctx: &Ctx, class: &str, member: &str) -> crate::api::MemberKind {
    if let Some(kind) = crate::instance::object::ComponentKind::from_name(class) {
        let method = crate::scripting::objects::builtin::METHODS
            .iter()
            .any(|&(owner, name, _, _)| name == member && owner.is_none_or(|owner| owner == kind));
        return if method {
            crate::api::MemberKind::Method
        } else {
            crate::api::MemberKind::Property
        };
    }
    let world = ctx.world.borrow();
    let registry = &world.data_model.reflection;
    let found = registry
        .class(class)
        .and_then(|descriptor| descriptor.members.iter().find(|m| m.name == member))
        .or_else(|| {
            registry
                .classes()
                .filter(|descriptor| {
                    api::is_a(descriptor.name, class) || api::is_a(class, descriptor.name)
                })
                .find_map(|descriptor| descriptor.members.iter().find(|m| m.name == member))
        });
    match found.map(|descriptor| descriptor.kind) {
        Some(crate::reflection::MemberKind::Property) => crate::api::MemberKind::Property,
        Some(crate::reflection::MemberKind::Event) => crate::api::MemberKind::Event,
        Some(crate::reflection::MemberKind::Method) | None => crate::api::MemberKind::Method,
    }
}

fn reflected_class_arg(this: &LuaServiceObject, value: &Value, what: &str) -> mlua::Result<String> {
    match value {
        Value::String(name) => Ok(name.to_str()?.to_string()),
        Value::UserData(_) => {
            let id = service_instance_arg(&this.ctx, value.clone(), what)?;
            this.ctx
                .world
                .borrow()
                .node(id)
                .map(|node| node.class.name().to_owned())
                .ok_or_else(|| {
                    mlua::Error::runtime(format!("{what} was given a destroyed Instance"))
                })
        }
        _ => Err(mlua::Error::runtime(format!(
            "{what} expects a class name or an Instance"
        ))),
    }
}

fn rule_table(
    lua: &Lua,
    tag: &'static str,
    classes: &'static [&'static str],
) -> mlua::Result<mlua::Table> {
    let table = lua.create_table()?;
    table.set("Rule", tag)?;
    table.set("Classes", string_list_table(lua, &owned(classes))?)?;
    Ok(table)
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn parent_rule_table(lua: &Lua, class: &str) -> mlua::Result<mlua::Table> {
    use crate::api::ParentRule;
    match api::parent_rule(class) {
        ParentRule::Any => rule_table(lua, "Any", &[]),
        ParentRule::Anywhere => rule_table(lua, "Anywhere", &[]),
        ParentRule::Under(classes) => rule_table(lua, "Under", classes),
        ParentRule::Unparentable => rule_table(lua, "Unparentable", &[]),
    }
}

fn child_rule_table(lua: &Lua, class: &str) -> mlua::Result<mlua::Table> {
    use crate::api::ChildRule;
    match api::child_rule(class) {
        ChildRule::Any => rule_table(lua, "Any", &[]),
        ChildRule::Storage => rule_table(lua, "Storage", &[]),
        ChildRule::Only(classes) => rule_table(lua, "Only", classes),
        ChildRule::Nothing => rule_table(lua, "Nothing", &[]),
    }
}

fn verdict_table(
    lua: &Lua,
    child: &str,
    verdict: crate::api::Containment,
) -> mlua::Result<mlua::Table> {
    use crate::api::Containment;
    let table = lua.create_table()?;
    table.set("Allowed", verdict.is_allowed())?;
    table.set("Verdict", verdict.tag())?;
    table.set("Reason", verdict.reason())?;
    match verdict {
        Containment::NotItsPlace { child, belongs } => {
            table.set("Child", child)?;
            table.set("Belongs", string_list_table(lua, &owned(belongs))?)?;
        }
        Containment::NotAccepted {
            parent,
            accepts,
            inverted,
        } => {
            table.set("Parent", parent)?;
            table.set("Accepts", string_list_table(lua, &owned(accepts))?)?;
            table.set("Inverted", inverted)?;
        }
        Containment::Unparentable { child } => {
            table.set("Child", child)?;
        }
        Containment::Allowed | Containment::RootHoldsServices | Containment::Unknown => {}
    }
    if let Some(home) = api::natural_home(child) {
        table.set("Home", home)?;
    }
    Ok(table)
}

fn class_table(lua: &Lua, spec: &'static ClassSpec) -> mlua::Result<mlua::Table> {
    use crate::api::ClassKind;
    let name = spec.name();
    let table = lua.create_table()?;
    table.set("Name", name)?;
    table.set("Superclass", spec.superclass)?;
    table.set(
        "Kind",
        match spec.kind {
            ClassKind::Abstract => "Abstract",
            ClassKind::Creatable => "Creatable",
            ClassKind::Singleton => "Singleton",
            ClassKind::Service => "Service",
        },
    )?;
    table.set("Creatable", spec.is_creatable())?;
    table.set("Service", spec.is_service())?;
    let family = api::family(name);
    table.set("Family", family.id())?;
    table.set("FamilyLabel", family.label())?;
    table.set("Parents", parent_rule_table(lua, name)?)?;
    table.set("Children", child_rule_table(lua, name)?)?;
    table.set("Container", api::is_container(name))?;
    if let Some(home) = api::required_home(name) {
        table.set("RequiredHome", home)?;
    }
    if let Some(home) = api::natural_home(name) {
        table.set("Home", home)?;
    }
    let ancestry: Vec<String> = api::ancestry(name).map(|step| step.to_owned()).collect();
    table.set("Ancestry", string_list_table(lua, &ancestry)?)?;
    Ok(table)
}

struct ClassFilter {
    creatable: Option<bool>,
    service: Option<bool>,
    family: Option<String>,
}

impl ClassFilter {
    fn read(value: Option<mlua::Table>) -> mlua::Result<Self> {
        let Some(table) = value else {
            return Ok(Self {
                creatable: None,
                service: None,
                family: None,
            });
        };
        Ok(Self {
            creatable: table.get("Creatable")?,
            service: table.get("Service")?,
            family: table.get("Family")?,
        })
    }

    fn admits(&self, spec: &ClassSpec) -> bool {
        if self
            .creatable
            .is_some_and(|want| want != spec.is_creatable())
        {
            return false;
        }
        if self.service.is_some_and(|want| want != spec.is_service()) {
            return false;
        }
        if let Some(family) = &self.family
            && api::family(spec.name()).id() != family
        {
            return false;
        }
        true
    }
}

pub(super) fn add_reflection_service_methods<M: UserDataMethods<LuaServiceObject>>(
    methods: &mut M,
) {
    methods.add_method("CanParent", |lua, this, (child, parent): (Value, Value)| {
        this.only(ClassId::Reflection, "CanParent")?;
        let child = reflected_class_arg(this, &child, "CanParent")?;
        let parent = reflected_class_arg(this, &parent, "CanParent")?;
        let belongs = api::can_parent(&child, &parent);
        let table = verdict_table(lua, &child, api::must_parent(&child, &parent))?;
        table.set("Advised", belongs.is_allowed())?;
        if !belongs.is_allowed() {
            table.set("Advice", belongs.reason())?;
        }
        Ok(table)
    });

    methods.add_method(
        "GetAcceptedChildren",
        |lua, this, (parent, filter): (Value, Option<mlua::Table>)| {
            this.only(ClassId::Reflection, "GetAcceptedChildren")?;
            let parent = reflected_class_arg(this, &parent, "GetAcceptedChildren")?;
            let filter = ClassFilter::read(filter)?;
            let names: Vec<String> = api::classes()
                .filter(|spec| filter.admits(spec))
                .filter(|spec| api::can_parent(spec.name(), &parent).is_allowed())
                .map(|spec| spec.name().to_owned())
                .collect();
            string_list_table(lua, &names)
        },
    );

    methods.add_method("GetHome", |lua, this, class: Value| {
        this.only(ClassId::Reflection, "GetHome")?;
        let class = reflected_class_arg(this, &class, "GetHome")?;
        let table = lua.create_table()?;
        table.set("Required", api::required_home(&class))?;
        table.set("Natural", api::natural_home(&class))?;
        Ok(table)
    });

    methods.add_method("GetClass", |lua, this, class: Value| {
        this.only(ClassId::Reflection, "GetClass")?;
        let class = reflected_class_arg(this, &class, "GetClass")?;
        match api::class_by_name(&class) {
            Some(spec) => Ok(Value::Table(class_table(lua, spec)?)),
            None => Ok(Value::Nil),
        }
    });

    methods.add_method(
        "GetThreadSafety",
        |_, this, (class, member): (Value, String)| {
            this.only(ClassId::Reflection, "GetThreadSafety")?;
            let class = reflected_class_arg(this, &class, "GetThreadSafety")?;
            let kind = member_kind(&this.ctx, &class, &member);
            Ok(enum_item(
                "ThreadSafety",
                THREAD_SAFETIES,
                api::thread_safety(&class, &member, kind).wire_value(),
            ))
        },
    );

    methods.add_method("GetClasses", |lua, this, filter: Option<mlua::Table>| {
        this.only(ClassId::Reflection, "GetClasses")?;
        let filter = ClassFilter::read(filter)?;
        let names: Vec<String> = api::classes()
            .filter(|spec| filter.admits(spec))
            .map(|spec| spec.name().to_owned())
            .collect();
        string_list_table(lua, &names)
    });

    methods.add_method("GetFamilies", |lua, this, ()| {
        this.only(ClassId::Reflection, "GetFamilies")?;
        let list = lua.create_table()?;
        for family in Family::ALL {
            let entry = lua.create_table()?;
            entry.set("Id", family.id())?;
            entry.set("Label", family.label())?;
            list.push(entry)?;
        }
        Ok(list)
    });

    methods.add_method("ClassIsA", |_, this, (class, ancestor): (Value, String)| {
        this.only(ClassId::Reflection, "ClassIsA")?;
        let class = reflected_class_arg(this, &class, "ClassIsA")?;
        Ok(api::is_a(&class, &ancestor))
    });
}
