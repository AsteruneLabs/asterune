use asterune_platform::time::{Duration, Instant};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::profiles::{SigningEntry, SigningStep};
use super::report::{SigningStamp, SigningStatus};
use crate::i18n::tr;

const DEFAULT_TIMEOUT: u64 = 300;

const OUTPUT_TAIL: usize = 4096;

pub fn find_program(command: &str) -> Option<PathBuf> {
    super::preflight::program_on_path(command)
}

pub struct Subject<'a> {
    pub artifact: &'a Path,
    pub product: &'a Path,
    pub name: &'a str,
    pub target: super::ExportTarget,
    pub version: &'a str,
    pub application_id: &'a str,
    pub build_id: &'a str,
}

pub fn run(entry: &SigningEntry, subject: &Subject<'_>) -> Vec<SigningStamp> {
    let mut stamps = Vec::new();
    for step in &entry.steps {
        let stamp = run_step(step, subject);
        let failed = stamp.status == SigningStatus::Failed;
        stamps.push(stamp);
        if failed {
            break;
        }
    }
    stamps
}

pub fn failed(stamps: &[SigningStamp]) -> Option<String> {
    let failure = stamps
        .iter()
        .find(|stamp| stamp.status == SigningStatus::Failed)?;
    let said = if failure.output.is_empty() {
        tr!("export.labels.no_tool_output")
    } else {
        failure.output.clone()
    };
    Some(match failure.exit_code {
        Some(code) => tr!(
            "export.messages.signing_step_step_failed_status_code_said",
            step = failure.step.as_str(),
            code = code,
            said = said
        ),
        None => tr!(
            "export.messages.signing_step_step_failed_said",
            step = failure.step.as_str(),
            said = said
        ),
    })
}

fn run_step(step: &SigningStep, subject: &Subject<'_>) -> SigningStamp {
    let name = step.label.clone().unwrap_or_else(|| step.command.clone());
    let arguments: Vec<String> = step
        .arguments
        .iter()
        .map(|argument| expand(argument, subject, true))
        .collect();
    let recorded: Vec<String> = step
        .arguments
        .iter()
        .map(|argument| expand(argument, subject, false))
        .collect();
    let started = Instant::now();
    let timeout = Duration::from_secs(step.timeout_seconds.unwrap_or(DEFAULT_TIMEOUT));

    let outcome = execute(&step.command, &arguments, timeout);
    let seconds = started.elapsed().as_secs_f64();
    let (status, exit_code, output) = match outcome {
        Ok((code, _)) if code == Some(0) => (SigningStatus::Signed, code, String::new()),
        Ok((code, output)) => (fail(step), code, tail(&output)),
        Err(error) => (fail(step), None, error),
    };
    SigningStamp {
        step: name,
        command: step.command.clone(),
        arguments: recorded,
        status,
        exit_code,
        seconds,
        output,
    }
}

fn fail(step: &SigningStep) -> SigningStatus {
    if step.required {
        SigningStatus::Failed
    } else {
        SigningStatus::Skipped
    }
}

fn execute(
    command: &str,
    arguments: &[String],
    timeout: Duration,
) -> Result<(Option<i32>, String), String> {
    let mut child = asterune_spawn::Child::start(
        Command::new(command).args(arguments).stdin(Stdio::null()),
        asterune_spawn::Piped {
            stdin: false,
            stdout: true,
            stderr: true,
        },
    )
    .map_err(|error| {
        tr!(
            "export.errors.failed_run_command_error",
            command = command.to_string(),
            error = error.to_string()
        )
    })?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        asterune_platform::thread::Builder::new().spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let mut bytes = Vec::new();
                let _ = pipe.read_to_end(&mut bytes);
                text = String::from_utf8_lossy(&bytes).into_owned();
            }
            text
        })
    };
    let unread = |error: std::io::Error| error.to_string();
    let out = drain(child.take_stdout()).map_err(unread)?;
    let err = drain(child.take_stderr()).map_err(unread)?;

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline || crate::tasks::current_cancelled() {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                asterune_platform::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => {
                return Err(tr!(
                    "export.errors.failed_wait_command_error",
                    command = command.to_string(),
                    error = error.to_string()
                ));
            }
        }
    };
    let mut output = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    if !stderr.is_empty() {
        if !output.is_empty() {
            output.push('\n');
        }
        output.push_str(&stderr);
    }
    match status {
        Some(status) => Ok((status.code(), output)),
        None => Err(tr!(
            "export.messages.command_timed_out_after_seconds_seconds_stopped",
            command = command,
            seconds = timeout.as_secs(),
            output = output
        )),
    }
}

