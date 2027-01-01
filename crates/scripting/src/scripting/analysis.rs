use asterune_runtime::layout::check::{ScriptSyntax, SyntaxError};

inventory::submit! {
    ScriptSyntax(|source| {
        analyze_script_source(source)
            .into_iter()
            .map(|error| SyntaxError { line: error.line + 1, message: error.message })
            .collect()
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScriptSyntaxDiagnostic {
    pub line: usize,
    pub message: String,
    pub incomplete_input: bool,
}

pub fn analyze_script_source(source: &str) -> Vec<ScriptSyntaxDiagnostic> {
    match mlua::Compiler::new().compile(source) {
        Ok(_) => Vec::new(),
        Err(mlua::Error::SyntaxError {
            message,
            incomplete_input,
        }) => vec![parse_syntax_error(message, incomplete_input)],
        Err(error) => vec![ScriptSyntaxDiagnostic {
            line: 0,
            message: error.to_string(),
            incomplete_input: false,
        }],
    }
}

fn parse_syntax_error(message: String, incomplete_input: bool) -> ScriptSyntaxDiagnostic {
    let message = message.trim().to_owned();
    let (line, message) = message
        .split_once(':')
        .and_then(|(line, detail)| line.trim().parse::<usize>().ok().map(|line| (line, detail)))
        .map_or((0, message.as_str()), |(line, detail)| {
            (line.saturating_sub(1), detail.trim())
        });
    ScriptSyntaxDiagnostic {
        line,
        message: message.to_owned(),
        incomplete_input,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiler_analysis_locates_errors() {
        assert!(analyze_script_source("local value: number = 3\nreturn value").is_empty());
        let diagnostics = analyze_script_source("local ok = true\nlocal = broken");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].line, 1);
        assert!(!diagnostics[0].message.is_empty());
    }

    #[test]
    fn compiler_analysis_marks_incomplete_input() {
        let diagnostics = analyze_script_source("if true then\n");
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].incomplete_input);
    }
}
