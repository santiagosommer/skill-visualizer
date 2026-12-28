use serde_json::Value;
use std::cell::Cell;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Document, Element, HtmlElement, Node, Window};

pub use sv_view::render_content::esc;

#[derive(Clone, Debug)]
pub struct ApiError {
    pub message: String,
    pub status: Option<u16>,
    pub body: Value,
}

impl ApiError {
    pub fn new(message: impl Into<String>) -> Self {
        ApiError {
            message: message.into(),
            status: None,
            body: Value::Null,
        }
    }
}

pub type Res<T> = Result<T, ApiError>;

pub fn js_error(value: &JsValue) -> ApiError {
    let message = js_sys::Reflect::get(value, &"message".into())
        .ok()
        .and_then(|m| m.as_string())
        .or_else(|| value.as_string())
        .unwrap_or_else(|| "The operation could not be completed.".to_string());
    ApiError::new(message)
}

pub fn window() -> Window {
    web_sys::window().expect("window")
}

pub fn document() -> Document {
    window().document().expect("document")
}

pub fn dialog() -> web_sys::HtmlDialogElement {
    by_id("dialog").expect("dialog").unchecked_into()
}

pub fn file_dialog() -> web_sys::HtmlDialogElement {
    by_id("file-dialog").expect("file dialog").unchecked_into()
}

pub fn by_id(id: &str) -> Option<Element> {
    document().get_element_by_id(id)
}

pub fn q(selector: &str) -> Option<Element> {
    document().query_selector(selector).ok().flatten()
}

pub fn q_in(root: &Element, selector: &str) -> Option<Element> {
    root.query_selector(selector).ok().flatten()
}

pub fn qa(selector: &str) -> Vec<Element> {
    collect(document().query_selector_all(selector).ok())
}

pub fn qa_in(root: &Element, selector: &str) -> Vec<Element> {
    collect(root.query_selector_all(selector).ok())
}

fn collect(list: Option<web_sys::NodeList>) -> Vec<Element> {
    let Some(list) = list else { return Vec::new() };
    (0..list.length())
        .filter_map(|index| list.item(index))
        .filter_map(|node| node.dyn_into::<Element>().ok())
        .collect()
}

pub fn set_html(element: &Element, html: &str) {
    element.set_inner_html(html);
}

pub fn set_html_at(selector: &str, html: &str) {
    if let Some(element) = q(selector) {
        element.set_inner_html(html);
    }
}

pub fn text_of(selector: &str, text: &str) {
    if let Some(element) = q(selector) {
        element.set_text_content(Some(text));
    }
}

pub fn dataset(element: &Element, name: &str) -> Option<String> {
    element.get_attribute(&format!("data-{name}"))
}

pub fn attr_or_empty(element: &Element, name: &str) -> String {
    element.get_attribute(name).unwrap_or_default()
}

pub fn is_disabled(element: &Element) -> bool {
    element.has_attribute("disabled")
}

pub fn set_disabled(element: &Element, disabled: bool) {
    if disabled {
        let _ = element.set_attribute("disabled", "");
    } else {
        let _ = element.remove_attribute("disabled");
    }
}

pub fn set_hidden(element: &Element, hidden: bool) {
    if let Some(html) = element.dyn_ref::<HtmlElement>() {
        html.set_hidden(hidden);
    }
}

pub fn has_layout(element: &Element) -> bool {
    element.get_client_rects().length() > 0
}

pub fn focus_element(target: Option<&Element>) -> bool {
    match target {
        Some(element) if !is_disabled(element) && has_layout(element) => {
            let options = web_sys::FocusOptions::new();
            options.set_prevent_scroll(true);
            if let Some(html) = element.dyn_ref::<HtmlElement>() {
                let _ = html.focus_with_options(&options);
            }
            true
        }
        _ => false,
    }
}

pub fn focus_plain(target: Option<Element>) {
    if let Some(html) = target.and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
        let _ = html.focus();
    }
}

pub fn active_element() -> Option<Element> {
    document().active_element()
}

pub fn closest(element: &Element, selector: &str) -> Option<Element> {
    element.closest(selector).ok().flatten()
}

pub fn target_element(event: &web_sys::Event) -> Option<Element> {
    let target = event.target()?;
    match target.dyn_into::<Element>() {
        Ok(element) => Some(element),
        Err(target) => target
            .dyn_into::<Node>()
            .ok()
            .and_then(|node| node.parent_element()),
    }
}

pub fn contains(root: &Element, node: &Element) -> bool {
    root.contains(Some(node))
}

pub fn input_value(element: &Element) -> String {
    if let Some(input) = element.dyn_ref::<web_sys::HtmlInputElement>() {
        input.value()
    } else if let Some(area) = element.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        area.value()
    } else if let Some(select) = element.dyn_ref::<web_sys::HtmlSelectElement>() {
        select.value()
    } else {
        String::new()
    }
}

