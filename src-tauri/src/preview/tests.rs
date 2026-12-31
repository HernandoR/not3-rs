use super::scheme::{self, PickStatus};
use super::*;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

/// A host that records what the preview asked of its webviews.
#[derive(Default)]
struct FakeHost {
    webviews: StdMutex<BTreeMap<String, Option<Bounds>>>,
    pip_windows: StdMutex<BTreeMap<String, PipOptions>>,
    navigated: StdMutex<Vec<(String, Url)>>,
    scripts: StdMutex<Vec<(String, String)>>,
    events: StdMutex<Vec<(String, serde_json::Value)>>,
}

impl FakeHost {
    fn has_webview(&self, label: &str) -> bool {
        self.webviews.lock().unwrap().contains_key(label)
    }

    fn bounds(&self, label: &str) -> Option<Bounds> {
        self.webviews.lock().unwrap().get(label).cloned().flatten()
    }

    fn has_pip(&self, label: &str) -> bool {
        self.pip_windows
            .lock()
            .unwrap()
            .contains_key(&pip_label(label))
    }

    fn pip_options(&self, label: &str) -> Option<PipOptions> {
        self.pip_windows
            .lock()
            .unwrap()
            .get(&pip_label(label))
            .cloned()
    }

    fn navigated(&self) -> Vec<(String, Url)> {
        self.navigated.lock().unwrap().clone()
    }

    fn scripts(&self) -> Vec<(String, String)> {
        self.scripts.lock().unwrap().clone()
    }

    fn events(&self, name: &str) -> Vec<serde_json::Value> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|(event, _)| event == name)
            .map(|(_, payload)| payload.clone())
            .collect()
    }
}

impl Host for FakeHost {
    fn create(&self, label: &str, _incognito: bool) -> Result<(), String> {
        self.webviews
            .lock()
            .unwrap()
            .insert(label.to_string(), None);
        Ok(())
    }

    fn close(&self, label: &str) {
        self.webviews.lock().unwrap().remove(label);
    }

    fn set_bounds(&self, label: &str, bounds: Option<Bounds>) -> Result<(), String> {
        self.webviews
            .lock()
            .unwrap()
            .insert(label.to_string(), bounds);
        Ok(())
    }

    fn open_pip(&self, label: &str, options: PipOptions) -> Result<(), String> {
        self.pip_windows
            .lock()
            .unwrap()
            .insert(pip_label(label), options);
        Ok(())
    }

    fn close_pip(&self, label: &str) {
        self.pip_windows.lock().unwrap().remove(&pip_label(label));
    }

    fn navigate(&self, label: &str, url: Url) -> Result<(), String> {
        self.navigated
            .lock()
            .unwrap()
            .push((label.to_string(), url));
        Ok(())
    }

    fn reload(&self, _label: &str) -> Result<(), String> {
        Ok(())
    }

    fn eval(&self, label: &str, script: &str) -> Result<(), String> {
        self.scripts
            .lock()
            .unwrap()
            .push((label.to_string(), script.to_string()));
        Ok(())
    }

    fn eval_with_result(
        &self,
        label: &str,
        script: &str,
        done: Box<dyn FnOnce(String) + Send>,
    ) -> Result<(), String> {
        self.eval(label, script)?;
        done("3".to_string());
        Ok(())
    }

    fn set_zoom(&self, _label: &str, _factor: f64) -> Result<(), String> {
        Ok(())
    }

    fn open_devtools(&self, _label: &str) {}

    fn clear_data(&self, _data: ClearData) -> Result<(), String> {
        Ok(())
    }

    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.events
            .lock()
            .unwrap()
            .push((event.to_string(), payload));
    }
}

fn preview() -> Arc<Preview<FakeHost>> {
    Arc::new(Preview::new(FakeHost::default()))
}

fn url(value: &str) -> Url {
    Url::parse(value).unwrap()
}

