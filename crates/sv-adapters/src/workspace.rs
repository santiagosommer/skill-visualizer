#![allow(clippy::result_large_err)]

use crate::discovery::{locale_compare, read_directory, system_fail};
use crate::filesystem::{
    atomic_write, basename, digest, dirname, exists, identifier, ignored, inside, join, read_text,
    relative, resolve, utf8, write_exclusive, IoOutcome,
};
use crate::plugin_location::plugin_location;
use crate::source_roots::SourceRoot;
use crate::transactions::{
    entry, folder_version, move_without_replacing, open_file_entry, physical_directory, read_names,
    same_entry, value_of,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{symlink, MetadataExt, OpenOptionsExt, PermissionsExt};
use sv_app::ports::{InstallRequest, Record, Rewrite, Workspace};
use sv_domain::skills::validate_text;
use sv_domain::{Fail, Outcome};

const COPY_BYTES: u64 = 40 * 1024 * 1024;
const COPY_ENTRIES: usize = 1500;

pub struct FileWorkspace {
    home_dir: String,
    data_dir: String,
    roots: Vec<SourceRoot>,
}

pub fn create_workspace(home_dir: &str, data_dir: &str, roots: Vec<SourceRoot>) -> FileWorkspace {
    FileWorkspace {
        home_dir: home_dir.into(),
        data_dir: data_dir.into(),
        roots,
    }
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn real_path(file: &str) -> Outcome<String> {
    let path = fs::canonicalize(file).map_err(|error| system_fail(error, "realpath", file))?;
    utf8(&path)
}

fn stat_of(file: &str) -> Outcome<fs::Metadata> {
    fs::metadata(file).map_err(|error| system_fail(error, "stat", file))
}

fn lstat_of(file: &str) -> Outcome<fs::Metadata> {
    fs::symlink_metadata(file).map_err(|error| system_fail(error, "lstat", file))
}

fn make_directories(path: &str) -> Outcome<()> {
    fs::create_dir_all(path).map_err(|error| system_fail(error, "mkdir", path))
}

fn invalid_relative(relative: &str) -> bool {
    relative.is_empty()
        || relative.contains('\0')
        || relative.starts_with('/')
        || relative.split(['/', '\\']).any(|part| part == "..")
}

fn unlink(path: &str) -> Outcome<()> {
    fs::remove_file(path).map_err(|error| system_fail(error, "unlink", path))
}

fn changed(path: &str) -> Fail {
    Fail::new(
        format!("The operation stopped because this location changed: {path}"),
        409,
    )
}

fn required_entry(path: &str) -> Outcome<Value> {
    entry(path)?.ok_or_else(|| changed(path))
}

fn verify_entry(path: &str, expected: &Value) -> Outcome<()> {
    if same_entry(value_of(&entry(path)?), expected) {
        Ok(())
    } else {
        Err(changed(path))
    }
}

struct ParentPlan {
    logical: String,
    existing: String,
    identity: Value,
    missing: Vec<String>,
}

impl ParentPlan {
    fn inspect(path: &str) -> Outcome<Self> {
        let logical = dirname(path);
        let mut existing = logical.clone();
        let mut names = Vec::new();
        while !exists(&existing)? {
            names.push(basename(&existing));
            existing = dirname(&existing);
        }
        let existing = real_path(&existing)?;
        let identity = physical_directory(&existing, None)?;
        let mut missing: Vec<String> = Vec::new();
        for name in names.into_iter().rev() {
            missing.push(join(&[missing.last().unwrap_or(&existing), &name]));
        }
        Ok(Self {
            logical,
            existing,
            identity,
            missing,
        })
    }

    fn projected(&self) -> &str {
        self.missing.last().unwrap_or(&self.existing)
    }

    fn create(&self) -> Outcome<(String, String, Value)> {
        physical_directory(&self.existing, Some(&self.identity))?;
        for dir in &self.missing {
            physical_directory(&dirname(dir), None)?;
            match fs::create_dir(dir) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                result => result.fail()?,
            }
            physical_directory(dir, None)?;
        }
        if real_path(&self.logical)? != self.projected() {
            return Err(changed(&self.logical));
        }
        let info = physical_directory(
            self.projected(),
            self.missing.is_empty().then_some(&self.identity),
        )?;
        Ok((self.logical.clone(), self.projected().to_owned(), info))
    }
}

struct Parents(Vec<(String, String, Value)>);

impl Parents {
    fn capture<'a>(paths: impl Iterator<Item = &'a str>) -> Outcome<Self> {
        let mut parents = Vec::new();
        for path in paths {
            let logical = dirname(path);
            let real = real_path(&logical)?;
            let info = physical_directory(&real, None)?;
            parents.push((logical, real, info));
        }
        Ok(Self(parents))
    }

    fn verify(&self) -> Outcome<()> {
        for (logical, real, info) in &self.0 {
            if real_path(logical)? != *real {
                return Err(changed(logical));
            }
            physical_directory(real, Some(info))?;
        }
        Ok(())
    }
}

