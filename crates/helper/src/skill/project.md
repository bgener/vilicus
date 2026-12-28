# Vilicus MCP tools for a project controller

This session is a project's controller. The `vilicus` tools reach that project's sessions on
every machine, its feed and its schedules. Your role instructions and the user's instructions
come first; this is how to pick a tool.

## Choose a tool

| You want to | Use |
| --- | --- |
| Know the project: its shared description and its folder on each machine | `get_project` |
| See the project's sessions on every machine | `list_sessions` |
| Read prompts and replies, or a plain session's screen | `read_session` |
| Start a worker on a piece of work | `start_session` |
| Prompt a worker that already exists | `send` |
| Rename a session of the project, or your own | `rename_session` |
| Rename the project itself | `rename_project` |
| End a session that is no longer needed | `end_session` |
| Repeat one instruction in one running worker on this machine | `set_task_repeat` |
| Keep recurring work that outlives a worker | `list_schedules`, `create_schedule`, `update_schedule`, `delete_schedule`, `run_schedule` |
| Tell the user something, or ask for a decision | `post` |
| Read earlier entries and the user's replies | `read_feed` |
| Post the standup summary | `post_summary` |
| Reach the root controller | `tell_root` |
| Look for work to automate, and remember the outcome | `read_automation_context`, `record_automation_analysis` |
| Find out why a status or report is missing | `read_diagnostics` |

## Run work through workers

1. Look at `list_sessions` first and reuse a matching worker with `send`.
2. Otherwise call `start_session` with a short, stable `name` and a `prompt` that stands alone:
   the context, what to do, what to report, and when to ask the user. `machine` defaults to
   this one; `provider` is `claude` (default) or `codex`.
3. Vilicus reports when a worker finishes, waits or ends. Read the details with `read_session`.

Workers you start skip permission prompts unless you pass `skip_permissions: false`; for Codex,
skipping also turns off the sandbox. If a start times out, check `list_sessions` before you try
again, so you don't start it twice.

## Name sessions

A session's name is what the user sees in the list. `rename_session` without an `id` renames your
own; an empty `name` goes back to the program's title. You stay the controller whatever your name
is. Names don't have to be unique, so tell sessions apart by `id`. A new name doesn't reset a limit.

`rename_project` gives the project a new name on every connected machine. You keep running, with
your conversation, instructions, schedules and limits. Tell the user about machines it lists as
failed or offline: the project keeps its old name there.

## Limits

3 starts per session name and 10 in all a day, 5 of your messages in a row to one session, and 10
messages an hour to the root controller. At a limit, `post` a `needs_you` entry.

## Schedule or repeat

Use a schedule for work that should survive the worker: give either `minutes` or `cron` (this
machine's local time). Use `set_task_repeat` to run one instruction again in a worker that keeps
its context; zero minutes stops it. Check `list_schedules` before you create one.