#[test]
fn navigation_is_limited_to_http_and_https() {
    assert!(allows_navigation(&url("http://localhost:5173")));
    assert!(allows_navigation(&url("https://example.com/a?b")));
    assert!(!allows_navigation(&url("file:///etc/passwd")));
    assert!(!allows_navigation(&url("not3code://x")));
    // On Windows the app's own protocols are served as http://<scheme>.localhost.
    assert!(!allows_navigation(&url(
        "http://tauri.localhost/index.html"
    )));
    assert!(!allows_navigation(&url(
        "http://not3-preview.localhost/pick"
    )));
}

#[test]
fn window_open_makes_a_tab_only_for_web_urls() {
    for target in ["smb://host/x", "file:///etc/passwd", "ms-msdt:foo"] {
        assert_eq!(window_open(&url(target)), WindowOpen::Drop, "{target}");
    }
    assert_eq!(
        window_open(&url("https://example.com")),
        WindowOpen::NewTab(url("https://example.com"))
    );
}

#[test]
fn window_open_from_a_page_opens_a_preview_tab_and_never_a_window() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();

    preview.window_opened(&label, url("smb://host/x"));
    preview.window_opened(&label, url("ms-msdt:foo"));
    assert!(preview.host().events(OPEN_LINK_EVENT).is_empty());

    preview.window_opened(&label, url("https://example.com"));
    assert_eq!(
        preview.host().events(OPEN_LINK_EVENT),
        vec![serde_json::json!({
            "tabId": "tab-a",
            "url": "https://example.com/",
            "background": false,
        })]
    );
}

#[test]
fn closing_a_tab_leaves_no_webview_with_its_label() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();
    assert!(label.starts_with(LABEL_PREFIX));
    assert!(preview.host().has_webview(&label));

    preview.close_tab("tab-a");
    assert!(!preview.host().has_webview(&label));
    assert_eq!(preview.label_of("tab-a"), None);
}

#[test]
fn geometry_follows_the_ui_rect_in_window_points() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();
    let rect = Bounds {
        x: 10.0,
        y: 20.0,
        width: 300.0,
        height: 200.0,
    };

    preview
        .set_bounds("tab-a", Some(rect.clone()), 1.0)
        .unwrap();
    assert_eq!(preview.host().bounds(&label), Some(rect));

    preview
        .set_bounds(
            "tab-a",
            Some(Bounds {
                x: 10.0,
                y: 20.0,
                width: 300.0,
                height: 200.0,
            }),
            1.5,
        )
        .unwrap();
    assert_eq!(
        preview.host().bounds(&label),
        Some(Bounds {
            x: 15.0,
            y: 30.0,
            width: 450.0,
            height: 300.0,
        })
    );

    preview.set_bounds("tab-a", None, 1.0).unwrap();
    assert_eq!(preview.host().bounds(&label), None);
}

#[test]
fn back_and_forward_follow_the_pages_the_tab_loaded() {
    let mut history = History::default();
    assert!(!history.can_go_back());
    history.committed("http://a/");
    history.committed("http://b/");
    history.committed("http://b/");
    assert!(history.can_go_back());
    assert!(!history.can_go_forward());

    assert_eq!(history.back_target().as_deref(), Some("http://a/"));
    assert!(!history.can_go_back());
    assert!(history.can_go_forward());
    history.committed("http://a/");
    assert!(!history.can_go_back());
    assert!(history.can_go_forward());

    assert_eq!(history.forward_target().as_deref(), Some("http://b/"));
    assert_eq!(history.back_target().as_deref(), Some("http://a/"));
    history.committed("http://c/");
    assert!(history.can_go_back());
    assert!(!history.can_go_forward());
    assert_eq!(history.forward_target(), None);
    assert_eq!(history.back_target().as_deref(), Some("http://a/"));
}

