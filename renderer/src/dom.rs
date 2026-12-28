use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{
    Document, Element, Event, EventTarget, HtmlDialogElement, HtmlElement, HtmlInputElement,
    HtmlSelectElement, HtmlTextAreaElement, Window,
};

pub fn window() -> Window {
    web_sys::window().expect("desktop window")
}
pub fn document() -> Document {
    window().document().expect("desktop document")
}
pub fn node(id: &str) -> Element {
    document()
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("Missing interface element {id}"))
}
pub fn input(id: &str) -> HtmlInputElement {
    node(id).unchecked_into()
}
pub fn select(id: &str) -> HtmlSelectElement {
    node(id).unchecked_into()
}
pub fn textarea(id: &str) -> HtmlTextAreaElement {
    node(id).unchecked_into()
}
pub fn dialog(id: &str) -> HtmlDialogElement {
    node(id).unchecked_into()
}
pub fn focus(id: &str) {
    let _ = node(id).unchecked_into::<HtmlElement>().focus();
}
/// Applies the macOS wording that the page keeps beside its Windows text.
pub fn use_mac_wording() {
    let Ok(items) = document().query_selector_all("[data-mac]") else {
        return;
    };
    for index in 0..items.length() {
        if let Some(item) = items
            .item(index)
            .and_then(|item| item.dyn_into::<Element>().ok())
        {
            item.set_text_content(item.get_attribute("data-mac").as_deref());
        }
    }
}
pub fn refocus(selector: &str) {
    if let Ok(Some(element)) = document().query_selector(selector) {
        let _ = element.unchecked_into::<HtmlElement>().focus();
    }
}

pub fn text(id: &str, value: impl AsRef<str>) {
    node(id).set_text_content(Some(value.as_ref()));
}
pub fn html(id: &str, value: impl AsRef<str>) {
    node(id).set_inner_html(value.as_ref());
}
pub fn attr(node: &Element, key: &str, value: &str) {
    let _ = node.set_attribute(key, value);
}
pub fn class(node: &Element, name: &str, state: bool) {
    let _ = node.class_list().toggle_with_force(name, state);
}
pub fn visible(id: &str, state: bool) {
    class(&node(id), "hidden", !state);
}
pub fn disabled(id: &str, state: bool) {
    if state {
        attr(&node(id), "disabled", "");
    } else {
        let _ = node(id).remove_attribute("disabled");
    }
}
pub fn show(id: &str) {
    let dialog = dialog(id);
    if !dialog.open() {
        let _ = dialog.show_modal();
    }
}
pub fn close(id: &str) {
    dialog(id).close();
}
pub fn on(target: &EventTarget, kind: &str, callback: impl FnMut(Event) + 'static) {
    let callback = Closure::<dyn FnMut(Event)>::new(callback);
    target
        .add_event_listener_with_callback(kind, callback.as_ref().unchecked_ref())
        .expect("register interface listener");
    callback.forget();
}
pub fn toast(value: &str, error: bool) {
    let element = document()
        .create_element("div")
        .expect("create notification");
    element.set_class_name(if error { "toast error" } else { "toast" });
    element.set_text_content(Some(value));
    let _ = node("toastRegion").append_child(&element);
    let remove = Closure::once_into_js(move || element.remove());
    let _ = window()
        .set_timeout_with_callback_and_timeout_and_arguments_0(remove.unchecked_ref(), 5000);
}
pub fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}
pub fn html_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            ch => escaped.push(ch),
        }
    }
    escaped
}
pub fn external(kind: &str, target: &str, class: &str, label: &str) -> String {
    format!(
        "<a href=\"#\" class=\"{class}\" data-link=\"{kind}\" data-target=\"{}\">{label}</a>",
        html_escape(target)
    )
}
pub fn error_text(error: JsValue) -> String {
    error
        .as_string()
        .or_else(|| {
            js_sys::Reflect::get(&error, &JsValue::from_str("message"))
                .ok()
                .and_then(|value| value.as_string())
        })
        .unwrap_or_else(|| "The desktop service returned an unexpected error.".into())
}
pub fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}
