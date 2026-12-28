use serde_json::Value;
use sv_domain::{Fail, Outcome};

fn unavailable() -> Fail {
    Fail::new(
        "Could not complete the operation. Check permissions and try again.",
        500,
    )
}

pub trait LibraryApi: Send + Sync {
    fn overview(&self) -> Outcome<Value>;
    fn catalog(&self, revision: Option<&str>) -> Value;
    fn refresh_catalog(&self, payload: &Value) -> Outcome<Value>;
    fn detail(&self, id: Option<&str>) -> Outcome<Value>;
    fn read_file(&self, id: Option<&str>, file: &str) -> Outcome<Value>;
    fn history(&self, id: Option<&str>, file: &str) -> Outcome<Value>;
    fn plugin_files(&self, id: Option<&str>) -> Outcome<Value>;
    fn read_plugin_file(&self, id: Option<&str>, file: &str) -> Outcome<Value>;
    fn save_file(&self, payload: &Value) -> Outcome<Value>;
    fn restore_file(&self, payload: &Value) -> Outcome<Value>;
    fn metadata(&self, payload: &Value) -> Outcome<Value>;
    fn create_skill(&self, payload: &Value) -> Outcome<Value>;
    fn copy_skill(&self, payload: &Value) -> Outcome<Value>;
    fn retire_skill(&self, payload: &Value) -> Outcome<Value>;
    fn restore_skill(&self, payload: &Value) -> Outcome<Value>;
    fn add_project(&self, payload: &Value) -> Outcome<Value>;
    fn create_instruction(&self, payload: &Value) -> Outcome<Value>;
    fn library_settings(&self) -> Outcome<Value> {
        Err(unavailable())
    }
    fn browse_library_folders(&self, _payload: &Value) -> Outcome<Value> {
        Err(unavailable())
    }
    fn review_library(&self, _payload: &Value) -> Outcome<Value> {
        Err(unavailable())
    }
    fn apply_library(&self, _payload: &Value) -> Outcome<Value> {
        Err(unavailable())
    }
}