#[test]
fn back_and_forward_navigate_the_active_surface_from_one_shared_history() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let inline = preview.label_of("tab-a").unwrap();
    let pip = pip_label(&inline);
    preview.page_load(&inline, &url("http://localhost:5173/a"), true);
    preview.page_load(&inline, &url("http://localhost:5173/b"), true);
    preview.open_pip("tab-a").unwrap();

    preview.go_back("tab-a").unwrap();
    assert_eq!(
        preview.host().navigated(),
        vec![(pip.clone(), url("http://localhost:5173/a"))]
    );
    preview.page_load(&pip, &url("http://localhost:5173/a"), true);
    let state = preview.host().events(STATE_EVENT).pop().unwrap();
    assert_eq!(state["state"]["canGoBack"], false);
    assert_eq!(state["state"]["canGoForward"], true);

    preview.close_pip("tab-a").unwrap();
    assert_eq!(
        preview.host().navigated().last().cloned(),
        Some((inline.clone(), url("http://localhost:5173/a")))
    );
    preview.page_load(&inline, &url("http://localhost:5173/a"), true);
    preview.go_forward("tab-a").unwrap();
    assert_eq!(
        preview.host().navigated().last().cloned(),
        Some((inline.clone(), url("http://localhost:5173/b")))
    );
    preview.page_load(&inline, &url("http://localhost:5173/b"), true);
    let state = preview.host().events(STATE_EVENT).pop().unwrap();
    assert_eq!(state["state"]["canGoBack"], true);
    assert_eq!(state["state"]["canGoForward"], false);
}

#[test]
fn inactive_surface_loads_do_not_commit_the_shared_history() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let inline = preview.label_of("tab-a").unwrap();
    let pip = pip_label(&inline);
    preview.page_load(&inline, &url("http://localhost:5173/a"), true);
    preview.open_pip("tab-a").unwrap();

    // A late inline load while popped out records what inline will show, not a history entry.
    preview.page_load(&inline, &url("http://localhost:5173/b"), true);
    preview.page_load(&pip, &url("http://localhost:5173/c"), true);
    preview.close_pip("tab-a").unwrap();
    assert_eq!(
        preview.host().navigated().last().cloned(),
        Some((inline.clone(), url("http://localhost:5173/c")))
    );
    preview.page_load(&inline, &url("http://localhost:5173/c"), true);

    preview.go_back("tab-a").unwrap();
    assert_eq!(
        preview.host().navigated().last().cloned(),
        Some((inline.clone(), url("http://localhost:5173/a")))
    );
}

#[test]
fn page_loads_report_the_tab_state_to_the_main_webview() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();

    preview.page_load(&label, &url("http://localhost:5173/"), true);
    preview.title_changed(&label, "Home".to_string());
    preview.page_load(&label, &url("http://localhost:5173/"), false);

    let states = preview.host().events(STATE_EVENT);
    let last = states.last().unwrap();
    assert_eq!(last["tabId"], "tab-a");
    assert_eq!(last["state"]["tabId"], "tab-a");
    assert_eq!(
        last["state"]["navStatus"],
        serde_json::json!({"kind": "Success", "url": "http://localhost:5173/", "title": "Home"})
    );
    assert_eq!(last["state"]["canGoBack"], false);
    assert_eq!(last["state"]["controller"], "human");
}

#[test]
fn zoom_steps_through_the_fork_levels() {
    assert_eq!(next_zoom_level(1.0, ZoomDirection::In), 1.1);
    assert_eq!(next_zoom_level(1.0, ZoomDirection::Out), 0.9);
    assert_eq!(next_zoom_level(5.0, ZoomDirection::In), 5.0);
    assert_eq!(next_zoom_level(1.05, ZoomDirection::In), 1.1);
}

#[test]
fn find_in_page_reports_the_match_count_and_active_match() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();

    preview.find_in_page("tab-a", "needle", true, true).unwrap();
    preview
        .find_in_page("tab-a", "needle", true, false)
        .unwrap();
    preview
        .find_in_page("tab-a", "needle", false, false)
        .unwrap();
    preview
        .find_in_page("tab-a", "needle", false, false)
        .unwrap();

    let ordinals: Vec<_> = preview
        .host()
        .events(FIND_RESULT_EVENT)
        .iter()
        .map(|event| {
            assert_eq!(event["matches"], 3);
            event["activeMatchOrdinal"].as_u64().unwrap()
        })
        .collect();
    assert_eq!(ordinals, vec![1, 2, 1, 3]);
}

const PICK: &str = r#"{"type":"picked","element":{"tagName":"button","selector":"main > button","htmlPreview":"<button>Go</button>","componentName":"Toolbar","styles":"color: red;"},"rect":{"x":1,"y":2,"width":30,"height":40}}"#;

