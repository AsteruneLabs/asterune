pub mod analysis;
pub mod api;
pub mod ast;
#[cfg(test)]
mod astrux_tests;
pub mod check;
pub mod display;
pub mod edits;
pub mod env;
pub mod escapes;
pub mod features;
mod fx;
pub mod instances;
pub mod lexer;
#[cfg(test)]
mod linked_tests;
pub mod parser;
pub mod program;
#[cfg(test)]
mod repository_files;
pub mod text;
pub mod types;
pub mod workspace;

pub use analysis::{Analysis, Diagnostic, DiagnosticTag, Mode, Severity};
pub use check::{ModuleHost, NoModules, RequireFailure, build_env, check};
pub use env::GlobalEnv;
pub use instances::InstanceTree;
pub use parser::{ParseError, Parsed, parse};
pub use program::ProgramBuilder;
pub use text::{LineIndex, Position, Range, Span};
pub use types::{DocId, NodeId, TypeId};
pub use workspace::Workspace;
