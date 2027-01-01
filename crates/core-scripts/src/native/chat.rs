use std::collections::BTreeMap;

use asterune_game_core::native::{
    App, CoreScript, Events, Res, ResMut, Result, Role, Stage, Time, WorldEdit,
};
use asterune_game_core::world::NO_ON_INVOKE;
use asterune_game_core::world_api::{
    BindableEvent, BindableFired, BindableFunction, BubbleColor, Folder, Handle, InvocationResult,
    NamedClass, RemoteEvent, RemoteEventReceived, RemoteValue, WorldRead,
};

use super::shell::{
    ChatRelay, RELAY_CHATTED, RELAY_FOLDER, RELAY_SUBMITTED, RELAY_SYSTEM, chat_relay,
};

pub const SCRIPT: CoreScript = CoreScript {
    id: "chat/Chat",
    package: Some(PACKAGE),
    parent: None,
    roles: &[Role::Server, Role::Client],
    install,
    source: include_str!("chat.rs"),
};

pub const ASTRA_TWIN: &str =
    include_str!("../../../../engine/packages/asterune/chat/Server/Chat.server.astra");

pub const ASTRA_TWIN_CLIENT: &str =
    include_str!("../../../../engine/packages/asterune/chat/Client/Chat.client.astra");

pub const PACKAGE: &str = "@asterune/chat";

pub const PER_SECOND: f64 = 1.0;
pub const BURST: f64 = 5.0;

pub const FILTER: &str = "Filter";
pub const SAY: &str = "Say";
pub const LINE: &str = "Line";
pub const NOTICE: &str = "Notice";

pub const FILTER_SECONDS: f64 = 10.0;

pub const TOO_FAST: &str = "You're sending messages too fast. Wait a moment and try again.";
pub const NOT_SENT: &str = "Your message couldn't be sent.";

