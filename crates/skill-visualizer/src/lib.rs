#![allow(clippy::result_large_err)]
mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}
pub mod demo;
pub mod http;

use std::net::TcpListener;
use std::sync::Arc;
use sv_adapters::filesystem;
use sv_adapters::store::{create_store, StoreOptions};
use sv_app::api::LibraryApi;
use sv_domain::{Fail, Outcome};

pub use http::ServerHandle;

#[derive(Default)]
pub struct AppOptions {
    pub home_dir: Option<String>,
    pub data_dir: Option<String>,
    pub store: Option<Arc<dyn LibraryApi>>,
    pub demo: bool,
}

pub struct App {
    library: Arc<dyn LibraryApi>,
    demo: bool,
}

pub fn checkout_dir() -> String {
    filesystem::normalize(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

pub fn default_home() -> Outcome<String> {
    std::env::var("SKILL_VISUALIZER_HOME")
        .or_else(|_| std::env::var("HOME"))
        .map_err(|_| Fail::bad("The home folder is not set. Set SKILL_VISUALIZER_HOME."))
}

pub fn create_app(options: AppOptions) -> Outcome<App> {
    let library = match options.store {
        Some(store) => store,
        None => {
            let home_dir = match options.home_dir {
                Some(home) => home,
                None => default_home()?,
            };
            let data_dir = options
                .data_dir
                .or_else(|| std::env::var("SKILL_VISUALIZER_DATA").ok())
                .unwrap_or_else(|| filesystem::join(&[&checkout_dir(), ".data"]));
            let store: Arc<dyn LibraryApi> = create_store(StoreOptions {
                home_dir,
                data_dir,
                transaction_checkpoint: None,
            })?;
            store
        }
    };
    Ok(App {
        library,
        demo: options.demo,
    })
}

impl App {
    pub fn serve(self, listener: TcpListener) -> Outcome<ServerHandle> {
        http::start(listener, self.library, self.demo)
    }
}
