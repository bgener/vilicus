//! The Schedules tab: the list of a controller's scheduled prompts, and the editor of one.

use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{
    Align, ComboBox, DragValue, Label, Layout, Response, RichText, Sense, TextEdit, Ui, UiBuilder,
    WidgetInfo, vec2,
};
use vilicus_client::{
    AgentProvider, ClaudeRole, ClaudeState, ControllerInfo, PromptSchedule, ScheduleStatus,
    ScheduleTarget, SessionInfo, SessionStatus, Uuid, cron::Cron,
};

use super::{ControllerForm, MachineView, Marks, Place, dim, note, provider_choice};
use crate::{
    dialog, privacy,
    sidebar::ERROR,
    theme::{self, color},
    tree::key_of,
};

const MAX_SCHEDULES: usize = 32;
const ROW_HEIGHT: f32 = 58.0;

/// The tab. `open`: the schedule in the editor, `None` for the list. Returns the schedule to
/// run now.
pub(super) fn show(
    ui: &mut Ui,
    form: &mut ControllerForm,
    open: &mut Option<Uuid>,
    machine: &MachineView,
    project: Option<&str>,
    marks: &mut Marks,
) -> Option<Uuid> {
    if !machine.scheduler {
        note(ui, "Update this machine's helper to use scheduled prompts.");
    } else if !form.on {
        note(ui, "Turn on the controller to run these schedules.");
    } else if machine.paused {
        note(ui, "Controllers are paused.");
    }
    let saved = machine
        .controllers
        .iter()
        .find(|c| c.settings.project.as_deref().map(key_of) == project.map(key_of));
    // An agent may have removed the open one meanwhile.
    let position = open.and_then(|id| form.schedules.iter().flatten().position(|s| s.id == id));
    match position {
        Some(at) => editor(ui, form, at, open, machine, saved, project, marks),
        None => {
            *open = None;
            list(ui, form, open, machine, saved, marks);
            None
        }
    }
}

/// What the machine says about `schedule`, while it is as saved there.
fn status<'a>(
    saved: Option<&'a ControllerInfo>,
    schedule: &PromptSchedule,
) -> Option<&'a ScheduleStatus> {
    saved
        .filter(|c| (c.settings.schedules.iter().flatten()).any(|s| s == schedule))
        .and_then(|c| c.schedule_status.get(&schedule.id))
}

/// When it runs next, for a schedule that is on under a controller that runs.
fn due(form: &ControllerForm, machine: &MachineView, on: bool, status: &ScheduleStatus) -> String {
    if !form.on || !on || machine.paused {
        return String::new();
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    due_in(status.next_at.saturating_sub(now).div_ceil(60_000))
}

fn list(
    ui: &mut Ui,
    form: &mut ControllerForm,
    open: &mut Option<Uuid>,
    machine: &MachineView,
    saved: Option<&ControllerInfo>,
    marks: &mut Marks,
) {
    let details: Vec<String> = (form.schedules.iter().flatten())
        .map(|s| {
            let mut parts = vec![timing(s), target_name(ui, s, machine)];
            if let Some(status) = status(saved, s) {
                if status.run_requested {
                    parts.push("Manual run pending".into());
                }
                parts.push(due(form, machine, s.enabled, status));
            }
            parts.retain(|p| !p.is_empty());
            parts.join(" · ")
        })
        .collect();
    let count = details.len();
    if count == 0 {
        dialog::card(ui, |ui| {
            ui.label(RichText::new("No scheduled prompts").size(14.5));
            dialog::hint(
                ui,
                "Send a prompt at an interval or at set times, such as a review of open PRs every 30 minutes.",
            );
        });
    } else {
        dialog::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let schedules = form.schedules.iter_mut().flatten();
            for (i, (schedule, detail)) in schedules.zip(&details).enumerate() {
                if i > 0 {
                    ui.separator();
                }
                let marked = marks.in_schedule(schedule.id);
                if ui
                    .push_id(schedule.id, |ui| row(ui, schedule, detail, marked))
                    .inner
                {
                    *open = Some(schedule.id);
                }
            }
        });
    }
    let room = machine.scheduler && count < MAX_SCHEDULES;
    let add = ui.add_enabled(room, dialog::button("+ Add schedule", false));
    if add.clicked() {
        let schedule = PromptSchedule {
            id: Uuid::new_v4(),
            enabled: true,
            minutes: 30,
            target: ScheduleTarget::Controller,
            prompt: String::new(),
            skip_permissions: machine.schedule_permissions.then_some(true),
            cron: None,
        };
        *open = Some(schedule.id);
        marks.jump = Some(Place::Prompt(schedule.id));
        form.schedules.get_or_insert_with(Vec::new).push(schedule);
    }
}

