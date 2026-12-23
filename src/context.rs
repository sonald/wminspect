//! What the user says about their task: a directory name, a goal, or a small file. The
//! directory is never looked into.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::core::facts::{Facts, FieldId, Micros, Observation, Value};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextFile {
    #[serde(default)]
    project: Project,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    name: Option<String>,
    aliases: Option<Vec<String>>,
    goal: Option<String>,
    topics: Option<Vec<String>>,
}

/// Where the context comes from. The command line wins over the file.
#[derive(Debug, Clone, Default)]
pub struct ContextSource {
    pub file: Option<PathBuf>,
    pub directory: Option<PathBuf>,
    pub goal: Option<String>,
}

impl ContextSource {
    pub fn is_empty(&self) -> bool {
        self.file.is_none() && self.directory.is_none() && self.goal.is_none()
    }

    /// Read the file again and put everything together.
    pub fn load(&self, at: Micros) -> Result<Facts, String> {
        let mut project = Project::default();
        let mut file_source = String::new();
        if let Some(path) = &self.file {
            let text = std::fs::read_to_string(path)
                .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
            let file: ContextFile = toml::from_str(&text)
                .map_err(|err| format!("{}: {}", path.display(), err.to_string().trim_end()))?;
            project = file.project;
            file_source = path.display().to_string();
        }
        let mut name_source = file_source.as_str();
        if let Some(directory) = &self.directory {
            // Another project: what the file says about the old one does not apply.
            let name = directory_name(directory)?;
            project.aliases = Some(vec![name.clone()]);
            project.topics = None;
            project.name = Some(name);
            name_source = "--project";
        }
        let mut goal_source = file_source.as_str();
        if let Some(goal) = &self.goal {
            project.goal = Some(goal.clone());
            goal_source = "--goal";
        }
        let mut facts = Facts::new();
        let mut put = |field, value: Option<Value>, source: &str| {
            if let Some(value) = value {
                facts.insert(field, Observation::known(value, source.to_string(), at));
            }
        };
        let text = |text: Option<String>| {
            let text = text?.trim().to_string();
            (!text.is_empty()).then_some(Value::Str(text))
        };
        let list = |items: Option<Vec<String>>| {
            let items: Vec<String> = items?
                .into_iter()
                .filter(|i| !i.trim().is_empty())
                .collect();
            (!items.is_empty()).then_some(Value::Set(items))
        };
        put(FieldId::ProjectName, text(project.name), name_source);
        put(FieldId::ProjectAliases, list(project.aliases), name_source);
        put(FieldId::ProjectGoal, text(project.goal), goal_source);
        put(FieldId::ProjectTopics, list(project.topics), &file_source);
        Ok(facts)
    }
}

/// The last part of the path, also for `.` and `..`.
fn directory_name(directory: &Path) -> Result<String, String> {
    let absolute = directory
        .canonicalize()
        .map_err(|err| format!("--project {}: {err}", directory.display()))?;
    absolute
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| format!("--project {}: has no name", directory.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(source: &ContextSource) -> Result<Vec<(&'static str, String, String)>, String> {
        let facts = source.load(0)?;
        Ok(facts
            .iter()
            .map(|(field, fact)| {
                let field = field.name().strip_prefix("context.project.").unwrap();
                let value = fact.value().unwrap().to_string();
                (field, value, fact.source.to_string())
            })
            .collect())
    }

    #[test]
    fn the_command_line_wins_over_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wm.toml");
        std::fs::write(
            &file,
            "[project]\nname = \"old\"\naliases = [\"old\", \"older\"]\ngoal = \"find it\"\ntopics = [\"X11\"]\n",
        )
        .unwrap();
        let mut source = ContextSource {
            file: Some(file.clone()),
            ..Default::default()
        };
        let path = file.display().to_string();
        let line = |field, value: &str, source: &str| (field, value.into(), source.into());
        assert_eq!(
            load(&source).unwrap(),
            [
                line("name", "\"old\"", &path),
                line("aliases", "[old, older]", &path),
                line("goal", "\"find it\"", &path),
                line("topics", "[X11]", &path),
            ]
        );

        let project = dir.path().join("wminspect");
        std::fs::create_dir(&project).unwrap();
        source.directory = Some(project.join("."));
        source.goal = Some("something else".into());
        assert_eq!(
            load(&source).unwrap(),
            [
                line("name", "\"wminspect\"", "--project"),
                line("aliases", "[wminspect]", "--project"),
                line("goal", "\"something else\"", "--goal"),
            ]
        );
    }

    #[test]
    fn mistakes_in_the_file_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wm.toml");
        let source = ContextSource {
            file: Some(file.clone()),
            ..Default::default()
        };
        assert!(load(&source).unwrap_err().contains("cannot read"));
        std::fs::write(&file, "[project]\ngaol = \"typo\"\n").unwrap();
        assert!(load(&source).unwrap_err().contains("gaol"));
        // An empty text is not a goal.
        std::fs::write(&file, "[project]\ngoal = \" \"\ntopics = []\n").unwrap();
        assert_eq!(load(&source).unwrap(), []);
    }
}
