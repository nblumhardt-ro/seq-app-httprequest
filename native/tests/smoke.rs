//! Runs the WASI build under `wasmtime`, the way Seq does, against a local HTTP server.
//!
//! These need `cargo build --release --target wasm32-wasip2` to have run, and `wasmtime` on the
//! `PATH` or named by the `WASMTIME` environment variable.

use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::{Command, Output, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};

use serde_json::Value;

const MODULE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/target/wasm32-wasip2/release/httprequest.wasm"
);

const EVENT: &str =
    r#"{"@t":"2026-01-01T00:00:00.0000000Z","@mt":"Hello, {Name}!","@i":"event-1","Name":"world"}"#;

struct Request {
    line: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| &**v)
    }
}

/// Serve `500` to paths starting with `/fail`, and `200` to all others.
fn serve() -> (String, Receiver<Request>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (sender, receiver) = mpsc::channel();

    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let mut lines = reader.by_ref().lines().map(Result::unwrap);

            let line = lines.next().unwrap();
            let headers = lines
                .take_while(|header| !header.is_empty())
                .map(|header| {
                    let (name, value) = header.split_once(':').unwrap();
                    (name.to_string(), value.trim().to_string())
                })
                .collect();

            let mut request = Request {
                line,
                headers,
                body: String::new(),
            };
            let content_length = request
                .header("content-length")
                .map_or(0, |v| v.parse().unwrap());
            reader
                .by_ref()
                .take(content_length)
                .read_to_string(&mut request.body)
                .unwrap();

            let response = if request.line.contains(" /fail") {
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope"
            } else {
                "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            };
            reader.get_mut().write_all(response.as_bytes()).unwrap();

            if sender.send(request).is_err() {
                break;
            }
        }
    });

    (address, receiver)
}

/// Run the app with the sandbox arguments Seq uses, feeding it `events`.
fn run(settings: &[(&str, &str)], events: &[&str]) -> (Output, Vec<Value>) {
    let mut wasmtime = Command::new(env::var_os("WASMTIME").unwrap_or_else(|| "wasmtime".into()));
    wasmtime.args(["run", "-C", "cache=n"]);
    for (name, value) in settings {
        let name = format!("SEQ_APP_SETTING_{}", name.to_uppercase());
        wasmtime.args(["--env", &name]).env(name, value);
    }
    wasmtime.args(["-S", "http", "--", MODULE]);

    let mut app = wasmtime
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("wasmtime should be on the `PATH`, or named by `WASMTIME`");

    let mut stdin = app.stdin.take().unwrap();
    for event in events {
        writeln!(stdin, "{event}").unwrap();
    }
    drop(stdin);

    let output = app.wait_with_output().unwrap();
    let diagnostics = String::from_utf8_lossy(&output.stderr)
        .lines()
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|_| panic!("diagnostics should be CLEF: {line}"))
        })
        .collect();

    (output, diagnostics)
}

#[test]
#[ignore = "needs the release wasm32-wasip2 build, and wasmtime"]
fn events_are_sent_as_requests() {
    let (address, requests) = serve();

    let (output, diagnostics) = run(
        &[
            ("Url", &format!("http://{address}/hook?name={{Name}}")),
            ("Body", r#"{"name":"{Name}"}"#),
            ("BodyIsTemplate", "True"),
            ("MediaType", "application/json"),
            (
                "AuthenticationHeader",
                "Authorization: Basic YWxhZGRpbjpvcGVuc2VzYW1l",
            ),
            ("OtherHeaders", "X-Test-A: a\nX-Test-B: b"),
        ],
        &[EVENT, "", EVENT],
    );

    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    for _ in 0..2 {
        let request = requests.recv().unwrap();

        // Templates are echoed, not evaluated
        assert_eq!("POST /hook?name=%7BName%7D HTTP/1.1", request.line);
        assert_eq!(r#"{"name":"{Name}"}"#, request.body);
        assert_eq!(Some(&*address), request.header("Host"));
        assert_eq!(
            Some("application/json; charset=utf-8"),
            request.header("Content-Type")
        );
        assert_eq!(Some("17"), request.header("Content-Length"));
        assert_eq!(
            Some("Basic YWxhZGRpbjpvcGVuc2VzYW1l"),
            request.header("Authorization")
        );
        assert_eq!(Some("a"), request.header("X-Test-A"));
        assert_eq!(Some("b"), request.header("X-Test-B"));
    }
    assert!(requests.try_recv().is_err());
}

#[test]
#[ignore = "needs the release wasm32-wasip2 build, and wasmtime"]
fn requests_have_no_body_by_default() {
    let (address, requests) = serve();

    let (output, _) = run(
        &[("Url", &format!("http://{address}")), ("Method", "GET")],
        &[EVENT],
    );
    assert!(output.status.success());

    let request = requests.recv().unwrap();
    assert_eq!("GET / HTTP/1.1", request.line);
    assert_eq!(None, request.header("Content-Type"));
    assert_eq!(None, request.header("Content-Length"));
}

#[test]
#[ignore = "needs the release wasm32-wasip2 build, and wasmtime"]
fn failed_requests_are_reported() {
    let (address, _requests) = serve();
    let url = format!("http://{address}/fail");

    let (output, diagnostics) = run(
        &[("Url", &url), ("ExtendedErrorDiagnostics", "True")],
        &[EVENT],
    );
    assert!(output.status.success());

    let [diagnostic] = &diagnostics[..] else {
        panic!("{diagnostics:?}")
    };
    assert!(diagnostic["@t"].is_string());
    assert_eq!("Error", diagnostic["@l"]);
    assert_eq!(
        "Outbound HTTP request failed with status code {StatusCode}",
        diagnostic["@mt"]
    );
    assert_eq!(500, diagnostic["StatusCode"]);
    assert_eq!("nope", diagnostic["ResponseBody"]);
    assert_eq!(url, diagnostic["RequestUrl"]);
}

#[test]
#[ignore = "needs the release wasm32-wasip2 build, and wasmtime"]
fn invalid_settings_stop_the_app() {
    let (output, diagnostics) = run(&[("AuthenticationHeader", "Name: Value")], &[EVENT]);
    assert!(!output.status.success());

    let [diagnostic] = &diagnostics[..] else {
        panic!("{diagnostics:?}")
    };
    assert_eq!("Fatal", diagnostic["@l"]);
    assert_eq!("The `Url` setting is required.", diagnostic["Error"]);
}