/// One schedule in the list: the start of its prompt, `detail`, and its switch. True when it
/// was clicked to open it.
fn row(ui: &mut Ui, schedule: &mut PromptSchedule, detail: &str, marked: bool) -> bool {
    let name = first_line(ui, schedule);
    let size = vec2(ui.available_width(), ROW_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(eframe::egui::Role::Button, ui.is_enabled(), &name));
    if resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(rect, 7, color(theme::ITEM_HOVER));
    }
    if marked {
        let line = rect.with_max_x(rect.left() + 3.0);
        ui.painter()
            .rect_filled(line.shrink2(vec2(0.0, 8.0)), 1, ERROR);
    }
    // The labels let clicks through to the row; the switch, added after it, takes its own.
    let inside = UiBuilder::new()
        .max_rect(rect.shrink2(vec2(10.0, 0.0)))
        .layout(Layout::right_to_left(Align::Center));
    ui.scope_builder(inside, |ui| {
        if dialog::switch(ui, &format!("Enabled: {name}"), schedule.enabled) {
            schedule.enabled = !schedule.enabled;
        }
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.add_space(9.0);
            let mut title = RichText::new(&name).size(14.5);
            if !schedule.enabled {
                title = title.color(color(theme::TEXT_DIM));
            }
            ui.add(Label::new(title).truncate().selectable(false));
            ui.add(Label::new(dim(detail)).truncate().selectable(false));
        });
    });
    resp.on_hover_cursor(eframe::egui::CursorIcon::PointingHand)
        .clicked()
}

#[allow(clippy::too_many_arguments)]
fn editor(
    ui: &mut Ui,
    form: &mut ControllerForm,
    at: usize,
    open: &mut Option<Uuid>,
    machine: &MachineView,
    saved: Option<&ControllerInfo>,
    project: Option<&str>,
    marks: &mut Marks,
) -> Option<Uuid> {
    if ui.add(dialog::button("‹ All schedules", false)).clicked() {
        *open = None;
    }
    let (provider, codex_skip_permissions) = (form.provider, form.codex_skip_permissions);
    let schedule = form.schedules.as_mut()?.get_mut(at)?;
    let id = schedule.id;
    ui.push_id(id, |ui| {
        dialog::card(ui, |ui| prompt_editor(ui, schedule, marks));
        dialog::card(ui, |ui| {
            timing_editor(ui, schedule, machine.cron_schedules, marks);
        });
        dialog::card(ui, |ui| match project {
            Some(project) => target_editor(
                ui,
                schedule,
                machine,
                project,
                provider,
                codex_skip_permissions,
                marks,
            ),
            None => {
                dialog::field(ui, "Destination", marks.at(Place::Target(id)), |ui| {
                    ui.label("Root controller")
                });
            }
        });
    });
    let schedule = &form.schedules.as_ref()?[at];
    let status = status(saved, schedule);
    let reason = if !machine.online || !machine.schedule_actions {
        Some("Connect to a helper that supports Run now.")
    } else if status.is_none() {
        Some("Save this schedule before running it.")
    } else if machine.paused || !saved.is_some_and(|c| c.settings.on) {
        Some("Turn on the controller and resume controllers to run this schedule.")
    } else if status.is_some_and(|s| s.run_requested) {
        Some("A manual run is already pending.")
    } else {
        None
    };
    if let Some(status) = status {
        if status.run_requested {
            note(ui, "Manual run pending");
        }
        let due = due(form, machine, schedule.enabled, status);
        if !due.is_empty() {
            note(ui, due);
        }
        if let Some(last) = &status.last_result {
            note(ui, format!("Last run · {}", privacy::text(ui.ctx(), last)));
        }
    }
    let (mut run, mut remove) = (None, false);
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(reason.is_none(), dialog::button("Run now", false))
            .on_disabled_hover_text(reason.unwrap_or_default())
            .clicked()
        {
            run = Some(id);
        }
        let text = RichText::new("Remove schedule").size(13.5).color(ERROR);
        remove = ui
            .add(eframe::egui::Button::new(text).min_size(vec2(0.0, 30.0)))
            .clicked();
    });
    if remove {
        form.schedules.as_mut()?.remove(at);
        *open = None;
    }
    run
}