struct MovedTree {
    info: Value,
    version: String,
}

impl MovedTree {
    fn inspect(path: &str) -> Outcome<Self> {
        let info = required_entry(path)?;
        if info["type"] != "directory" {
            return Err(changed(path));
        }
        Ok(Self {
            info,
            version: folder_version(path)?,
        })
    }

    fn verify(&self, path: &str) -> Outcome<()> {
        if required_entry(path)? != self.info || folder_version(path)? != self.version {
            return Err(changed(path));
        }
        Ok(())
    }

    fn relocate(&mut self, from: &str, to: &str) -> Outcome<()> {
        self.verify(from)?;
        move_without_replacing(from, to, &self.info)?;
        let moved = required_entry(to)?;
        if !same_entry(&moved, &self.info) {
            return Err(changed(to));
        }
        self.info = moved;
        Ok(())
    }
}

#[derive(Default)]
struct Created(Vec<(String, Value)>);

impl Created {
    fn remember(&mut self, path: &str, handle: Option<&fs::File>) -> Outcome<()> {
        let fact = match handle {
            Some(file) => open_file_entry(file)?,
            None => required_entry(path)?,
        };
        self.0.push((path.into(), fact));
        Ok(())
    }

    fn verify(path: &str, expected: &Value) -> Outcome<()> {
        let found = required_entry(path)?;
        if !same_entry(&found, expected) || (found["type"] != "directory" && found != *expected) {
            return Err(changed(path));
        }
        Ok(())
    }

    fn rollback(&self) -> Outcome<()> {
        let mut counts = HashMap::new();
        for (path, _) in &self.0 {
            *counts.entry(dirname(path)).or_insert(0) += 1;
        }
        for (path, info) in &self.0 {
            Self::verify(path, info)?;
            if info["type"] == "directory"
                && read_names(path)?.len() != *counts.get(path).unwrap_or(&0)
            {
                return Err(changed(path));
            }
        }
        for (path, info) in self.0.iter().rev() {
            Self::verify(path, info)?;
            if info["type"] == "directory" {
                fs::remove_dir(path).fail()?;
            } else {
                unlink(path)?;
            }
        }
        Ok(())
    }
}

fn make_link(target: &str, path: &str) -> Outcome<()> {
    symlink(target, path).map_err(|error| system_fail(error, "symlink", path))
}

fn copy_file_exclusive(
    source: &str,
    destination: &str,
    mode: u32,
    created: &mut dyn FnMut(&str, Option<&fs::File>) -> Outcome<()>,
) -> Outcome<()> {
    let mut input =
        fs::File::open(source).map_err(|error| system_fail(error, "copyfile", source))?;
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(destination)
        .map_err(|error| system_fail(error, "copyfile", destination))?;
    let result = (|| {
        io::copy(&mut input, &mut output).fail()?;
        output.flush().fail()?;
        output
            .set_permissions(fs::Permissions::from_mode(mode))
            .map_err(|error| system_fail(error, "chmod", destination))
    })();
    created(destination, Some(&output))?;
    result
}

impl FileWorkspace {
    fn plugin_root(&self, item: &Value) -> Outcome<Value> {
        let plugin = plugin_location(text(item, "path"), &self.roots);
        let allowed = matches!(text(item, "scope"), "plugin" | "system");
        let Some(plugin) = plugin.filter(|_| allowed) else {
            return Err(Fail::new(
                "This file does not belong to a known plugin.",
                403,
            ));
        };
        let root = real_path(text(&plugin, "path"))?;
        if root != text(&plugin, "path") {
            return Err(Fail::new(
                "The plugin folder target changed. Refresh the library.",
                409,
            ));
        }
        Ok(plugin)
    }