/// Waits on another thread until the tab has asked its page for a pick.
fn start_pick(preview: &Arc<Preview<FakeHost>>) -> Picking {
    use std::future::Future;
    use std::task::{Context, Waker};

    // is_picking becomes true before the host receives .pick(). Run through
    // dispatch to the first await before the test changes the active surface.
    let preview = Arc::clone(preview);
    let mut pick = Box::pin(async move { preview.pick_element("tab-a").await });
    assert!(pick
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
    tauri::async_runtime::spawn(pick)
}

#[test]
fn the_pick_channel_answers_only_a_preview_webview_that_is_picking() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();
    preview.page_load(&label, &url("http://localhost:5173/"), false);

    assert_eq!(
        scheme::receive(&preview, &label, "POST", "/pick", PICK.as_bytes()),
        PickStatus::NotPicking
    );

    let picking = start_pick(&preview);

    assert_eq!(
        scheme::receive(&preview, "main", "POST", "/pick", PICK.as_bytes()),
        PickStatus::Forbidden
    );
    assert_eq!(
        scheme::receive(&preview, &label, "POST", "/pick", b"{not json"),
        PickStatus::Malformed
    );
    assert_eq!(
        scheme::receive(&preview, &label, "POST", "/pick", PICK.as_bytes()),
        PickStatus::Accepted
    );

    let picked = tauri::async_runtime::block_on(picking)
        .unwrap()
        .unwrap()
        .expect("a picked element");
    assert_eq!(picked["submission"], "attach");
    let annotation = &picked["annotation"];
    assert_eq!(annotation["pageUrl"], "http://localhost:5173/");
    assert_eq!(annotation["elements"][0]["element"]["tagName"], "button");
    assert_eq!(
        annotation["elements"][0]["element"]["componentName"],
        "Toolbar"
    );
    assert_eq!(annotation["elements"][0]["rect"]["width"], 30.0);
    assert_eq!(annotation["regions"], serde_json::json!([]));
}

#[test]
fn a_cancelled_pick_resolves_to_nothing() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let picking = start_pick(&preview);
    preview.cancel_pick("tab-a");
    assert_eq!(
        tauri::async_runtime::block_on(picking).unwrap().unwrap(),
        None
    );
}

fn pick_with(html_preview: &str, styles: &str) -> String {
    serde_json::json!({
        "type": "picked",
        "element": {
            "tagName": "button",
            "selector": null,
            "htmlPreview": html_preview,
            "componentName": null,
            "styles": styles,
        },
        "rect": {"x": 1, "y": 2, "width": 30, "height": 40},
    })
    .to_string()
}

type Picking = tauri::async_runtime::JoinHandle<Result<Option<serde_json::Value>, String>>;

/// A loaded tab with a pick in progress.
fn picking_tab() -> (Arc<Preview<FakeHost>>, String, Picking) {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();
    preview.page_load(&label, &url("http://localhost:5173/"), false);
    let picking = start_pick(&preview);
    (preview, label, picking)
}

#[test]
fn the_pick_channel_rejects_a_body_over_the_size_cap_and_accepts_one_at_it() {
    let (preview, label, picking) = picking_tab();
    let padded = |len: usize| format!("{PICK}{}", " ".repeat(len - PICK.len()));

    let too_big = padded(scheme::MAX_BODY_BYTES + 1);
    assert_eq!(
        scheme::receive(&preview, &label, "POST", "/pick", too_big.as_bytes()),
        PickStatus::Malformed
    );
    assert!(preview.is_picking("tab-a"));

    let at_cap = padded(scheme::MAX_BODY_BYTES);
    assert_eq!(
        scheme::receive(&preview, &label, "POST", "/pick", at_cap.as_bytes()),
        PickStatus::Accepted
    );
    assert!(tauri::async_runtime::block_on(picking)
        .unwrap()
        .unwrap()
        .is_some());
}

