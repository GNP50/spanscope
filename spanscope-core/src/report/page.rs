//! The report page: the viewer with the profile inside.

/// The only copy of the viewer; `npm run build` in `viewer/` writes it.
const TEMPLATE: &str = include_str!("../../assets/viewer.html");
/// Larger profiles are chosen by the reader of the report instead of being embedded.
pub(crate) const INLINE_LIMIT: usize = 50 * 1024 * 1024;
/// Present in every report made from the template and in no profile.
pub(crate) const MARKER: &str = "<script id=\"spanscope-bootstrap\"";

/// The page that lists many projects; the same command writes it.
#[cfg(feature = "catalog")]
const CATALOG: &str = include_str!("../../assets/catalog.html");
/// Present in every page made from that template.
#[cfg(feature = "catalog")]
pub(crate) const CATALOG_MARKER: &str = "<script id=\"spanscope-catalog\"";

/// JSON that cannot end the script element around it.
fn escape(source: &str) -> String {
    let mut escaped = String::with_capacity(source.len());
    for character in source.chars() {
        match character {
            '<' => escaped.push_str("\\u003c"),
            '>' => escaped.push_str("\\u003e"),
            '&' => escaped.push_str("\\u0026"),
            '\u{2028}' => escaped.push_str("\\u2028"),
            '\u{2029}' => escaped.push_str("\\u2029"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// An element with JSON that the viewer finds by its id.
pub(crate) fn embed(id: &str, json: &str) -> String {
    format!(
        "<script id=\"{id}\" type=\"application/json\">{}</script>",
        escape(json)
    )
}

/// `bootstrap` tells the viewer what to load, `elements` hold what is embedded.
pub(crate) fn page(bootstrap: &serde_json::Value, elements: &str) -> String {
    TEMPLATE
        .replace("__SPANSCOPE_BOOTSTRAP__", &escape(&bootstrap.to_string()))
        .replace("</body>", &format!("{elements}\n</body>"))
}

/// Text as the contents of an element.
#[cfg(feature = "catalog")]
fn escape_text(source: &str) -> String {
    source
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The report of one of many cases, with its name as the title of the window.
#[cfg(feature = "catalog")]
pub(crate) fn titled_page(title: &str, bootstrap: &serde_json::Value, elements: &str) -> String {
    let title = format!("<title>{} — spanscope</title>", escape_text(title));
    page(bootstrap, elements).replacen("<title>spanscope — execution profile</title>", &title, 1)
}

/// The page that lists `cases`.
#[cfg(feature = "catalog")]
pub(crate) fn catalog(cases: &serde_json::Value) -> String {
    CATALOG.replace("__SPANSCOPE_CATALOG__", &escape(&cases.to_string()))
}
