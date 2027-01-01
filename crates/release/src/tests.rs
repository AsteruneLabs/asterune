use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use asterune_update::client::{Install, Updater};
use asterune_update::decide::Decision;
use asterune_update::layout;
use asterune_update::target;
use asterune_version::{Build, Channel, Updates, Version};

use super::*;

fn serve(root: PathBuf) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let target = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
            let mut range = None;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("range: bytes=") {
                    range = value.trim().trim_end_matches('-').parse::<usize>().ok();
                }
            }
            log.lock().unwrap().push(target.clone());
            let path = target.split('?').next().unwrap().trim_start_matches('/');
            let response = match std::fs::read(root.join(path)) {
                Ok(bytes) => {
                    let (status, body) = match range {
                        Some(from) if from <= bytes.len() => {
                            ("206 Partial Content", bytes[from..].to_vec())
                        }
                        _ => ("200 OK", bytes),
                    };
                    let mut out = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .into_bytes();
                    out.extend(body);
                    out
                }
                Err(_) => {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_vec()
                }
            };
            let _ = stream.write_all(&response);
        }
    });
    (address, asked)
}

fn write_app(app: &Path, version: &str) {
    std::fs::create_dir_all(app.join("assets")).unwrap();
    let studio = format!("asterune-studio{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(app.join(studio), format!("studio {version}")).unwrap();
    let big: Vec<u8> = (0..200_000u32)
        .flat_map(|n| n.wrapping_mul(2654435761).to_le_bytes())
        .collect();
    let mut changed = big.clone();
    if version != "26.1.1" {
        changed[5000..5100].fill(1);
    }
    std::fs::write(app.join("assets").join("engine.pak"), changed).unwrap();
    std::fs::write(app.join("same.txt"), "unchanged").unwrap();
}

fn archive_name(version: &str) -> String {
    let extension = if cfg!(windows) { "zip" } else { "tar.zst" };
    format!(
        "Asterune-Studio-{version}-{}.{extension}",
        target::current()
    )
}

fn package(work: &Path, assets: &Path, version: &str) -> PathBuf {
    let parent = work.join(format!("pkg-{version}"));
    let folder = parent.join("Asterune Studio");
    write_app(&folder.join(format!("app-{version}")), version);
    let launcher = if cfg!(windows) {
        "Asterune Studio.exe"
    } else {
        "asterune-studio"
    };
    std::fs::write(folder.join(launcher), "launcher").unwrap();
    layout::write(
        &folder,
        &layout::State {
            current: Version::parse(version).unwrap(),
            previous: None,
            staged: None,
            healthy: true,
            attempts: 0,
            rolled_back_from: None,
        },
    )
    .unwrap();
    std::fs::create_dir_all(assets).unwrap();
    let out = assets.join(archive_name(version));
    if cfg!(windows) {
        let tar = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/tar.exe");
        let status = std::process::Command::new(tar)
            .args(["-a", "-cf"])
            .arg(&out)
            .arg("Asterune Studio")
            .current_dir(&parent)
            .status()
            .unwrap();
        assert!(status.success());
        return out;
    }
    let encoder = zstd::stream::Encoder::new(std::fs::File::create(&out).unwrap(), 3)
        .unwrap()
        .auto_finish();
    let mut tar = tar::Builder::new(encoder);
    tar.append_dir_all("Asterune Studio", &folder).unwrap();
    tar.finish().unwrap();
    std::fs::write(
        assets.join(format!("Asterune-Studio-{version}-linux-x86_64.AppImage")),
        format!("an AppImage of {version}").repeat(64),
    )
    .unwrap();
    out
}

fn run_tool(args: &[&str]) {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    run(&args).unwrap();
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn installed_build_receives_release_delta() {
    let work = std::env::temp_dir().join(format!("asterune-release-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    run_tool(&["keygen", work.join("keys").to_str().unwrap()]);
    let secret = std::fs::read_to_string(work.join("keys").join("updates.key")).unwrap();
    // SAFETY: the only test in this binary that reads or writes it.
    unsafe { std::env::set_var(SECRET_KEY_VAR, secret) };
    let public = std::fs::read_to_string(work.join("keys").join("updates.pub")).unwrap();
    let key: &'static str = Box::leak(
        public
            .lines()
            .nth(1)
            .unwrap()
            .trim()
            .to_owned()
            .into_boxed_str(),
    );

    let served = work.join("served");
    let (address, asked) = serve(served.clone());
    let manifest = served.join("channels").join("stable.json");
    let manifest_arg = manifest.to_str().unwrap();
    for version in ["26.1.1", "26.1.2"] {
        let assets = served.join("releases").join(version);
        package(&work, &assets, version);
        let assets_arg = assets.to_str().unwrap();
        run_tool(&[
            "deltas",
            "--assets",
            assets_arg,
            "--version",
            version,
            "--manifest",
            manifest_arg,
            "--work",
            work.join("deltas").to_str().unwrap(),
        ]);
        run_tool(&[
            "manifest",
            "add",
            "--manifest",
            manifest_arg,
            "--assets",
            assets_arg,
            "--base-url",
            &format!("{address}/releases/{version}"),
            "--version",
            version,
            "--notes",
            work.join("keys").join("updates.pub").to_str().unwrap(),
        ]);
    }
    let current = target::current();
    assert!(
        served
            .join(format!(
                "releases/26.1.2/delta-26.1.1-to-26.1.2-{current}.pack"
            ))
            .is_file()
    );
    let written: asterune_update::manifest::Manifest =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    let target = written
        .latest
        .as_ref()
        .and_then(|latest| latest.target(current))
        .unwrap();
    let from = Version::parse("26.1.1").unwrap();
    assert!(target.delta(&from, "app").is_some());
    assert_eq!(
        target.delta(&from, "appimage").is_some(),
        cfg!(target_os = "linux")
    );
    run_tool(&[
        "manifest",
        "verify",
        "--manifest",
        manifest_arg,
        "--key",
        work.join("keys").join("updates.pub").to_str().unwrap(),
    ]);

    let installed = work.join("installed");
    asterune_update::client::archive::unpack(
        &served.join("releases/26.1.1").join(archive_name("26.1.1")),
        &asterune_update::client::archive::under(|part| part == "Asterune Studio", &installed),
    )
    .unwrap();
    let root = installed.clone();
    let build = Build {
        version: Version::parse("26.1.1").unwrap(),
        channel: Channel::Stable,
        full: "26.1.1",
        commit: "test",
        date: None,
        official: false,
        updates: Some(Updates {
            url: Box::leak(address.clone().into_boxed_str()),
            key,
        }),
    };
    let user = work.join("user");
    let updater = Updater::new(
        build,
        user.clone(),
        Install::Directory {
            root: root.clone(),
            version: build.version,
        },
    );
    let checked = updater.check(false).unwrap();
    assert_eq!(checked.counted, Some("dwm"));
    let Decision::Update(release) = checked.decision else {
        panic!("{:?}", checked.decision)
    };
    assert_eq!(release.version.to_string(), "26.1.2");
    assert_eq!(updater.check(false).unwrap().counted, None);
    let count_flags = asked
        .lock()
        .unwrap()
        .iter()
        .filter(|path| path.contains("count="))
        .count();
    assert_eq!(count_flags, 1);

    let never = std::sync::atomic::AtomicBool::new(false);
    let staged = updater.stage(&release, &mut |_| {}, &never).unwrap();
    assert_eq!(staged.path, layout::app_dir(&root, &release.version));
    assert!(
        !asked
            .lock()
            .unwrap()
            .iter()
            .any(|path| path.ends_with(&archive_name("26.1.2"))),
        "the delta was used, not the full download"
    );
    let (launch, _) = layout::prepare(&root).unwrap();
    assert_eq!(
        launch,
        layout::Launch::Switched {
            from: build.version,
            to: release.version
        }
    );
    let expected =
        std::fs::read(work.join("pkg-26.1.2/Asterune Studio/app-26.1.2/assets/engine.pak"))
            .unwrap();
    assert_eq!(
        std::fs::read(layout::app_dir(&root, &release.version).join("assets/engine.pak")).unwrap(),
        expected
    );

    let mut bytes = Vec::new();
    std::fs::File::open(&manifest)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    std::fs::write(
        &manifest,
        String::from_utf8(bytes)
            .unwrap()
            .replace("26.1.2", "26.1.9"),
    )
    .unwrap();
    assert!(matches!(
        updater.check(true),
        Err(asterune_update::client::Error::Verify(_))
    ));
    let _ = std::fs::remove_dir_all(&work);
}

#[test]
fn asset_filename_encodes_version_target_and_kind() {
    let parsed = assets::parse("Asterune-Studio-26.2.0-beta.1-macos-aarch64.app.tar.zst").unwrap();
    assert_eq!(
        (
            parsed.version.to_string(),
            parsed.target.as_str(),
            parsed.kind
        ),
        ("26.2.0-beta.1".to_owned(), "macos-aarch64", Kind::App)
    );
    let delta = assets::parse("delta-26.1.0-to-26.1.1-windows-x86_64.pack").unwrap();
    assert_eq!(
        delta.from.map(|from| from.to_string()).as_deref(),
        Some("26.1.0")
    );
    assert_eq!(
        assets::parse("Asterune-Studio-26.1.0-linux-x86_64-setup.exe")
            .unwrap()
            .kind,
        Kind::Installer
    );
    assert!(assets::parse("SHA256SUMS").is_none());
    assert_eq!(
        workspace_version("[workspace]\n[workspace.package]\nversion = \"26.1.0-dev\"\n"),
        Some("26.1.0-dev".to_owned())
    );
}
