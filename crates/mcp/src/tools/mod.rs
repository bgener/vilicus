//! The tools: their definitions per role ([`list`]) and what each call does ([`call`]); the
//! project controller's in [`project`], the root controller's in [`root`].
//!
//! A project controller's tools see and touch only its project's sessions and feed entries
//! (projects compared by key); the root controller's read every project and work through the
//! project controllers. Every tool that changes something first checks the pause on machine 0
//! (this computer) and refuses while the controllers are paused. A tool's answer is pretty JSON
//! or a sentence; a refusal or failure is an error result with the reason.

mod automation;
mod project;
mod root;
mod scheduler;
mod worker;

use serde_json::{Value, json};
use vilicus_client::{
    Client, ConnState, ControllerInfo, FeedEntry, FeedKind, Outcome, ProjectInfo, SessionInfo, Uuid,
};
use vilicus_helper::{
    claude::{MESSAGE_MAX, SIZE_REFUSED},
    projects::key,
};

use crate::{Role, Server};

/// What every changing tool answers while the controllers are paused.
pub(crate) const PAUSED: &str = "Controllers are paused; wait until the user resumes them";
/// The kinds a controller posts with `post`.
const POST_KINDS: [&str; 4] = ["done", "started", "needs_you", "problem"];

/// A tool's answer: a text, and whether it is an error.
pub(crate) struct ToolResult {
    text: String,
    pub(crate) is_error: bool,
}

impl ToolResult {
    fn ok(text: impl Into<String>) -> ToolResult {
        ToolResult {
            text: text.into(),
            is_error: false,
        }
    }

    fn err(text: impl Into<String>) -> ToolResult {
        ToolResult {
            text: text.into(),
            is_error: true,
        }
    }

    /// `value` as pretty JSON.
    fn json(value: &Value) -> ToolResult {
        ToolResult::ok(serde_json::to_string_pretty(value).unwrap_or_default())
    }

    /// The `tools/call` result.
    pub(crate) fn into_json(self) -> Value {
        json!({
            "content": [{"type": "text", "text": self.text}],
            "isError": self.is_error,
        })
    }
}

// ----- Definitions ------------------------------------------------------------------------

/// The tools of `role`, as `tools/list` gives them.
pub(crate) fn list(role: &Role) -> Vec<Value> {
    let mut tools = match role {
        Role::Worker => worker::tools(),
        Role::Project(_) => project::tools(),
        Role::Root => root::tools(),
    };
    tools.extend(scheduler::tools(role));
    tools
}

/// Whether `role` has tool `name`.
pub(crate) fn has(role: &Role, name: &str) -> bool {
    list(role).iter().any(|tool| tool["name"] == name)
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required},
    })
}

