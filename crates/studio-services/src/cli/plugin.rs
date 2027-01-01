use asterune_platform::time::Duration;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::plugins::testing::{TestOptions, TestOutcome, TestReport};
use crate::plugins::validate::{Severity, Validation, validate};
use crate::plugins::{DocumentAccess, Permissions, scaffold};
use anyhow::{Result, anyhow, bail};

use super::{flag_value, required_path};

pub fn plugin(
    mut args: impl Iterator<Item = OsString>,
    run_plugin_tests: fn(&Path, &TestOptions) -> Result<TestReport>,
) -> Result<()> {
    let action = args
        .next()
        .and_then(|value| value.into_string().ok())
        .ok_or_else(|| anyhow!("plugin requires an action: validate, test, new, or types"))?;
    match action.as_str() {
        "validate" => validate_command(args),
        "test" => test_command(args, run_plugin_tests),
        "new" => new_command(args),
        "types" => types_command(args),
        other => bail!("invalid plugin action {other:?}: expected validate, test, new, or types"),
    }
}

fn folder(value: Option<OsString>) -> Result<PathBuf> {
    let path = required_path(value, "plugin directory")?;
    if !asterune_platform::fs::is_dir(&path) {
        bail!("{} is not a directory", path.display());
    }
    Ok(path)
}

fn print_validation(validation: &Validation) {
    if let Some(manifest) = &validation.manifest {
        println!(
            "{} {} ({}): {} Astra file{}, {} spec{}",
            manifest.name,
            manifest.version,
            manifest.id,
            validation.files,
            if validation.files == 1 { "" } else { "s" },
            validation.specs,
            if validation.specs == 1 { "" } else { "s" },
        );
    }
    for finding in &validation.findings {
        let place = finding
            .location()
            .map(|location| format!("{location}: "))
            .unwrap_or_default();
        println!("  {}: {place}{}", finding.severity.name(), finding.message);
    }
    let errors = validation.count(Severity::Error);
    let warnings = validation.count(Severity::Warning);
    if errors + warnings == 0 {
        println!("No problems found.");
    } else {
        println!(
            "{errors} error{}, {warnings} warning{}",
            if errors == 1 { "" } else { "s" },
            if warnings == 1 { "" } else { "s" },
        );
    }
}

fn validate_command(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let path = folder(args.next())?;
    let mut json = false;
    let mut strict = false;
    for flag in args {
        match flag.to_str() {
            Some("--json") => json = true,
            Some("--strict") => strict = true,
            other => bail!("unknown flag {other:?} for plugin validate"),
        }
    }
    let validation = validate(&path);
    if json {
        println!("{}", serde_json::to_string_pretty(&validation.to_json())?);
    } else {
        print_validation(&validation);
    }
    if !validation.passed(strict) {
        std::process::exit(1);
    }
    Ok(())
}

fn print_report(report: &TestReport) {
    let mut file = "";
    for result in &report.results {
        if result.file != file {
            file = &result.file;
            println!("{file}");
        }
        let mark = match result.outcome {
            TestOutcome::Passed => "✓",
            TestOutcome::Failed => "✗",
            TestOutcome::Skipped => "-",
        };
        let time = if result.outcome == TestOutcome::Skipped {
            String::from(" (skipped)")
        } else {
            format!(" ({:.0} ms)", result.milliseconds)
        };
        println!("  {mark} {}{time}", result.name);
        if let Some(message) = &result.message {
            for line in message.lines() {
                println!("      {line}");
            }
        }
    }
    if let Some(fatal) = &report.fatal {
        println!("Test run aborted: {fatal}");
        if !report.output.is_empty() {
            println!("Plugin output:");
            for line in report.output.iter().rev().take(20).rev() {
                println!("  {line}");
            }
        }
    }
    println!(
        "{} passed, {} failed, {} skipped ({:.1} s)",
        report.count(TestOutcome::Passed),
        report.count(TestOutcome::Failed),
        report.count(TestOutcome::Skipped),
        report.seconds
    );
    if let Some(kept) = &report.kept {
        println!(
            "Preserved scratch project and settings in {}",
            kept.display()
        );
    }
}

fn test_command(
    mut args: impl Iterator<Item = OsString>,
    run_plugin_tests: fn(&Path, &TestOptions) -> Result<TestReport>,
) -> Result<()> {
    let path = folder(args.next())?;
    let mut options = TestOptions::default();
    let mut json = false;
    let mut validate_first = true;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--filter") => {
                options.filter = Some(flag_value("--filter", args.next(), "a test name filter")?)
            }
            Some("--timeout") => {
                let seconds: u64 = flag_value("--timeout", args.next(), "seconds")?
                    .parse()
                    .map_err(|_| anyhow!("--timeout requires an integer number of seconds"))?;
                options.timeout = Some(Duration::from_secs(seconds));
            }
            Some("--keep") => options.keep = true,
            Some("--json") => json = true,
            Some("--no-validate") => validate_first = false,
            other => bail!("unknown flag {other:?} for plugin test"),
        }
    }
    if validate_first {
        let validation = validate(&path);
        if !validation.passed(false) {
            if json {
                println!("{}", serde_json::to_string_pretty(&validation.to_json())?);
            } else {
                print_validation(&validation);
                println!("Validation failed; tests not run.");
            }
            std::process::exit(1);
        }
    }
    let report = run_plugin_tests(&path, &options)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report.to_json())?);
    } else {
        println!("Testing {} ({})", report.name, report.plugin);
        print_report(&report);
    }
    if !report.passed() {
        std::process::exit(1);
    }
    Ok(())
}

fn new_command(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let parent = required_path(args.next(), "parent directory")?;
    let name = args
        .next()
        .and_then(|value| value.into_string().ok())
        .ok_or_else(|| {
            anyhow!(
                "plugin new requires a name: asterune-studio plugin new <directory> \"My Plugin\""
            )
        })?;
    let mut publisher = String::from("me");
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--publisher") => {
                publisher = flag_value("--publisher", args.next(), "a publisher name")?
            }
            other => bail!("unknown flag {other:?} for plugin new"),
        }
    }
    asterune_platform::fs::create_dir_all(&parent)?;
    let permissions = Permissions {
        document: DocumentAccess::Write,
        ..Default::default()
    };
    let (root, id) = scaffold::create(&parent, &name, &publisher, &permissions)
        .map_err(|problem| anyhow!(problem))?;
    println!("Created {name} ({id}) in {}", root.display());
    println!(
        "Run tests with: asterune-studio plugin test {}",
        root.display()
    );
    Ok(())
}

fn types_command(mut args: impl Iterator<Item = OsString>) -> Result<()> {
    let path = folder(args.next())?;
    scaffold::write_types(&path).map_err(|problem| anyhow!(problem))?;
    println!(
        "Wrote plugin API type definitions to {}",
        path.join(scaffold::api_dir()).display()
    );
    Ok(())
}
