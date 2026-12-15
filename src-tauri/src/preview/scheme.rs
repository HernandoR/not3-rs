//! The `not3-preview://` scheme carries the element-pick and pointer messages, a preview page's
//! only way back to the app. Pick replies are answered only for a `preview-<n>` webview that is
//! picking; pointer events are accepted only from the tab's active inline or PiP surface.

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
    RateLimited,
}

impl PickStatus {
    pub fn http_status(&self) -> u16 {
        match self {
            Self::Accepted => 204,
            Self::Forbidden => 403,
            Self::Malformed => 400,
            Self::NotPicking => 409,
            Self::RateLimited => 429,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PointerPhase {
    Move,
    Click,
}

/// A pointer message is page-reported display data, never trusted input: the shell forwards it
/// as an event after validation and bounds its rate per active surface.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pointer {
    pub phase: PointerPhase,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PickMessage {
    Picked(Picked),
    Cancelled,
    Pointer(Pointer),
}

impl PickMessage {
    fn within_limits(&self) -> bool {
        match self {
            Self::Picked(Picked { element, rect }) => {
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
            Self::Cancelled => true,
            Self::Pointer(Pointer { x, y, .. }) => x.is_finite() && y.is_finite(),
        }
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
        Some(PickMessage::Pointer(pointer)) => preview.deliver_pointer(label, pointer),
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
