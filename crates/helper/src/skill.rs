//! The skill that tells a managed agent how to use its `vilicus` MCP tools.
//!
//! Each role gets its own text (`skill/*.md`), naming only the tools that role has. The files
//! live in `<claude dir>\skills\<role>`, laid out as a Claude Code plugin, and belong to
//! Vilicus: nothing goes into the user's Claude or Codex folders or into a project.
//! - **Claude Code** loads the folder for one session (`--plugin-dir`).
//! - **Codex** has no option for one session's skills, so its `SessionStart` hook announces the
//!   skill's name, description and file ([`announcement`]). [`SKILL_VAR`] names the file, only
//!   in the sessions that have the tools.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use vilicus_protocol::ClaudeRole;

use crate::config::write_atomic;

/// The skill's name.
pub const NAME: &str = "using-vilicus-mcp";
/// The Claude Code plugin around it, which prefixes the skill's name. Not plain `vilicus`: a
/// plugin given for one session hides an installed one of the same name.
pub const PLUGIN: &str = "vilicus-session";
/// The variable that names a Codex session's skill file for its hook.
pub(crate) const SKILL_VAR: &str = "VILICUS_SKILL";

/// What an agent sees before it opens the skill. One plain line: it goes into YAML as it is.
const DESCRIPTION: &str = "How to use this session's vilicus MCP tools. Use before delegating \
work to another session, following or prompting sessions, messaging a controller, posting to \
the feed, scheduling recurring work, or diagnosing a missing Vilicus status or report.";

/// The folder and the text of `role`'s skill; none for a role this build doesn't know.
fn source(role: ClaudeRole) -> Option<(&'static str, &'static str)> {
    match role {
        ClaudeRole::Worker => Some(("worker", include_str!("skill/worker.md"))),
        ClaudeRole::Controller => Some(("project", include_str!("skill/project.md"))),
        ClaudeRole::Root => Some(("root", include_str!("skill/root.md"))),
        ClaudeRole::Unknown => None,
    }
}

/// The `SKILL.md` of `role`.
pub fn text(role: ClaudeRole) -> Option<String> {
    let (_, body) = source(role)?;
    let common = include_str!("skill/common.md");
    Some(format!(
        "---\nname: {NAME}\ndescription: {DESCRIPTION}\n---\n\n{body}{common}"
    ))
}

/// A role's skill on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Skill {
    /// The plugin folder, for Claude Code's `--plugin-dir`.
    pub plugin: PathBuf,
    /// Its `SKILL.md`.
    pub file: PathBuf,
}

/// Writes `role`'s skill under `dir` (the claude folder) where it isn't there as this build has
/// it; none for a role this build doesn't know.
pub(crate) fn prepare(dir: &Path, role: ClaudeRole) -> io::Result<Option<Skill>> {
    let (Some((folder, _)), Some(text)) = (source(role), text(role)) else {
        return Ok(None);
    };
    let plugin = dir.join("skills").join(folder);
    let file = plugin.join("skills").join(NAME).join("SKILL.md");
    let manifest = serde_json::json!({
        "name": PLUGIN,
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Vilicus's own guide to its MCP tools, for sessions Vilicus started",
    });
    // The skill first: a folder with a manifest is a whole plugin.
    keep(&file, &text)?;
    keep(
        &plugin.join(".claude-plugin").join("plugin.json"),
        &manifest.to_string(),
    )?;
    Ok(Some(Skill { plugin, file }))
}

/// Makes `file` hold `text`, writing only when it doesn't yet: running sessions read it.
fn keep(file: &Path, text: &str) -> io::Result<()> {
    if fs::read_to_string(file).is_ok_and(|old| old == text) {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    write_atomic(file, text)
}

/// What a Codex session is told at its start about the skill in `file`, the way Codex lists its
/// own skills; none when the file is gone.
pub(crate) fn announcement(file: &Path) -> Option<String> {
    file.is_file().then(|| {
        format!(
            "## Vilicus skill\n\nVilicus started this session and provides one more skill for it. \
Read its file before you first use the `vilicus` MCP tools.\n\n- {NAME}: {DESCRIPTION} (file: {})\n",
            file.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: [ClaudeRole; 3] = [ClaudeRole::Worker, ClaudeRole::Controller, ClaudeRole::Root];

    #[test]
    fn each_role_gets_its_own_plugin_and_an_unknown_role_none() {
        let dir = tempfile::tempdir().unwrap();
        let skills = ROLES.map(|role| {
            let skill = prepare(dir.path(), role).unwrap().unwrap();
            assert_eq!(
                fs::read_to_string(&skill.file).unwrap(),
                text(role).unwrap()
            );
            assert_eq!(
                skill.file,
                skill.plugin.join("skills").join(NAME).join("SKILL.md")
            );
            let manifest = skill.plugin.join(".claude-plugin").join("plugin.json");
            let manifest: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(manifest).unwrap()).unwrap();
            assert_eq!(manifest["name"], PLUGIN);
            skill.plugin
        });
        assert!(skills[0] != skills[1] && skills[1] != skills[2] && skills[0] != skills[2]);
        assert_eq!(prepare(dir.path(), ClaudeRole::Unknown).unwrap(), None);
    }

    #[test]
    fn the_front_matter_is_plain_yaml() {
        for role in ROLES {
            let text = text(role).unwrap();
            let mut lines = text.lines();
            assert_eq!(lines.next(), Some("---"));
            assert_eq!(lines.next(), Some("name: using-vilicus-mcp"));
            let description = lines.next().unwrap().strip_prefix("description: ").unwrap();
            // Unquoted: neither may appear inside.
            assert!(!description.contains(": ") && !description.contains(" #"));
            assert!(description.len() <= 1024);
            assert_eq!(lines.next(), Some("---"));
        }
    }

    #[test]
    fn an_older_text_is_replaced_and_a_current_one_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let skill = prepare(dir.path(), ClaudeRole::Worker).unwrap().unwrap();
        let written = || fs::metadata(&skill.file).unwrap().modified().unwrap();
        let first = written();
        std::thread::sleep(std::time::Duration::from_millis(30));
        prepare(dir.path(), ClaudeRole::Worker).unwrap();
        assert_eq!(written(), first);
        fs::write(&skill.file, "an older build's").unwrap();
        prepare(dir.path(), ClaudeRole::Worker).unwrap();
        assert_eq!(
            fs::read_to_string(&skill.file).unwrap(),
            text(ClaudeRole::Worker).unwrap()
        );
    }

    #[test]
    fn a_missing_file_is_not_announced() {
        let dir = tempfile::tempdir().unwrap();
        let skill = prepare(dir.path(), ClaudeRole::Root).unwrap().unwrap();
        let told = announcement(&skill.file).unwrap();
        assert!(told.contains(NAME) && told.contains(&skill.file.display().to_string()));
        fs::remove_file(&skill.file).unwrap();
        assert_eq!(announcement(&skill.file), None);
    }
}