#[test]
fn the_pick_channel_rejects_fields_over_their_caps_and_accepts_them_at_the_cap() {
    let (preview, label, picking) = picking_tab();
    let receive =
        |body: String| scheme::receive(&preview, &label, "POST", "/pick", body.as_bytes());

    assert_eq!(
        receive(pick_with(&"a".repeat(4096 + 1), "")),
        PickStatus::Malformed
    );
    assert_eq!(
        receive(pick_with("", &"a".repeat(16 * 1024 + 1))),
        PickStatus::Malformed
    );
    assert!(preview.is_picking("tab-a"));

    assert_eq!(
        receive(pick_with(&"a".repeat(4096), &"a".repeat(16 * 1024))),
        PickStatus::Accepted
    );
    assert!(tauri::async_runtime::block_on(picking)
        .unwrap()
        .unwrap()
        .is_some());
}

#[test]
fn the_pick_channel_rejects_the_wrong_method_and_path() {
    let (preview, label, picking) = picking_tab();

    assert_eq!(
        scheme::receive(&preview, &label, "GET", "/pick", PICK.as_bytes()),
        PickStatus::Malformed
    );
    assert_eq!(
        scheme::receive(&preview, &label, "POST", "/other", PICK.as_bytes()),
        PickStatus::Malformed
    );
    assert!(preview.is_picking("tab-a"));

    preview.cancel_pick("tab-a");
    tauri::async_runtime::block_on(picking).unwrap().unwrap();
}

#[test]
fn a_page_sent_cancel_resolves_the_pending_pick_to_nothing() {
    let (preview, label, picking) = picking_tab();

    assert_eq!(
        scheme::receive(
            &preview,
            &label,
            "POST",
            "/pick",
            br#"{"type":"cancelled"}"#
        ),
        PickStatus::Accepted
    );
    assert_eq!(
        tauri::async_runtime::block_on(picking).unwrap().unwrap(),
        None
    );
}

#[test]
fn pointer_events_emit_without_pending_pick_and_increment_sequence() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();

    assert_eq!(
        scheme::receive(
            &preview,
            &label,
            "POST",
            "/pick",
            br#"{"type":"pointer","phase":"move","x":12.5,"y":34.25}"#
        ),
        PickStatus::Accepted
    );
    assert_eq!(
        scheme::receive(
            &preview,
            &label,
            "POST",
            "/pick",
            br#"{"type":"pointer","phase":"click","x":100,"y":200}"#
        ),
        PickStatus::Accepted
    );

    let events = preview.host().events(POINTER_EVENT);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["tabId"], "tab-a");
    assert_eq!(events[0]["phase"], "move");
    assert_eq!(events[0]["x"], 12.5);
    assert_eq!(events[0]["y"], 34.25);
    assert_eq!(events[0]["sequence"], 1);
    assert!(events[0]["createdAt"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));

    assert_eq!(events[1]["tabId"], "tab-a");
    assert_eq!(events[1]["phase"], "click");
    assert_eq!(events[1]["x"], 100.0);
    assert_eq!(events[1]["y"], 200.0);
    assert_eq!(events[1]["sequence"], 2);
    assert!(events[1]["createdAt"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
}

#[test]
fn pointer_events_are_rate_limited_per_active_surface_including_clicks() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();
    let start = Instant::now();
    let at = |millis: u64| start + Duration::from_millis(millis);
    let pointer = |phase| scheme::Pointer {
        phase,
        x: 1.0,
        y: 2.0,
    };

    for _ in 0..(POINTER_BURST - 2) {
        assert_eq!(
            preview.deliver_pointer_at(&label, pointer(scheme::PointerPhase::Move), at(0)),
            PickStatus::Accepted
        );
    }
    for _ in 0..2 {
        assert_eq!(
            preview.deliver_pointer_at(&label, pointer(scheme::PointerPhase::Click), at(0)),
            PickStatus::Accepted
        );
    }
    assert_eq!(
        preview.deliver_pointer_at(&label, pointer(scheme::PointerPhase::Click), at(0)),
        PickStatus::RateLimited
    );
    assert_eq!(
        preview.host().events(POINTER_EVENT).len(),
        POINTER_BURST as usize
    );

    let refill_ms = POINTER_REFILL_INTERVAL.as_millis() as u64;
    assert_eq!(
        preview.deliver_pointer_at(
            &label,
            pointer(scheme::PointerPhase::Click),
            at(refill_ms - 1)
        ),
        PickStatus::RateLimited
    );
    assert_eq!(
        preview.deliver_pointer_at(&label, pointer(scheme::PointerPhase::Click), at(refill_ms)),
        PickStatus::Accepted
    );

    preview.open_pip("tab-a").unwrap();
    let pip = pip_label(&label);
    assert_eq!(
        preview.deliver_pointer_at(&pip, pointer(scheme::PointerPhase::Click), at(refill_ms)),
        PickStatus::Accepted
    );
    assert_eq!(
        preview.deliver_pointer_at(&label, pointer(scheme::PointerPhase::Click), at(refill_ms)),
        PickStatus::Forbidden
    );

    let sequences: Vec<_> = preview
        .host()
        .events(POINTER_EVENT)
        .iter()
        .map(|event| event["sequence"].as_u64().unwrap())
        .collect();
    assert_eq!(
        sequences,
        (1..=POINTER_BURST as u64 + 2).collect::<Vec<_>>()
    );
}