pub fn set_input_value(element: &Element, value: &str) {
    if let Some(input) = element.dyn_ref::<web_sys::HtmlInputElement>() {
        input.set_value(value);
    } else if let Some(area) = element.dyn_ref::<web_sys::HtmlTextAreaElement>() {
        area.set_value(value);
    } else if let Some(select) = element.dyn_ref::<web_sys::HtmlSelectElement>() {
        select.set_value(value);
    }
}

pub fn confirm(message: &str) -> bool {
    window().confirm_with_message(message).unwrap_or(false)
}

pub fn matches_media(query: &str) -> bool {
    window()
        .match_media(query)
        .ok()
        .flatten()
        .is_some_and(|list| list.matches())
}

pub fn set_timeout(ms: i32, callback: impl FnOnce() + 'static) -> i32 {
    let function = Closure::once_into_js(callback);
    window()
        .set_timeout_with_callback_and_timeout_and_arguments_0(function.unchecked_ref(), ms)
        .unwrap_or(0)
}

pub fn clear_timeout(handle: i32) {
    window().clear_timeout_with_handle(handle);
}

pub fn request_animation_frame(callback: impl FnOnce() + 'static) {
    let function = Closure::once_into_js(callback);
    let _ = window().request_animation_frame(function.unchecked_ref());
}

pub fn listen<T: wasm_bindgen::convert::FromWasmAbi + 'static>(
    target: &web_sys::EventTarget,
    event: &str,
    capture: bool,
    handler: impl FnMut(T) + 'static,
) {
    let closure = Closure::<dyn FnMut(T)>::new(handler);
    if capture {
        let _ = target.add_event_listener_with_callback_and_bool(
            event,
            closure.as_ref().unchecked_ref(),
            true,
        );
    } else {
        let _ = target.add_event_listener_with_callback(event, closure.as_ref().unchecked_ref());
    }
    closure.forget();
}

pub fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

pub async fn api(path: &str, payload: Option<Value>) -> Res<Value> {
    let init = web_sys::RequestInit::new();
    if let Some(payload) = &payload {
        init.set_method("POST");
        let headers = web_sys::Headers::new().map_err(|e| js_error(&e))?;
        headers
            .set("Content-Type", "application/json")
            .map_err(|e| js_error(&e))?;
        headers
            .set("x-session-token", &crate::state::with(|s| s.token.clone()))
            .map_err(|e| js_error(&e))?;
        init.set_headers(&headers);
        init.set_body(&JsValue::from_str(&payload.to_string()));
    }
    let response = JsFuture::from(window().fetch_with_str_and_init(&format!("/api/{path}"), &init))
        .await
        .map_err(|e| js_error(&e))?;
    let response: web_sys::Response = response.unchecked_into();
    let parsed = JsFuture::from(response.json().map_err(|e| js_error(&e))?)
        .await
        .map_err(|e| js_error(&e))?;
    let text = js_sys::JSON::stringify(&parsed)
        .map_err(|e| js_error(&e))?
        .as_string()
        .unwrap_or_default();
    let result: Value = serde_json::from_str(&text).map_err(|e| ApiError::new(e.to_string()))?;
    if !response.ok() {
        let message = result
            .get("error")
            .filter(|v| crate::state::truthy(Some(v)))
            .map(|v| sv_view::text::js_string(Some(v)))
            .unwrap_or_else(|| "The operation could not be completed.".to_string());
        return Err(ApiError {
            message,
            status: Some(response.status()),
            body: result,
        });
    }
    Ok(result)
}

thread_local! {
    static TOAST_TIMER: Cell<i32> = const { Cell::new(0) };
}

pub fn notify(message: &str, error: bool) {
    if let Some(toast) = by_id("toast") {
        toast.set_text_content(Some(message));
        toast.set_class_name(if error { "error" } else { "" });
        set_hidden(&toast, false);
        if let Some(announcer) = by_id("announcer") {
            announcer.set_text_content(Some(message));
        }
        TOAST_TIMER.with(|timer| clear_timeout(timer.get()));
        let handle = set_timeout(if error { 7000 } else { 4000 }, || {
            if let Some(toast) = by_id("toast") {
                set_hidden(&toast, true);
            }
        });
        TOAST_TIMER.with(|timer| timer.set(handle));
    }
}

pub fn announce(message: &str) {
    if let Some(announcer) = by_id("announcer") {
        announcer.set_text_content(Some(message));
    }
}

pub fn fail_message(error: &ApiError) {
    notify(&error.message, true);
}

