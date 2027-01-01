use asterune_game_core::HostFailure;
use asterune_luau_contract::{AstraType, Domain, Nothing, operation};
use serde::{Deserialize, Serialize};

use super::StudioHost;

/// MCP client that Studio can configure.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
pub(crate) struct AgentClient {
    pub id: String,
    pub label: String,
    /// True if the client uses this Studio installation.
    pub installed: bool,
    /// Launch command configured for the client.
    pub command: Option<String>,
    /// True if the client is installed locally.
    pub present: bool,
    /// Path to the client configuration file.
    pub path: Option<String>,
}

/// MCP server settings and status.
#[derive(Clone, Debug, PartialEq, Serialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentsStatus {
    pub enabled: bool,
    pub port: Option<u16>,
    /// Configuration snippet for the MCP client.
    pub snippet: Option<String>,
    pub executable: Option<String>,
    pub clients: Vec<AgentClient>,
    /// Number of calls completed since the bridge started.
    pub served: usize,
    pub last_tool: Option<String>,
    pub last_seconds: Option<f64>,
    /// Currently connected agents.
    pub busy: usize,
}

/// Controls the agent activity indicator in the title bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentActivity {
    pub enabled: bool,
    pub in_flight: usize,
    /// Time since the most recent response.
    pub since_millis: Option<f64>,
    /// Completed call count. Fetch `agents.steps` when this increases.
    #[serde(default)]
    pub served: usize,
    /// Agents with recorded calls or active tasks.
    #[serde(default)]
    pub agents: Vec<AgentPresence>,
}

/// Last call time and active task count for one agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentPresence {
    /// Agent display name used to identify the task owner.
    pub name: String,
    /// Time since the last call. Omitted for agents with tasks but no calls.
    pub since_millis: Option<f64>,
    /// Number of active tasks for this agent.
    pub tasks: usize,
}

/// Recorded MCP call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentStep {
    /// Response sequence number, starting at 1.
    pub index: usize,
    /// Display name of the calling agent.
    pub agent: String,
    pub tool: String,
    /// Edit label or file name associated with the call.
    pub subject: Option<String>,
    /// Subjects affected by the call. Studio uses these references for activity and navigation.
    #[serde(default)]
    pub subjects: Vec<String>,
    pub failed: bool,
    pub ago_millis: f64,
}

/// Studio command available through MCP.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
pub(crate) struct CommandInfo {
    pub id: String,
    pub title: String,
    /// True when the command can run.
    pub ready: bool,
    /// Reason the command is disabled.
    pub reason: Option<String>,
}

#[derive(Deserialize, AstraType)]
struct PublishedCommands {
    commands: Vec<CommandInfo>,
}

/// Returns the result of a command requested by an agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
pub(crate) struct CommandRan {
    pub request: u64,
    pub id: String,
    pub ran: bool,
    pub reason: Option<String>,
}

/// Inspector row exposed to the agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InspectedRow {
    /// Identifier used by the `set` and `press` actions.
    pub name: String,
    pub label: String,
    /// Formatted value displayed in the Inspector.
    pub value: String,
    pub kind: Option<String>,
    pub read_only: bool,
    /// Button activated by the `press` action.
    pub action: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InspectedCard {
    pub name: String,
    pub label: String,
    pub rows: Vec<InspectedRow>,
}

/// Primary button invoked with the `action` verb.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InspectedAction {
    pub key: String,
    pub label: String,
}

/// A subject as the Inspector pages it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, AstraType)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Inspected {
    pub request: Option<u64>,
    pub subject: String,
    pub found: bool,
    pub title: String,
    pub kind: String,
    pub detail: Option<String>,
    /// It is drawn as well (a graph, a problem's code), which rows do not
    /// hold: its own tool reads the rest.
    pub drawn: bool,
    pub cards: Vec<InspectedCard>,
    pub actions: Vec<InspectedAction>,
    /// `fresh`, `stale`, `building`, `broken`, or empty when nothing derives it.
    pub freshness: String,
    pub made_from: Vec<String>,
    pub used_by: Vec<String>,
    pub made_by: Option<String>,
}

const RESULTS_KEPT: usize = 32;

