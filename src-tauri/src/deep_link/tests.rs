use super::*;

const STATE: &str = "state-0123456789abcdef";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize?response_type=code\
     &client_id=oaiapp_test&redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback\
     &scope=openid&code_challenge=abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0123456\
     &code_challenge_method=S256&state=state-0123456789abcdef";

fn handoff(return_url: &str) -> Handoff {
    Handoff {
        authorization_url: AUTHORIZE.to_string(),
        return_url: return_url.to_string(),
        environment_id: "env-1".to_string(),
        instance_id: "codex".to_string(),
        flow_id: "flow-1".to_string(),
    }
}

fn handoff_link(handoff: &Handoff) -> String {
    let request = serde_json::json!({
        "authorizationUrl": handoff.authorization_url,
        "returnUrl": handoff.return_url,
        "environmentId": handoff.environment_id,
        "instanceId": handoff.instance_id,
        "flowId": handoff.flow_id,
    });
    let mut url = Url::parse("not3code://auth/codex").unwrap();
    url.query_pairs_mut()
        .append_pair("request", &request.to_string());
    url.to_string()
}

#[test]
fn routes_each_known_host() {
    assert!(matches!(
        classify("not3code://open?path=%2Fhome%2Fme%2Fsrc"),
        Ok(Link::Open(_))
    ));
    for app in [
        "not3code://new?prompt=hi",
        "not3code://threads/env/thread-1",
        "not3code://pair?url=https%3A%2F%2Fexample.com",
    ] {
        assert_eq!(classify(app), Ok(Link::App(app.to_string())));
    }
    assert_eq!(
        classify("not3code://app/settings/providers?instanceId=work&code=secret#x"),
        Ok(Link::Resume(
            "/settings/providers?instanceId=work".to_string()
        ))
    );
    assert_eq!(
        classify("not3code://app/welcome?code=secret#agents:machine-id"),
        Ok(Link::Resume("/welcome#agents:machine-id".to_string()))
    );
    let expected = handoff("https://app.t3.codes/settings/providers?instanceId=codex");
    assert_eq!(
        classify(&handoff_link(&expected)),
        Ok(Link::CodexHandoff(expected))
    );
}

#[test]
fn rejects_other_schemes_unknown_hosts_and_long_links() {
    for rejected in [
        "https://app.t3.codes/new".to_string(),
        "t3code://new".to_string(),
        "not3code://settings".to_string(),
        "not3code://open".to_string(),
        "not3code://app/threads/x".to_string(),
        "not3code://app/welcome/../threads".to_string(),
        "not3code://auth/other".to_string(),
        handoff_link(&handoff("https://attacker.example/settings")),
        handoff_link(&Handoff {
            authorization_url: AUTHORIZE.replace("oaiapp_test", "someone"),
            ..handoff("https://app.t3.codes/settings")
        }),
        format!("not3code://new?prompt={}", "x".repeat(MAX_LINK_BYTES)),
    ] {
        assert!(classify(&rejected).is_err(), "{rejected}");
    }
}

#[test]
fn the_return_check_matches_the_web_app() {
    for (input, expected) in [
        (
            "not3code://app/settings/providers?instanceId=work&code=secret",
            Some("not3code://app/settings/providers?instanceId=work"),
        ),
        (
            "http://127.0.0.1:3773/welcome?code=x#agents:m-1",
            Some("http://127.0.0.1:3773/welcome#agents:m-1"),
        ),
        (
            "https://app.t3.codes/settings#secret",
            Some("https://app.t3.codes/settings"),
        ),
        (
            "tauri://localhost/settings/providers?instanceId=w",
            Some("tauri://localhost/settings/providers?instanceId=w"),
        ),
        ("not3code://attacker/welcome", None),
        ("https://attacker.example/welcome", None),
        ("http://user:pw@127.0.0.1/settings", None),
        ("not3code://app/new", None),
    ] {
        assert_eq!(
            provider_auth_return_url(input).map(String::from).as_deref(),
            expected,
            "{input}"
        );
    }
}

#[test]
fn the_delivery_carries_the_callback_in_the_fragment_only() {
    let handoff = handoff("https://app.t3.codes/welcome?x=1#agents:m-1");
    let callback = format!("http://127.0.0.1:1455/auth/callback?code=abc&state={STATE}");
    let delivered = Url::parse(&delivery_url(&handoff, &callback).unwrap()).unwrap();
    assert_eq!(
        delivered.origin().ascii_serialization(),
        "https://app.t3.codes"
    );
    assert_eq!(delivered.path(), "/welcome");
    assert_eq!(delivered.query(), None);
    let fragment = delivered.fragment().unwrap();
    let encoded = fragment.strip_prefix("codex-auth=").unwrap();
    let decoded: serde_json::Value = serde_json::from_str(
        &percent_encoding::percent_decode_str(encoded)
            .decode_utf8()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        decoded,
        serde_json::json!({
            "environmentId": "env-1",
            "instanceId": "codex",
            "flowId": "flow-1",
            "callbackUrl": callback,
            "returnHash": "#agents:m-1",
        })
    );

    let other = callback.replace(STATE, "other-state-0123456");
    assert!(delivery_url(&handoff, &other).is_err());
}

#[test]
fn a_resumed_page_opens_on_the_webviews_own_origin() {
    for (current, expected) in [
        (
            "tauri://localhost/",
            "tauri://localhost/settings?instanceId=w",
        ),
        (
            "http://tauri.localhost/threads/x",
            "http://tauri.localhost/settings?instanceId=w",
        ),
        (
            "http://localhost:1420/welcome",
            "http://localhost:1420/settings?instanceId=w",
        ),
    ] {
        let target = webview_target(&Url::parse(current).unwrap(), "/settings?instanceId=w");
        assert_eq!(target.map(String::from).as_deref(), Some(expected));
    }
}