fn string(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

/// The argument that names a session, and its name in earlier builds, still taken.
fn session_name_fields(fields: &mut Value, description: &str) {
    fields["name"] = string(description);
    fields["task"] =
        json!({"type": "string", "deprecated": true, "description": "Old name of `name`"});
}

/// `rename_project` for `which` project, with its other arguments.
fn rename_project_tool(which: &str, mut fields: Value, required: &[&str]) -> Value {
    fields["name"] = string("The new name, at most 40 characters");
    tool(
        "rename_project",
        &format!(
            "Rename {which} on every connected machine, also while its controller runs. Sessions, \
             instructions, schedules, permissions and limits go with it, and the controller \
             keeps its conversation. A name another project has is refused. Returns the machines \
             where it was renamed, failed, or which are offline."
        ),
        fields,
        required,
    )
}

fn session_id(description: &str) -> Value {
    string(&format!("{description}: its id, as list_sessions gives it"))
}

fn since(what: &str) -> Value {
    json!({
        "type": "integer",
        "minimum": 0,
        "description": format!("Only {what} at or after this time, in unix milliseconds"),
    })
}

/// `read_session`'s `since`, which defaults to 7 days ago.
fn since_turns() -> Value {
    json!({
        "type": "integer",
        "minimum": 0,
        "description": "Only the turns asked at or after this time, in unix milliseconds; \
                        default: 7 days ago",
    })
}

/// Unix milliseconds now.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// `post`'s `kind`.
fn post_kind_schema() -> Value {
    json!({
        "type": "string",
        "enum": POST_KINDS,
        "description": "done, started, needs_you or problem",
    })
}

/// `post`'s `links`.
fn links_schema() -> Value {
    json!({
        "type": "array",
        "items": {"type": "string"},
        "maxItems": 5,
        "description": "Up to 5 http(s) links",
    })
}

// ----- Calls ------------------------------------------------------------------------------

/// Whether the controller of project `k` (a key) is on, and on which machine, as the claims of the
/// connected machines have it: the one that wins (see `ControllerClaim`).
fn claimed(client: &Client, all: &[Machine], k: &str) -> Option<Uuid> {
    let connected = (0..all.len()).filter(|&m| all[m].connected);
    connected
        .flat_map(|m| client.lock(m).claims.clone())
        .filter(|c| c.project.as_deref() == Some(k))
        .max_by_key(|c| (c.rev, c.machine, c.on))
        .filter(|c| c.on)
        .map(|c| c.machine)
}

/// Renames project `p` on every connected machine that has it. The controller's machine goes
/// first, and alone: it is the one that may refuse, and then nothing has changed anywhere.
async fn rename_project(server: &Server, p: &str, args: &Value) -> Result<ToolResult, String> {
    let client = server.view().await;
    unless_paused(&client)?;
    let name = required_text(args, "name")?.trim().to_owned();
    let all = machines(&client);
    let (from, to) = (key(p), key(&name));
    let find = |m: usize, k: &str| all[m].projects.iter().find(|q| key(&q.name) == k);
    let mut on: Vec<usize> = (0..all.len())
        .filter(|&m| all[m].connected && find(m, &from).is_some())
        .collect();
    if on.is_empty() {
        return Err(format!(
            "No connected machine has a project named {}",
            p.trim()
        ));
    }
    if on
        .iter()
        .all(|&m| find(m, &from).is_some_and(|q| q.name == name))
    {
        return Err(format!("The project is called {name} already"));
    }
    if from != to {
        if let Some(m) = (0..all.len()).find(|&m| find(m, &to).is_some()) {
            return Err(format!(
                "A project named {name} already exists on {}",
                all[m].name
            ));
        }
        if claimed(&client, &all, &to).is_some() {
            return Err(format!(
                "A controller of a project named {name} is on; choose another name"
            ));
        }
    }
    // Machines whose helper tells no claims still list their controllers.
    let listed = || controller_on(&all, &from);
    let first = match claimed(&client, &all, &from) {
        Some(id) => Some(
            (0..all.len())
                .find(|&m| all[m].connected && all[m].id == id)
                .ok_or_else(|| {
                    let away = all.iter().find(|machine| machine.id == id);
                    format!(
                        "The controller of {} runs on {}, which is offline: rename the project \
                         when it is back",
                        p.trim(),
                        away.map_or("another computer", |machine| &machine.name)
                    )
                })?,
        ),
        None => listed(),
    };
    if let Some(at) = first.and_then(|first| on.iter().position(|&m| m == first)) {
        on[..=at].rotate_right(1);
    }
    let rename = |m: usize| {
        let (client, name) = (&client, &name);
        let project = find(m, &from).cloned();
        async move {
            let project = project.ok_or("the project is gone")?;
            let previous = project.name.clone();
            let project = ProjectInfo {
                name: name.clone(),
                ..project
            };
            let request = client.set_project(m, project, Some(previous), false);
            done(server.outcome(client, m, request).await?)
        }
    };
    let first = on[0];
    if let Err(why) = rename(first).await {
        return Err(if why == crate::late(&all[first].name) {
            format!("{why}; check whether the project has its new name there before you try again")
        } else {
            format!("Nothing was renamed. {}: {why}", all[first].name)
        });
    }
    let rest = futures_util::future::join_all(on[1..].iter().map(|&m| rename(m))).await;
    let mut renamed = vec![all[first].name.as_str()];
    let mut failed = Vec::new();
    for (&m, done) in on[1..].iter().zip(rest) {
        match done {
            Ok(()) => renamed.push(&all[m].name),
            Err(why) => failed.push(json!({"machine": all[m].name, "error": why})),
        }
    }
    let offline: Vec<&str> = (all.iter())
        .filter(|machine| !machine.connected)
        .map(|machine| machine.name.as_str())
        .collect();
    let mut answer = json!({
        "name": name, "renamed_on": renamed, "failed_on": failed, "offline": offline,
    });
    if !failed.is_empty() || !offline.is_empty() {
        answer["note"] = json!(format!(
            "A machine that failed or is offline keeps the project under its old name, {}, if it \
             has it: rename it there in Vilicus's window",
            p.trim()
        ));
    }
    Ok(ToolResult::json(&answer))
}

/// The connected machine that lists the controller of project `k` (a key) as on.
fn controller_on(all: &[Machine], k: &str) -> Option<usize> {
    all.iter().position(|machine| {
        machine.connected
            && (machine.controller_list.iter()).any(|c| {
                c.settings.on && c.settings.project.as_deref().is_some_and(|p| key(p) == k)
            })
    })
}

/// Check the live session on the local helper before dispatching a managed call.
pub(crate) async fn call(server: &Server, name: &str, args: &Value) -> ToolResult {
    if server.own_session.is_none() && server.sync().lock(0).config.token.is_empty() {
        return ToolResult::err("Launch a managed Vilicus session to use its tools");
    }
    // A controller's or a worker's project, as its running session is labelled: that follows a
    // rename.
    let mut own_project = match &server.role {
        Role::Project(p) => Some(p.clone()),
        Role::Worker | Role::Root => None,
    };
    if let Some(id) = server.own_session {
        let client = server.view().await;
        let local = client.lock(0);
        let own = local.sessions.iter().find(|s| s.id == id);
        let valid = matches!(local.conn, ConnState::Connected { .. })
            && own.is_some_and(|s| {
                use vilicus_client::ClaudeRole;
                match &server.role {
                    Role::Root => project::is_running(s, ClaudeRole::Root),
                    Role::Project(_) => {
                        own_project = controlled_project(s).map(str::to_owned);
                        own_project.is_some()
                    }
                    Role::Worker => {
                        own_project.clone_from(&s.project);
                        own_project.is_some() && project::is_running(s, ClaudeRole::Worker)
                    }
                }
            });
        if !valid {
            return ToolResult::err(
                "The running session does not have this Vilicus role in this project",
            );
        }
    }
    if scheduler::NAMES.contains(&name) {
        return scheduler::call(server, own_project.as_deref(), name, args)
            .await
            .unwrap_or_else(ToolResult::err);
    }
    let done = match &server.role {
        Role::Worker => match own_project {
            Some(p) => worker::call(server, &p, name, args).await,
            None => Err("A running project worker is required".into()),
        },
        Role::Project(_) => match own_project {
            Some(p) => project::call(server, &p, name, args).await,
            None => Err("A running project controller is required".into()),
        },
        Role::Root => root::call(server, name, args).await,
    };
    done.unwrap_or_else(ToolResult::err)
}

fn diagnostics_tool(worker: bool) -> Value {
    let mut fields = json!({"id": string("Managed session id, defaults to your own")});
    if !worker {
        fields["machine"] = string("Machine name for a closed session, defaults to this machine");
    }
    tool(
        "read_diagnostics",
        "Troubleshoot stale status icons and missing controller reports. Returns recent timestamped hook, publication and reporting events, current status and helper build. Inspect both the worker and its controller when diagnosing a missed report.",
        fields,
        &[],
    )
}

async fn read_diagnostics(
    server: &Server,
    scope: vilicus_client::DiagnosticScope,
    args: &Value,
) -> Result<ToolResult, String> {
    let id = id_arg(args, "id")?
        .or(server.own_session)
        .ok_or("A session id is required")?;
    let client = server.view().await;
    let all = machines(&client);
    let m = if server.role == Role::Worker {
        0
    } else if let Some(machine) = text_arg(args, "machine")? {
        machine_named(&all, &machine)?
    } else {
        find(&all, id).map_or(0, |(m, _)| m)
    };
    offline(&all[m])?;
    let request = client.read_diagnostics(m, id, scope);
    match server.outcome(&client, m, request).await? {
        Outcome::Diagnostics(snapshot) => {
            let machine = client.lock(m);
            let observed = machine.sessions.iter().find(|s| s.id == id).map(|s| json!({
                    "process": s.status, "busy": s.busy, "agent_state": s.managed().map(|a| a.state),
                    "stuck": s.managed().is_some_and(|a| a.stuck), "changed_at": s.managed().map(|a| a.changed_at),
                }));
            Ok(ToolResult::json(
                &json!({"machine": machine.config.name, "helper_build": machine.helper.build,
                "observed_status": observed, "diagnostics": snapshot}),
            ))
        }
        Outcome::Failed(why) => Err(why),
        other => Err(unexpected(&other)),
    }
}

/// What a tool reads of one machine, copied under a brief lock.
struct Machine {
    name: String,
    connected: bool,
    /// Its id in the network; nil without one.
    id: Uuid,
    /// Its helper runs Claude sessions.
    controllers: bool,
    codex_sessions: bool,
    /// Its helper knows projects.
    has_projects: bool,
    sessions: Vec<SessionInfo>,
    feed: Vec<FeedEntry>,
    projects: Vec<ProjectInfo>,
    /// The controllers set up there.
    controller_list: Vec<ControllerInfo>,
}

/// Every machine of `client`, in its order (this computer first).
fn machines(client: &Client) -> Vec<Machine> {
    (0..client.machine_count())
        .map(|m| {
            let s = client.lock(m);
            Machine {
                name: s.config.name.clone(),
                connected: matches!(s.conn, ConnState::Connected { .. }),
                id: s.machine_id.unwrap_or_default(),
                controllers: s.supports_controllers(),
                codex_sessions: s.supports(vilicus_client::FEATURE_CODEX_SESSIONS),
                has_projects: s.supports_projects(),
                sessions: s.sessions.clone(),
                feed: s.feed.clone(),
                projects: s.projects.clone(),
                controller_list: s.controllers.clone(),
            }
        })
        .collect()
}

/// The machine (index) that lists session `id`, and the session.
fn find(machines: &[Machine], id: Uuid) -> Option<(usize, &SessionInfo)> {
    machines.iter().enumerate().find_map(|(m, machine)| {
        let session = machine.sessions.iter().find(|s| s.id == id)?;
        Some((m, session))
    })
}

/// Session `id` of project `p`, and its machine; refused when no machine lists it in `p`.
fn find_ours(machines: &[Machine], id: Uuid, p: &str) -> Result<(usize, SessionInfo), String> {
    match find(machines, id) {
        Some((m, s)) if in_project(s.project.as_deref(), p) => Ok((m, s.clone())),
        _ => Err(not_ours(id, p)),
    }
}

/// The project whose controller runs in `s`, by its current name. The label is this computer's
/// background part's, which alone starts controllers and renames their projects.
pub(crate) fn controlled_project(s: &SessionInfo) -> Option<&str> {
    let controller = project::is_running(s, vilicus_client::ClaudeRole::Controller);
    s.project.as_deref().filter(|_| controller)
}

fn in_project(project: Option<&str>, p: &str) -> bool {
    project.is_some_and(|q| key(q) == key(p))
}

fn not_ours(id: Uuid, p: &str) -> String {
    format!("{id} is not a session of {p}")
}

/// The machine named `name` (ignoring case); refused with the names there are.
fn machine_named(machines: &[Machine], name: &str) -> Result<usize, String> {
    (machines.iter())
        .position(|machine| machine.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| {
            let names: Vec<&str> = machines.iter().map(|m| m.name.as_str()).collect();
            format!(
                "There is no machine named {name}; the machines are {}",
                names.join(", ")
            )
        })
}

fn offline(machine: &Machine) -> Result<(), String> {
    if machine.connected {
        Ok(())
    } else {
        Err(format!("{} is offline", machine.name))
    }
}

/// Refused while the network's controllers are paused, as this computer (machine 0) says, and
/// while that isn't known (see [`pause_check`]).
fn unless_paused(client: &Client) -> Result<(), String> {
    let s = client.lock(0);
    let connected = matches!(s.conn, ConnState::Connected { .. });
    let supports = s.supports_controllers();
    pause_check(
        &s.config.name,
        connected,
        supports,
        s.controllers_known,
        s.paused,
    )
}

/// Whether a changing tool may go on, from what machine `name` (this computer) said: only
/// while it is connected, its helper has controllers, it has told the pause on this connection
/// (`known`), and that is not `paused`. Never on a pause state it can't vouch for.
fn pause_check(
    name: &str,
    connected: bool,
    supports: bool,
    known: bool,
    paused: bool,
) -> Result<(), String> {
    if !connected {
        Err(format!("{name} is offline"))
    } else if !supports {
        Err(too_old(name))
    } else if !known {
        Err(format!("{name} hasn't answered yet; try again in a moment"))
    } else if paused {
        Err(PAUSED.to_owned())
    } else {
        Ok(())
    }
}

/// Why machine `name` can't run what controllers ask.
fn too_old(name: &str) -> String {
    format!("The helper on {name} is too old for controllers; update it")
}

/// Refused unless `machine` is connected and its helper runs Claude sessions: checked before an
/// allowance is spent on it.
fn able(machine: &Machine) -> Result<(), String> {
    offline(machine)?;
    if machine.controllers {
        Ok(())
    } else {
        Err(too_old(&machine.name))
    }
}

/// `Done`, or the reason it failed.
fn done(outcome: Outcome) -> Result<(), String> {
    match outcome {
        Outcome::Done => Ok(()),
        Outcome::Failed(why) => Err(why),
        // Controllers never ask to create folders: the same words as a helper without the
        // `project_folders` feature.
        Outcome::FolderMissing(folder) => Err(format!("Folder not found: {folder}")),
        other => Err(unexpected(&other)),
    }
}

fn unexpected(outcome: &Outcome) -> String {
    format!("Unexpected answer: {outcome:?}")
}

// ----- Arguments --------------------------------------------------------------------------

/// String argument `name`, if given.
fn text_arg(args: &Value, name: &str) -> Result<Option<String>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{name} must be a string")),
    }
}