fn prompt_editor(ui: &mut Ui, schedule: &mut PromptSchedule, marks: &mut Marks) {
    let place = Place::Prompt(schedule.id);
    let r = dialog::field(ui, "Prompt", marks.at(place), |ui| {
        dialog::long_text(ui, "prompt", 220.0, |ui| {
            privacy::edit(ui, &mut schedule.prompt, |v| {
                dialog::multiline(TextEdit::multiline(v))
                    .id_salt("prompt text")
                    .desired_rows(5)
                    .hint_text("Review open PRs requesting my review and report new findings.")
            })
        })
    });
    marks.reveal(place, &r);
}

/// Enabled, and when it runs: every so many minutes, or (on a helper that takes them, or for a
/// schedule that already has one) a cron expression.
fn timing_editor(
    ui: &mut Ui,
    schedule: &mut PromptSchedule,
    cron_supported: bool,
    marks: &mut Marks,
) {
    let detail = "Off keeps the schedule without running it.";
    if dialog::toggle(ui, "Enabled", detail, schedule.enabled) {
        schedule.enabled = !schedule.enabled;
    }
    ui.add_space(4.0);
    let place = Place::Timing(schedule.id);
    // The cron field says what is wrong as it is typed, before any Save.
    let wrong = (schedule.cron.as_deref()).and_then(|c| Cron::parse(c).err());
    let problem = wrong.as_deref().or(marks.at(place));
    let r = dialog::field(ui, "Runs", problem, |ui| {
        ui.horizontal(|ui| {
            if cron_supported || schedule.cron.is_some() {
                let on_cron = schedule.cron.is_some();
                if dialog::choice(ui, !on_cron, "Every") {
                    schedule.cron = None;
                }
                ui.add_enabled_ui(cron_supported || on_cron, |ui| {
                    if dialog::choice(ui, on_cron, "Cron") && !on_cron {
                        schedule.cron = Some("0 9 * * 1-5".to_owned());
                    }
                });
            } else {
                ui.label("Every");
            }
            match &mut schedule.cron {
                Some(cron) => ui.add(
                    dialog::line(TextEdit::singleline(cron))
                        .id_salt("cron")
                        .desired_width(180.0)
                        .hint_text("0 9 * * 1-5"),
                ),
                None => ui.add(
                    DragValue::new(&mut schedule.minutes)
                        .range(1..=u32::MAX)
                        .suffix(" min"),
                ),
            }
        })
        .inner
    });
    marks.reveal(place, &r);
    if schedule.cron.is_some() {
        dialog::hint(
            ui,
            "Minute, hour, day of month, month, day of week, in this machine's local time. \
             0 9 * * 1-5 is 09:00 on weekdays, */30 8-18 * * * every half hour from 08:00.",
        );
        if !cron_supported {
            note(ui, "Update this machine's helper to run cron schedules.");
        }
    }
}

/// "Due", or "Due in …" for `minutes` from now.
fn due_in(minutes: u64) -> String {
    match minutes {
        0 => "Due".into(),
        1..120 => format!("Due in {minutes} min"),
        120..2_880 => format!("Due in {} h {} min", minutes / 60, minutes % 60),
        _ => format!("Due in {} days", minutes / 1_440),
    }
}

/// When it runs, for the list.
fn timing(schedule: &PromptSchedule) -> String {
    match (&schedule.cron, schedule.minutes) {
        (Some(cron), _) => format!("Cron {cron}"),
        (None, m) if m >= 1_440 && m % 1_440 == 0 => format!("Every {} d", m / 1_440),
        (None, m) if m >= 60 && m % 60 == 0 => format!("Every {} h", m / 60),
        (None, m) => format!("Every {m} min"),
    }
}

/// The start of its prompt, as its name in the list. A row shows less than this.
fn first_line(ui: &Ui, schedule: &PromptSchedule) -> String {
    let text = privacy::text(ui.ctx(), schedule.prompt.trim());
    match text.lines().next().unwrap_or_default() {
        "" => "New prompt".into(),
        line => line.chars().take(200).collect(),
    }
}

/// Where it goes, for the list.
fn target_name(ui: &Ui, schedule: &PromptSchedule, machine: &MachineView) -> String {
    match &schedule.target {
        ScheduleTarget::Controller if machine.direct_project_schedules => "New session".into(),
        ScheduleTarget::Controller => "Controller".into(),
        ScheduleTarget::NewSession { task, .. } => {
            match privacy::text(ui.ctx(), task.trim()).as_ref() {
                "" => "New session each run".into(),
                task => format!("New session: {task}"),
            }
        }
        ScheduleTarget::Worker { session } => (machine.sessions.iter())
            .find(|s| s.id == *session)
            .map(|s| session_label(ui, s))
            .unwrap_or_else(|| format!("Unavailable · {}", &session.to_string()[..8])),
    }
}

