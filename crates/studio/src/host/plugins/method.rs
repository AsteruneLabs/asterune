use crate::plugins::{DocumentAccess, Permissions};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Permission {
    None,
    Read,
    Write,
    Scripts,
    Files,
    AssetsRead,
    AssetsWrite,
}

impl Permission {
    pub(super) fn allows(self, permissions: &Permissions) -> bool {
        match self {
            Self::None => true,
            Self::Read => permissions.document >= DocumentAccess::Read,
            Self::Write => permissions.document >= DocumentAccess::Write,
            Self::Scripts => permissions.scripts,
            Self::Files => permissions.files,
            Self::AssetsRead => permissions.assets >= DocumentAccess::Read,
            Self::AssetsWrite => permissions.assets >= DocumentAccess::Write,
        }
    }

    pub(super) fn check(self, permissions: &Permissions, name: &str) -> Result<(), String> {
        if self.allows(permissions) {
            return Ok(());
        }
        let line = match self {
            Self::Read => "\"document\": \"read\"",
            Self::Write => "\"document\": \"write\"",
            Self::Scripts => "\"scripts\": true",
            Self::Files => "\"files\": true",
            Self::AssetsRead => "\"assets\": \"read\"",
            Self::AssetsWrite => "\"assets\": \"write\"",
            Self::None => unreachable!("an unrestricted method cannot be refused"),
        };
        Err(format!(
            "Permission denied for {name}. Add {line} to editor.permissions in package.json"
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Method {
    Output,
    ClassIsA,
    ClassSuperclass,
    Document(DocumentMethod),
    Settings(SettingsMethod),
    Files(FileMethod),
    Assets(AssetMethod),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DocumentMethod {
    Revision,
    Root,
    Nodes,
    Relocate,
    Children,
    Descendants,
    Properties,
    Attributes,
    Find,
    Query,
    Edit,
    Begin,
    Preview,
    Commit,
    Cancel,
    Session,
    Execute,
    Source,
    SelectionGet,
    SelectionSet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsMethod {
    Get,
    Set,
    Replace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileMethod {
    Pick,
    Poll,
    Save,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AssetMethod {
    List,
    Read,
    Import,
}

impl Method {
    pub(super) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "output" => Self::Output,
            "class.isA" => Self::ClassIsA,
            "class.superclass" => Self::ClassSuperclass,
            "settings.get" => Self::Settings(SettingsMethod::Get),
            "settings.set" => Self::Settings(SettingsMethod::Set),
            "settings.replace" => Self::Settings(SettingsMethod::Replace),
            "document.revision" => Self::Document(DocumentMethod::Revision),
            "document.root" => Self::Document(DocumentMethod::Root),
            "document.nodes" => Self::Document(DocumentMethod::Nodes),
            "document.relocate" => Self::Document(DocumentMethod::Relocate),
            "document.children" => Self::Document(DocumentMethod::Children),
            "document.descendants" => Self::Document(DocumentMethod::Descendants),
            "document.properties" => Self::Document(DocumentMethod::Properties),
            "document.attributes" => Self::Document(DocumentMethod::Attributes),
            "document.find" => Self::Document(DocumentMethod::Find),
            "document.query" => Self::Document(DocumentMethod::Query),
            "document.edit" => Self::Document(DocumentMethod::Edit),
            "document.begin" => Self::Document(DocumentMethod::Begin),
            "document.preview" => Self::Document(DocumentMethod::Preview),
            "document.commit" => Self::Document(DocumentMethod::Commit),
            "document.cancel" => Self::Document(DocumentMethod::Cancel),
            "document.session" => Self::Document(DocumentMethod::Session),
            "document.execute" => Self::Document(DocumentMethod::Execute),
            "document.source" => Self::Document(DocumentMethod::Source),
            "selection.get" => Self::Document(DocumentMethod::SelectionGet),
            "selection.set" => Self::Document(DocumentMethod::SelectionSet),
            "files.pick" => Self::Files(FileMethod::Pick),
            "files.poll" => Self::Files(FileMethod::Poll),
            "files.save" => Self::Files(FileMethod::Save),
            "assets.list" => Self::Assets(AssetMethod::List),
            "assets.read" => Self::Assets(AssetMethod::Read),
            "assets.import" => Self::Assets(AssetMethod::Import),
            _ => return None,
        })
    }

    pub(super) fn permission(self) -> Permission {
        match self {
            Self::Output
            | Self::ClassIsA
            | Self::ClassSuperclass
            | Self::Settings(SettingsMethod::Get | SettingsMethod::Set | SettingsMethod::Replace)
            | Self::Document(DocumentMethod::Revision) => Permission::None,
            Self::Document(
                DocumentMethod::Root
                | DocumentMethod::Nodes
                | DocumentMethod::Relocate
                | DocumentMethod::Children
                | DocumentMethod::Descendants
                | DocumentMethod::Properties
                | DocumentMethod::Attributes
                | DocumentMethod::Find
                | DocumentMethod::Query
                | DocumentMethod::Session
                | DocumentMethod::SelectionGet
                | DocumentMethod::SelectionSet,
            ) => Permission::Read,
            Self::Document(
                DocumentMethod::Edit
                | DocumentMethod::Begin
                | DocumentMethod::Preview
                | DocumentMethod::Commit
                | DocumentMethod::Cancel,
            ) => Permission::Write,
            Self::Document(DocumentMethod::Execute | DocumentMethod::Source) => Permission::Scripts,
            Self::Files(FileMethod::Pick | FileMethod::Poll | FileMethod::Save) => {
                Permission::Files
            }
            Self::Assets(AssetMethod::List | AssetMethod::Read) => Permission::AssetsRead,
            Self::Assets(AssetMethod::Import) => Permission::AssetsWrite,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ViewMethod {
    Raycast,
    Ray,
    Project,
    Camera,
    LookAt,
}

impl ViewMethod {
    pub(super) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "viewport.raycast" => Self::Raycast,
            "viewport.ray" => Self::Ray,
            "viewport.project" => Self::Project,
            "viewport.camera" => Self::Camera,
            "viewport.lookAt" => Self::LookAt,
            _ => return None,
        })
    }
}
