#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Family {
    pub name: &'static str,
    pub class: &'static str,
    pub members: &'static [Member],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: &'static str,
    pub astra: &'static str,
    pub kind: Kind,
    pub docs: &'static str,
    pub rust: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Property {
        value_type: &'static str,
        writable: bool,
        replicated: bool,
        changed: bool,
    },
    Method {
        params: &'static [Param],
        returns: Option<&'static str>,
        parallel: Option<&'static str>,
        reads: bool,
        yields: bool,
    },
    Event {
        params: &'static [Param],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: &'static str,
    pub ty: &'static str,
}

impl Member {
    pub fn signature(&self, class: &str) -> Option<String> {
        let (params, returns, separator) = match self.kind {
            Kind::Method {
                params, returns, ..
            } => (params, returns, ':'),
            Kind::Event { params } => (params, None, '.'),
            Kind::Property { .. } => return None,
        };
        let params: Vec<String> = params
            .iter()
            .map(|param| format!("{}: {}", param.name, param.ty))
            .collect();
        let mut line = format!("{class}{separator}{}({})", self.astra, params.join(", "));
        if let Some(returns) = returns {
            line.push_str(": ");
            line.push_str(returns);
        }
        Some(line)
    }
}

impl Family {
    pub fn member(&self, astra: &str) -> Option<&Member> {
        self.members.iter().find(|member| member.astra == astra)
    }
}

pub trait AstraType {
    const NAME: &'static str;
}

macro_rules! astra_types {
    ($($rust:ty => $name:literal),* $(,)?) => {
        $(impl AstraType for $rust {
            const NAME: &'static str = $name;
        })*
    };
}

astra_types! {
    bool => "boolean",
    f32 => "number",
    f64 => "number",
    i32 => "number",
    u32 => "number",
    String => "string",
    &str => "string",
}
