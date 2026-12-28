use crate::state::{self, SavedFocus};
use crate::util::*;
use serde_json::Value;
use wasm_bindgen::JsCast;
use web_sys::Element;

#[derive(Default)]
pub struct DialogOpts {
    pub wide: bool,
    pub action: Option<String>,
    pub context: Value,
}

impl DialogOpts {
    pub fn new() -> Self {
        DialogOpts::default()
    }

    pub fn wide() -> Self {
        DialogOpts {
            wide: true,
            ..DialogOpts::default()
        }
    }

    pub fn action(mut self, action: &str) -> Self {
        self.action = Some(action.to_string());
        self
    }

    pub fn context(mut self, context: Value) -> Self {
        self.context = context;
        self
    }

    pub fn with_wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }
}

pub fn remember_focus() -> Option<SavedFocus> {
    let element = active_element()?;
    if element.tag_name() == "BODY" {
        return None;
    }
    Some(remember_focus_of(&element))
}

pub fn remember_focus_of(element: &Element) -> SavedFocus {
    SavedFocus {
        element: element.clone(),
        id: element.id(),
        action: dataset(element, "action"),
        view: dataset(element, "view"),
        origin: dataset(element, "origin"),
        item: dataset(element, "id"),
        filter: dataset(element, "filter"),
        section: dataset(element, "section"),
        tree_key: dataset(element, "tree-key"),
    }
}

pub fn restore_focus(saved: &Option<SavedFocus>) {
    let Some(saved) = saved else { return };
    if dialog().open() {
        return;
    }
    if saved.element.is_connected() && focus_element(Some(&saved.element)) {
        return;
    }
    if !saved.id.is_empty() && focus_element(by_id(&saved.id).as_ref()) {
        return;
    }
    let target = qa("[data-action]").into_iter().find(|element| {
        dataset(element, "action") == saved.action
            && dataset(element, "view") == saved.view
            && dataset(element, "origin") == saved.origin
            && dataset(element, "id") == saved.item
            && dataset(element, "filter") == saved.filter
            && dataset(element, "section") == saved.section
            && dataset(element, "tree-key") == saved.tree_key
    });
    if focus_element(target.as_ref()) {
        return;
    }
    let fallback = q("#detail-title").or_else(|| q("#section-title"));
    focus_element(fallback.as_ref());
}

pub fn remember_list() {
    if let Some(list) = by_id("library-list") {
        if has_layout(&list) {
            let top = list.scroll_top() as f64;
            state::update(|s| s.list_scroll = top);
        }
    }
}

pub fn restore_list() {
    if let Some(list) = by_id("library-list") {
        list.set_scroll_top(state::with(|s| s.list_scroll) as i32);
    }
}

pub fn can_leave() -> bool {
    !state::with(|s| s.dirty()) || confirm("You have unsaved changes. Discard them and continue?")
}

pub fn open_dialog(title: &str, body: &str, footer: &str, opts: DialogOpts) {
    let dialog = dialog();
    if !dialog.open() {
        let invoker = state::with(|s| s.action_invoker.clone()).or_else(remember_focus);
        state::update(|s| s.dialog_invoker = invoker);
    }
    let _ = dialog.class_list().toggle_with_force("wide", opts.wide);
    let footer = if footer.is_empty() {
        String::new()
    } else {
        format!("<div class=\"dialog-footer\">{footer}</div>")
    };
    dialog.set_inner_html(&format!(
        "<div class=\"dialog-header\"><h2 id=\"dialog-title\" tabindex=\"-1\">{}</h2><button class=\"icon-button ghost\" data-dialog=\"close\" aria-label=\"Close dialog\">{}</button></div><div class=\"dialog-body\">{body}<div id=\"dialog-error\" class=\"notice error\" hidden role=\"alert\"></div></div>{footer}",
        esc(title),
        icon("close")
    ));
    state::update(|s| {
        s.dialog_action = opts.action.clone();
        s.dialog_context = opts.context.clone();
    });
    if !dialog.open() {
        let _ = dialog.show_modal();
    } else {
        let title = q_in(dialog.unchecked_ref(), "#dialog-title");
        focus_element(title.as_ref());
    }
}

pub fn dialog_context() -> Value {
    state::with(|s| s.dialog_context.clone())
}

pub fn dialog_action() -> Option<String> {
    state::with(|s| s.dialog_action.clone())
}

pub fn set_dialog_error(message: &str) {
    if let Some(target) = by_id("dialog-error") {
        target.set_text_content(Some(message));
        set_hidden(&target, false);
    }
}

pub const CANCEL_BUTTON: &str = "<button type=\"button\" data-dialog=\"close\">Cancel</button>";

pub fn client_label(id: &str) -> String {
    match id {
        "codex" => "Codex",
        "claude" => "Claude Code",
        "kiro" => "Kiro",
        _ => "undefined",
    }
    .to_string()
}

pub const CLIENT_IDS: [&str; 3] = ["codex", "claude", "kiro"];