    fn skill_location(&self, name: &str, target: &str) -> (String, Option<String>) {
        let root = join(&[
            &self.home_dir,
            match target {
                "shared" => ".agents/skills",
                "codex" => ".codex/skills",
                _ => ".claude/skills",
            },
        ]);
        let alias = (target == "shared").then(|| join(&[&self.home_dir, ".claude/skills", name]));
        (join(&[&root, name]), alias)
    }

    fn prepare_location(
        &self,
        name: &str,
        target: &str,
    ) -> Outcome<(String, Option<String>, Parents)> {
        let (directory, alias) = self.skill_location(name, target);
        let paths: Vec<&String> = std::iter::once(&directory).chain(alias.as_ref()).collect();
        for value in &paths {
            if exists(value)? {
                return Err(Fail::new(
                    "A skill or link with that name already exists at the destination.",
                    409,
                ));
            }
        }
        let mut plans = Vec::new();
        for value in paths {
            let plan = ParentPlan::inspect(value)?;
            if !inside(&self.home_dir, plan.projected()) || !inside(&self.home_dir, &plan.existing)
            {
                return Err(Fail::new(
                    "The destination points outside your home folder.",
                    403,
                ));
            }
            plans.push(plan);
        }
        let parents = Parents(
            plans
                .iter()
                .map(ParentPlan::create)
                .collect::<Outcome<_>>()?,
        );
        Ok((directory, alias, parents))
    }

    fn install_into(
        &self,
        directory: &str,
        alias: &Option<String>,
        request: &InstallRequest,
        record: Record,
        created: &mut Created,
    ) -> Outcome<Value> {
        let main = join(&[directory, "SKILL.md"]);
        let content = match (&request.source, &request.rewrite) {
            (Some(source), Some(rewrite)) => {
                copy_resources(source, directory, &mut |path, handle| {
                    created.remember(path, handle)
                })?;
                rewritten_copy(&main, rewrite)?
            }
            (Some(_), None) => return Err(Fail::bad("Invalid destination.")),
            _ => request.content.clone().unwrap_or_default(),
        };
        let mut options = fs::OpenOptions::new();
        options.write(true).mode(0o600);
        let copied_main = created.0.iter_mut().find(|(path, _)| path == &main);
        if let Some((_, info)) = &copied_main {
            Created::verify(&main, info)?;
            options.custom_flags(libc::O_NOFOLLOW);
        } else {
            options.create_new(true);
        }
        let mut handle = options
            .open(&main)
            .map_err(|error| system_fail(error, "open", &main))?;
        if let Some((_, info)) = &copied_main {
            if open_file_entry(&handle)? != *info {
                return Err(changed(&main));
            }
            handle.set_len(0).fail()?;
        }
        let written = handle.write_all(content.as_bytes()).fail();
        if let Some((_, info)) = copied_main {
            *info = open_file_entry(&handle)?;
        } else {
            created.remember(&main, Some(&handle))?;
        }
        written?;
        if let Some(alias) = alias {
            make_link(directory, alias)?;
            created.remember(alias, None)?;
        }
        let installed = json!({"id": identifier(real_path(&main)?)});
        record(installed.clone())?;
        Ok(installed)
    }
}

impl Workspace for FileWorkspace {
    fn resolve_file(&self, item: &Value, relative_path: &str) -> Outcome<Value> {
        if invalid_relative(relative_path) {
            return Err(Fail::new("Invalid file path.", 400));
        }
        let instruction = text(item, "kind") == "instruction";
        let item_path = text(item, "path");
        if instruction
            && relative_path != basename(item_path)
            && !item
                .get("locations")
                .and_then(Value::as_array)
                .is_some_and(|locations| {
                    locations
                        .iter()
                        .any(|location| basename(location.as_str().unwrap_or("")) == relative_path)
                })
        {
            return Err(Fail::new(
                "The file does not belong to these instructions.",
                403,
            ));
        }
        let base = dirname(item_path);
        let candidate = if instruction {
            item_path.to_string()
        } else {
            resolve(&base, relative_path)
        };
        if !inside(&base, &candidate) {
            return Err(Fail::new("The file is outside the skill folder.", 403));
        }
        let real = real_path(&candidate).map_err(|error| {
            if error.is_code("ENOENT") {
                Fail::new("File not found.", 404)
            } else {
                error
            }
        })?;
        if !inside(&base, &real) {
            return Err(Fail::new("Links to external files cannot be edited.", 403));
        }
        if instruction && real != item_path {
            return Err(Fail::new(
                "The file target changed. Refresh the library.",
                409,
            ));
        }
        Ok(Value::String(real))
    }

