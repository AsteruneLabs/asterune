use super::*;
use crate::playtest::local::http_get;
use std::collections::HashSet;
use std::time::Instant;

#[test]
#[ignore = "needs built Studio/server binaries, a display and graphics adapter"]
fn playtest_replicates_scene_and_updates_to_two_clients() {
    let binaries = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug");
    let player = binaries.join(format!("asterune-studio{}", std::env::consts::EXE_SUFFIX));
    let server = binaries.join(format!("asterune-server{}", std::env::consts::EXE_SUFFIX));
    assert!(
        player.is_file() && server.is_file(),
        "build asterune-studio and asterune-server first"
    );
    let root = asterune_testkit::scratch("network-place");
    let mut project = StudioProject::create(root.join("project"), "Networked").unwrap();
    let starter = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Client)
        .unwrap()
        .id;
    let script = project
        .document_mut()
        .insert_instance(ClassId::Script, Some(starter))
        .unwrap();
    project
        .document_mut()
        .set_script_property(
            script,
            crate::ScriptProperty::Source(
                r#"
        local probe = game:GetService("Shared"):WaitForChild("DeliveryProbe", 20)
        assert(probe and probe.Value == "from the server", "live replicated value never arrived")
        print("NETWORK_DELIVERY_READY", game:GetService("Players").LocalPlayer.UserId)
    "#
                .into(),
            ),
        )
        .unwrap();
    let script = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .unwrap();
    project
        .document_mut()
        .set_script_property(
            script,
            crate::ScriptProperty::Source(
                r#"
        game:GetService("Players").PlayerAdded:Connect(function()
            task.delay(0.5, function()
                local storage = game:GetService("Shared")
                if not storage:FindFirstChild("DeliveryProbe") then
                    storage:SetAttribute("DeliveryProbe", "from the server")
                end
            end)
        end)
    "#
                .into(),
            ),
        )
        .unwrap();
    let place = root.join("networked.astx");
    fs::write(&place, project.document().to_astx_authored().unwrap()).unwrap();
    let listen = free_local_port().unwrap();
    let status = free_status_port().unwrap();
    let token = session::token();
    let mut supervisor = PlaySupervisor::default();
    supervisor
        .launch(&token, |run, _| {
            let mut command = Command::new(server);
            command
                .arg("--game")
                .arg(&place)
                .arg("--listen")
                .arg(format!("127.0.0.1:{listen}"))
                .arg("--status")
                .arg(format!("127.0.0.1:{status}"))
                .env(asterune_env::LOG_PIPE.name(), &token);
            run.spawn(command, "Server", "the server starts")?;
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                anyhow::ensure!(
                    run.poll().is_pending(),
                    "server exited before becoming ready"
                );
                if http_get(status, "/ready", Duration::from_millis(500))
                    .is_ok_and(|answer| answer.starts_with("HTTP/1.1 200"))
                {
                    break;
                }
                anyhow::ensure!(Instant::now() < deadline, "server did not become ready");
                std::thread::sleep(Duration::from_millis(50));
            }
            for index in 1..=2 {
                let mut command = Command::new(&player);
                command
                    .arg("play-internal")
                    .arg(&place)
                    .arg("Networked")
                    .arg("--connect")
                    .arg(format!("127.0.0.1:{listen}"))
                    .arg("--player")
                    .arg(format!("Client {index}"))
                    .env(asterune_env::LOG_PIPE.name(), &token)
                    .env(asterune_env::NO_CRASH_DIALOG.name(), "1")
                    .env(asterune_env::EXIT_AFTER.name(), "45");
                run.spawn(command, &format!("Client {index}"), "a client starts")?;
            }
            Ok(())
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut seen = HashSet::new();
    let mut output = Vec::new();
    while seen.len() < 2 && Instant::now() < deadline && supervisor.is_running() {
        for line in supervisor.drain_output() {
            if line.text.contains("NETWORK_DELIVERY_READY") {
                seen.insert(line.source.clone());
            }
            output.push(format!("{}: {}", line.source, line.text));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let ready = http_get(status, "/ready", Duration::from_secs(1)).unwrap();
    let status: serde_json::Value =
        serde_json::from_str(ready.split_once("\r\n\r\n").unwrap().1).unwrap();
    supervisor.stop().unwrap();
    assert_eq!(
        seen,
        HashSet::from(["Client 1".to_owned(), "Client 2".to_owned()]),
        "{}",
        output.join("\n")
    );
    assert_eq!(status["players"], 2, "both clients remain joined: {status}");
    fs::remove_dir_all(root).unwrap();
}