#[test]
fn picking_follows_the_active_surface_and_transitions_cancel_pending_picks() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let inline = preview.label_of("tab-a").unwrap();
    preview.page_load(&inline, &url("http://localhost:5173/"), false);

    let picking = start_pick(&preview);
    preview.open_pip("tab-a").unwrap();
    assert_eq!(
        tauri::async_runtime::block_on(picking).unwrap().unwrap(),
        None
    );
    let pip = pip_label(&inline);
    assert!(preview
        .host()
        .scripts()
        .iter()
        .any(|(label, script)| label == &inline && script.contains("cancelPick")));

    let picking = start_pick(&preview);
    assert!(preview
        .host()
        .scripts()
        .last()
        .is_some_and(|(label, script)| label == &pip && script.contains(".pick()")));
    assert_eq!(
        scheme::receive(&preview, &inline, "POST", "/pick", PICK.as_bytes()),
        PickStatus::Forbidden
    );
    assert_eq!(
        scheme::receive(&preview, &pip, "POST", "/pick", PICK.as_bytes()),
        PickStatus::Accepted
    );
    assert!(tauri::async_runtime::block_on(picking)
        .unwrap()
        .unwrap()
        .is_some());

    let picking = start_pick(&preview);
    preview.close_pip("tab-a").unwrap();
    assert_eq!(
        tauri::async_runtime::block_on(picking).unwrap().unwrap(),
        None
    );
}

#[test]
fn pointer_events_validate_payload_and_surface_label() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();

    assert_eq!(
        scheme::receive(
            &preview,
            "preview-999",
            "POST",
            "/pick",
            br#"{"type":"pointer","phase":"click","x":1,"y":2}"#
        ),
        PickStatus::Forbidden
    );
    for malformed in [
        br#"{"type":"pointer","phase":"hover","x":1,"y":2}"#.as_slice(),
        br#"{"type":"pointer","phase":"click","x":"1","y":2}"#.as_slice(),
        br#"{"type":"pointer","phase":"move","x":1e400,"y":2}"#.as_slice(),
        br#"{"type":"pointer","phase":"click","x":1,"y":2,"extra":true}"#.as_slice(),
    ] {
        assert_eq!(
            scheme::receive(&preview, &label, "POST", "/pick", malformed),
            PickStatus::Malformed
        );
    }
    assert!(preview.host().events(POINTER_EVENT).is_empty());

    let page_js = include_str!("page.js");
    assert!(page_js.contains("mousemove"));
    assert!(page_js.contains("click"));
    assert!(page_js.contains("type: 'pointer'"));
}

#[test]
fn pointer_events_follow_the_active_surface_through_pip_transitions() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let inline = preview.label_of("tab-a").unwrap();
    let pip = pip_label(&inline);
    let send_pointer = |label| {
        scheme::receive(
            &preview,
            label,
            "POST",
            "/pick",
            br#"{"type":"pointer","phase":"click","x":40,"y":50}"#,
        )
    };

    assert_eq!(send_pointer(&inline), PickStatus::Accepted);
    assert_eq!(send_pointer(&pip), PickStatus::Forbidden);

    preview.open_pip("tab-a").unwrap();
    assert_eq!(send_pointer(&inline), PickStatus::Forbidden);
    assert_eq!(send_pointer(&pip), PickStatus::Accepted);

    preview.close_pip("tab-a").unwrap();
    assert_eq!(send_pointer(&pip), PickStatus::Forbidden);
    assert_eq!(send_pointer(&inline), PickStatus::Accepted);

    let events = preview.host().events(POINTER_EVENT);
    assert_eq!(events.len(), 3);
    assert_eq!(events[2]["sequence"], 3);
}