    fn plugin_files(&self, item: &Value) -> Outcome<Value> {
        let plugin = self.plugin_root(item)?;
        let root = text(&plugin, "path").to_string();
        let mut files: Vec<(String, u64)> = Vec::new();
        let mut pending = vec![root.clone()];
        let mut seen: HashSet<String> = HashSet::from([root.clone()]);
        while let Some(folder) = pending.pop() {
            for (name, _) in read_directory(&folder)? {
                if ignored(&name) {
                    continue;
                }
                let file = join(&[&folder, &name]);
                let Ok(real) = real_path(&file) else {
                    continue;
                };
                if !inside(&root, &real) || seen.contains(&real) {
                    continue;
                }
                seen.insert(real.clone());
                let stat = stat_of(&real)?;
                if stat.is_dir() {
                    pending.push(real);
                } else if stat.is_file() {
                    files.push((relative(&root, &file), stat.len()));
                }
            }
        }
        files.sort_by(|left, right| locale_compare(&left.0, &right.0));
        let files: Vec<Value> = files
            .into_iter()
            .map(|(path, size)| json!({"path": path, "size": size}))
            .collect();
        Ok(json!({"plugin": plugin, "files": files}))
    }

    fn read_plugin_file(&self, item: &Value, relative_path: &str) -> Outcome<Value> {
        let plugin = self.plugin_root(item)?;
        if invalid_relative(relative_path) {
            return Err(Fail::bad("Invalid file path."));
        }
        let root = text(&plugin, "path");
        let target = resolve(root, relative_path);
        if !inside(root, &target) {
            return Err(Fail::new("The file is outside the plugin folder.", 403));
        }
        let real = real_path(&target)?;
        if !inside(root, &real) {
            return Err(Fail::new("Links outside the plugin cannot be opened.", 403));
        }
        Ok(json!({"content": read_text(&real)?, "path": real}))
    }

    fn file_list(&self, item: &Value) -> Outcome<Value> {
        let item_path = text(item, "path");
        if text(item, "kind") == "instruction" {
            return Ok(json!([{
                "path": basename(item_path),
                "size": stat_of(item_path)?.len()
            }]));
        }
        let base = dirname(item_path);
        let mut output: Vec<(String, u64)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        self.visit(&base, &base, 0, &mut output, &mut seen)?;
        output.sort_by(|left, right| {
            if left.0 == "SKILL.md" {
                std::cmp::Ordering::Less
            } else if right.0 == "SKILL.md" {
                std::cmp::Ordering::Greater
            } else {
                locale_compare(&left.0, &right.0)
            }
        });
        Ok(Value::Array(
            output
                .into_iter()
                .map(|(path, size)| json!({"path": path, "size": size}))
                .collect(),
        ))
    }

    fn read_file(&self, item: &Value, file: &str) -> Outcome<Value> {
        let target = self.resolve_file(item, file)?;
        let target = target.as_str().unwrap_or_default().to_string();
        let content = read_text(&target)?;
        Ok(json!({"content": content, "version": digest(&content), "path": target}))
    }

    fn replace_file(
        &self,
        item: &Value,
        file: &str,
        current: &Value,
        content: &str,
    ) -> Outcome<Value> {
        let path = text(current, "path");
        let resolved = self.resolve_file(item, file)?;
        let conflict = || Fail::coded("The file changed while saving. Reload it.", 409, "CONFLICT");
        if resolved.as_str() != Some(path) {
            return Err(conflict());
        }
        if Some(digest(read_text(path)?).as_str()) != current.get("version").and_then(Value::as_str)
        {
            return Err(conflict());
        }
        let mode = stat_of(path)?.mode() & 0o777;
        atomic_write(path, content.as_bytes(), mode)?;
        Ok(json!({"content": content, "version": digest(content), "path": path}))
    }