fn tail(output: &str) -> String {
    let trimmed = output.trim();
    if trimmed.len() <= OUTPUT_TAIL {
        return trimmed.to_owned();
    }
    let mut start = trimmed.len() - OUTPUT_TAIL;
    while start < trimmed.len() && !trimmed.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &trimmed[start..])
}

fn expand(argument: &str, subject: &Subject<'_>, resolve_env: bool) -> String {
    let mut out = String::with_capacity(argument.len());
    let mut rest = argument;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[at..]);
            return out;
        };
        let key = &after[..end];
        rest = &after[end + 1..];
        match key.strip_prefix("env:") {
            Some(variable) => {
                if resolve_env {
                    out.push_str(&std::env::var(variable).unwrap_or_default());
                } else {
                    out.push_str(&format!("${{env:{variable}}}"));
                }
            }
            None => out.push_str(&value_of(key, subject).unwrap_or_else(|| format!("${{{key}}}"))),
        }
    }
    out.push_str(rest);
    out
}

fn value_of(key: &str, subject: &Subject<'_>) -> Option<String> {
    Some(match key {
        "artifact" => subject.artifact.display().to_string(),
        "product" => subject.product.display().to_string(),
        "name" => subject.name.to_owned(),
        "target" => subject.target.key().to_owned(),
        "version" => subject.version.to_owned(),
        "appId" => subject.application_id.to_owned(),
        "buildId" => subject.build_id.to_owned(),
        _ => return None,
    })
}

