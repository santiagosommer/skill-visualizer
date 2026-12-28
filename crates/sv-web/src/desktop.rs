use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_namespace = ["window", "webkit", "messageHandlers", "svQuit"], js_name = postMessage)]
    fn exchange(message: &str) -> Result<js_sys::Promise, JsValue>;
}

pub async fn listen() {
    if !js_sys::Reflect::has(&crate::util::window(), &"webkit".into()).unwrap_or(false) {
        return;
    }
    let mut message = String::from("ready");
    while let Ok(reply) = exchange(&message) {
        let Ok(ticket) = JsFuture::from(reply).await else {
            break;
        };
        let Some(ticket) = ticket.as_string() else {
            break;
        };
        let state = if crate::events::unsaved() {
            "dirty"
        } else {
            "clean"
        };
        message = format!("{ticket}:{state}");
    }
}