/// String argument `name`, which must be given and not blank.
/// The session name in `args`: `name`, or `task` as earlier builds called it; `None` when it is
/// absent or blank.
fn session_name_arg(args: &Value) -> Result<Option<String>, String> {
    let given = |field| Ok::<_, String>(text_arg(args, field)?.map(|t| t.trim().to_owned()));
    let name = match (given("name")?, given("task")?) {
        (Some(name), Some(task)) if name != task => {
            return Err("Give name only: task is its old name".into());
        }
        (name, task) => name.or(task),
    };
    Ok(name.filter(|name| !name.is_empty()))
}

/// `rename_session`, saying which sessions the caller may rename.
fn rename_session_tool(which: &str) -> Value {
    tool(
        "rename_session",
        &format!(
            "Rename a session by its id. {which} Only that session changes, also when others \
             have the same name. An empty name goes back to its program's title."
        ),
        json!({
            "id": session_id("The session; default: your own"),
            "name": string("The new name, at most 40 characters"),
        }),
        &["name"],
    )
}

fn required_text(args: &Value, name: &str) -> Result<String, String> {
    (text_arg(args, name)?)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("{name} is required"))
}

/// A message to be typed into a session (argument `name`): given, not blank, and within the
/// helper's limit, with the helper's own sentence. A larger one never goes out (over 4 MiB the
/// helper would close the whole connection, and every call waiting on it).
fn message_arg(args: &Value, name: &str) -> Result<String, String> {
    let text = required_text(args, name)?;
    if text.len() > MESSAGE_MAX {
        return Err(SIZE_REFUSED.to_owned());
    }
    Ok(text)
}