pub fn examples() -> std::collections::BTreeMap<String, SigningEntry> {
    let mut examples = std::collections::BTreeMap::new();
    examples.insert(
        "windows".to_owned(),
        SigningEntry {
            label: Some("Authenticode".to_owned()),
            steps: vec![SigningStep {
                label: Some("signtool".to_owned()),
                command: "signtool".to_owned(),
                arguments: vec![
                    "sign".into(),
                    "/fd".into(),
                    "sha256".into(),
                    "/f".into(),
                    "${env:WINDOWS_CERT_PFX}".into(),
                    "/p".into(),
                    "${env:WINDOWS_CERT_PASSWORD}".into(),
                    "/tr".into(),
                    "http://timestamp.digicert.com".into(),
                    "/td".into(),
                    "sha256".into(),
                    "${artifact}".into(),
                ],
                requires: vec!["WINDOWS_CERT_PFX".into(), "WINDOWS_CERT_PASSWORD".into()],
                timeout_seconds: None,
                required: true,
            }],
        },
    );
    examples.insert(
        "macos".to_owned(),
        SigningEntry {
            label: Some("Developer ID and notarization".to_owned()),
            steps: vec![
                SigningStep {
                    label: Some("codesign".to_owned()),
                    command: "codesign".to_owned(),
                    arguments: vec![
                        "--force".into(),
                        "--options".into(),
                        "runtime".into(),
                        "--timestamp".into(),
                        "--sign".into(),
                        "${env:APPLE_SIGNING_IDENTITY}".into(),
                        "${artifact}".into(),
                    ],
                    requires: vec!["APPLE_SIGNING_IDENTITY".into()],
                    timeout_seconds: None,
                    required: true,
                },
                SigningStep {
                    label: Some("notarize".to_owned()),
                    command: "xcrun".to_owned(),
                    arguments: vec![
                        "notarytool".into(),
                        "submit".into(),
                        "${artifact}".into(),
                        "--apple-id".into(),
                        "${env:APPLE_ID}".into(),
                        "--team-id".into(),
                        "${env:APPLE_TEAM_ID}".into(),
                        "--password".into(),
                        "${env:APPLE_NOTARY_PASSWORD}".into(),
                        "--wait".into(),
                    ],
                    requires: vec![
                        "APPLE_ID".into(),
                        "APPLE_TEAM_ID".into(),
                        "APPLE_NOTARY_PASSWORD".into(),
                    ],
                    timeout_seconds: Some(3600),
                    required: true,
                },
                SigningStep {
                    label: Some("staple".to_owned()),
                    command: "xcrun".to_owned(),
                    arguments: vec!["stapler".into(), "staple".into(), "${artifact}".into()],
                    requires: Vec::new(),
                    timeout_seconds: None,
                    required: true,
                },
            ],
        },
    );
    examples.insert(
        "linux".to_owned(),
        SigningEntry {
            label: Some("Detached signature".to_owned()),
            steps: vec![SigningStep {
                label: Some("gpg".to_owned()),
                command: "gpg".to_owned(),
                arguments: vec![
                    "--batch".into(),
                    "--yes".into(),
                    "--local-user".into(),
                    "${env:LINUX_SIGNING_KEY}".into(),
                    "--detach-sign".into(),
                    "--armor".into(),
                    "${artifact}".into(),
                ],
                requires: vec!["LINUX_SIGNING_KEY".into()],
                timeout_seconds: None,
                required: true,
            }],
        },
    );
    examples
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subject<'a>(artifact: &'a Path, product: &'a Path) -> Subject<'a> {
        Subject {
            artifact,
            product,
            name: "Tower",
            target: super::super::ExportTarget::LinuxX86_64,
            version: "1.2.3",
            application_id: "com.example.tower",
            build_id: "0123456789abcdef",
        }
    }

    #[test]
    fn signing_secret_redacted() {
        // SAFETY: a value this test owns, in a variable nothing else reads.
        unsafe { std::env::set_var(asterune_env::TEST_SIGNING_SECRET.name(), "hunter2") };
        let artifact = PathBuf::from("/tmp/Tower/Tower");
        let product = PathBuf::from("/tmp/Tower");
        let subject = subject(&artifact, &product);
        let argument = "--pass=${env:ASTERUNE_TEST_SIGNING_SECRET}";
        assert_eq!(expand(argument, &subject, true), "--pass=hunter2");
        assert_eq!(
            expand(argument, &subject, false),
            "--pass=${env:ASTERUNE_TEST_SIGNING_SECRET}"
        );

        assert_eq!(expand("${artifact}", &subject, true), "/tmp/Tower/Tower");
        assert_eq!(expand("${product}", &subject, true), "/tmp/Tower");
        assert_eq!(
            expand(
                "v${version} ${name} ${target} ${appId} ${buildId}",
                &subject,
                true
            ),
            "v1.2.3 Tower linux-x86_64 com.example.tower 0123456789abcdef"
        );
        assert_eq!(expand("${nonsense}", &subject, true), "${nonsense}");
        assert_eq!(expand("${unclosed", &subject, true), "${unclosed");
        assert_eq!(expand("plain", &subject, true), "plain");
        unsafe { std::env::remove_var(asterune_env::TEST_SIGNING_SECRET.name()) };
    }

    #[cfg(unix)]
    #[test]
    fn failed_signing_step_fails_build() {
        let artifact = PathBuf::from("/tmp");
        let subject = subject(&artifact, &artifact);
        let step = |command: &str, required: bool| SigningStep {
            label: Some(command.to_owned()),
            command: command.to_owned(),
            arguments: Vec::new(),
            requires: Vec::new(),
            timeout_seconds: Some(30),
            required,
        };
        let entry = SigningEntry {
            label: None,
            steps: vec![step("true", true), step("false", true), step("true", true)],
        };
        let stamps = run(&entry, &subject);
        assert_eq!(stamps.len(), 2, "the step after a failure was attempted");
        assert_eq!(stamps[0].status, SigningStatus::Signed);
        assert_eq!(stamps[1].status, SigningStatus::Failed);
        assert!(failed(&stamps).is_some());

        let entry = SigningEntry {
            label: None,
            steps: vec![step("false", false), step("true", true)],
        };
        let stamps = run(&entry, &subject);
        assert_eq!(stamps.len(), 2);
        assert_eq!(stamps[0].status, SigningStatus::Skipped);
        assert!(failed(&stamps).is_none());

        let entry = SigningEntry {
            label: None,
            steps: vec![step("asterune-no-such-tool", true)],
        };
        let stamps = run(&entry, &subject);
        assert_eq!(stamps[0].status, SigningStatus::Failed);
        assert!(
            stamps[0].output.contains("Failed to run"),
            "{}",
            stamps[0].output
        );
    }

    #[test]
    fn signing_examples_declare_secrets() {
        for (name, entry) in examples() {
            assert!(!entry.steps.is_empty(), "{name}");
            for step in &entry.steps {
                for argument in &step.arguments {
                    if let Some(rest) = argument.strip_prefix("${env:") {
                        let variable = rest.trim_end_matches('}');
                        assert!(
                            step.requires.iter().any(|named| named == variable),
                            "{name}: {} uses {variable} and does not declare it",
                            step.command
                        );
                    }
                }
            }
        }
    }
}
