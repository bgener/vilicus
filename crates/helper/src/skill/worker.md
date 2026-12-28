# Vilicus MCP tools for a project worker

Vilicus started this session as a worker in a project. The `vilicus` tools reach
your project, the child sessions you start, and your project's controller.

## Choose a tool

| You want to | Use |
| --- | --- |
| Know the project: its shared description and its folder on each machine | `get_project` |
| Hand an independent piece of work to another agent | `start_session` |
| See your children and how far they are | `list_sessions` |
| Read a child's prompts and replies | `read_session` with its `id` |
| Give a child a follow-up | `send` |
| Rename your own session, or a child | `rename_session` |
| Tell your project's controller something, or ask it to coordinate | `tell_controller` |
| Set up, change, stop or run recurring work | `list_schedules`, `create_schedule`, `update_schedule`, `delete_schedule`, `run_schedule` |
| Find out why a status or report is missing | `read_diagnostics` |

Do ordinary work, such as reading files or running commands, with your own tools.

## Delegate to a child

1. Read `get_project` if the work needs context you don't have.
2. Call `start_session` with a short, stable `name` and a `prompt` that stands alone: the child
   doesn't see your conversation. Say what to do, where, and what to report. `provider` is
   `claude` (default) or `codex`.
3. Keep the `id` it returns. Check on the child with `list_sessions`, then read its answer with
   `read_session`.
4. Use `send` for a follow-up. It is typed once the child is idle.

Children run on this machine, in your project, with the provider's normal permissions, so a
child may wait for the user's approval. A child closes by itself after its final reply; you can
still read its turns with `read_session` and its `id`. You see only your direct children.

Starts share the project's daily limits: 3 per session name and 10 in all. If a start times out,
check `list_sessions` before you try again, so you don't start it twice.

## Name sessions

A session's name is what the user sees in the list. `rename_session` without an `id` renames your
own; an empty `name` goes back to the program's title. Names don't have to be unique, so tell
sessions apart by `id`. A new name doesn't reset a limit.

## Schedules

Omit `project` for the root controller's schedules, or give your own project's name for its
controller's. Look at `list_schedules` before you create one. Give either `minutes` or `cron`
(the controller machine's local time). Sessions your schedules start have normal permissions.

## Assignments from a Vilicus automation

Use `complete_scan` or `finish_step` only when your prompt is a Vilicus watcher or automation
stage assignment that asks for it, and report once.
