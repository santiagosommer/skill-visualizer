#![allow(clippy::result_large_err)]
use crate::filesystem::{
    atomic_write, digest, dirname, io_fail, join, realpath, temporary_name, utf8, write_exclusive,
    IoOutcome,
};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::sync::atomic::{AtomicBool, Ordering as Atomic};
use std::sync::{Arc, Mutex};
use sv_domain::{Fail, Outcome};

pub type Checkpoint = Arc<dyn Fn(&str) -> Outcome<()> + Send + Sync>;
pub type TreeInspector = Arc<dyn Fn(&str) -> Outcome<Value> + Send + Sync>;
pub type Commit<'a> = &'a mut dyn FnMut(&[Value]) -> Outcome<()>;
pub type Populate<'a> = Option<&'a mut dyn FnMut(&str) -> Outcome<()>>;

static NULL: Value = Value::Null;

pub fn changed(message: Option<&str>) -> Fail {
    Fail::coded(
        message.unwrap_or("Files changed after review. Review the operation again."),
        409,
        "STALE_REVIEW",
    )
}

pub fn blocked(file: &str) -> Fail {
    Fail::coded(
        format!(
            "Recovery paused because this path changed: {file}. Restore the reviewed location and restart the app."
        ),
        409,
        "RECOVERY_BLOCKED",
    )
}

pub fn js_cmp(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

pub fn read_names(directory: &str) -> Outcome<Vec<String>> {
    let mut names = Vec::new();
    for item in fs::read_dir(directory).fail()? {
        names.push(utf8(std::path::Path::new(&item.fail()?.file_name()))?);
    }
    Ok(names)
}

fn nanos(seconds: i64, nanoseconds: i64) -> i128 {
    i128::from(seconds) * 1_000_000_000 + i128::from(nanoseconds)
}

pub fn entry(file: &str) -> Outcome<Option<Value>> {
    let stat = match fs::symlink_metadata(file) {
        Ok(stat) => stat,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_fail(error)),
    };
    let target = if stat.is_symlink() {
        Some(utf8(&fs::read_link(file).fail()?)?)
    } else {
        None
    };
    Ok(Some(metadata_entry(&stat, target)))
}

pub(crate) fn open_file_entry(file: &fs::File) -> Outcome<Value> {
    Ok(metadata_entry(&file.metadata().fail()?, None))
}

fn metadata_entry(stat: &fs::Metadata, target: Option<String>) -> Value {
    let birth = match stat.created() {
        Ok(time) => match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(span) => span.as_nanos() as i128,
            Err(error) => -(error.duration().as_nanos() as i128),
        },
        Err(_) => nanos(stat.ctime(), stat.ctime_nsec()),
    };
    let kind = if stat.file_type().is_symlink() {
        "link"
    } else if stat.is_dir() {
        "directory"
    } else if stat.is_file() {
        "file"
    } else {
        "other"
    };
    let mut item = Map::new();
    item.insert(
        "identity".into(),
        json!(format!("{}:{}:{}", stat.dev(), stat.ino(), birth)),
    );
    item.insert("type".into(), json!(kind));
    if let Some(target) = target {
        item.insert("target".into(), Value::String(target));
    }
    item.insert("device".into(), json!(stat.dev().to_string()));
    item.insert(
        "stamp".into(),
        json!(format!(
            "{}:{}:{}",
            stat.len(),
            nanos(stat.mtime(), stat.mtime_nsec()),
            nanos(stat.ctime(), stat.ctime_nsec())
        )),
    );
    Value::Object(item)
}

pub fn value_of(item: &Option<Value>) -> &Value {
    item.as_ref().unwrap_or(&NULL)
}

pub fn same_entry(a: &Value, b: &Value) -> bool {
    if a.is_null() || b.is_null() {
        return a.is_null() && b.is_null();
    }
    a.get("type") == b.get("type")
        && a.get("identity") == b.get("identity")
        && a.get("target") == b.get("target")
}

fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn physical_directory(directory: &str, expected: Option<&Value>) -> Outcome<Value> {
    let info = entry(directory)?;
    let ok = match &info {
        Some(found) if text(found, "type") == "directory" => {
            realpath(directory)? == directory
                && expected.is_none_or(|value| value.is_null() || same_entry(found, value))
        }
        _ => false,
    };
    match (ok, info) {
        (true, Some(found)) => Ok(found),
        _ => Err(changed(Some(&format!(
            "The folder changed or is a symbolic link: {directory}"
        )))),
    }
}

fn mkdir(file: &str, mode: Option<u32>) -> Outcome<()> {
    let mut builder = fs::DirBuilder::new();
    if let Some(mode) = mode {
        builder.mode(mode);
    }
    builder.create(file).fail()
}

fn read_lossy(file: &str) -> Outcome<String> {
    Ok(String::from_utf8_lossy(&fs::read(file).fail()?).into_owned())
}

pub fn move_without_replacing(from: &str, to: &str, info: &Value) -> Outcome<()> {
    if !same_entry(value_of(&entry(from)?), info) || entry(to)?.is_some() {
        return Err(changed(None));
    }
    if text(info, "type") == "directory" {
        mkdir(to, None)?;
    } else {
        write_exclusive(to, b"", 0o600)?;
    }
    let reserved = entry(to)?;
    let attempt = (|| -> Outcome<()> {
        if !same_entry(value_of(&entry(to)?), value_of(&reserved))
            || !same_entry(value_of(&entry(from)?), info)
        {
            return Err(changed(None));
        }
        fs::rename(from, to).fail()
    })();
    if let Err(error) = attempt {
        if same_entry(value_of(&entry(to)?), value_of(&reserved)) {
            if text(info, "type") == "directory" {
                fs::remove_dir(to).fail()?;
            } else {
                fs::remove_file(to).fail()?;
            }
        }
        return Err(error);
    }
    Ok(())
}

pub fn folder_version(folder: &str) -> Outcome<String> {
    let mut pending = vec![String::new()];
    let mut listed: Vec<Value> = Vec::new();
    while let Some(directory) = pending.pop() {
        let mut names = read_names(&join(&[folder, &directory]))?;
        names.sort_by(|a, b| js_cmp(a, b));
        for name in names {
            let relative = join(&[&directory, &name]);
            let relative = if directory.is_empty() {
                name.clone()
            } else {
                relative
            };
            let item = entry(&join(&[folder, &relative]))?.ok_or_else(|| changed(None))?;
            listed.push(json!([
                relative,
                item["identity"],
                item["stamp"],
                item.get("target").cloned().unwrap_or(Value::Null)
            ]));
            if text(&item, "type") == "directory" {
                pending.push(relative);
            }
        }
    }
    Ok(digest(serde_json::to_string(&listed).unwrap_or_default()))
}

fn pretty(value: &Value) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(value).unwrap_or_default()
    )
}

fn file_of(step: &Map<String, Value>) -> String {
    ["file", "to"]
        .iter()
        .filter_map(|key| step.get(*key).and_then(Value::as_str))
        .next()
        .unwrap_or("")
        .to_string()
}

fn get<'a>(step: &'a Map<String, Value>, key: &str) -> &'a Value {
    step.get(key).unwrap_or(&NULL)
}

fn string<'a>(step: &'a Map<String, Value>, key: &str) -> &'a str {
    step.get(key).and_then(Value::as_str).unwrap_or("")
}

fn truthy(value: &Value) -> bool {
    sv_domain::personal_library::truthy(Some(value))
}

struct Journal {
    id: String,
    steps: Vec<Value>,
}

impl Journal {
    fn json(&self) -> String {
        serde_json::to_string(&json!({ "version": 1, "id": self.id, "steps": self.steps }))
            .unwrap_or_default()
    }
}

struct Lock {
    file: String,
    owned: Value,
}

impl Lock {
    fn release(self) -> Outcome<()> {
        if same_entry(value_of(&entry(&self.file)?), &self.owned) {
            fs::remove_file(&self.file).fail()?;
        }
        Ok(())
    }
}

