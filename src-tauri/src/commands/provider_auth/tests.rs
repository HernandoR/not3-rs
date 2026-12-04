use super::*;
use crate::utils::free_port;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Instant;

const STATE: &str = "state-0123456789abcdef";
const CHALLENGE: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0123456";

fn authorization_url(port: u16, extra: &str) -> String {
    format!(
        "https://auth.openai.com/api/accounts/authorize?response_type=code&client_id=oaiapp_test\
         &redirect_uri=http%3A%2F%2F127.0.0.1%3A{port}%2Fauth%2Fcallback&scope=openid\
         &code_challenge={CHALLENGE}&code_challenge_method=S256&state={STATE}{extra}"
    )
}

/// Sends one raw request to the listener once it accepts; the status and the whole response.
fn send(port: u16, request_line: &str) -> (u16, String) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut stream = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => break stream,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => panic!("the listener never accepted: {error}"),
        }
    };
    write!(
        stream,
        "{request_line} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    (status, response)
}

#[test]
fn accepts_only_a_chatgpt_pkce_request_with_a_loopback_redirect() {
    let request = codex_authorization_request(&authorization_url(1455, "")).unwrap();
    assert_eq!(request.state, STATE);
    assert_eq!(
        request.redirect_uri.as_str(),
        "http://127.0.0.1:1455/auth/callback"
    );

    for bad in [
        authorization_url(1455, "").replace("auth.openai.com", "auth.example.com"),
        authorization_url(1455, "").replace("https://", "http://"),
        authorization_url(1455, "").replace("127.0.0.1", "localhost"),
        authorization_url(1455, "").replace("S256", "plain"),
        authorization_url(1455, "").replace("oaiapp_test", "someone_else"),
        authorization_url(1455, &format!("&state={STATE}")),
        authorization_url(1455, "#fragment"),
        authorization_url(1455, "").replace(STATE, "short"),
        authorization_url(0, ""),
        format!("{}&pad={}", authorization_url(1455, ""), "x".repeat(16_384)),
    ] {
        assert!(codex_authorization_request(&bad).is_err(), "{bad}");
    }
}

#[test]
fn delivers_the_matching_callback_and_drops_others() {
    let port = free_port();
    let request = codex_authorization_request(&authorization_url(port, "")).unwrap();
    let callbacks = Arc::new(ProviderAuthCallbacks::default());
    let opened = Arc::new(Mutex::new(Vec::new()));
    let flow = {
        let (callbacks, opened, request) =
            (Arc::clone(&callbacks), Arc::clone(&opened), request.clone());
        std::thread::spawn(move || {
            callbacks.receive(
                &request,
                &|url| {
                    opened.lock().unwrap().push(url.to_string());
                    true
                },
                None,
                CALLBACK_TIMEOUT,
            )
        })
    };

    let wrong_state = send(
        port,
        "GET /auth/callback?code=abc&state=other-state-0123456",
    );
    assert_eq!(wrong_state.0, 400);
    assert_eq!(
        send(port, &format!("POST /auth/callback?code=abc&state={STATE}")).0,
        400
    );
    assert_eq!(
        send(
            port,
            &format!("GET /auth/callback?code=abc&error=x&state={STATE}")
        )
        .0,
        400
    );
    assert_eq!(
        send(port, &format!("GET /elsewhere?code=abc&state={STATE}")).0,
        400
    );
    assert!(
        !flow.is_finished(),
        "a callback for another sign-in is dropped"
    );

    let (status, page) = send(port, &format!("GET /auth/callback?code=abc&state={STATE}"));
    assert_eq!(status, 200);
    assert!(page.contains("cache-control: no-store"), "{page}");
    assert_eq!(
        flow.join().unwrap().unwrap(),
        format!("http://127.0.0.1:{port}/auth/callback?code=abc&state={STATE}")
    );
    assert_eq!(*opened.lock().unwrap(), [request.authorization_url]);
    TcpListener::bind(("127.0.0.1", port)).expect("the port is free again");
}

#[test]
fn a_handoff_sends_the_browser_on_to_its_destination() {
    let port = free_port();
    let request = codex_authorization_request(&authorization_url(port, "")).unwrap();
    let callbacks = Arc::new(ProviderAuthCallbacks::default());
    let flow = {
        let (callbacks, request) = (Arc::clone(&callbacks), request.clone());
        std::thread::spawn(move || {
            callbacks.receive(
                &request,
                &|_| true,
                Some(&|callback| Ok(format!("https://app.t3.codes/settings#{}", callback.len()))),
                CALLBACK_TIMEOUT,
            )
        })
    };
    let (status, response) = send(port, &format!("GET /auth/callback?code=abc&state={STATE}"));
    assert_eq!(status, 303);
    assert!(
        response.contains("location: https://app.t3.codes/settings#"),
        "{response}"
    );
    assert!(flow.join().unwrap().is_ok());
}

#[test]
fn a_cancelled_or_expired_sign_in_fails_and_frees_its_port() {
    let port = free_port();
    let request = codex_authorization_request(&authorization_url(port, "")).unwrap();
    let callbacks = Arc::new(ProviderAuthCallbacks::default());
    let flow = {
        let (callbacks, request) = (Arc::clone(&callbacks), request.clone());
        std::thread::spawn(move || callbacks.receive(&request, &|_| true, None, CALLBACK_TIMEOUT))
    };
    assert_eq!(send(port, "GET /elsewhere").0, 400);
    let second = callbacks.receive(&request, &|_| true, None, CALLBACK_TIMEOUT);
    assert!(second.unwrap_err().contains("already open"));

    callbacks.cancel(STATE);
    assert!(flow.join().unwrap().unwrap_err().contains("cancelled"));
    TcpListener::bind(("127.0.0.1", port)).expect("the port is free again");

    let expired = callbacks.receive(&request, &|_| true, None, Duration::from_millis(200));
    assert!(expired.unwrap_err().contains("expired"));
    let unopened = callbacks.receive(&request, &|_| false, None, CALLBACK_TIMEOUT);
    assert!(unopened.unwrap_err().contains("browser"));
}

#[test]
fn a_port_in_use_is_named() {
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let request = codex_authorization_request(&authorization_url(port, "")).unwrap();
    let error = ProviderAuthCallbacks::default()
        .receive(&request, &|_| true, None, CALLBACK_TIMEOUT)
        .unwrap_err();
    assert!(error.contains("in use"), "{error}");
}
