mod policy;

use js_sys::{Array, Reflect};
use serde_json::{json, Value};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    Document, Element, Event, EventInit, HtmlElement, HtmlSelectElement, HtmlTextAreaElement,
    MutationObserver, MutationObserverInit, Response,
};

type Result<T> = std::result::Result<T, JsValue>;
thread_local! { static BOOKMARK: RefCell<Option<Element>> = const { RefCell::new(None) }; }
fn window() -> web_sys::Window {
    web_sys::window().unwrap()
}
fn doc() -> Document {
    window().document().unwrap()
}
fn all(s: &str) -> Result<Vec<Element>> {
    let nodes = doc().query_selector_all(s)?;
    Ok((0..nodes.length())
        .filter_map(|i| nodes.item(i)?.dyn_into().ok())
        .collect())
}
fn one(s: &str) -> Result<Element> {
    doc()
        .query_selector(s)?
        .ok_or_else(|| format!("Missing {s}").into())
}
fn visible(e: &Element) -> Result<bool> {
    let mut parent = e.parent_element();
    while let Some(p) = parent {
        let Some(d) = p.closest("details")? else {
            break;
        };
        if !d.has_attribute("open")
            && !d
                .query_selector(":scope > summary")?
                .is_some_and(|s| s.contains(Some(e)))
        {
            return Ok(false);
        }
        parent = d.parent_element();
    }
    let rect = e.get_bounding_client_rect();
    Ok(rect.width() > 0.
        && rect.height() > 0.
        && window()
            .get_computed_style(e)?
            .is_some_and(|s| s.get_property_value("visibility").as_deref() != Ok("hidden")))
}
fn text(e: &Element) -> String {
    e.text_content()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn event(name: &str) -> Result<Event> {
    let init = EventInit::new();
    init.set_bubbles(true);
    init.set_cancelable(true);
    Event::new_with_event_init_dict(name, &init)
}
async fn fetch(path: &str) -> Result<Response> {
    JsFuture::from(window().fetch_with_str(path))
        .await?
        .dyn_into()
}
async fn body(response: &Response) -> Result<String> {
    JsFuture::from(response.text()?)
        .await?
        .as_string()
        .ok_or("missing text".into())
}
async fn api(path: &str, value: &Value) -> Result<Value> {
    let session: Value = serde_json::from_str(&body(&fetch("/api/session").await?).await?)
        .map_err(|e| e.to_string())?;
    let headers = web_sys::Headers::new()?;
    headers.set(
        "x-session-token",
        session["token"].as_str().ok_or("no token")?,
    )?;
    let init = web_sys::RequestInit::new();
    if !value.is_null() {
        init.set_method("POST");
        headers.set("content-type", "application/json")?;
        init.set_body(&value.to_string().into());
    }
    init.set_headers(&headers);
    let response: Response = JsFuture::from(window().fetch_with_str_and_init(path, &init))
        .await?
        .dyn_into()?;
    let data: Value = serde_json::from_str(&body(&response).await?).map_err(|e| e.to_string())?;
    Ok(json!({"status": response.status(), "data": data}))
}
async fn headers() -> Result<Value> {
    let page = fetch("/").await?;
    let wasm = fetch("/sv_web_bg.wasm").await?;
    let script = fetch("/app.js").await?;
    let bytes: js_sys::ArrayBuffer = JsFuture::from(wasm.array_buffer()?).await?.dyn_into()?;
    Ok(
        json!({"csp":page.headers().get("content-security-policy")?,"wasm":wasm.headers().get("content-type")?,"script":script.headers().get("content-type")?,"wasm_bytes":bytes.byte_length()}),
    )
}
async fn execute(command: Value) -> Result<Value> {
    let selector = command[1].as_str().unwrap_or_default();
    let arg = &command[2];
    match command[0].as_str().unwrap_or_default() {
        "first-open" => Ok(json!(one(selector)?.has_attribute("open"))),
        "contains" => Ok(json!(all(selector)?
            .iter()
            .any(|e| text(e).contains(arg.as_str().unwrap_or_default())))),
        "text" => Ok(json!(doc()
            .query_selector(selector)?
            .as_ref()
            .map(text)
            .unwrap_or_default())),
        "value" => Ok(json!(Reflect::get(
            one(selector)?.as_ref(),
            &"value".into()
        )?
        .as_string())),
        "present" | "center" => {
            let mut found = Vec::new();
            for e in all(selector)? {
                if visible(&e)? && text(&e).contains(arg.as_str().unwrap_or_default()) {
                    found.push(e);
                }
            }
            if command[0] == "present" {
                return Ok(json!(!found.is_empty()));
            }
            let e = if command[3] == true {
                found.last()
            } else {
                found.first()
            };
            let Some(e) = e else { return Ok(Value::Null) };
            let options = web_sys::ScrollIntoViewOptions::new();
            options.set_block(web_sys::ScrollLogicalPosition::Center);
            options.set_inline(web_sys::ScrollLogicalPosition::Center);
            e.scroll_into_view_with_scroll_into_view_options(&options);
            let r = e.get_bounding_client_rect();
            let (x, y) = (r.left() + r.width() / 2., r.top() + r.height() / 2.);
            let hit = doc().element_from_point(x as f32, y as f32);
            Ok(
                json!({"x":x,"y":y,"ok":hit.as_ref().is_some_and(|h| e.contains(Some(h)) || h.contains(Some(e))),"hit":hit.map(|e|e.tag_name())}),
            )
        }
        "click" => {
            one(selector)?.dyn_into::<HtmlElement>()?.click();
            Ok(Value::Null)
        }
        "select" => {
            let s: HtmlSelectElement = one(selector)?.dyn_into()?;
            let v = arg.as_str().ok_or("missing value")?;
            s.set_value(v);
            if s.value() != v {
                return Err("Missing option".into());
            }
            s.dispatch_event(&event("change")?)?;
            Ok(Value::Null)
        }
        "range" | "editor" => {
            let e: HtmlTextAreaElement = one("#editor")?.dyn_into()?;
            if command[0] == "range" {
                e.focus()?;
                let end = e.text_length();
                e.set_selection_range(
                    command[1].as_u64().map_or(end, |x| x as u32),
                    arg.as_u64().map_or(end, |x| x as u32),
                )?;
            }
            Ok(
                json!({"value":e.value(),"start":e.selection_start()?,"end":e.selection_end()?,"focused":doc().active_element().as_ref()==Some(e.as_ref())}),
            )
        }
        "bookmark" => {
            BOOKMARK.set(Some(one(selector)?));
            Ok(Value::Null)
        }
        "same" => Ok(json!(BOOKMARK.with_borrow(
            |b| b.as_ref() == doc().query_selector(selector).ok().flatten().as_ref()
        ))),
        "starred" => Ok(json!(all(".skill-row")?
            .iter()
            .any(|e| text(e).contains(selector)
                && e.query_selector(".star").ok().flatten().is_some()))),
        "beforeunload" => Ok(json!(!window().dispatch_event(&event("beforeunload")?)?)),
        "metrics" => Ok(
            json!({"scroll":doc().document_element().ok_or("no root")?.scroll_width(), "body":doc().body().ok_or("no body")?.scroll_width(), "inner":window().inner_width()?.as_f64().ok_or("no viewport")? as u32, "select":visible(&one("#section-select")?)?,"nav":visible(&one(".desktop-navigation")?)?}),
        ),
        "pwned" => Ok(json!(
            !Reflect::get(&window(), &"__pwn".into())?.is_undefined()
        )),
        "api" => api(selector, arg).await,
        "headers" => headers().await,
        "csp" => Ok(policy::violations()),
        other => Err(format!("Unknown probe operation: {other}").into()),
    }
}
fn commands(root: &Element) -> Result<()> {
    let target = root.clone();
    let callback = Closure::<dyn FnMut()>::new(move || {
        let Some(request) = target.get_attribute("data-probe-request") else {
            return;
        };
        let root = target.clone();
        spawn_local(async move {
            let result = match serde_json::from_str::<Value>(&request) {
                Ok(v) => json!([
                    v[0],
                    match execute(v[1].clone()).await {
                        Ok(data) => json!({"ok":data}),
                        Err(e) => json!({"error":format!("{e:?}")}),
                    }
                ]),
                Err(_) => Value::Null,
            };
            let _ = root.set_attribute("data-probe-reply", &result.to_string());
        });
    });
    let observer = MutationObserver::new(callback.as_ref().unchecked_ref())?;
    let options = MutationObserverInit::new();
    options.set_attribute_filter(&Array::of1(&"data-probe-request".into()));
    observer.observe_with_options(root, &options)?;
    callback.forget();
    Ok(())
}
#[wasm_bindgen(start)]
pub fn start() -> Result<()> {
    policy::install()?;
    let root = doc().document_element().ok_or("no document")?;
    commands(&root)?;
    let entry = one("script[type='application/sv-probe-entry']")?;
    let script: web_sys::HtmlScriptElement = doc().create_element("script")?.dyn_into()?;
    script.set_type("module");
    script.set_src(&entry.get_attribute("src").ok_or("missing entry src")?);
    entry.replace_with_with_node_1(&script)?;
    root.set_attribute("data-probe-ready", "true")?;
    if window().location().hash()? == "#webkit" {
        spawn_local(async {
            let result = policy::smoke().await;
            doc().set_title(&match result {
                Ok(v) => format!("PASS {v}"),
                Err(e) => format!("FAIL {e:?}"),
            });
        });
    }
    Ok(())
}
