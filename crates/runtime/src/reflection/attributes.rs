#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PropertyCategory {
    Data,
    Behavior,
    State,
    Appearance,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mutability {
    ReadOnly,
    ReadWrite,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PropertyFunctionality {
    pub is_public: bool,
    pub can_replicate: bool,
    pub can_xml_read: bool,
    pub can_xml_write: bool,
    pub is_scriptable: bool,
    pub always_clone: bool,
}

impl PropertyFunctionality {
    pub const fn standard() -> Self {
        Self {
            is_public: true,
            can_replicate: true,
            can_xml_read: true,
            can_xml_write: true,
            is_scriptable: true,
            always_clone: false,
        }
    }

    pub const fn scripting() -> Self {
        Self {
            is_public: true,
            can_replicate: true,
            can_xml_read: false,
            can_xml_write: false,
            is_scriptable: true,
            always_clone: false,
        }
    }

    pub const fn read_only() -> Self {
        Self {
            is_public: true,
            can_replicate: false,
            can_xml_read: false,
            can_xml_write: false,
            is_scriptable: true,
            always_clone: false,
        }
    }

    pub const fn member_only() -> Self {
        Self {
            is_public: true,
            can_replicate: false,
            can_xml_read: false,
            can_xml_write: false,
            is_scriptable: true,
            always_clone: false,
        }
    }

    pub const fn replicate_clone() -> Self {
        Self {
            is_public: false,
            can_replicate: true,
            can_xml_read: false,
            can_xml_write: false,
            is_scriptable: false,
            always_clone: true,
        }
    }
}

impl Default for PropertyFunctionality {
    fn default() -> Self {
        Self::standard()
    }
}
