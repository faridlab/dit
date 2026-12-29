//! A run survives an interrupted wait for the answer.
//!
//! In a file of its own because it pauses the whole test process.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;

use dit_model::Expect;
use dit_morse::{run, LocalConfig, PlannedStep, Policy, RunPlan};

/// Linux ends a socket read that has a timeout with `EINTR` when the process
/// is paused and resumed. The answer is still on its way, so the run waits on.
#[test]
fn a_run_goes_on_waiting_after_its_process_was_paused_and_resumed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request).unwrap();
        // The client now waits for its answer; pause and resume it there.
        std::thread::sleep(Duration::from_millis(200));
        let pid = std::process::id();
        let paused = Command::new("sh")
            .args([
                "-c",
                &format!("kill -STOP {pid}; sleep 0.2; kill -CONT {pid}"),
            ])
            .status()
            .unwrap();
        assert!(paused.success());
        std::thread::sleep(Duration::from_millis(200));
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .unwrap();
    });

    let mut allow = LocalConfig::default();
    allow.allow("127.0.0.1");
    let plan = RunPlan {
        scenario: "health".into(),
        base_url: format!("http://127.0.0.1:{port}"),
        files: Default::default(),
        vars: Default::default(),
        steps: vec![PlannedStep {
            id: "health".into(),
            base_url: None,
            method: "GET".into(),
            path: "/health".into(),
            params: vec![],
            headers: vec![],
            query: vec![],
            body: None,
            expect: Expect {
                status: Some(200),
                json: vec![],
            },
            capture: vec![],
        }],
    };
    let outcome = run(
        &plan,
        &Policy {
            allow,
            timeout_secs: 10,
        },
    );
    assert!(outcome.passed(), "{outcome:#?}");
    server.join().unwrap();
}
