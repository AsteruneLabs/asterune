use asterune_collaborate_protocol::clash::{ClashKind, Key};
use asterune_collaborate_protocol::{Clash, Role, State};
use asterune_game_core::HostFailure;
use asterune_luau_contract::AstraType;
use serde::{Deserialize, Serialize};

use crate::collaborate::CollaborateHub;

/// A way to sign in a server offers.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Provider {
    pub id: String,
    pub label: String,
}

/// Account signed in to the server.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Account {
    pub id: i64,
    pub name: String,
    pub initials: String,
    /// `#rrggbb`.
    pub colour: String,
    /// `member` or `admin` (manages invites, members and the server).
    pub role: String,
}

/// Someone with an account on a server.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MemberRow {
    pub account: i64,
    pub name: String,
    pub initials: String,
    pub colour: String,
    pub email: Option<String>,
    /// `member` or `admin`.
    pub role: String,
    /// Unix milliseconds.
    pub last_seen_ms: Option<u64>,
    pub me: bool,
}

/// An open invite to a server (admins see them).
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InviteRow {
    /// Names the invite (never its code).
    pub id: String,
    pub role: String,
    /// The project it opens, when it names one.
    pub project: Option<String>,
    pub uses_left: u32,
    /// Unix milliseconds.
    pub expires_ms: Option<u64>,
    pub note: Option<String>,
    pub created_by: Option<String>,
}

/// A project the account may open.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Project {
    pub id: i64,
    pub slug: String,
    pub name: String,
}

/// A server this machine knows.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Server {
    pub url: String,
    /// The server's own name, once it answered.
    pub name: Option<String>,
    pub providers: Vec<Provider>,
    pub account: Option<Account>,
    pub projects: Vec<Project>,
    /// Everyone with an account here, admins first, once fetched
    /// (`collaborate.members`).
    pub members: Vec<MemberRow>,
    /// Open invites, for admins.
    pub invites: Vec<InviteRow>,
}

/// An invite looked at, not yet taken.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Invite {
    pub link: String,
    pub server: String,
    pub server_name: String,
    pub project: Option<String>,
    /// `member` or `admin`.
    pub role: String,
    pub providers: Vec<Provider>,
    /// Taking it goes through a provider's sign-in (else a name will do).
    pub needs_provider: bool,
    /// Signed in to its server already: taking it only joins.
    pub signed_in: bool,
}

/// Someone in the open project's workspace.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Person {
    pub id: u64,
    pub name: String,
    pub initials: String,
    pub colour: String,
    pub role: String,
    /// An agent working for someone.
    pub agent: bool,
    pub me: bool,
}

/// An offline edit someone else changed meanwhile.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClashRow {
    pub index: u64,
    /// `field` or `deleted`.
    pub kind: String,
    /// Affected object or file name.
    pub subject: String,
    /// Path of the affected field, such as `properties.Position`.
    pub field: String,
    pub mine: Option<String>,
    pub theirs: Option<String>,
    pub by: String,
    pub time_ms: u64,
}

/// The open Collaborate project's link.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Live {
    pub server: String,
    pub project: String,
    /// `connecting`, `live`, `offline`, `refused`.
    pub status: String,
    pub reason: Option<String>,
    /// Edits not yet taken by the server.
    pub waiting: u64,
    pub role: Option<String>,
    /// Why editing is off, when it is.
    pub read_only: Option<String>,
    /// Why this workspace is locked, when it is (admins still edit).
    pub locked: Option<String>,
    /// The workspace: `main` or a branch's name.
    pub workspace: String,
    pub people: Vec<Person>,
    pub clashes: Vec<ClashRow>,
    /// Why the server refused edits lately.
    pub refused: Vec<String>,
}

