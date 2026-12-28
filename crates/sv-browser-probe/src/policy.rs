use super::*;
use js_sys::{Function, Promise};
use std::cell::Cell;
use web_sys::{
    ErrorEvent, EventTarget, MutationRecord, PromiseRejectionEvent, SecurityPolicyViolationEvent,
};

thread_local! {
    static CSP: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    static ERRORS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static STYLES: Cell<u32> = const { Cell::new(0) };
}
pub(super) fn violations() -> Value {
    CSP.with_borrow(|v| json!(v))
}
fn on<T: wasm_bindgen::convert::FromWasmAbi + 'static>(
    target: &EventTarget,
    name: &str,
    f: impl FnMut(T) + 'static,
) -> Result<()> {
    let cb = Closure::<dyn FnMut(T)>::new(f);
    target.add_event_listener_with_callback(name, cb.as_ref().unchecked_ref())?;
    cb.forget();
    Ok(())
}
pub(super) fn install() -> Result<()> {
    on(
        &doc(),
        "securitypolicyviolation",
        |e: SecurityPolicyViolationEvent| {
            let el = e.target().and_then(|t| t.dyn_into::<Element>().ok());
            CSP.with_borrow_mut(|v|v.push(json!({"directive":e.effective_directive(),"blocked":e.blocked_uri(),"source":e.source_file(),"line":e.line_number(),"target":el.as_ref().map(Element::tag_name),"id":el.map(|e|e.id())})));
        },
    )?;
    if window().location().hash()? != "#webkit" {
        return Ok(());
    }
    on(&window(), "error", |e: ErrorEvent| {
        ERRORS.with_borrow_mut(|v| v.push(e.message()))
    })?;
    on(
        &window(),
        "unhandledrejection",
        |e: PromiseRejectionEvent| ERRORS.with_borrow_mut(|v| v.push(format!("{:?}", e.reason()))),
    )?;
    let console = Reflect::get(&window(), &"console".into())?;
    let original: Function = Reflect::get(&console, &"error".into())?.dyn_into()?;
    let receiver = console.clone();
    let cb = Closure::<dyn FnMut(JsValue)>::new(move |arg| {
        ERRORS.with_borrow_mut(|v| v.push(format!("console.error: {arg:?}")));
        let _ = original.call1(&receiver, &arg);
    });
    Reflect::set(&console, &"error".into(), cb.as_ref())?;
    cb.forget();
    let cb = Closure::<dyn FnMut(Array)>::new(|records: Array| {
        for record in records.iter() {
            let r: MutationRecord = record.unchecked_into();
            if r.type_() == "attributes" {
                STYLES.set(STYLES.get() + 1)
            }
            let nodes = r.added_nodes();
            for i in 0..nodes.length() {
                if nodes
                    .item(i)
                    .and_then(|n| n.dyn_into::<Element>().ok())
                    .is_some_and(|n| {
                        n.has_attribute("style")
                            || n.query_selector("[style]").ok().flatten().is_some()
                    })
                {
                    STYLES.set(STYLES.get() + 1)
                }
            }
        }
    });
    let observer = MutationObserver::new(cb.as_ref().unchecked_ref())?;
    let opts = MutationObserverInit::new();
    opts.set_child_list(true);
    opts.set_subtree(true);
    opts.set_attribute_filter(&Array::of1(&"style".into()));
    observer.observe_with_options(&doc(), &opts)?;
    cb.forget();
    Ok(())
}
async fn delay(ms: i32) -> Result<()> {
    JsFuture::from(Promise::new(&mut |resolve, reject| {
        if let Err(e) = window().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms)
        {
            let _ = reject.call1(&JsValue::NULL, &e);
        }
    }))
    .await?;
    Ok(())
}
fn check(glue: &str, url: &str) -> Result<usize> {
    let warnings = CSP.with_borrow(|v| v.clone());
    for w in &warnings {
        let allowed = w["directive"] == "style-src-attr"
            && w["blocked"] == "inline"
            && w["target"] == "SELECT"
            && [
                "section-select",
                "source-filter",
                "category-filter",
                "tag-filter",
            ]
            .contains(&w["id"].as_str().unwrap_or(""))
            && w["source"] == url
            && w["line"]
                .as_u64()
                .and_then(|n| n.checked_sub(1))
                .and_then(|n| glue.lines().nth(n as usize))
                .map(str::trim)
                == Some("arg0.innerHTML = getStringFromWasm0(arg1, arg2);");
        if !allowed {
            return Err(format!("unexpected CSP violation: {w}").into());
        }
    }
    let errors = ERRORS.with_borrow(|v| v.clone());
    if STYLES.get() != 0 || !all("[style]")?.is_empty() || !errors.is_empty() {
        return Err(format!("style mutations: {}; errors: {errors:?}", STYLES.get()).into());
    }
    Ok(warnings.len())
}
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch,js_namespace=["window","webkit","messageHandlers","svSmoke"], js_name=postMessage)]
    fn request_quit_check(ticket: &str) -> std::result::Result<Promise, JsValue>;
}
async fn expect_quit(ticket: &str, state: &str) -> Result<()> {
    let actual = JsFuture::from(request_quit_check(ticket)?).await?;
    let expected = format!("{ticket}:{state}");
    if actual.as_string().as_deref() != Some(expected.as_str()) {
        return Err(format!("expected {expected}, received {actual:?}").into());
    }
    Ok(())
}
pub(super) async fn smoke() -> Result<Value> {
    for _ in 0..250 {
        if !all(".skill-row")?.is_empty() {
            break;
        }
        delay(100).await?;
    }
    let nav = all(".nav-button")?.len();
    let rows = all(".skill-row")?.len();
    if nav != 5 || rows == 0 || !all(".boot")?.is_empty() {
        return Err(format!("boot: {nav} sections, {rows} rows").into());
    }
    let h = headers().await?;
    if h["wasm"] != "application/wasm"
        || !h["csp"]
            .as_str()
            .is_some_and(|s| s.contains("'wasm-unsafe-eval'"))
    {
        return Err(format!("asset headers: {h}").into());
    }
    let src = one("script[type=module][src]:not([src='/probe.js'])")?
        .get_attribute("src")
        .ok_or("no entry")?;
    let url = format!("{}{src}", window().location().origin()?);
    let glue = body(&fetch(&src).await?).await?;
    check(&glue, &url)?;
    one(".desktop-navigation [data-section=projects]")?
        .dyn_into::<HtmlElement>()?
        .click();
    for _ in 0..50 {
        if text(&one("#section-title")?) == "Projects" {
            break;
        }
        delay(100).await?
    }
    delay(250).await?;
    if text(&one("#section-title")?) != "Projects" {
        return Err("Projects did not open".into());
    }
    let warnings = check(&glue, &url)?;
    one(".desktop-navigation [data-section=personal]")?
        .dyn_into::<HtmlElement>()?
        .click();
    for _ in 0..50 {
        if doc().query_selector("[data-action=new-skill]")?.is_some() {
            break;
        }
        delay(50).await?;
    }
    expect_quit("1", "clean").await?;
    one("[data-action=new-skill]")?
        .dyn_into::<HtmlElement>()?
        .click();
    for _ in 0..50 {
        if doc()
            .query_selector("#dialog[open] #create-form")?
            .is_some()
        {
            break;
        }
        delay(50).await?
    }
    let field: web_sys::HtmlInputElement =
        one("#dialog[open] #create-form input[name=name]")?.dyn_into()?;
    let original = field.value();
    field.set_value("temporary unsaved draft");
    expect_quit("2", "dirty").await?;
    field.set_value(&original);
    expect_quit("3", "clean").await?;
    one("#dialog [data-dialog=close]")?
        .dyn_into::<HtmlElement>()?
        .click();
    Ok(
        json!({"nav":nav,"rows":rows,"title":"Projects","nativeSelectEvents":warnings,"headers":h,"quit":["clean","dirty","clean"]}),
    )
}
