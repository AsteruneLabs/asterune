use asterune_game_protocol::RemoteValue;

use crate::instance::InstanceId;
use crate::session::RemoteScriptMessage;
use crate::world::model::{EventLog, World};

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteEventReceived {
    pub remote: InstanceId,
    pub player: Option<i64>,
    pub arguments: Vec<RemoteValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteRejection {
    pub remote: InstanceId,
    pub player: Option<i64>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BindableFired {
    pub event: InstanceId,
    pub arguments: Vec<RemoteValue>,
    pub origin: u64,
}

pub const NO_ON_INVOKE: &str = "BindableFunction has no OnInvoke callback";

#[derive(Clone, Debug, PartialEq)]
pub struct BindableInvoked {
    pub call: u64,
    pub function: InstanceId,
    pub arguments: Vec<RemoteValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InvocationReceived {
    pub call: u64,
    pub remote: InstanceId,
    pub player: Option<i64>,
    pub arguments: Vec<RemoteValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InvocationResult {
    pub call: u64,
    pub result: Result<Vec<RemoteValue>, String>,
}

#[derive(Debug, Default)]
pub(crate) struct Remotes {
    outbox: Vec<RemoteScriptMessage>,
    inbox: EventLog<RemoteEventReceived>,
    answered: std::collections::HashSet<InstanceId>,
    next_call: u64,
    invocations: EventLog<InvocationReceived>,
    answers: Vec<(u64, Result<Vec<RemoteValue>, String>)>,
    results: EventLog<InvocationResult>,
    local_calls: std::collections::HashMap<u64, u64>,
    schemas:
        std::collections::HashMap<InstanceId, std::sync::Arc<crate::remote_schema::RemoteSchema>>,
    rejections: EventLog<RemoteRejection>,
    bindables: EventLog<BindableFired>,
    bindable_calls: EventLog<BindableInvoked>,
    bindable_handlers: std::collections::HashSet<InstanceId>,
}

impl World {
    pub fn send_remote_event(
        &mut self,
        remote: InstanceId,
        to_server: bool,
        player: Option<i64>,
        arguments: Vec<RemoteValue>,
    ) {
        self.remotes.outbox.push(RemoteScriptMessage {
            instance_id: remote,
            player_id: player,
            to_server,
            function: false,
            call_id: 0,
            arguments,
        });
    }

    pub fn fire_bindable(&mut self, event: InstanceId, arguments: Vec<RemoteValue>, origin: u64) {
        self.remotes.bindables.push(BindableFired {
            event,
            arguments,
            origin,
        });
    }

    pub fn bindable_fires(&self) -> &EventLog<BindableFired> {
        &self.remotes.bindables
    }

    pub fn invoke_bindable(&mut self, function: InstanceId, arguments: Vec<RemoteValue>) -> u64 {
        self.remotes.next_call += 1;
        let call = self.remotes.next_call;
        if self.remotes.bindable_handlers.contains(&function) {
            self.remotes.bindable_calls.push(BindableInvoked {
                call,
                function,
                arguments,
            });
        } else {
            self.complete_invocation(call, Err(NO_ON_INVOKE.to_owned()));
        }
        call
    }

    pub fn set_bindable_handler(&mut self, function: InstanceId, handled: bool) {
        if handled {
            self.remotes.bindable_handlers.insert(function);
        } else {
            self.remotes.bindable_handlers.remove(&function);
        }
    }

    pub fn bindable_invocations(&self) -> &EventLog<BindableInvoked> {
        &self.remotes.bindable_calls
    }

    pub fn drain_remote_messages(&mut self) -> Vec<RemoteScriptMessage> {
        std::mem::take(&mut self.remotes.outbox)
    }

    pub fn receive_remote_event(
        &mut self,
        remote: InstanceId,
        player: Option<i64>,
        arguments: Vec<RemoteValue>,
    ) {
        if !self.accept_remote_arguments(remote, player, &arguments) {
            return;
        }
        self.remotes.inbox.push(RemoteEventReceived {
            remote,
            player,
            arguments,
        });
    }

    pub fn remote_events(&self) -> &EventLog<RemoteEventReceived> {
        &self.remotes.inbox
    }

    pub fn answer_invocations(&mut self, remote: InstanceId) {
        self.remotes.answered.insert(remote);
    }

    pub fn answers_invocations(&self, remote: InstanceId) -> bool {
        self.remotes.answered.contains(&remote)
    }

    pub fn receive_invocation(
        &mut self,
        remote: InstanceId,
        player: Option<i64>,
        arguments: Vec<RemoteValue>,
    ) -> u64 {
        self.remotes.next_call += 1;
        let call = self.remotes.next_call;
        self.remotes.invocations.push(InvocationReceived {
            call,
            remote,
            player,
            arguments,
        });
        call
    }

    pub fn invocations(&self) -> &EventLog<InvocationReceived> {
        &self.remotes.invocations
    }

    pub fn answer_invocation(&mut self, call: u64, result: Result<Vec<RemoteValue>, String>) {
        self.remotes.answers.push((call, result));
    }

    pub fn drain_invocation_answers(&mut self) -> Vec<(u64, Result<Vec<RemoteValue>, String>)> {
        std::mem::take(&mut self.remotes.answers)
    }

    pub fn invoke_server(&mut self, remote: InstanceId, arguments: Vec<RemoteValue>) -> u64 {
        self.remotes.next_call += 1;
        let call = self.remotes.next_call;
        self.remotes.outbox.push(RemoteScriptMessage {
            instance_id: remote,
            player_id: None,
            to_server: true,
            function: true,
            call_id: call,
            arguments,
        });
        call
    }

    pub fn complete_invocation(&mut self, call: u64, result: Result<Vec<RemoteValue>, String>) {
        self.remotes.results.push(InvocationResult { call, result });
    }

    pub fn invocation_results(&self) -> &EventLog<InvocationResult> {
        &self.remotes.results
    }

    pub fn deliver_local_remotes(&mut self, local_player: Option<i64>) {
        for (call, result) in std::mem::take(&mut self.remotes.answers) {
            match self.remotes.local_calls.remove(&call) {
                Some(caller) => self.complete_invocation(caller, result),
                None => self.remotes.answers.push((call, result)),
            }
        }
        for message in std::mem::take(&mut self.remotes.outbox) {
            if message.function {
                if !message.to_server || !self.answers_invocations(message.instance_id) {
                    self.complete_invocation(
                        message.call_id,
                        Err("nothing answers this remote function".to_owned()),
                    );
                    continue;
                }
                let call =
                    self.receive_invocation(message.instance_id, local_player, message.arguments);
                self.remotes.local_calls.insert(call, message.call_id);
                continue;
            }
            let player = if message.to_server {
                local_player
            } else if message.player_id.is_none() || message.player_id == local_player {
                None
            } else {
                continue;
            };
            self.receive_remote_event(message.instance_id, player, message.arguments);
        }
    }

    pub(crate) fn begin_frame_remotes(&mut self) {
        self.remotes.inbox.begin_frame();
        self.remotes.invocations.begin_frame();
        self.remotes.results.begin_frame();
        self.remotes.rejections.begin_frame();
        self.remotes.bindables.begin_frame();
        self.remotes.bindable_calls.begin_frame();
    }

    /// What a game declared of its remotes that the instances do not hold:
    /// the remote functions it answers, and each remote's argument types.
    /// Kept across a restart, as its startup systems that declared them do
    /// not run again.
    pub(crate) fn capture_remotes(&self) -> (Vec<InstanceId>, Vec<(InstanceId, Vec<String>)>) {
        let mut answered: Vec<InstanceId> = self.remotes.answered.iter().copied().collect();
        answered.sort();
        let mut types: Vec<(InstanceId, Vec<String>)> = self
            .remotes
            .schemas
            .iter()
            .map(|(remote, schema)| (*remote, schema.sources.clone()))
            .collect();
        types.sort_by_key(|(remote, _)| *remote);
        (answered, types)
    }

    pub(crate) fn restore_remotes(
        &mut self,
        answered: Vec<InstanceId>,
        types: Vec<(InstanceId, Vec<String>)>,
    ) -> Vec<(InstanceId, String)> {
        self.remotes.answered.extend(answered);
        types
            .into_iter()
            .filter_map(|(remote, types)| {
                self.set_remote_types(remote, Some(types))
                    .err()
                    .map(|error| (remote, error))
            })
            .collect()
    }

    pub fn set_remote_types(
        &mut self,
        remote: InstanceId,
        types: Option<Vec<String>>,
    ) -> Result<(), String> {
        match types {
            Some(types) => {
                let schema = crate::remote_schema::RemoteSchema::new(types)?;
                self.remotes
                    .schemas
                    .insert(remote, std::sync::Arc::new(schema));
            }
            None => {
                self.remotes.schemas.remove(&remote);
            }
        }
        Ok(())
    }

    pub fn remote_types(&self, remote: InstanceId) -> Option<Vec<String>> {
        self.remotes
            .schemas
            .get(&remote)
            .map(|schema| schema.sources.clone())
    }

    pub fn check_remote_arguments(
        &self,
        remote: InstanceId,
        arguments: &[RemoteValue],
    ) -> Result<(), String> {
        match self.remotes.schemas.get(&remote).cloned() {
            Some(schema) => schema.check(arguments, self),
            None => Ok(()),
        }
    }

    #[doc(hidden)]
    pub fn accept_remote_arguments(
        &mut self,
        remote: InstanceId,
        player: Option<i64>,
        arguments: &[RemoteValue],
    ) -> bool {
        match self.check_remote_arguments(remote, arguments) {
            Ok(()) => true,
            Err(reason) => {
                self.remotes.rejections.push(RemoteRejection {
                    remote,
                    player,
                    reason,
                });
                false
            }
        }
    }

    pub fn remote_rejections(&self) -> &EventLog<RemoteRejection> {
        &self.remotes.rejections
    }
}