pub fn icon(name: &str) -> String {
    let path = match name {
        "library" => "<path d=\"M4 4h5v16H4zm11 0h5v16h-5zM10 5l4-1 4 15-4 1\"/>",
        "search" => "<circle cx=\"10.5\" cy=\"10.5\" r=\"6.5\"/><path d=\"m16 16 4 4\"/>",
        "plus" => "<path d=\"M12 5v14M5 12h14\"/>",
        "refresh" => "<path d=\"M20 7v5h-5M4 17v-5h5M6 7a7 7 0 0 1 12-2l2 3M4 16l2 3a7 7 0 0 0 12-2\"/>",
        "folder" => "<path d=\"M3 7V5h6l2 2h10v13H3z\"/>",
        "archive" => "<path d=\"M3 4h18v5H3zM5 9v11h14V9M9 13h6\"/>",
        "layers" => "<path d=\"m12 3 10 5-10 5L2 8zM3 12l9 5 9-5M3 16l9 5 9-5\"/>",
        "star" => "<path d=\"m12 3 2.8 5.8 6.4.9-4.6 4.5 1.1 6.4-5.7-3-5.7 3 1.1-6.4L2.8 9.7l6.4-.9z\"/>",
        "back" => "<path d=\"m14 5-7 7 7 7M7 12h14\"/>",
        "filters" => "<path d=\"M4 7h16M4 17h16\"/><circle cx=\"9\" cy=\"7\" r=\"2\" fill=\"var(--bg)\"/><circle cx=\"15\" cy=\"17\" r=\"2\" fill=\"var(--bg)\"/>",
        "chevron" => "<path d=\"m7 10 5 5 5-5\"/>",
        "close" => "<path d=\"m6 6 12 12M6 18 18 6\"/>",
        "settings" => "<circle cx=\"12\" cy=\"12\" r=\"3\"/><path d=\"M12 2v3m0 14v3M2 12h3m14 0h3M5 5l2 2m10 10 2 2m0-14-2 2M7 17l-2 2\"/>",
        _ => "<path d=\"M6 3h8l4 4v14H6zM14 3v5h5M9 12h6M9 16h6\"/>",
    };
    format!(
        "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{path}</svg>"
    )
}

pub fn scope_name(scope: &str) -> String {
    match scope {
        "personal" => "Personal",
        "project" => "Project",
        "plugin" => "Plugin",
        "system" => "System",
        "global" => "Global",
        other => other,
    }
    .to_string()
}

pub fn short_path(value: &str) -> String {
    let strip = |prefix: &str, text: &str| -> Option<String> {
        let rest = text.strip_prefix(prefix)?;
        let slash = rest.find('/')?;
        (slash > 0).then(|| format!("~/{}", &rest[slash + 1..]))
    };
    strip("/Users/", value)
        .or_else(|| strip("/home/", value))
        .unwrap_or_else(|| value.to_string())
}

pub fn date(value: &str) -> String {
    let locales = js_sys::Array::of1(&"en".into());
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &"dateStyle".into(), &"medium".into());
    let _ = js_sys::Reflect::set(&options, &"timeStyle".into(), &"short".into());
    let format = js_sys::Intl::DateTimeFormat::new(&locales, &options);
    let when = js_sys::Date::new(&JsValue::from_str(value));
    format
        .format()
        .call1(&JsValue::UNDEFINED, &when)
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_else(|| "Invalid Date".to_string())
}

pub fn locale_number(value: usize) -> String {
    js_sys::Number::from(value as f64)
        .to_locale_string("en")
        .as_string()
        .unwrap_or_else(|| value.to_string())
}

pub fn transition_region(selector: &str) {
    if matches_media("(prefers-reduced-motion: reduce)") {
        return;
    }
    let Some(element) = q(selector) else { return };
    let from = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&from, &"opacity".into(), &0.65.into());
    let _ = js_sys::Reflect::set(&from, &"transform".into(), &"translateY(3px)".into());
    let to = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&to, &"opacity".into(), &1.into());
    let _ = js_sys::Reflect::set(&to, &"transform".into(), &"translateY(0)".into());
    let frames = js_sys::Array::of2(&from, &to);
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &"duration".into(), &160.into());
    let _ = js_sys::Reflect::set(
        &options,
        &"easing".into(),
        &"cubic-bezier(0.25, 1, 0.5, 1)".into(),
    );
    if let Ok(animate) = js_sys::Reflect::get(&element, &"animate".into()) {
        if let Some(animate) = animate.dyn_ref::<js_sys::Function>() {
            let _ = animate.call2(&element, &frames, &options);
        }
    }
}

pub fn encode(value: &str) -> String {
    sv_view::text::encode_uri_component(value)
}

pub fn jstr(value: &Value, key: &str) -> String {
    sv_view::text::js_string_or_empty(value.get(key))
}

pub fn jesc(value: &Value, key: &str) -> String {
    esc(&jstr(value, key))
}

pub fn sget<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

pub fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub fn flag(value: &Value, key: &str) -> bool {
    crate::state::truthy(value.get(key))
}

#[cfg(test)]
mod tests {
    use super::short_path;

    #[test]
    fn short_path_replaces_the_home_prefix_like_the_reference() {
        assert_eq!(short_path("/Users/me/x/y"), "~/x/y");
        assert_eq!(short_path("/home/me/x"), "~/x");
        assert_eq!(short_path("/var/x"), "/var/x");
        assert_eq!(short_path("/Users//x"), "/Users//x");
    }
}
