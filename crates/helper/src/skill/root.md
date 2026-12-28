# Vilicus MCP tools for the root controller

This session is the root controller. The `vilicus` tools read every project on every machine,
and act through the project controllers. Your role instructions and the user's instructions come
first; this is how to pick a tool.

## Choose a tool

| You want to | Use |
| --- | --- |
| See the projects, their machines and controllers | `list_projects` |
| Add a project on a machine | `create_project` |
| Rename a project, also while its controller runs | `rename_project` |
| See every controller's settings and state | `controllers` |
| Get work done in a project | `tell_controller` |
| See sessions, of one project or all | `list_sessions` |
| Read a session's prompts and replies | `read_session` with its `project` |
| Rename a session of any project, or your own | `rename_session` |
| Tell the user something, or ask for a decision | `post` |
| Read earlier entries and the user's replies | `read_feed` |
| Manage recurring work | `list_schedules`, `create_schedule`, `update_schedule`, `delete_schedule`, `run_schedule` |
| Find out why a status or report is missing | `read_diagnostics` |
| Investigate slow or failed actions on a machine | `read_machine_logs` |

## Work through the project controllers

You don't start, prompt or end sessions yourself; renaming one is all you change in it. Send the project's controller a message that
stands alone with `tell_controller`: what is wanted, why, and what to report back. If that
controller isn't running, `controllers` shows its settings; tell the user with `post`.

`tell_controller` takes 10 messages an hour to each project. At the limit, `post` a `needs_you`
entry.

## Schedules

Omit `project` for your own schedules, or name a project to manage its controller's. Give either
`minutes` or `cron` (the controller machine's local time). Check `list_schedules` before you
create one.