/// Session id argument `name`, if given.
fn id_arg(args: &Value, name: &str) -> Result<Option<Uuid>, String> {
    let parse = |text: String| {
        (text.trim().parse::<Uuid>())
            .map_err(|_| format!("{name} must be a session id, as list_sessions gives it"))
    };
    text_arg(args, name)?.map(parse).transpose()
}

fn required_id(args: &Value, name: &str) -> Result<Uuid, String> {
    id_arg(args, name)?.ok_or_else(|| format!("{name} is required"))
}

/// `since` (unix ms), if given.
fn since_arg(args: &Value) -> Result<Option<u64>, String> {
    match args.get("since") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => (v.as_u64())
            .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
            .map(Some)
            .ok_or_else(|| "since must be a time in unix milliseconds".to_owned()),
    }
}

/// `links`: a list of strings, none when not given.
fn links_arg(args: &Value) -> Result<Vec<String>, String> {
    let wrong = || "links must be a list of strings".to_owned();
    match args.get("links") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => (items.iter())
            .map(|item| item.as_str().map(str::to_owned).ok_or_else(wrong))
            .collect(),
        Some(_) => Err(wrong()),
    }
}

fn post_kind(kind: &str) -> Result<FeedKind, String> {
    match kind.trim() {
        "done" => Ok(FeedKind::Done),
        "started" => Ok(FeedKind::Started),
        "needs_you" => Ok(FeedKind::NeedsYou),
        "problem" => Ok(FeedKind::Problem),
        _ => Err("kind must be one of done, started, needs_you or problem".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use vilicus_client::ClaudeRole;
    use vilicus_helper::skill;

    use super::*;

    #[test]
    fn a_missing_folder_reads_as_before_to_a_controller() {
        assert_eq!(
            done(Outcome::FolderMissing(r"C:\Work\New".into())),
            Err(r"Folder not found: C:\Work\New".to_owned())
        );
    }

    #[test]
    fn arguments_are_checked() {
        let args = json!({"text": " ", "since": -1, "links": [1], "id": "nope", "kind": "summary"});
        assert_eq!(
            required_text(&args, "text").unwrap_err(),
            "text is required"
        );
        assert_eq!(
            required_text(&args, "task").unwrap_err(),
            "task is required"
        );
        assert!(since_arg(&args).is_err());
        assert!(links_arg(&args).is_err());
        assert!(id_arg(&args, "id").is_err());
        assert!(post_kind("summary").is_err());
        let args = json!({"since": 5, "links": ["https://a"], "id": Uuid::from_u128(1)});
        assert_eq!(since_arg(&args), Ok(Some(5)));
        assert_eq!(links_arg(&args), Ok(vec!["https://a".to_owned()]));
        assert_eq!(id_arg(&args, "id"), Ok(Some(Uuid::from_u128(1))));
        for kind in POST_KINDS {
            assert!(post_kind(kind).is_ok(), "{kind}");
        }
    }

    #[test]
    fn changes_go_on_only_on_a_pause_state_that_is_known_and_off() {
        assert_eq!(pause_check("ROG", true, true, true, false), Ok(()));
        assert_eq!(
            pause_check("ROG", true, true, true, true),
            Err(PAUSED.to_owned())
        );
        assert_eq!(
            pause_check("ROG", true, true, false, false),
            Err("ROG hasn't answered yet; try again in a moment".to_owned())
        );
        // Kept from an earlier connection: not vouched for while offline.
        assert_eq!(
            pause_check("ROG", false, false, true, false),
            Err("ROG is offline".to_owned())
        );
        assert_eq!(
            pause_check("ROG", true, false, false, false),
            Err("The helper on ROG is too old for controllers; update it".to_owned())
        );
    }

    #[test]
    fn a_message_is_1_byte_to_16_kib() {
        let at_most = "é".repeat(MESSAGE_MAX / 2);
        assert_eq!(
            message_arg(&json!({"text": at_most}), "text"),
            Ok(at_most.clone())
        );
        let over = format!("{at_most}x");
        assert_eq!(
            message_arg(&json!({"text": over}), "text"),
            Err(SIZE_REFUSED.to_owned())
        );
        assert_eq!(
            message_arg(&json!({"text": " "}), "text"),
            Err("text is required".to_owned())
        );
    }

    #[test]
    fn the_root_has_no_project_tools() {
        assert!(has(&Role::Project("Acme".into()), "tell_root"));
        assert!(!has(&Role::Root, "tell_root"));
        assert!(!has(&Role::Root, "send"));
        assert!(has(&Role::Root, "list_projects"));
        assert!(has(&Role::Root, "list_sessions"));
        assert!(!has(&Role::Project("Acme".into()), "list_projects"));
    }

    fn names(role: &Role) -> BTreeSet<String> {
        (list(role).iter())
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn each_roles_skill_names_exactly_its_own_tools() {
        let roles = [
            (Role::Worker, ClaudeRole::Worker),
            (Role::Project("Acme".into()), ClaudeRole::Controller),
            (Role::Root, ClaudeRole::Root),
        ];
        let every: BTreeSet<String> = roles.iter().flat_map(|(role, _)| names(role)).collect();
        for (role, managed) in roles {
            let text = skill::text(managed).unwrap();
            // Every second part is code: `name`, or a longer sample that isn't a tool.
            let named: BTreeSet<String> = (text.split('`').skip(1).step_by(2))
                .filter(|code| every.contains(*code))
                .map(str::to_owned)
                .collect();
            assert_eq!(named, names(&role), "{managed:?}");
        }
    }
}