pub fn install(app: &mut App) -> Result {
    match app.role() {
        Role::Server => {
            app.insert_snapshot_resource("core.ChatRelay", Relay::default());
            app.add_system("core.ChatRelay", Stage::Events, relay)?;
        }
        Role::Client => app.add_system("core.ChatCarry", Stage::Input, carry)?,
        Role::Solo => {
            app.insert_snapshot_resource("core.ChatSolo", Relay::default());
            app.add_system("core.ChatSolo", Stage::Input, solo)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Interface {
    relay: ChatRelay,
    system: Handle<BindableEvent>,
    filter: Handle<BindableFunction>,
    say: Handle<RemoteEvent>,
    line: Handle<RemoteEvent>,
    notice: Handle<RemoteEvent>,
}

fn find(read: &WorldRead) -> Option<Interface> {
    let relay = chat_relay(read)?;
    let remote = |name| {
        read.find_first_child::<RemoteEvent>(relay.folder, name)
            .ok()
            .flatten()
    };
    Some(Interface {
        relay,
        system: relay.system?,
        filter: read
            .find_first_child::<BindableFunction>(relay.folder, FILTER)
            .ok()
            .flatten()?,
        say: remote(SAY)?,
        line: remote(LINE)?,
        notice: remote(NOTICE)?,
    })
}

fn make(scene: &mut WorldEdit) -> Result<Interface> {
    if let Some(found) = find(&scene.read()) {
        return Ok(found);
    }
    let shared = scene.shared()?;
    let folder = match scene
        .read()
        .find_first_child::<Folder>(shared, RELAY_FOLDER)?
    {
        Some(folder) => folder,
        None => scene.spawn(Folder::named(RELAY_FOLDER), shared)?,
    };
    for name in [RELAY_SUBMITTED, RELAY_CHATTED, RELAY_SYSTEM] {
        if scene
            .read()
            .find_first_child::<BindableEvent>(folder, name)?
            .is_none()
        {
            scene.spawn(BindableEvent::named(name), folder)?;
        }
    }
    if scene
        .read()
        .find_first_child::<BindableFunction>(folder, FILTER)?
        .is_none()
    {
        scene.spawn(BindableFunction::named(FILTER), folder)?;
    }
    for name in [SAY, LINE, NOTICE] {
        if scene
            .read()
            .find_first_child::<RemoteEvent>(folder, name)?
            .is_none()
        {
            scene.spawn(RemoteEvent::named(name), folder)?;
        }
    }
    Ok(find(&scene.read()).expect("the chat relay's instances were just made"))
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Relay {
    clock: f64,
    left: BTreeMap<i64, (f64, f64)>,
    pending: Vec<Pending>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Pending {
    call: u64,
    player: i64,
    text: String,
    asked: f64,
}

impl Relay {
    fn spend(&mut self, player: i64) -> bool {
        let now = self.clock;
        let (left, at) = self.left.entry(player).or_insert((BURST, now));
        *left = (*left + (now - *at) * PER_SECOND).min(BURST);
        *at = now;
        if *left < 1.0 {
            return false;
        }
        *left -= 1.0;
        true
    }

    fn ask(
        &mut self,
        scene: &mut WorldEdit,
        interface: Interface,
        player: i64,
        text: String,
    ) -> Result<Option<Verdict>> {
        let Some(who) = scene.read().player_instance(player) else {
            return Ok(None);
        };
        let call = scene.invoke_bindable(
            interface.filter,
            (RemoteValue::Instance(who.id()), text.clone()),
        )?;
        let (answers, _) = scene.read().invocation_results_since(0);
        if let Some(answer) = answers.iter().find(|answer| answer.call == call) {
            return Ok(Some(verdict(answer, text)));
        }
        self.pending.push(Pending {
            call,
            player,
            text,
            asked: self.clock,
        });
        Ok(None)
    }

    fn settle(&mut self, answers: &Events<InvocationResult>) -> Vec<(i64, Verdict)> {
        let mut settled = Vec::new();
        for answer in answers.iter() {
            if let Some(at) = self
                .pending
                .iter()
                .position(|line| line.call == answer.call)
            {
                let line = self.pending.remove(at);
                settled.push((line.player, verdict(answer, line.text)));
            }
        }
        let now = self.clock;
        self.pending.retain(|line| {
            let waiting = now - line.asked < FILTER_SECONDS;
            if !waiting {
                settled.push((line.player, Verdict::Drop(Some(NOT_SENT.to_owned()))));
            }
            waiting
        });
        settled
    }
}

enum Verdict {
    Send(String),
    Drop(Option<String>),
}

fn verdict(answer: &InvocationResult, text: String) -> Verdict {
    match &answer.result {
        Err(error) if error == NO_ON_INVOKE => Verdict::Send(text),
        Err(_) => Verdict::Drop(Some(NOT_SENT.to_owned())),
        Ok(values) => {
            let reason = values
                .get(1)
                .and_then(RemoteValue::as_str)
                .map(str::trim)
                .filter(|reason| !reason.is_empty())
                .map(str::to_owned);
            match values.first().and_then(RemoteValue::as_str) {
                Some(said) => {
                    let said = asterune_game_core::world::chat_text(said);
                    if said.is_empty() {
                        Verdict::Drop(reason)
                    } else {
                        Verdict::Send(said)
                    }
                }
                None => Verdict::Drop(reason),
            }
        }
    }
}

fn relay(
    mut scene: WorldEdit,
    mut state: ResMut<Relay>,
    time: Res<Time>,
    heard: Events<RemoteEventReceived>,
    answers: Events<InvocationResult>,
    fired: Events<BindableFired>,
) -> Result {
    let interface = make(&mut scene)?;
    state.clock += f64::from(time.dt());
    let mut settled = state.settle(&answers);
    for event in heard.iter().filter(|event| event.is(interface.say)) {
        let (Some(player), Some((text,))) = (event.player, event.args::<(String,)>()) else {
            continue;
        };
        let text = asterune_game_core::world::chat_text(&text);
        if text.is_empty() {
            continue;
        }
        if !state.spend(player) {
            scene.fire_client(interface.notice, player, (TOO_FAST.to_owned(),))?;
            continue;
        }
        if let Some(verdict) = state.ask(&mut scene, interface, player, text)? {
            settled.push((player, verdict));
        }
    }
    for (player, verdict) in settled {
        match verdict {
            Verdict::Send(text) => {
                if hear(&mut scene, interface, player, &text, false)? {
                    scene.fire_all_clients(interface.line, (player as f64, text))?;
                }
            }
            Verdict::Drop(Some(reason)) if scene.read().player(player).is_ok() => {
                scene.fire_client(interface.notice, player, (reason,))?;
            }
            Verdict::Drop(_) => {}
        }
    }
    for fired in fired.iter().filter(|fired| fired.is(interface.system)) {
        if let Some(text) = system_text(fired) {
            scene.fire_all_clients(interface.notice, (text,))?;
        }
    }
    let read = scene.read();
    state.left.retain(|player, _| read.player(*player).is_ok());
    Ok(())
}

fn system_text(fired: &BindableFired) -> Option<String> {
    let text = fired.arguments.first()?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn carry(
    mut scene: WorldEdit,
    submitted: Events<BindableFired>,
    heard: Events<RemoteEventReceived>,
) -> Result {
    let Some(interface) = find(&scene.read()) else {
        return Ok(());
    };
    for fired in submitted
        .iter()
        .filter(|fired| fired.is(interface.relay.submitted))
    {
        if let Some((text,)) = fired.args::<(String,)>() {
            scene.fire_server(interface.say, (text,))?;
        }
    }
    for event in heard.iter().filter(|event| event.player.is_none()) {
        if event.is(interface.line)
            && let Some((player, text)) = event.args::<(i64, String)>()
        {
            hear(&mut scene, interface, player, &text, true)?;
        } else if event.is(interface.notice)
            && let Some((text,)) = event.args::<(String,)>()
        {
            scene.fire_bindable(interface.system, (text,))?;
        }
    }
    Ok(())
}

fn solo(
    mut scene: WorldEdit,
    mut state: ResMut<Relay>,
    time: Res<Time>,
    fired: Events<BindableFired>,
    answers: Events<InvocationResult>,
) -> Result {
    let interface = make(&mut scene)?;
    state.clock += f64::from(time.dt());
    let Some(player) = scene.read().local_player_id() else {
        return Ok(());
    };
    let mut settled = state.settle(&answers);
    for fired in fired
        .iter()
        .filter(|fired| fired.is(interface.relay.submitted))
    {
        let Some((text,)) = fired.args::<(String,)>() else {
            continue;
        };
        let text = asterune_game_core::world::chat_text(&text);
        if !text.is_empty()
            && let Some(verdict) = state.ask(&mut scene, interface, player, text)?
        {
            settled.push((player, verdict));
        }
    }
    for (player, verdict) in settled {
        match verdict {
            Verdict::Send(text) => {
                hear(&mut scene, interface, player, &text, true)?;
            }
            Verdict::Drop(Some(reason)) => scene.fire_bindable(interface.system, (reason,))?,
            Verdict::Drop(None) => {}
        }
    }
    Ok(())
}

fn hear(
    scene: &mut WorldEdit,
    interface: Interface,
    player: i64,
    text: &str,
    bubble: bool,
) -> Result<bool> {
    let Some(who) = scene.read().player_instance(player) else {
        return Ok(false);
    };
    scene.fire_bindable(
        interface.relay.chatted,
        (RemoteValue::Instance(who.id()), text.to_owned()),
    )?;
    let body = scene
        .read()
        .player(player)
        .ok()
        .and_then(|player| player.controlled());
    if bubble && let Some(body) = body {
        scene.say_bubble(body.upcast(), text, BubbleColor::White)?;
    }
    Ok(true)
}
