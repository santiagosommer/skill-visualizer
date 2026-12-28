use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use sv_domain::Outcome;

pub type Rewrite = Arc<dyn Fn(&str) -> String + Send + Sync>;
pub type Progress<'a> = &'a (dyn Fn(Value) + Sync);
pub type Record<'a> = &'a mut dyn FnMut(Value) -> Outcome<()>;
pub type Guarded<'a> = &'a mut dyn FnMut() -> Outcome<Value>;

#[derive(Clone)]
pub struct InstallRequest {
    pub name: String,
    pub target: String,
    pub content: Option<String>,
    pub source: Option<Value>,
    pub rewrite: Option<Rewrite>,
}

#[derive(Clone, Debug, Default)]
pub struct ScanContext {
    pub root: Option<String>,
    pub entries: BTreeMap<String, Value>,
    pub reserved_ids: BTreeSet<String>,
    pub old_roots: Vec<String>,
    pub configured: bool,
    pub warning: Option<String>,
}

pub trait Discovery: Send + Sync {
    fn scan(&self, state: &Value, progress: Option<Progress>) -> Outcome<Value>;
}

pub trait Workspace: Send + Sync {
    fn resolve_file(&self, item: &Value, relative: &str) -> Outcome<Value>;
    fn plugin_files(&self, item: &Value) -> Outcome<Value>;
    fn read_plugin_file(&self, item: &Value, relative: &str) -> Outcome<Value>;
    fn file_list(&self, item: &Value) -> Outcome<Value>;
    fn read_file(&self, item: &Value, file: &str) -> Outcome<Value>;
    fn replace_file(
        &self,
        item: &Value,
        file: &str,
        current: &Value,
        content: &str,
    ) -> Outcome<Value>;
    fn install_skill(&self, request: InstallRequest, record: Record) -> Outcome<Value>;
    fn copy_resources(&self, item: &Value, directory: &str) -> Outcome<()>;
    fn retire_skill(
        &self,
        item: &Value,
        items: &[Value],
        archive: &Value,
        record: Record,
    ) -> Outcome<Value>;
    fn restore_skill(
        &self,
        archive: &Value,
        remove: &mut dyn FnMut() -> Outcome<()>,
    ) -> Outcome<Value>;
    fn resolve_project(&self, input: &Value) -> Outcome<Value>;
    fn create_instruction(&self, request: &Value) -> Outcome<Value>;
}

pub trait LocalData: Send + Sync {
    fn load_stored_state(&self) -> Outcome<Option<Value>>;
    fn load_state(&self) -> Outcome<Value>;
    fn save_state(&self, state: &Value) -> Outcome<()>;
    fn read_history(&self, id: &str, file: &str) -> Outcome<Value>;
    fn write_history(&self, id: &str, file: &str, revisions: &Value) -> Outcome<()>;
}

pub trait Context: Send + Sync {
    fn state(&self) -> Value;
    fn commit_state(&self, next: Value) -> Outcome<()>;
    fn overview(&self) -> Outcome<Value>;
    fn new_id(&self) -> String;
    fn now(&self) -> String;
}

pub type CommitStep<'a> = &'a mut dyn FnMut(&[Value]) -> Outcome<()>;
pub type PopulateStep<'a> = &'a mut dyn FnMut(&str) -> Outcome<()>;

fn unavailable<T>() -> Outcome<T> {
    Err(sv_domain::Fail::new(
        "This personal library operation is not available.",
        500,
    ))
}

pub trait PersonalLibraryPort: Send + Sync {
    fn guard(&self, operation: Guarded) -> Outcome<Value>;
    fn recover(&self, last_operation: &mut dyn FnMut() -> Outcome<Option<String>>) -> Outcome<()>;
    fn scan_context(&self, device: Option<&Value>) -> Outcome<ScanContext>;
    fn native_root(&self, folder: &str) -> bool;

    fn assert_ready(&self) -> Outcome<()> {
        Ok(())
    }
    fn recovery(&self) -> Option<String> {
        None
    }
    fn active(&self, _device: &Value, _strict: bool) -> Outcome<Option<Value>> {
        unavailable()
    }
    fn inspect_root(&self, _input: &Value) -> Outcome<Value> {
        unavailable()
    }
    fn browse_folders(&self, _input: Option<&Value>) -> Outcome<Value> {
        unavailable()
    }
    fn inventory(&self, _root: &Value) -> Outcome<Vec<Value>> {
        unavailable()
    }
    fn library_names(&self, _root: &Value) -> Outcome<Vec<String>> {
        unavailable()
    }
    fn client_root(&self, _client: &str) -> Outcome<Value> {
        unavailable()
    }
    fn client_inventory(&self, _profile: &Value) -> Outcome<Vec<Value>> {
        unavailable()
    }
    fn link(
        &self,
        _profile: &Value,
        _registered: &Value,
        _ownership: Option<&Value>,
    ) -> Outcome<Value> {
        unavailable()
    }
    fn adoption(&self, _item: &Value) -> Outcome<Value> {
        unavailable()
    }
    fn tree(&self, _folder: &str) -> Outcome<Value> {
        unavailable()
    }
    fn entry(&self, _file: &str) -> Outcome<Option<Value>> {
        unavailable()
    }
    fn archive_location(&self, _id: &str) -> Outcome<Value> {
        unavailable()
    }
    fn directory_steps(&self, _observed: &Value) -> Vec<Value> {
        Vec::new()
    }
    fn manifest_step(&self, _root: &Value, _value: &Value) -> Value {
        Value::Null
    }
    fn move_step(
        &self,
        _from: &str,
        _to: &str,
        _source: &Value,
        _destination: &Value,
        _reviewed_source: Option<&Value>,
    ) -> Outcome<Value> {
        unavailable()
    }
    fn populate(
        &self,
        _directory: &str,
        _source: Option<&Value>,
        _content: Option<&str>,
        _rewrite: Option<&Rewrite>,
    ) -> Outcome<()> {
        unavailable()
    }
    fn run(
        &self,
        _id: &str,
        _operations: Vec<Value>,
        _commit: CommitStep,
        _populate: Option<PopulateStep>,
    ) -> Outcome<()> {
        unavailable()
    }
    fn endpoint(&self, _client: &str) -> String {
        String::new()
    }
    fn overlaps(&self, _a: &str, _b: &str) -> bool {
        false
    }
    fn target(&self, _root: &Value, _name: &str) -> String {
        String::new()
    }
    fn library_root(&self, _root: &Value) -> Value {
        Value::Null
    }
    fn equal(&self, a: &Value, b: &Value) -> bool {
        a == b
    }
}
