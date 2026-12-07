use super::*;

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
        "not3code://app.t3.codes/settings".to_string(),
        "t3code-dev://app/settings".to_string(),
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
            "not3code://app/welcome?code=x#agents:m-1",
            Some("not3code://app/welcome#agents:m-1"),
        ),
        (
            "tauri://localhost/settings/providers?instanceId=w",
            Some("tauri://localhost/settings/providers?instanceId=w"),
        ),
        (
            "http://tauri.localhost/settings#secret",
            Some("http://tauri.localhost/settings"),
        ),
        // Only this app's own origins: never upstream's hosted app, its dev scheme, a web page
        // or a loopback server.
        ("https://app.t3.codes/settings", None),
        ("t3code-dev://app/settings", None),
        ("t3code://app/settings", None),
        ("http://127.0.0.1:3773/welcome", None),
        ("http://localhost:1420/settings", None),
        ("tauri://localhost:1/settings", None),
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

#[test]
fn a_chatgpt_sign_in_handoff_is_not_a_route() {
    // Any web page can launch a deep link, so the shell runs no sign-in a link asks for: the
    // fork's `auth/codex` handoff sent the OAuth code to the link's own return address.
    let request = serde_json::json!({
        "authorizationUrl": "https://auth.openai.com/api/accounts/authorize?response_type=code",
        "returnUrl": "https://app.t3.codes/settings",
        "environmentId": "env-1",
        "instanceId": "codex",
        "flowId": "flow-1",
    });
    let mut link = Url::parse("not3code://auth/codex").unwrap();
    link.query_pairs_mut()
        .append_pair("request", &request.to_string());
    assert!(classify(link.as_str()).is_err());
}