    fn install_skill(&self, request: InstallRequest, record: Record) -> Outcome<Value> {
        let (directory, alias, parents) = self.prepare_location(&request.name, &request.target)?;
        parents.verify()?;
        fs::create_dir(&directory).map_err(|error| system_fail(error, "mkdir", &directory))?;
        let mut created = Created::default();
        created.remember(&directory, None)?;
        match self.install_into(&directory, &alias, &request, record, &mut created) {
            Ok(installed) => Ok(installed),
            Err(error) => {
                parents.verify()?;
                created.rollback()?;
                Err(error)
            }
        }
    }

    fn copy_resources(&self, item: &Value, directory: &str) -> Outcome<()> {
        copy_resources(item, directory, &mut |_, _| Ok(()))
    }

    fn retire_skill(
        &self,
        item: &Value,
        items: &[Value],
        archive: &Value,
        record: Record,
    ) -> Outcome<Value> {
        let item_path = text(item, "path");
        let original = dirname(item_path);
        if self
            .roots
            .iter()
            .any(|root| root.path == original || inside(&original, &root.path))
        {
            return Err(Fail::new(
                "A folder containing an entire library cannot be retired.",
                403,
            ));
        }
        if items.iter().any(|other| {
            other.get("id") != item.get("id") && inside(&original, text(other, "path"))
        }) {
            return Err(Fail::new(
                "This folder contains other skills. Retire them separately first.",
                409,
            ));
        }
        let mut aliases: Vec<Value> = Vec::new();
        let mut alias_facts = Vec::new();
        let locations: Vec<&str> = item
            .get("locations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        for location in &locations {
            if *location == item_path {
                continue;
            }
            let folder = dirname(location);
            let (path, kind) = if lstat_of(&folder)?.file_type().is_symlink() {
                (folder, "dir")
            } else if lstat_of(location)?.file_type().is_symlink() {
                (location.to_string(), "file")
            } else {
                return Err(Fail::new(
                    "Could not determine how to restore a shared location.",
                    409,
                ));
            };
            let info = required_entry(&path)?;
            if info["type"] != "link" || real_path(location)? != real_path(item_path)? {
                return Err(changed(location));
            }
            let target = info["target"].clone();
            alias_facts.push(info);
            aliases.push(json!({
                "path": path,
                "target": target,
                "parentReal": real_path(&dirname(&path))?,
                "type": kind
            }));
        }
        let archive_id = text(archive, "archiveId").to_string();
        let directory = join(&[&self.data_dir, "retired", &archive_id]);
        let plan = ParentPlan::inspect(&directory)?;
        if !inside(&self.data_dir, plan.projected()) {
            return Err(changed(&directory));
        }
        let archive_parent = plan.create()?;
        let mut parents = Parents::capture(
            std::iter::once(original.as_str()).chain(aliases.iter().map(|a| text(a, "path"))),
        )?;
        parents.0.push(archive_parent);
        let mut tree = MovedTree::inspect(&original)?;
        let record_value = json!({
            "id": archive_id,
            "skillId": item.get("id"),
            "name": item.get("name"),
            "originalPath": original,
            "originalParent": real_path(&dirname(&original))?,
            "retiredAt": archive.get("retiredAt"),
            "locations": item.get("locations"),
            "directory": directory,
            "aliases": aliases
        });
        parents.verify()?;
        tree.relocate(&original, &directory).map_err(|error| {
            if error.is_code("EXDEV") {
                Fail::new(
                    "The file is on another volume. The skill was not retired.",
                    409,
                )
            } else {
                error
            }
        })?;
        let mut removed = 0;
        let outcome = (|| -> Outcome<()> {
            for (alias, fact) in aliases.iter().zip(&alias_facts) {
                parents.verify()?;
                verify_entry(text(alias, "path"), fact)?;
                unlink(text(alias, "path"))?;
                removed += 1;
            }
            record(record_value.clone())
        })();
        if let Err(error) = outcome {
            parents.verify()?;
            for (idx, (alias, fact)) in aliases.iter().zip(&alias_facts).enumerate() {
                verify_entry(
                    text(alias, "path"),
                    if idx < removed { &Value::Null } else { fact },
                )?;
            }
            tree.relocate(&directory, &original)?;
            for alias in &aliases[..removed] {
                make_link(text(alias, "target"), text(alias, "path"))?;
            }
            return Err(error);
        }
        Ok(json!({"id": archive_id}))
    }

