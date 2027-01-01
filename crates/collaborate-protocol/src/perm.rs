use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::State;
use crate::op::Op;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Member,
    Admin,
}

impl Role {
    pub const ALL: [Role; 2] = [Role::Member, Role::Admin];

    pub fn name(self) -> &'static str {
        match self {
            Role::Member => "member",
            Role::Admin => "admin",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|role| role.name().eq_ignore_ascii_case(text))
    }

    pub fn can_manage(self) -> bool {
        self == Role::Admin
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Denied {
    pub reason: String,
}

impl fmt::Display for Denied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

pub trait Permissions {
    fn check(&self, state: &State, op: &Op) -> Result<(), Denied>;
}

pub struct AllowAll;

impl Permissions for AllowAll {
    fn check(&self, _: &State, _: &Op) -> Result<(), Denied> {
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    pub account: u64,
    pub role: Role,
    pub read_only: Option<String>,
}

impl Rules {
    pub fn new(account: u64, role: Role) -> Self {
        Self {
            account,
            role,
            read_only: None,
        }
    }
}

impl Permissions for Rules {
    fn check(&self, _: &State, _: &Op) -> Result<(), Denied> {
        match &self.read_only {
            Some(reason) => Err(Denied {
                reason: reason.clone(),
            }),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_edit_and_only_admins_manage() {
        let state = State::new(1);
        let op = Op::Delete { id: 4 };
        for role in Role::ALL {
            assert!(Rules::new(1, role).check(&state, &op).is_ok(), "{role}");
        }
        assert!(!Role::Member.can_manage());
        assert!(Role::Admin.can_manage());
    }

    #[test]
    fn role_names_match_between_json_and_text() {
        for role in Role::ALL {
            assert_eq!(serde_json::to_value(role).unwrap(), role.name());
        }
        assert_eq!(
            serde_json::from_str::<Role>("\"admin\"").unwrap(),
            Role::Admin
        );
    }

    #[test]
    fn read_only_rejects_with_reason() {
        let mut rules = Rules::new(1, Role::Admin);
        rules.read_only = Some("restoring".into());
        let denied = rules
            .check(&State::new(1), &Op::Delete { id: 4 })
            .unwrap_err();
        assert_eq!(denied.reason, "restoring");
    }

    #[test]
    fn role_names_round_trip() {
        for role in Role::ALL {
            assert_eq!(Role::parse(role.name()), Some(role));
        }
        assert_eq!(Role::parse("Editor"), None);
        assert_eq!(Role::parse("ADMIN"), Some(Role::Admin));
    }
}
