#![allow(clippy::result_large_err)]

use crate::discovery::create_discovery;
use crate::filesystem::{now_iso, random_uuid, realpath, resolve, utf8, IoOutcome};
use crate::local_data::create_local_data;
use crate::personal_library::PersonalLibrary;
use crate::source_roots::source_roots;
use crate::transactions::Checkpoint;
use crate::workspace::create_workspace;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::sync::Arc;
use sv_app::library::{Library, LibraryPorts};
use sv_domain::Outcome;

pub struct StoreOptions {
    pub home_dir: String,
    pub data_dir: String,
    pub transaction_checkpoint: Option<Checkpoint>,
}

fn absolute(path: &str) -> Outcome<String> {
    let current = utf8(&std::env::current_dir().fail()?)?;
    Ok(resolve(&current, path))
}

pub fn create_store(options: StoreOptions) -> Outcome<Arc<Library>> {
    let home_dir = realpath(&absolute(&options.home_dir)?)?;
    let data_target = absolute(&options.data_dir)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&data_target)
        .fail()?;
    let data_dir = realpath(&data_target)?;
    let roots = source_roots(&home_dir);
    let workspace = Arc::new(create_workspace(&home_dir, &data_dir, roots.clone()));
    let personal = PersonalLibrary::new(
        &home_dir,
        &data_dir,
        workspace.clone(),
        options.transaction_checkpoint,
    );
    Library::new(LibraryPorts {
        discovery: Arc::new(create_discovery(
            &home_dir,
            &data_dir,
            roots,
            Some(personal.clone()),
        )),
        workspace,
        local_data: Arc::new(create_local_data(&data_dir)),
        personal_library: Some(personal),
        new_id: Arc::new(random_uuid),
        now: Arc::new(now_iso),
    })
}