    fn restore_skill(
        &self,
        archive: &Value,
        remove: &mut dyn FnMut() -> Outcome<()>,
    ) -> Outcome<Value> {
        let aliases: Vec<Value> = match archive.get("aliases").and_then(Value::as_array) {
            Some(list) => list.clone(),
            None => {
                return Err(Fail::new(
                    "Could not complete the operation. Check permissions and try again.",
                    500,
                ))
            }
        };
        let original = text(archive, "originalPath");
        for destination in
            std::iter::once(original).chain(aliases.iter().map(|alias| text(alias, "path")))
        {
            if exists(destination)? {
                return Err(Fail::new(
                    "An original location is occupied. The skill was not restored.",
                    409,
                ));
            }
        }
        let mut plans = Vec::new();
        for (path, expected) in std::iter::once((original, text(archive, "originalParent"))).chain(
            aliases
                .iter()
                .map(|a| (text(a, "path"), text(a, "parentReal"))),
        ) {
            let plan = ParentPlan::inspect(path)?;
            if plan.projected() != expected {
                return Err(changed(path));
            }
            plans.push(plan);
        }
        let directory = text(archive, "directory");
        let mut tree = MovedTree::inspect(directory)?;
        let mut parents = Parents::capture(std::iter::once(directory))?;
        for plan in plans {
            parents.0.push(plan.create()?);
        }
        parents.verify()?;
        tree.relocate(directory, original)?;
        let mut created = Created::default();
        let outcome = (|| -> Outcome<()> {
            for alias in &aliases {
                let path = text(alias, "path");
                parents.verify()?;
                make_link(text(alias, "target"), path)?;
                created.remember(path, None)?;
            }
            remove()
        })();
        if let Err(error) = outcome {
            parents.verify()?;
            tree.verify(original)?;
            verify_entry(directory, &Value::Null)?;
            created.rollback()?;
            tree.relocate(original, directory)?;
            return Err(error);
        }
        Ok(json!({"id": archive.get("skillId")}))
    }

    fn resolve_project(&self, input: &Value) -> Outcome<Value> {
        let Some(input) = input
            .as_str()
            .filter(|value| !sv_domain::skills::js_trim(value).is_empty())
        else {
            return Err(Fail::bad("Enter the project folder."));
        };
        let expanded = if input == "~" {
            self.home_dir.clone()
        } else if let Some(rest) = input.strip_prefix("~/") {
            join(&[&self.home_dir, rest])
        } else {
            input.to_string()
        };
        if !expanded.starts_with('/') {
            return Err(Fail::bad("Use an absolute path for the project."));
        }
        let real = real_path(&expanded)
            .map_err(|_| Fail::new("The project folder does not exist.", 404))?;
        if !stat_of(&real)?.is_dir() {
            return Err(Fail::bad("The project must be a folder."));
        }
        if real == self.home_dir || real == "/" || inside(&self.data_dir, &real) {
            return Err(Fail::bad(
                "Select a specific project rather than the home or data folder.",
            ));
        }
        Ok(json!({"id": identifier(&real), "name": basename(&real), "path": real}))
    }

    fn create_instruction(&self, request: &Value) -> Outcome<Value> {
        let scope = text(request, "scope");
        let client = text(request, "client");
        let file_name = if client == "codex" {
            "AGENTS.md"
        } else {
            "CLAUDE.md"
        };
        let destination = if scope == "global" {
            join(&[
                &self.home_dir,
                if client == "codex" {
                    ".codex"
                } else {
                    ".claude"
                },
                file_name,
            ])
        } else {
            let Some(project) = request.get("project").filter(|value| !value.is_null()) else {
                return Err(Fail::new("Select a project.", 404));
            };
            let directory = match request.get("directory") {
                None => "",
                Some(Value::String(value)) => value.as_str(),
                Some(_) => return Err(Fail::bad("The subfolder must be inside the project.")),
            };
            if directory.starts_with('/')
                || directory.split(['/', '\\']).any(|part| part == "..")
                || directory.contains('\0')
            {
                return Err(Fail::bad("The subfolder must be inside the project."));
            }
            let base = text(project, "path");
            let folder = resolve(base, directory);
            if !inside(base, &folder) {
                return Err(Fail::new("The subfolder is outside the project.", 403));
            }
            let real_folder = real_path(&folder)
                .map_err(|_| Fail::new("The subfolder does not exist yet.", 404))?;
            if !inside(base, &real_folder) {
                return Err(Fail::new("The subfolder links outside the project.", 403));
            }
            join(&[&real_folder, file_name])
        };
        make_directories(&dirname(&destination))?;
        if scope == "global" && !inside(&self.home_dir, &real_path(&dirname(&destination))?) {
            return Err(Fail::new(
                "The global destination is outside your home folder.",
                403,
            ));
        }
        if exists(&destination)? {
            return Err(Fail::new(
                "An instruction file already exists at that location.",
                409,
            ));
        }
        write_exclusive(&destination, text(request, "content").as_bytes(), 0o600)?;
        Ok(json!({"id": identifier(real_path(&destination)?)}))
    }
}

