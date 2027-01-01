#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ExecutionContext {
    GameServer,
    GameClient,
    Studio,
    Plugin,
    Core,
}

impl ExecutionContext {
    pub const fn name(self) -> &'static str {
        match self {
            Self::GameServer => "GameServer",
            Self::GameClient => "GameClient",
            Self::Studio => "Studio",
            Self::Plugin => "Plugin",
            Self::Core => "Core",
        }
    }

    pub const fn bit(self) -> u8 {
        1 << self as u8
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Contexts(u8);

impl Contexts {
    pub const NONE: Self = Self(0);
    pub const GAME_SERVER: Self = Self(ExecutionContext::GameServer.bit());
    pub const GAME_CLIENT: Self = Self(ExecutionContext::GameClient.bit());
    pub const STUDIO: Self = Self(ExecutionContext::Studio.bit());
    pub const PLUGIN: Self = Self(ExecutionContext::Plugin.bit());
    pub const CORE: Self = Self(ExecutionContext::Core.bit());

    pub const GAME: Self = Self(Self::GAME_SERVER.0 | Self::GAME_CLIENT.0);
    pub const EVERYWHERE: Self = Self(Self::GAME.0 | Self::STUDIO.0);
    pub const SERVER_SIDE: Self = Self(Self::GAME_SERVER.0 | Self::STUDIO.0);
    pub const CLIENT_SIDE: Self = Self(Self::GAME_CLIENT.0 | Self::STUDIO.0);
    pub const EDITOR: Self = Self(Self::STUDIO.0 | Self::PLUGIN.0);

    pub const fn contains(self, context: ExecutionContext) -> bool {
        self.0 & context.bit() != 0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = ExecutionContext> {
        [
            ExecutionContext::GameServer,
            ExecutionContext::GameClient,
            ExecutionContext::Studio,
            ExecutionContext::Plugin,
            ExecutionContext::Core,
        ]
        .into_iter()
        .filter(move |context| self.contains(*context))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Capability {
    None,
    LocalUser,
    Network,
    Storage,
    Http,
    StudioEdit,
    CoreUi,
    Internal,
    Debug,
    TestAutomation,
}

impl Capability {
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::LocalUser => "LocalUser",
            Self::Network => "Network",
            Self::Storage => "Storage",
            Self::Http => "Http",
            Self::StudioEdit => "StudioEdit",
            Self::CoreUi => "CoreUi",
            Self::Internal => "Internal",
            Self::Debug => "Debug",
            Self::TestAutomation => "TestAutomation",
        }
    }

    pub const fn is_open(self) -> bool {
        matches!(self, Self::None)
    }

    pub const fn granted_to(self, context: ExecutionContext) -> bool {
        use ExecutionContext::*;
        match self {
            Self::None => true,
            Self::Network | Self::Storage | Self::Http => {
                matches!(context, GameServer | GameClient | Studio | Core)
            }
            Self::LocalUser => matches!(context, GameClient | Studio | Core),
            Self::StudioEdit => matches!(context, Studio | Plugin),
            Self::CoreUi => matches!(context, Core),
            Self::Internal => matches!(context, Core),
            Self::Debug => matches!(context, Studio | Plugin | Core),
            Self::TestAutomation => matches!(context, Studio | Plugin | Core),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_sets_contain_expected_contexts() {
        assert!(Contexts::GAME.contains(ExecutionContext::GameServer));
        assert!(Contexts::GAME.contains(ExecutionContext::GameClient));
        assert!(!Contexts::GAME.contains(ExecutionContext::Studio));
        assert!(Contexts::EVERYWHERE.contains(ExecutionContext::Studio));
        assert!(!Contexts::EVERYWHERE.contains(ExecutionContext::Core));
        assert_eq!(Contexts::SERVER_SIDE.iter().count(), 2);
        assert!(Contexts::NONE.is_empty());
    }

    #[test]
    fn capabilities_granted_to_expected_contexts() {
        assert!(Capability::None.is_open());
        assert!(!Capability::CoreUi.is_open());
        assert!(!Capability::StudioEdit.granted_to(ExecutionContext::GameServer));
        assert!(Capability::StudioEdit.granted_to(ExecutionContext::Studio));
        assert!(Capability::CoreUi.granted_to(ExecutionContext::Core));
        assert!(!Capability::CoreUi.granted_to(ExecutionContext::Studio));
        assert!(!Capability::LocalUser.granted_to(ExecutionContext::GameServer));
        assert!(Capability::LocalUser.granted_to(ExecutionContext::GameClient));
    }
}