fn running(pid: &str) -> bool {
    let trimmed = pid.trim();
    let number = if trimmed.is_empty() {
        Some(0.0)
    } else {
        trimmed.parse::<f64>().ok()
    };
    let Some(number) = number else {
        return true;
    };
    if number.fract() != 0.0 || !number.is_finite() || number <= 0.0 || number > f64::from(i32::MAX)
    {
        return true;
    }
    let result = unsafe { libc::kill(number as libc::pid_t, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

pub struct Transactions {
    journal_file: String,
    lock_file: String,
    checkpoint: Checkpoint,
    inspect_tree: TreeInspector,
    recovery: Mutex<Option<Fail>>,
    guarded: AtomicBool,
}

impl Transactions {
    pub fn new(
        data_dir: &str,
        checkpoint: Option<Checkpoint>,
        inspect_tree: TreeInspector,
    ) -> Transactions {
        Transactions {
            journal_file: join(&[data_dir, "library-operation.json"]),
            lock_file: join(&[data_dir, "library-operation.lock"]),
            checkpoint: checkpoint.unwrap_or_else(|| Arc::new(|_| Ok(()))),
            inspect_tree,
            recovery: Mutex::new(None),
            guarded: AtomicBool::new(false),
        }
    }

    fn recovery_error(&self) -> Fail {
        blocked(&self.journal_file)
    }

    fn set_recovery(&self, value: Option<Fail>) {
        *self.recovery.lock().unwrap_or_else(|e| e.into_inner()) = value;
    }

    fn lock(&self) -> Outcome<Lock> {
        let live = || {
            Fail::coded(
                "Another app process is working in this app data folder. Close it, then reopen this app.",
                409,
                "LIBRARY_BUSY",
            )
        };
        let candidate = temporary_name(&self.lock_file);
        write_exclusive(&candidate, std::process::id().to_string().as_bytes(), 0o600)?;
        let linked = (|| -> Outcome<()> {
            match fs::hard_link(&candidate, &self.lock_file) {
                Ok(()) => Ok(()),
                Err(error) => {
                    let failure = io_fail(error);
                    if !failure.is_code("EEXIST") {
                        return Err(failure);
                    }
                    let old = entry(&self.lock_file)?;
                    let old_value = value_of(&old);
                    if text(old_value, "type") != "file" || running(&read_lossy(&self.lock_file)?) {
                        return Err(live());
                    }
                    if !same_entry(value_of(&entry(&self.lock_file)?), old_value) {
                        return Err(live());
                    }
                    fs::remove_file(&self.lock_file).fail()?;
                    match fs::hard_link(&candidate, &self.lock_file) {
                        Ok(()) => Ok(()),
                        Err(error) => {
                            let failure = io_fail(error);
                            if failure.is_code("EEXIST") {
                                Err(live())
                            } else {
                                Err(failure)
                            }
                        }
                    }
                }
            }
        })();
        let removed = fs::remove_file(&candidate).fail();
        linked?;
        removed?;
        let owned = entry(&self.lock_file)?;
        Ok(Lock {
            file: self.lock_file.clone(),
            owned: owned.unwrap_or(Value::Null),
        })
    }

    fn persist(&self, journal: &Journal) -> Outcome<()> {
        atomic_write(&self.journal_file, journal.json().as_bytes(), 0o600)
    }

    fn save(&self, journal: &mut Journal, index: usize, step: &Map<String, Value>) -> Outcome<()> {
        let value = Value::Object(step.clone());
        if index < journal.steps.len() {
            journal.steps[index] = value;
        } else {
            journal.steps.push(value);
        }
        self.persist(journal)
    }

    fn touch_parents(&self, step: &Map<String, Value>) -> Outcome<()> {
        let Some(Value::Object(parents)) = step.get("parents") else {
            return Err(changed(None));
        };
        for (directory, identity) in parents {
            physical_directory(directory, Some(identity))?;
        }
        Ok(())
    }

    fn prepare(
        &self,
        step: &mut Map<String, Value>,
        journal: &mut Journal,
        index: usize,
    ) -> Outcome<()> {
        let file = file_of(step);
        let mut directories = vec![dirname(&file)];
        if let Some(from) = step.get("from").and_then(Value::as_str) {
            directories.push(dirname(from));
        }
        let mut parents = Map::new();
        for directory in &directories {
            parents.insert(directory.clone(), physical_directory(directory, None)?);
        }
        step.insert("parents".into(), Value::Object(parents.clone()));
        let parent = get(step, "parent");
        if truthy(parent) && !same_entry(get(&parents, &dirname(&file)), parent) {
            return Err(changed(None));
        }
        let current = entry(&file)?;
        let before = get(step, "before");
        if !same_entry(value_of(&current), before)
            || (text(before, "type") == "file"
                && value_of(&current).get("stamp") != before.get("stamp"))
        {
            return Err(changed(None));
        }
        if string(step, "kind") == "move" {
            let from = string(step, "from").to_string();
            let reviewed = get(step, "reviewedSource");
            if truthy(reviewed)
                && !same_entry(
                    get(&parents, &dirname(&from)),
                    reviewed.get("parent").unwrap_or(&NULL),
                )
            {
                return Err(changed(None));
            }
            let source = entry(&from)?;
            if !same_entry(value_of(&source), get(step, "source")) {
                return Err(changed(None));
            }
            if get(&parents, &dirname(&file)).get("device") != value_of(&source).get("device") {
                return Err(Fail::coded(
                    "The folders are on different volumes. Choose a destination on the same volume.",
                    409,
                    "CROSS_VOLUME",
                ));
            }
        }
        let kind = string(step, "kind").to_string();
        if ["link", "unlink", "manifest", "install"].contains(&kind.as_str()) {
            step.insert("stage".into(), json!(temporary_name(&file)));
        }
        if kind == "manifest" && current.is_some() {
            step.insert("backup".into(), json!(temporary_name(&file)));
        }
        self.save(journal, index, step)
    }

    fn place(
        &self,
        step: &mut Map<String, Value>,
        journal: &mut Journal,
        index: usize,
        populate: &mut Populate,
    ) -> Outcome<()> {
        let file = file_of(step);
        let stage = string(step, "stage").to_string();
        self.touch_parents(step)?;
        let set = |step: &mut Map<String, Value>, key: &str, value: Option<Value>| {
            step.insert(key.into(), value.unwrap_or(Value::Null));
        };
        match string(step, "kind") {
            "mkdir" => {
                mkdir(&file, Some(0o700))?;
                set(step, "placed", entry(&file)?);
            }
            "move" => {
                let from = string(step, "from").to_string();
                mkdir(&file, Some(0o700))?;
                set(step, "reservation", entry(&file)?);
                self.save(journal, index, step)?;
                let reviewed = get(step, "reviewedSource");
                if truthy(reviewed) {
                    let version = (self.inspect_tree)(&from)?;
                    if version.get("version") != reviewed.get("version") {
                        return Err(changed(None));
                    }
                }
                self.touch_parents(step)?;
                if !same_entry(value_of(&entry(&file)?), get(step, "reservation"))
                    || !same_entry(value_of(&entry(&from)?), get(step, "source"))
                {
                    return Err(changed(None));
                }
                fs::rename(&from, &file).fail()?;
            }
            "link" => {
                std::os::unix::fs::symlink(string(step, "target"), &stage).fail()?;
                set(step, "staged", entry(&stage)?);
                self.save(journal, index, step)?;
                self.touch_parents(step)?;
                write_exclusive(&file, b"", 0o600)?;
                set(step, "reservation", entry(&file)?);
                self.save(journal, index, step)?;
                self.touch_parents(step)?;
                if !same_entry(value_of(&entry(&file)?), get(step, "reservation"))
                    || !same_entry(value_of(&entry(&stage)?), get(step, "staged"))
                {
                    return Err(changed(None));
                }
                fs::rename(&stage, &file).fail()?;
            }
            "unlink" => {
                write_exclusive(&stage, b"", 0o600)?;
                set(step, "stageReservation", entry(&stage)?);
                let before = get(step, "before").clone();
                step.insert("staged".into(), before);
                self.save(journal, index, step)?;
                self.touch_parents(step)?;
                let mismatch = match step.get("previous") {
                    Some(previous) => previous.as_str() != Some(read_lossy(&file)?.as_str()),
                    None => false,
                };
                if !same_entry(value_of(&entry(&stage)?), get(step, "stageReservation"))
                    || !same_entry(value_of(&entry(&file)?), get(step, "before"))
                    || mismatch
                {
                    return Err(changed(None));
                }
                fs::rename(&file, &stage).fail()?;
            }
            "manifest" => {
                let content = pretty(get(step, "value"));
                write_exclusive(&stage, content.as_bytes(), 0o600)?;
                set(step, "staged", entry(&stage)?);
                let backup = step
                    .get("backup")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if let Some(backup) = &backup {
                    fs::hard_link(&file, backup).fail()?;
                    set(step, "backedUp", entry(backup)?);
                }
                self.save(journal, index, step)?;
                self.touch_parents(step)?;
                if backup.is_some() {
                    if !same_entry(get(step, "backedUp"), get(step, "before"))
                        || !same_entry(value_of(&entry(&file)?), get(step, "before"))
                        || get(step, "previous").as_str() != Some(read_lossy(&file)?.as_str())
                    {
                        return Err(changed(None));
                    }
                    fs::rename(&stage, &file).fail()?;
                } else {
                    fs::hard_link(&stage, &file).fail()?;
                }
            }
            "install" => {
                mkdir(&stage, Some(0o700))?;
                set(step, "staged", entry(&stage)?);
                self.save(journal, index, step)?;
                let populated = match populate.as_mut() {
                    Some(populate) => populate(&stage),
                    None => Err(Fail::new("The installation has no content.", 500)),
                };
                step.insert("outputVersion".into(), json!(folder_version(&stage)?));
                self.save(journal, index, step)?;
                populated?;
                self.touch_parents(step)?;
                mkdir(&file, Some(0o700))?;
                set(step, "reservation", entry(&file)?);
                self.save(journal, index, step)?;
                self.touch_parents(step)?;
                if !same_entry(value_of(&entry(&file)?), get(step, "reservation"))
                    || !same_entry(value_of(&entry(&stage)?), get(step, "staged"))
                {
                    return Err(changed(None));
                }
                fs::rename(&stage, &file).fail()?;
            }
            _ => {}
        }
        self.save(journal, index, step)
    }

    fn remove_stage(&self, file: Option<&str>, expected: &Value, folder: bool) -> Outcome<()> {
        let Some(file) = file.filter(|name| !name.is_empty()) else {
            return Ok(());
        };
        let Some(found) = entry(file)? else {
            return Ok(());
        };
        if !same_entry(&found, expected) {
            return Err(blocked(file));
        }
        if folder {
            fs::remove_dir_all(file).fail()
        } else {
            fs::remove_file(file).fail()
        }
    }

    fn reverse(&self, step: &Map<String, Value>) -> Outcome<()> {
        let file = file_of(step);
        let actual = entry(&file)?;
        let actual_value = value_of(&actual);
        self.touch_parents(step)
            .map_err(|_| blocked(&dirname(&file)))?;
        let stage = string(step, "stage");
        match string(step, "kind") {
            "move" => {
                let from = string(step, "from");
                if same_entry(actual_value, get(step, "source")) {
                    if entry(from)?.is_some() {
                        return Err(blocked(from));
                    }
                    move_without_replacing(&file, from, get(step, "source"))?;
                } else if actual.is_some() && same_entry(actual_value, get(step, "reservation")) {
                    fs::remove_dir(&file).fail()?;
                } else if actual.is_some()
                    || !same_entry(value_of(&entry(from)?), get(step, "source"))
                {
                    return Err(blocked(&file));
                }
            }
            "mkdir" => {
                if actual.is_some() {
                    if !same_entry(actual_value, get(step, "placed")) {
                        return Err(blocked(&file));
                    }
                    fs::remove_dir(&file).fail()?;
                }
            }
            "install" => {
                if actual.is_some() && same_entry(actual_value, get(step, "staged")) {
                    if step.get("outputVersion").and_then(Value::as_str)
                        != Some(folder_version(&file)?.as_str())
                    {
                        return Err(blocked(&file));
                    }
                    if entry(stage)?.is_some() {
                        return Err(blocked(stage));
                    }
                    move_without_replacing(&file, stage, get(step, "staged"))?;
                } else if actual.is_some() && same_entry(actual_value, get(step, "reservation")) {
                    fs::remove_dir(&file).fail()?;
                } else if actual.is_some() {
                    return Err(blocked(&file));
                }
            }
            "link" => {
                if actual.is_some()
                    && (same_entry(actual_value, get(step, "staged"))
                        || same_entry(actual_value, get(step, "reservation")))
                {
                    fs::remove_file(&file).fail()?;
                } else if actual.is_some() && truthy(get(step, "staged")) {
                    return Err(blocked(&file));
                }
            }
            "unlink" => {
                if actual.is_none() && same_entry(value_of(&entry(stage)?), get(step, "before")) {
                    move_without_replacing(stage, &file, get(step, "before"))?;
                } else if !same_entry(actual_value, get(step, "before")) {
                    return Err(blocked(&file));
                }
            }
            "manifest" => {
                if actual.is_some() && same_entry(actual_value, get(step, "staged")) {
                    if read_lossy(&file)? != pretty(get(step, "value")) {
                        return Err(blocked(&file));
                    }
                    if let Some(backup) = step.get("backup").and_then(Value::as_str) {
                        if !same_entry(value_of(&entry(backup)?), get(step, "before")) {
                            return Err(blocked(backup));
                        }
                        fs::rename(backup, &file).fail()?;
                    } else {
                        fs::remove_file(&file).fail()?;
                    }
                } else if !same_entry(actual_value, get(step, "before")) {
                    return Err(blocked(&file));
                }
            }
            _ => {}
        }
        self.cleanup(step)
    }

    fn cleanup(&self, step: &Map<String, Value>) -> Outcome<()> {
        let Some(stage) = step
            .get("stage")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return Ok(());
        };
        self.touch_parents(step)
            .map_err(|_| blocked(&dirname(stage)))?;
        let kind = string(step, "kind");
        if kind == "install" && entry(stage)?.is_some() {
            let output = get(step, "outputVersion");
            if !truthy(output) {
                return Ok(());
            }
            if output.as_str() != Some(folder_version(stage)?.as_str()) {
                return Err(blocked(stage));
            }
        }
        let present = entry(stage)?;
        let present_value = value_of(&present);
        let expected = if same_entry(present_value, get(step, "stageReservation")) {
            get(step, "stageReservation")
        } else {
            get(step, "staged")
        };
        let previous = step.get("previous");
        if kind == "unlink"
            && previous.is_some()
            && same_entry(present_value, get(step, "before"))
            && previous.and_then(Value::as_str) != Some(read_lossy(stage)?.as_str())
        {
            return Err(blocked(stage));
        }
        let backup = step
            .get("backup")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if let Some(backup) = backup {
            if same_entry(value_of(&entry(backup)?), get(step, "backedUp"))
                && previous.and_then(Value::as_str) != Some(read_lossy(backup)?.as_str())
            {
                return Err(blocked(backup));
            }
        }
        self.remove_stage(Some(stage), expected, kind == "install")?;
        self.remove_stage(backup, get(step, "backedUp"), false)
    }

    fn finish(&self, journal: &mut Journal, committed: bool) -> Outcome<()> {
        if committed {
            for step in &journal.steps {
                let step = step.as_object().ok_or_else(|| self.recovery_error())?;
                self.cleanup(step)?;
            }
        } else {
            while let Some(last) = journal.steps.last() {
                let step = last
                    .as_object()
                    .ok_or_else(|| self.recovery_error())?
                    .clone();
                self.reverse(&step)?;
                (self.checkpoint)(&format!("rollback:{}", string(&step, "kind")))?;
                journal.steps.pop();
                self.persist(journal)?;
            }
        }
        let own: Value = serde_json::from_str(&read_lossy(&self.journal_file)?)
            .map_err(|_| self.recovery_error())?;
        if own.get("id").and_then(Value::as_str) != Some(journal.id.as_str()) {
            return Err(self.recovery_error());
        }
        fs::remove_file(&self.journal_file).fail()
    }

    fn attempt(
        &self,
        journal: &mut Journal,
        operations: Vec<Value>,
        commit: Commit,
        populate: &mut Populate,
        committed: &mut bool,
    ) -> Outcome<()> {
        for (index, operation) in operations.into_iter().enumerate() {
            let Value::Object(mut step) = operation else {
                return Err(Fail::new("The operation is invalid.", 500));
            };
            self.prepare(&mut step, journal, index)?;
            self.place(&mut step, journal, index, populate)?;
            (self.checkpoint)(string(&step, "kind"))?;
        }
        commit(&journal.steps)?;
        *committed = true;
        (self.checkpoint)("commit")?;
        self.finish(journal, true)
    }

    fn transact(
        &self,
        id: &str,
        operations: Vec<Value>,
        commit: Commit,
        mut populate: Populate,
    ) -> Outcome<()> {
        let mut journal = Journal {
            id: id.to_string(),
            steps: Vec::new(),
        };
        if let Err(error) = write_exclusive(&self.journal_file, journal.json().as_bytes(), 0o600) {
            if error.is_code("EEXIST") {
                return Err(self.recovery_error());
            }
            return Err(error);
        }
        let mut committed = false;
        let result = self.attempt(
            &mut journal,
            operations,
            commit,
            &mut populate,
            &mut committed,
        );
        let Err(error) = result else {
            return Ok(());
        };
        match self.finish(&mut journal, committed) {
            Ok(()) => Err(error),
            Err(failure) => {
                let next = if failure.is_code("RECOVERY_BLOCKED") {
                    failure
                } else {
                    self.recovery_error()
                };
                self.set_recovery(Some(next.clone()));
                Err(next)
            }
        }
    }

    pub fn run(
        &self,
        id: &str,
        operations: Vec<Value>,
        commit: Commit,
        populate: Populate,
    ) -> Outcome<()> {
        if self.guarded.load(Atomic::SeqCst) {
            return self.transact(id, operations, commit, populate);
        }
        let mut operations = Some(operations);
        let mut commit = Some(commit);
        let mut populate = Some(populate);
        self.guard(&mut || {
            self.transact(
                id,
                operations.take().unwrap_or_default(),
                commit
                    .take()
                    .ok_or_else(|| Fail::new("The operation was reused.", 500))?,
                populate.take().flatten(),
            )?;
            Ok(Value::Null)
        })?;
        Ok(())
    }

    pub fn guard(&self, operation: &mut dyn FnMut() -> Outcome<Value>) -> Outcome<Value> {
        self.assert_ready()?;
        let lock = self.lock()?;
        self.guarded.store(true, Atomic::SeqCst);
        let result = operation();
        self.guarded.store(false, Atomic::SeqCst);
        lock.release()?;
        result
    }

    pub fn recover(
        &self,
        last_operation: &mut dyn FnMut() -> Outcome<Option<String>>,
    ) -> Outcome<()> {
        let mut held: Option<Lock> = None;
        let result = (|| -> Outcome<bool> {
            if entry(&self.journal_file)?.is_none() {
                return Ok(false);
            }
            held = Some(self.lock()?);
            let Some(current) = entry(&self.journal_file)? else {
                return Ok(false);
            };
            if text(&current, "type") != "file" {
                return Err(self.recovery_error());
            }
            let parsed: Value = serde_json::from_str(&read_lossy(&self.journal_file)?)
                .map_err(|_| self.recovery_error())?;
            let version = parsed.get("version").and_then(Value::as_f64);
            let (Some(id), Some(Value::Array(steps))) = (
                parsed.get("id").and_then(Value::as_str),
                parsed.get("steps"),
            ) else {
                return Err(self.recovery_error());
            };
            if version != Some(1.0) {
                return Err(self.recovery_error());
            }
            let mut journal = Journal {
                id: id.to_string(),
                steps: steps.clone(),
            };
            let last = last_operation()?;
            self.finish(&mut journal, last.as_deref() == Some(id))?;
            Ok(true)
        })();
        match result {
            Ok(true) => self.set_recovery(None),
            Ok(false) => {}
            Err(error) => {
                let next = if error.is_code("RECOVERY_BLOCKED") || error.is_code("LIBRARY_BUSY") {
                    error
                } else {
                    self.recovery_error()
                };
                self.set_recovery(Some(next));
            }
        }
        match held {
            Some(lock) => lock.release(),
            None => Ok(()),
        }
    }

    pub fn assert_ready(&self) -> Outcome<()> {
        match self
            .recovery
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub fn recovery(&self) -> Option<String> {
        self.recovery
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|error| error.message.clone())
    }
}
