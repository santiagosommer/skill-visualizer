#![allow(clippy::result_large_err)]

use crate::filesystem::{atomic_write, identifier, join, json_read};
use serde_json::{json, Value};
use sv_app::ports::LocalData;
use sv_domain::{Fail, Outcome};

pub struct FileLocalData {
    data_dir: String,
}

pub fn create_local_data(data_dir: &str) -> FileLocalData {
    FileLocalData {
        data_dir: data_dir.into(),
    }
}

impl FileLocalData {
    fn state_file(&self) -> String {
        join(&[&self.data_dir, "state.json"])
    }

    fn history_path(&self, id: &str, file: &str) -> String {
        join(&[
            &self.data_dir,
            "history",
            &format!("{}.json", identifier(format!("{id}\0{file}"))),
        ])
    }
}

fn truthy(value: Option<&Value>) -> bool {
    value.is_some_and(sv_domain::skills::truthy)
}

impl LocalData for FileLocalData {
    fn load_stored_state(&self) -> Outcome<Option<Value>> {
        let Some(state) = json_read(&self.state_file(), None)? else {
            return Ok(None);
        };
        let valid = truthy(Some(&state))
            && state.get("projects").is_some_and(Value::is_array)
            && truthy(state.get("metadata"))
            && state.get("archives").is_some_and(Value::is_array);
        if !valid {
            return Err(Fail::new("The local data format is invalid.", 500));
        }
        Ok(Some(state))
    }

    fn load_state(&self) -> Outcome<Value> {
        Ok(self
            .load_stored_state()?
            .unwrap_or_else(|| json!({"projects": [], "metadata": {}, "archives": []})))
    }

    fn save_state(&self, state: &Value) -> Outcome<()> {
        let text = serde_json::to_string_pretty(state).map_err(|_| {
            Fail::new(
                "Could not complete the operation. Check permissions and try again.",
                500,
            )
        })?;
        atomic_write(&self.state_file(), text.as_bytes(), 0o600)
    }

    fn read_history(&self, id: &str, file: &str) -> Outcome<Value> {
        Ok(json_read(&self.history_path(id, file), Some(json!([])))?.unwrap_or_else(|| json!([])))
    }

    fn write_history(&self, id: &str, file: &str, revisions: &Value) -> Outcome<()> {
        let text = serde_json::to_string(revisions).map_err(|_| {
            Fail::new(
                "Could not complete the operation. Check permissions and try again.",
                500,
            )
        })?;
        atomic_write(&self.history_path(id, file), text.as_bytes(), 0o600)
    }
}