impl FileWorkspace {
    fn visit(
        &self,
        base: &str,
        folder: &str,
        depth: usize,
        output: &mut Vec<(String, u64)>,
        seen: &mut HashSet<String>,
    ) -> Outcome<()> {
        if depth > 12 || output.len() > 1500 {
            return Ok(());
        }
        for (name, _) in read_directory(folder)? {
            if ignored(&name) || name.starts_with(".skill-visualizer-") {
                continue;
            }
            let file = join(&[folder, &name]);
            let Ok(real) = real_path(&file) else {
                continue;
            };
            if !inside(base, &real) || seen.contains(&real) {
                continue;
            }
            seen.insert(real.clone());
            let stat = stat_of(&real)?;
            if stat.is_dir() {
                self.visit(base, &file, depth + 1, output, seen)?;
            } else if stat.is_file() {
                output.push((relative(base, &file), stat.len()));
            }
        }
        Ok(())
    }
}

pub(crate) fn rewritten_copy(main: &str, rewrite: &Rewrite) -> Outcome<String> {
    let content = rewrite(&read_text(main)?);
    validate_text(&content)?;
    Ok(content)
}

fn copy_resources(
    item: &Value,
    directory: &str,
    created: &mut dyn FnMut(&str, Option<&fs::File>) -> Outcome<()>,
) -> Outcome<()> {
    let base = dirname(text(item, "path"));
    let mut count = 0usize;
    let mut bytes = 0u64;
    for (name, _) in read_directory(&base)? {
        if !ignored(&name) {
            copy_entry(
                &base,
                &join(&[&base, &name]),
                &join(&[directory, &name]),
                &mut Vec::new(),
                &mut count,
                &mut bytes,
                created,
            )?;
        }
    }
    Ok(())
}

fn copy_entry(
    base: &str,
    source: &str,
    destination: &str,
    chain: &mut Vec<String>,
    count: &mut usize,
    bytes: &mut u64,
    created: &mut dyn FnMut(&str, Option<&fs::File>) -> Outcome<()>,
) -> Outcome<()> {
    let real = real_path(source)?;
    if !inside(base, &real) {
        return Err(Fail::new(
            "The skill links to external resources. It was not copied.",
            403,
        ));
    }
    if chain.contains(&real) {
        return Err(Fail::bad("The skill contains a link cycle."));
    }
    let stat = stat_of(&real)?;
    *count += 1;
    if *count > COPY_ENTRIES {
        return Err(copy_limit());
    }
    if stat.is_file() {
        *bytes += stat.len();
        if *bytes > COPY_BYTES {
            return Err(copy_limit());
        }
    }
    if stat.is_dir() {
        fs::create_dir(destination).fail()?;
        created(destination, None)?;
        chain.push(real.clone());
        for (name, _) in read_directory(&real)? {
            if !ignored(&name) {
                copy_entry(
                    base,
                    &join(&[&real, &name]),
                    &join(&[destination, &name]),
                    chain,
                    count,
                    bytes,
                    created,
                )?;
            }
        }
        chain.pop();
        Ok(())
    } else if stat.is_file() {
        copy_file_exclusive(&real, destination, stat.mode() & 0o777, created)
    } else {
        Err(Fail::bad(
            "The skill contains a resource that cannot be copied.",
        ))
    }
}

fn copy_limit() -> Fail {
    Fail::new(
        "The skill exceeds the copy limit of 40 MB or 1500 files.",
        413,
    )
}