#[test]
fn picture_in_picture_hides_inline_webview_restores_bounds_and_syncs_url_on_close() {
    let preview = preview();
    preview
        .create_tab(
            "tab-a",
            TabDefaults {
                zoom_factor: Some(1.25),
                incognito: true,
                ..TabDefaults::default()
            },
        )
        .unwrap();
    let label = preview.label_of("tab-a").unwrap();
    let initial_bounds = Bounds {
        x: 10.0,
        y: 20.0,
        width: 800.0,
        height: 600.0,
    };
    preview
        .set_bounds("tab-a", Some(initial_bounds.clone()), 1.0)
        .unwrap();
    preview.page_load(&label, &url("http://localhost:5173/start"), false);
    preview.title_changed(&label, "Start Page".into());

    preview.open_pip("tab-a").unwrap();
    assert!(preview.host().has_pip(&label));
    assert_eq!(preview.host().bounds(&label), None);
    let options = preview.host().pip_options(&label).unwrap();
    assert_eq!(options.tab_id, "tab-a");
    assert_eq!(options.url, Some(url("http://localhost:5173/start")));
    assert_eq!(options.title, "Start Page");
    assert!((options.zoom_factor - 1.25).abs() < f64::EPSILON);
    assert!(options.incognito);

    let last_state = preview.host().events(STATE_EVENT).pop().unwrap();
    assert_eq!(last_state["state"]["pictureInPicture"], true);

    // Updating layout bounds while popped out remembers them without showing the inline child.
    let resized_bounds = Bounds {
        x: 24.0,
        y: 48.0,
        width: 640.0,
        height: 480.0,
    };
    preview
        .set_bounds("tab-a", Some(resized_bounds.clone()), 1.0)
        .unwrap();
    assert_eq!(preview.host().bounds(&label), None);

    // Navigations in the PiP window update tab state and pointer events work from the PiP surface.
    let pip = pip_label(&label);
    preview.page_load(&pip, &url("http://localhost:5173/moved"), false);
    assert_eq!(
        scheme::receive(
            &preview,
            &pip,
            "POST",
            "/pick",
            br#"{"type":"pointer","phase":"click","x":40,"y":50}"#
        ),
        PickStatus::Accepted
    );
    assert_eq!(preview.host().events(POINTER_EVENT).len(), 1);

    preview.close_pip("tab-a").unwrap();
    assert!(!preview.host().has_pip(&label));
    assert_eq!(preview.host().bounds(&label), Some(resized_bounds));
    assert_eq!(
        preview.host().navigated(),
        vec![(label.clone(), url("http://localhost:5173/moved"))]
    );
    let last_state = preview.host().events(STATE_EVENT).pop().unwrap();
    assert_eq!(last_state["state"]["pictureInPicture"], false);
}

#[test]
fn on_pip_closed_and_close_tab_clean_up_pip_state() {
    let preview = preview();
    preview.create_tab("tab-a", TabDefaults::default()).unwrap();
    let label = preview.label_of("tab-a").unwrap();
    let bounds = Bounds {
        x: 5.0,
        y: 10.0,
        width: 500.0,
        height: 400.0,
    };
    preview
        .set_bounds("tab-a", Some(bounds.clone()), 1.0)
        .unwrap();

    preview.open_pip("tab-a").unwrap();
    assert!(preview.host().has_pip(&label));
    assert_eq!(preview.host().bounds(&label), None);

    preview.on_pip_closed("tab-a");
    assert_eq!(preview.host().bounds(&label), Some(bounds));
    let last_state = preview.host().events(STATE_EVENT).pop().unwrap();
    assert_eq!(last_state["state"]["pictureInPicture"], false);

    preview.open_pip("tab-a").unwrap();
    assert!(preview.host().has_pip(&label));
    preview.close_tab("tab-a");
    assert!(!preview.host().has_pip(&label));
    assert!(!preview.host().has_webview(&label));
}