/// Everything Collaborate shows.
#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CollaborateState {
    pub revision: u64,
    pub servers: Vec<Server>,
    pub invite: Option<Invite>,
    /// Jobs under way ("signIn:https://…", "clone:castle").
    pub busy: Vec<String>,
    pub problem: Option<String>,
    /// A folder made of a shared project, to open.
    pub cloned: Option<String>,
    /// The invite link made last.
    pub invite_link: Option<String>,
    /// The code made last to sign another Studio in as this account.
    pub device_code: Option<DeviceCode>,
    /// The open project's link, in a project window that has one.
    pub live: Option<Live>,
    /// This window's project folder can be shared (a project window not
    /// yet in Collaborate mode).
    pub can_share: bool,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Url {
    pub url: String,
}

#[derive(Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceCode {
    pub server: String,
    /// `ABCDE-FGHJK`, typed into the other Studio.
    pub code: String,
    /// Unix milliseconds.
    pub expires_ms: u64,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Claim {
    pub url: String,
    pub code: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct SignIn {
    pub url: String,
    pub provider: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Link {
    pub link: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Accept {
    pub name: Option<String>,
    pub provider: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct CloneRequest {
    pub url: String,
    pub project: String,
    pub parent: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Share {
    pub url: String,
    pub name: String,
}

/// An invite link to make: to this project (in a project window, with no
/// `url`), or to the server at `url`.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct InviteRequest {
    pub url: Option<String>,
    /// `member` or `admin`.
    pub role: String,
    pub uses: Option<u32>,
    pub hours: Option<u32>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct SetRole {
    pub url: String,
    pub account: i64,
    /// `member` or `admin`.
    pub role: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Member {
    pub url: String,
    pub account: i64,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Revoke {
    pub url: String,
    pub id: String,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Lock {
    pub reason: Option<String>,
}

#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Resolve {
    pub clashes: Vec<u64>,
    pub mine: bool,
}

/// The changed event's payload.
#[derive(Serialize, Deserialize, AstraType)]
pub(crate) struct Changed {
    pub revision: u64,
}

pub(crate) fn failed(problem: impl Into<String>) -> HostFailure {
    HostFailure::new("failed", problem.into())
}

pub(crate) fn role_name(role: Role) -> String {
    role.name().to_owned()
}

pub(crate) fn parse_role(role: &str) -> Result<Role, String> {
    Role::parse(role).ok_or_else(|| format!("Unknown server role {role}. Use member or admin"))
}

pub(crate) fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

fn provider(info: &asterune_collaborate_protocol::client::ProviderInfo) -> Provider {
    Provider {
        id: info.id.clone(),
        label: info.label.clone(),
    }
}

pub(crate) fn hub_state(hub: &CollaborateHub) -> CollaborateState {
    let servers = hub
        .servers()
        .iter()
        .map(|server| Server {
            url: server.url.clone(),
            name: server.info.as_ref().map(|info| info.name.clone()),
            providers: server
                .info
                .iter()
                .flat_map(|info| info.providers.iter().map(provider))
                .collect(),
            account: server.tokens.account().map(|account| Account {
                id: account.id,
                initials: asterune_collaborate_protocol::presence::initials(&account.name),
                colour: hex(asterune_collaborate_protocol::presence::colour(
                    account.colour,
                    0.0,
                )),
                name: account.name,
                role: role_name(hub.role(&server.url).unwrap_or(account.role)),
            }),
            projects: hub
                .projects
                .get(&server.url)
                .into_iter()
                .flatten()
                .map(|project| Project {
                    id: project.id,
                    slug: project.slug.clone(),
                    name: project.name.clone(),
                })
                .collect(),
            members: hub
                .members
                .get(&server.url)
                .into_iter()
                .flatten()
                .map(|member| MemberRow {
                    account: member.account,
                    initials: asterune_collaborate_protocol::presence::initials(&member.name),
                    colour: hex(asterune_collaborate_protocol::presence::colour(
                        member.colour,
                        0.0,
                    )),
                    name: member.name.clone(),
                    email: member.email.clone(),
                    role: role_name(member.role),
                    last_seen_ms: member.last_seen_ms,
                    me: server
                        .tokens
                        .account()
                        .is_some_and(|account| account.id == member.account),
                })
                .collect(),
            invites: hub
                .invites
                .get(&server.url)
                .into_iter()
                .flatten()
                .map(|invite| InviteRow {
                    id: invite.id.clone(),
                    role: invite.role.clone(),
                    project: invite.project.clone(),
                    uses_left: invite.uses_left.max(0) as u32,
                    expires_ms: invite.expires_ms.map(|ms| ms.max(0) as u64),
                    note: invite.note.clone(),
                    created_by: invite.created_by.clone(),
                })
                .collect(),
        })
        .collect();
    let invite = hub.invite.as_ref().map(|invite| Invite {
        link: invite.link.clone(),
        server: invite.server.clone(),
        server_name: invite.info.server.clone(),
        project: invite.info.project.clone(),
        role: role_name(invite.info.role),
        providers: invite.info.providers.iter().map(provider).collect(),
        needs_provider: invite.info.needs_provider,
        signed_in: hub.account(&invite.server).is_some(),
    });
    CollaborateState {
        revision: hub.revision,
        servers,
        invite,
        busy: hub.busy.values().cloned().collect(),
        problem: hub.problem.clone(),
        cloned: hub.cloned.as_ref().map(|path| path.display().to_string()),
        invite_link: hub.invite_link.clone(),
        device_code: hub.device_code.as_ref().map(|link| DeviceCode {
            server: link.server.clone(),
            code: link.code.clone(),
            expires_ms: link.expires_ms,
        }),
        live: None,
        can_share: false,
    }
}

pub(crate) fn clash_row(
    index: usize,
    clash: &Clash,
    view: &State,
    name_of: &dyn Fn(u64) -> String,
) -> ClashRow {
    let record_name = |id| {
        view.record(id)
            .map(|record| record.name())
            .unwrap_or_else(|| format!("#{id}"))
    };
    let (subject, field) = match &clash.key {
        Key::Record(id) => (record_name(*id), String::new()),
        Key::Field(id, field) => (record_name(*id), field.to_string()),
        Key::Parent(id) => (record_name(*id), "parent".to_owned()),
        Key::Json(doc, path) | Key::JsonUnder(doc, path) => (doc.clone(), path.join(".")),
        Key::File(path) => (path.clone(), String::new()),
    };
    ClashRow {
        index: index as u64,
        kind: match clash.kind {
            ClashKind::Field => "field",
            ClashKind::Deleted => "deleted",
        }
        .to_owned(),
        subject,
        field,
        mine: clash.mine.as_ref().map(ToString::to_string),
        theirs: clash.theirs.as_ref().map(ToString::to_string),
        by: name_of(clash.by.account),
        time_ms: clash.time_ms,
    }
}

pub(crate) trait CollaborateWindow {
    fn collaborate_hub(&self) -> std::rc::Rc<std::cell::RefCell<CollaborateHub>>;
    fn collaborate_view(&self) -> CollaborateState;
    fn collaborate_share(&self, request: Share) -> Result<CollaborateState, HostFailure>;
    fn collaborate_invite(&self, request: InviteRequest) -> Result<CollaborateState, HostFailure>;
    fn collaborate_resolve(&self, request: Resolve) -> Result<CollaborateState, HostFailure>;
    fn collaborate_reconnect(&self) -> Result<CollaborateState, HostFailure>;
    fn collaborate_lock(&self, request: Lock) -> Result<CollaborateState, HostFailure>;
}

impl CollaborateWindow for crate::home::HomeHost {
    fn collaborate_hub(&self) -> std::rc::Rc<std::cell::RefCell<CollaborateHub>> {
        crate::collaborate::hub()
    }

    fn collaborate_view(&self) -> CollaborateState {
        hub_state(&self.collaborate_hub().borrow())
    }

    fn collaborate_share(&self, _: Share) -> Result<CollaborateState, HostFailure> {
        Err(failed("Open the project before sharing it"))
    }

    fn collaborate_invite(&self, request: InviteRequest) -> Result<CollaborateState, HostFailure> {
        let url = request
            .url
            .ok_or_else(|| failed("Open the project before inviting members"))?;
        let role = parse_role(&request.role).map_err(failed)?;
        with_hub(self, |hub| {
            hub.create_invite(&url, None, role, request.uses.unwrap_or(1), request.hours)
        })
    }

    fn collaborate_resolve(&self, _: Resolve) -> Result<CollaborateState, HostFailure> {
        Err(failed("no Collaborate project is open"))
    }

    fn collaborate_reconnect(&self) -> Result<CollaborateState, HostFailure> {
        Ok(self.collaborate_view())
    }

    fn collaborate_lock(&self, _: Lock) -> Result<CollaborateState, HostFailure> {
        Err(failed("no Collaborate project is open"))
    }
}

pub(crate) fn with_hub<H: CollaborateWindow>(
    host: &H,
    work: impl FnOnce(&mut CollaborateHub) -> Result<(), String>,
) -> Result<CollaborateState, HostFailure> {
    {
        let hub = host.collaborate_hub();
        let mut hub = hub.borrow_mut();
        work(&mut hub).map_err(failed)?;
        hub.revision += 1;
    }
    Ok(host.collaborate_view())
}

pub(crate) fn default_parent(parent: Option<String>) -> std::path::PathBuf {
    parent
        .filter(|parent| !parent.trim().is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::home::projects::directory)
}

macro_rules! collaborate_domain {
    ($name:ident, $host:ty) => {
        pub(crate) static $name: asterune_luau_contract::Domain<$host, asterune_game_core::HostFailure> =
            asterune_luau_contract::Domain {
                name: "Collaborate",
                doc: "Manages server accounts, invitations, project sharing and live sync conflicts.",
                source: "crates/studio/src/collaborate_contract.rs",
                codes: &["malformed"],
                operations: &[
                    asterune_luau_contract::operation!("collaborate.state" => "state", "Everything Collaborate shows.", () => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, (): ()| Ok::<_, asterune_game_core::HostFailure>(<$host as $crate::collaborate_contract::CollaborateWindow>::collaborate_view(host)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.addServer" => "addServer", "Adds a server by its address; it is asked about itself in the background.", $crate::collaborate_contract::Url => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Url| $crate::collaborate_contract::with_hub(host, |hub| hub.add_server(&request.url)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.forgetServer" => "forgetServer", "Forgets a server and signs out of it on this machine.", $crate::collaborate_contract::Url => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Url| $crate::collaborate_contract::with_hub(host, |hub| { hub.forget_server(&request.url); Ok(()) }), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.signIn" => "signIn", "Signs in through the browser with one of the server's providers.", $crate::collaborate_contract::SignIn => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::SignIn| $crate::collaborate_contract::with_hub(host, |hub| hub.sign_in(&request.url, &request.provider, None)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.signOut" => "signOut", "Signs this device out of a server.", $crate::collaborate_contract::Url => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Url| $crate::collaborate_contract::with_hub(host, |hub| { hub.sign_out(&request.url); Ok(()) }), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.inspectInvite" => "inspectInvite", "Looks at an invite link (the server's page or asterune://collaborate/join): it shows as `invite`.", $crate::collaborate_contract::Link => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Link| $crate::collaborate_contract::with_hub(host, |hub| hub.inspect_invite(&request.link)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.acceptInvite" => "acceptInvite", "Accepts an invitation using the current account, a new `name` or a sign-in `provider`.", $crate::collaborate_contract::Accept => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Accept| $crate::collaborate_contract::with_hub(host, |hub| hub.accept_invite(request.name.as_deref().unwrap_or_default(), request.provider.as_deref())), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.dismissInvite" => "dismissInvite", "Puts the invite looked at away.", () => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, (): ()| $crate::collaborate_contract::with_hub(host, |hub| { hub.invite = None; Ok(()) }), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.refresh" => "refresh", "Refreshes the account's project list.", $crate::collaborate_contract::Url => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Url| $crate::collaborate_contract::with_hub(host, |hub| hub.list_projects(&request.url)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.clone" => "clone", "Clones a shared project into a local folder and reports it through `cloned`.", $crate::collaborate_contract::CloneRequest => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::CloneRequest| {
                            let parent = $crate::collaborate_contract::default_parent(request.parent);
                            $crate::collaborate_contract::with_hub(host, |hub| hub.clone_project(&request.url, &request.project, parent))
                        }, asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.dismiss" => "dismiss", "Puts away the last problem, the folder made and the invite link made.", () => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, (): ()| $crate::collaborate_contract::with_hub(host, |hub| { hub.problem = None; hub.cloned = None; hub.invite_link = None; hub.device_code = None; Ok(()) }), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.linkDevice" => "linkDevice", "Creates a sign-in code for another Studio installation and reports it through `deviceCode`.", $crate::collaborate_contract::Url => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Url| $crate::collaborate_contract::with_hub(host, |hub| hub.link_device(&request.url)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.claimDevice" => "claimDevice", "Signs in to a server with a code another Studio of the account made.", $crate::collaborate_contract::Claim => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Claim| $crate::collaborate_contract::with_hub(host, |hub| hub.claim_device(&request.url, &request.code)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.members" => "members", "Requests server members and, for administrators, pending invitations.", $crate::collaborate_contract::Url => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Url| $crate::collaborate_contract::with_hub(host, |hub| hub.fetch_members(&request.url)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.setRole" => "setRole", "Changes a member's role. Requires administrator access and preserves at least one administrator.", $crate::collaborate_contract::SetRole => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::SetRole| $crate::collaborate_contract::with_hub(host, |hub| hub.set_role(&request.url, request.account, $crate::collaborate_contract::parse_role(&request.role)?)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.removeMember" => "removeMember", "Disables a member's account and signs out all their devices. Requires administrator access.", $crate::collaborate_contract::Member => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Member| $crate::collaborate_contract::with_hub(host, |hub| hub.remove_member(&request.url, request.account)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.revokeInvite" => "revokeInvite", "Stops an open invite working (admins only).", $crate::collaborate_contract::Revoke => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Revoke| $crate::collaborate_contract::with_hub(host, |hub| hub.revoke_invite(&request.url, &request.id)), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.lock" => "lock", "Locks the open project's workspace with a reason, or unlocks it (admins only): members cannot edit it while locked.", $crate::collaborate_contract::Lock => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Lock| <$host as $crate::collaborate_contract::CollaborateWindow>::collaborate_lock(host, request), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.share" => "share", "Shares this project on a server: the folder becomes the Collaborate project.", $crate::collaborate_contract::Share => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Share| <$host as $crate::collaborate_contract::CollaborateWindow>::collaborate_share(host, request), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.invite" => "invite", "Creates a project invite or a server invite for `url`. Read the result from `inviteLink`.", $crate::collaborate_contract::InviteRequest => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::InviteRequest| <$host as $crate::collaborate_contract::CollaborateWindow>::collaborate_invite(host, request), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.resolve" => "resolve", "Settles clashes from the Clash review.", $crate::collaborate_contract::Resolve => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, request: $crate::collaborate_contract::Resolve| <$host as $crate::collaborate_contract::CollaborateWindow>::collaborate_resolve(host, request), asterune_game_core::HostFailure::malformed),
                    asterune_luau_contract::operation!("collaborate.reconnect" => "reconnect", "Tries to reach the server again now.", () => $crate::collaborate_contract::CollaborateState,
                        |host: &$host, (): ()| <$host as $crate::collaborate_contract::CollaborateWindow>::collaborate_reconnect(host), asterune_game_core::HostFailure::malformed),
                ],
                events: &[asterune_luau_contract::Event {
                    wire: "collaborateChanged",
                    client: "onChanged",
                    doc: "Something Collaborate shows changed: read the state again.",
                    payload: asterune_luau_contract::shape_of::<$crate::collaborate_contract::Changed>,
                }],
            };
    };
}

collaborate_domain!(STUDIO_COLLABORATE, crate::host::StudioHost);
collaborate_domain!(HOME_COLLABORATE, crate::home::HomeHost);

#[cfg(test)]
pub(crate) fn collaborate_contract() -> (&'static str, String) {
    (
        STUDIO_COLLABORATE.name,
        asterune_luau_contract::generate(&STUDIO_COLLABORATE),
    )
}
