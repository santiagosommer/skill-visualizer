pub mod actions;
mod desktop;
pub mod events;
pub mod library_ui;
pub mod render;
pub mod state;
pub mod ui;
pub mod util;

use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn main() {
    events::install();
    wasm_bindgen_futures::spawn_local(desktop::listen());
    wasm_bindgen_futures::spawn_local(actions::start());
}
