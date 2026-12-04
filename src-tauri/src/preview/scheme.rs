//! The `not3-preview://` scheme carries the element-pick message, a preview page's only way
//! back to the app. The handler answers only a webview labelled `preview-<n>` whose tab is
//! picking, so a page cannot push a pick nobody asked for.

use super::{Host, Preview, LABEL_PREFIX, PAGE_API};
use serde::{Deserialize, Serialize};

pub const SCHEME: &str = "not3-preview";
pub(crate) const MAX_BODY_BYTES: usize = 256 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum PickStatus {
    Accepted,
    Forbidden,
    Malformed,
    NotPicking,
}

impl PickStatus {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::Accepted => 204,
            Self::Forbidden => 403,
            Self::Malformed => 400,
            Self::NotPicking => 409,
        }
    }
}

/// The element as the page script describes it; the shell adds the page URL and the time.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PickedElement {
    pub tag_name: String,
    pub selector: Option<String>,
    pub html_preview: String,
    pub component_name: Option<String>,
    pub styles: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picked {
    pub element: PickedElement,
    pub rect: Rect,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PickMessage {
    Picked(Picked),
    Cancelled,
}

impl PickMessage {
    fn within_limits(&self) -> bool {
        let Self::Picked(Picked { element, rect }) = self else {
            return true;
        };
        let short = |value: &str, max: usize| value.len() <= max;
        short(&element.tag_name, 64)
            && element
                .selector
                .as_deref()
                .is_none_or(|selector| short(selector, 2048))
            && short(&element.html_preview, 4096)
            && element
                .component_name
                .as_deref()
                .is_none_or(|name| short(name, 256))
            && short(&element.styles, 16 * 1024)
            && [rect.x, rect.y, rect.width, rect.height]
                .iter()
                .all(|value| value.is_finite())
    }
}

fn parse(body: &[u8]) -> Option<PickMessage> {
    if body.len() > MAX_BODY_BYTES {
        return None;
    }
    serde_json::from_slice::<PickMessage>(body)
        .ok()
        .filter(PickMessage::within_limits)
}

/// Handles one request to the scheme from the webview with this label.
pub fn receive<H: Host + 'static>(
    preview: &Preview<H>,
    label: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> PickStatus {
    if !label.starts_with(LABEL_PREFIX) {
        return PickStatus::Forbidden;
    }
    if method != "POST" || path != "/pick" {
        return PickStatus::Malformed;
    }
    match parse(body) {
        Some(message) => preview.deliver_pick(label, message),
        None => PickStatus::Malformed,
    }
}

/// Where the page script posts; Windows serves custom schemes as `http://<scheme>.localhost`.
fn pick_url() -> String {
    if cfg!(windows) {
        format!("http://{SCHEME}.localhost/pick")
    } else {
        format!("{SCHEME}://localhost/pick")
    }
}

/// The initialization script of every preview webview, and of no other webview.
pub fn page_script() -> String {
    let pick_url = serde_json::to_string(&pick_url()).expect("a string serializes");
    let api = serde_json::to_string(PAGE_API).expect("a string serializes");
    include_str!("page.js")
        .replace("__PICK_URL__", &pick_url)
        .replace("__PAGE_API__", &api)
}