fn session_label(ui: &Ui, session: &SessionInfo) -> String {
    let name = session.name().unwrap_or(&session.title);
    format!(
        "{} · {}",
        privacy::text(ui.ctx(), name),
        &session.id.to_string()[..8]
    )
}

fn target_editor(
    ui: &mut Ui,
    schedule: &mut PromptSchedule,
    machine: &MachineView,
    project: &str,
    controller_provider: AgentProvider,
    codex_skip_permissions: bool,
    marks: &mut Marks,
) {
    let place = Place::Target(schedule.id);
    let workers: Vec<_> = machine
        .sessions
        .iter()
        .filter(|s| {
            s.project
                .as_deref()
                .is_some_and(|p| key_of(p) == key_of(project))
                && s.status == SessionStatus::Running
                && s.managed()
                    .is_some_and(|a| a.role == ClaudeRole::Worker && a.state != ClaudeState::Ended)
        })
        .collect();
    let target = &mut schedule.target;
    let default_label = if machine.direct_project_schedules {
        "New session (project settings)"
    } else {
        "This controller"
    };
    let current = match target {
        ScheduleTarget::Controller => default_label.into(),
        ScheduleTarget::NewSession { .. } => "New session each run".into(),
        ScheduleTarget::Worker { session } => workers
            .iter()
            .find(|s| s.id == *session)
            .map(|s| session_label(ui, s))
            .unwrap_or_else(|| format!("Unavailable · {}", &session.to_string()[..8])),
    };
    let problem = marks.at(place);
    let named = matches!(target, ScheduleTarget::NewSession { .. });
    let r = dialog::field(ui, "Destination", problem.filter(|_| !named), |ui| {
        ComboBox::from_id_salt("destination")
            .width(ui.available_width())
            .truncate()
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.selectable_value(target, ScheduleTarget::Controller, default_label);
                if ui
                    .selectable_label(
                        matches!(target, ScheduleTarget::NewSession { .. }),
                        "New session each run",
                    )
                    .clicked()
                    && !matches!(target, ScheduleTarget::NewSession { .. })
                {
                    *target = ScheduleTarget::NewSession {
                        task: String::new(),
                        provider: controller_provider,
                    };
                }
                for worker in workers {
                    ui.selectable_value(
                        target,
                        ScheduleTarget::Worker { session: worker.id },
                        session_label(ui, worker),
                    );
                }
            })
            .response
    });
    if !named {
        marks.reveal(place, &r);
    }
    if let ScheduleTarget::NewSession { task, provider } = target {
        ui.add_space(4.0);
        let r: Response = dialog::field(ui, "Session name", problem.filter(|_| named), |ui| {
            privacy::edit(ui, task, |v| {
                dialog::line(TextEdit::singleline(v))
                    .id_salt("session name")
                    .hint_text("PR reviews")
            })
        });
        marks.reveal(place, &r);
        ui.add_space(4.0);
        dialog::field(ui, "Provider", None, |ui| {
            provider_choice(ui, provider, true)
        });
        if !machine.schedule_permissions {
            note(
                ui,
                match provider {
                    AgentProvider::Claude => "New Claude sessions skip permission prompts.",
                    AgentProvider::Codex => "New Codex sessions bypass approvals and sandboxing.",
                },
            );
        }
    }
    // The provider of the session this schedule starts, if it starts one.
    let starts = match &schedule.target {
        ScheduleTarget::NewSession { provider, .. } => Some(*provider),
        ScheduleTarget::Controller if machine.direct_project_schedules => Some(controller_provider),
        _ => None,
    };
    let Some(provider) = starts else {
        return;
    };
    if machine.schedule_permissions {
        let skip = schedule.skips_permissions(controller_provider, codex_skip_permissions);
        let detail = match provider {
            AgentProvider::Claude => "Start Claude with --dangerously-skip-permissions.",
            AgentProvider::Codex => {
                "Run Codex with --dangerously-bypass-approvals-and-sandbox. This disables approval prompts and sandboxing."
            }
        };
        ui.add_space(4.0);
        if dialog::toggle(ui, "Skip permissions", detail, skip) {
            schedule.skip_permissions = Some(!skip);
        }
    }
    note(
        ui,
        "The daily limit is 3 session starts per session name and 10 per project.",
    );
}
