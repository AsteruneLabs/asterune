use super::*;

#[test]
fn clients_wait_for_server_ready() {
    let port = free_status_port().expect("a free port");
    let refusal = wait_until_ready(port, Duration::from_millis(300), || Ok(()))
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("did not become ready"), "{refusal}");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming().take(1).flatten() {
            let mut stream = stream;
            let mut asked = [0u8; 256];
            let _ = stream.read(&mut asked);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    wait_until_ready(port, Duration::from_secs(5), || Ok(()))
        .expect("a server that says it is ready");
}

#[test]
fn readiness_reports_server_exit_instead_of_waiting_for_deadline() {
    let telemetry = super::super::output::Telemetry::default();
    let mut run = Run::new(telemetry.begin("readiness").unwrap());
    #[cfg(windows)]
    let command = {
        let mut command = Command::new("cmd");
        command.args(["/C", "exit 1"]);
        command
    };
    #[cfg(not(windows))]
    let command = {
        let mut command = Command::new("sh");
        command.args(["-c", "exit 1"]);
        command
    };
    run.spawn(command, "Server", "server fixture should launch")
        .unwrap();
    let error = run
        .wait_for_server(free_status_port().unwrap(), Duration::from_secs(10))
        .unwrap_err()
        .to_string();
    assert!(error.contains("exited before becoming ready"), "{error}");
}

#[cfg(not(windows))]
#[test]
fn server_alone_restarts_without_client() {
    let telemetry = super::super::output::Telemetry::default();
    let mut run = Run::new(telemetry.begin("server-alone").unwrap());
    let mut command = Command::new("sleep");
    command.arg("30");
    run.relaunch
        .push(super::super::run::Relaunch::of(&command, "Server"));
    run.spawn(command, "Server", "server fixture should launch")
        .unwrap();
    let built = super::super::native::NativeExecutables {
        server: Some(std::path::PathBuf::from("sleep")),
        ..Default::default()
    };
    run.restart_native(&built, std::path::Path::new("snapshot"))
        .expect("the server restarts with no client to start");
    assert!(run.has("Server"));
    run.stop().unwrap();
}

#[test]
fn debugger_distinguishes_rust_and_astra_breakpoints() {
    let rust = 1u64 << 62 | 7;
    assert!(rust_breakpoints_set(Some(&format!(
        r#"{{"breakpoints":{{"{rust}":[{{"line":3}}]}}}}"#
    ))));
    assert!(!rust_breakpoints_set(Some(
        r#"{"breakpoints":{"7":[{"line":3}]}}"#
    )));
    assert!(!rust_breakpoints_set(Some(&format!(
        r#"{{"breakpoints":{{"{rust}":[]}}}}"#
    ))));
    assert!(!rust_breakpoints_set(None));
}

#[cfg(not(windows))]
#[test]
fn waiting_clients_start_once_server_is_ready() {
    let telemetry = super::super::output::Telemetry::default();
    let mut run = Run::new(telemetry.begin("waiting").unwrap());
    let mut server = Command::new("sleep");
    server.arg("30");
    run.spawn(server, "Server", "server fixture should launch")
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    run.status = Some(listener.local_addr().unwrap().port());
    let mut client = Command::new("sleep");
    client.arg("30");
    run.waiting_clients = Some(vec![(client, "Client".to_owned())]);
    drop(listener);
    run.start_waiting_clients().unwrap();
    assert!(!run.has("Client"));
    let listener = std::net::TcpListener::bind(("127.0.0.1", run.status.unwrap())).unwrap();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming().take(1).flatten() {
            let mut stream = stream;
            let _ = stream.read(&mut [0u8; 256]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !run.has("Client") && std::time::Instant::now() < deadline {
        run.start_waiting_clients().unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        run.has("Client"),
        "the client starts once the server is ready"
    );
    run.stop().unwrap();
}

#[test]
fn untrusted_playtest_reports_trust_requirement() {
    let state = asterune_testkit::scratch("playtest-untrusted");
    crate::session::pin_state_for_test(Some(state.join("state")));
    let project = StudioProject::create(state.join("Orbs"), "Orbs").unwrap();
    assert_eq!(untrusted_flag(&project), Some("--untrusted"));
    crate::code::trust::trust(project.root()).unwrap();
    assert_eq!(untrusted_flag(&project), None);
    crate::session::pin_state_for_test(None);
}