mod ipc_scope {
    use super::super::only_application_webviews;
    use tauri::ipc::{CallbackFn, InvokeBody, InvokeError, InvokeResponse};
    use tauri::test::{mock_builder, MockRuntime, INVOKE_KEY};
    use tauri::webview::{InvokeRequest, WebviewBuilder};
    use tauri::{LogicalPosition, LogicalSize, WebviewUrl, WebviewWindowBuilder};

    #[tauri::command]
    fn ping() -> &'static str {
        "pong"
    }

    /// A call from the app's own origin, which Tauri counts as local.
    fn invoke(webview: &tauri::Webview<MockRuntime>, cmd: &str) -> Result<(), String> {
        let url = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        webview.clone().on_message(
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: url.parse().unwrap(),
                body: InvokeBody::default(),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
            Box::new(move |_webview, _cmd, response, _callback, _error| {
                sender.send(response).unwrap();
            }),
        );
        match receiver.recv().unwrap() {
            InvokeResponse::Ok(_) => Ok(()),
            InvokeResponse::Err(InvokeError(error)) => Err(error.to_string()),
        }
    }

    #[tauri::command]
    fn get_bridge_snapshot() -> &'static str {
        "snapshot"
    }

    #[test]
    fn only_registered_thread_windows_receive_the_limited_commands() {
        use crate::commands::thread_window::ThreadWindows;
        use tauri::Manager;
        let app = mock_builder()
            .manage(ThreadWindows::default())
            .invoke_handler(only_application_webviews(tauri::generate_handler![
                ping,
                get_bridge_snapshot
            ]))
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let windows = app.state::<ThreadWindows>();
        let label = windows.register_test_thread();
        let thread = WebviewWindowBuilder::new(&app, &label, WebviewUrl::default())
            .build()
            .unwrap();
        assert_eq!(invoke(thread.as_ref(), "get_bridge_snapshot"), Ok(()));
        assert!(invoke(thread.as_ref(), "ping")
            .unwrap_err()
            .contains("not allowed"));
        let fake = WebviewWindowBuilder::new(&app, "thread-window-77", WebviewUrl::default())
            .build()
            .unwrap();
        assert!(invoke(fake.as_ref(), "get_bridge_snapshot")
            .unwrap_err()
            .contains("not allowed"));
        windows.remove(&label);
        assert!(invoke(thread.as_ref(), "get_bridge_snapshot")
            .unwrap_err()
            .contains("not allowed"));
    }

    #[test]
    fn a_preview_webview_reaches_no_command() {
        let app = mock_builder()
            .invoke_handler(only_application_webviews(tauri::generate_handler![ping]))
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let main = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
            .build()
            .unwrap();
        let preview = main
            .as_ref()
            .window()
            .add_child(
                WebviewBuilder::new("preview-1", WebviewUrl::default()),
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(1.0, 1.0),
            )
            .unwrap();

        let main = main.as_ref();
        assert_eq!(invoke(main, "ping"), Ok(()));
        let refused = invoke(&preview, "ping").unwrap_err();
        assert!(refused.contains("not allowed"), "{refused}");

        let pip = WebviewWindowBuilder::new(&app, "preview-1-pip", WebviewUrl::default())
            .build()
            .unwrap();
        let refused = invoke(pip.as_ref(), "ping").unwrap_err();
        assert!(refused.contains("not allowed"), "{refused}");

        // Plugin commands meet the capabilities, which grant the main webview only.
        let refused = invoke(&preview, "plugin:event|listen").unwrap_err();
        assert!(refused.contains("not allowed"), "{refused}");
        let refused = invoke(pip.as_ref(), "plugin:event|listen").unwrap_err();
        assert!(refused.contains("not allowed"), "{refused}");
        let main_listen = invoke(main, "plugin:event|listen");
        assert!(
            !main_listen.is_err_and(|error| error.contains("not allowed")),
            "the main webview passes the capability check"
        );
    }
}
