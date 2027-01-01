use asterune_platform::time::Duration;
use std::path::PathBuf;

use serde_json::{Value, json};

#[derive(Clone, Debug, Default)]
pub struct TestOptions {
    pub filter: Option<String>,
    pub timeout: Option<Duration>,
    pub keep: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestOutcome {
    Passed,
    Failed,
    Skipped,
}

impl TestOutcome {
    pub fn name(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Clone, Debug)]
pub struct TestResult {
    pub file: String,
    pub name: String,
    pub outcome: TestOutcome,
    pub message: Option<String>,
    pub milliseconds: f64,
}

#[derive(Clone, Debug, Default)]
pub struct TestReport {
    pub plugin: String,
    pub name: String,
    pub specs: Vec<String>,
    pub results: Vec<TestResult>,
    pub fatal: Option<String>,
    pub output: Vec<String>,
    pub seconds: f64,
    pub kept: Option<PathBuf>,
}

impl TestReport {
    pub fn count(&self, outcome: TestOutcome) -> usize {
        self.results
            .iter()
            .filter(|result| result.outcome == outcome)
            .count()
    }

    pub fn passed(&self) -> bool {
        self.fatal.is_none() && self.count(TestOutcome::Failed) == 0
    }

    pub fn to_json(&self) -> Value {
        json!({
            "plugin": self.plugin,
            "name": self.name,
            "specs": self.specs,
            "passed": self.passed(),
            "fatal": self.fatal,
            "seconds": self.seconds,
            "counts": {
                "passed": self.count(TestOutcome::Passed),
                "failed": self.count(TestOutcome::Failed),
                "skipped": self.count(TestOutcome::Skipped),
            },
            "results": self.results.iter().map(|result| json!({
                "file": result.file,
                "name": result.name,
                "outcome": result.outcome.name(),
                "message": result.message,
                "ms": result.milliseconds,
            })).collect::<Vec<_>>(),
            "output": self.output,
        })
    }
}