impl StudioHost {
    pub(super) fn agent_commands(
        &self,
        args: &serde_json::Value,
    ) -> anyhow::Result<serde_json::Value> {
        use serde_json::json;
        let action = args["action"].as_str().unwrap_or("list");
        let answer = match action {
            "run" => {
                let id = args["id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("run needs an id"))?;
                let known = self
                    .agent
                    .commands
                    .borrow()
                    .iter()
                    .any(|command| command.id == id);
                if !known {
                    anyhow::bail!(
                        "Unknown Studio command {id}. Run action list to see available commands"
                    );
                }
                let request = self.agent.command_requests.get() + 1;
                self.agent.command_requests.set(request);
                self.push(json!({ "kind": "runCommand", "request": request, "id": id, "target": args["target"] }));
                json!({ "request": request, "queued": true, "note": "Queued for the next frame. Run action results to check the outcome." })
            }
            "results" => json!(
                self.agent
                    .command_results
                    .borrow()
                    .iter()
                    .collect::<Vec<_>>()
            ),
            "inspect" => {
                if let Some(request) = args["request"].as_u64() {
                    let answers = self.agent.inspected.borrow();
                    return Ok(
                        match answers
                            .iter()
                            .find(|answer| answer.request == Some(request))
                        {
                            Some(answer) => json!(answer),
                            None => {
                                json!({ "request": request, "pending": true, "note": "Pending. Studio processes the request on the next frame." })
                            }
                        },
                    );
                }
                if let Some(subject) = args["subject"].as_str()
                    && super::subject::Subject::parse(subject).is_none()
                {
                    anyhow::bail!(
                        "Invalid subject {subject}. Use instance:12, asset://…, or scene:…"
                    );
                }
                let mut run = serde_json::Map::new();
                run.insert("action".into(), json!("run"));
                run.insert("id".into(), json!("inspector.report"));
                let request = self.agent.command_requests.get() + 1;
                run.insert(
                    "target".into(),
                    json!({ "request": request, "subject": args["subject"] }),
                );
                self.agent_commands(&serde_json::Value::Object(run))?;
                json!({ "request": request, "queued": true, "note": "Call inspect with this request ID on the next frame to read the Inspector results." })
            }
            "act" => {
                let subject = args["subject"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("act needs a subject"))?;
                let kind = super::subject::Subject::parse(subject)
                    .map(|parsed| parsed.kind().to_owned())
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Invalid subject {subject}. Use instance:12, asset://…, or scene:…"
                        )
                    })?;
                let verb = args["verb"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("act needs a verb"))?;
                let mut queued = self.agent_commands(&json!({
                    "action": "run",
                    "id": "inspector.act",
                    "target": { "subject": subject, "verb": verb, "name": args["name"], "value": args["value"] },
                }))?;
                queued["kind"] = json!(kind);
                return Ok(queued);
            }
            _ => {
                let query = args["query"].as_str().unwrap_or("").to_lowercase();
                let commands: Vec<CommandInfo> = self
                    .agent
                    .commands
                    .borrow()
                    .iter()
                    .filter(|command| {
                        query.is_empty()
                            || command.id.to_lowercase().contains(&query)
                            || command.title.to_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect();
                json!(commands)
            }
        };
        Ok(answer)
    }

    fn publish_commands(&self, commands: Vec<CommandInfo>) {
        *self.agent.commands.borrow_mut() = commands;
    }

    fn inspected(&self, answer: Inspected) {
        let mut answers = self.agent.inspected.borrow_mut();
        answers.push_back(answer);
        while answers.len() > RESULTS_KEPT {
            answers.pop_front();
        }
    }

    fn command_ran(&self, ran: CommandRan) {
        let mut results = self.agent.command_results.borrow_mut();
        results.push_back(ran);
        while results.len() > RESULTS_KEPT {
            results.pop_front();
        }
    }
}

#[derive(Deserialize, AstraType)]
struct Enable {
    enabled: bool,
}

#[derive(Deserialize, AstraType)]
struct Install {
    client: String,
}

pub(crate) static AGENTS: Domain<StudioHost, HostFailure> = Domain {
    name: "Agents",
    doc: "Configures the MCP server, lists supported clients and reports agent activity.",
    source: "crates/studio/src/host/agents.rs",
    codes: &["malformed"],
    operations: &[
        operation!("agents.status" => "status", "Returns current MCP server settings and status.", () => AgentsStatus,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.agents_status()), HostFailure::malformed),
        operation!("agents.activity" => "activity", "Reports whether any agent is active.", () => AgentActivity,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.agents_activity()), HostFailure::malformed),
        operation!("agents.steps" => "steps", "Returns recent calls in chronological order.", () => Vec<AgentStep>,
            |host: &StudioHost, (): ()| Ok::<_, HostFailure>(host.agent_steps()), HostFailure::malformed),
        operation!("agents.publishCommands" => "publishCommands", "Lists Studio commands available to agents.", PublishedCommands => Nothing,
            |host: &StudioHost, request: PublishedCommands| { host.publish_commands(request.commands); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
        operation!("agents.inspected" => "inspected", "Returns the Inspector page for the requested subject.", Inspected => Nothing,
            |host: &StudioHost, request: Inspected| { host.inspected(request); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
        operation!("agents.commandRan" => "commandRan", "Returns the result of a command requested by an agent.", CommandRan => Nothing,
            |host: &StudioHost, request: CommandRan| { host.command_ran(request); Ok::<_, HostFailure>(Nothing) }, HostFailure::malformed),
        operation!("agents.enable" => "enable", "Starts or stops the bridge and returns its new status.", Enable => AgentsStatus,
            |host: &StudioHost, request: Enable| host
                .set_agents_enabled(request.enabled)
                .map_err(|error| HostFailure::from(format!("{error:#}"))), HostFailure::malformed),
        operation!("agents.install" => "install", "Configures the client to launch this Studio installation and returns its status.", Install => AgentsStatus,
            |host: &StudioHost, request: Install| host
                .install_agent_client(&request.client)
                .map_err(|error| HostFailure::from(format!("{error:#}"))), HostFailure::malformed),
    ],
    events: &[],
};
