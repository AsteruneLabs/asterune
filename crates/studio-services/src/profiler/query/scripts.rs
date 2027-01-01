use super::*;

pub(super) fn scripts(analysis: &Analysis) -> Scripts {
    let n = analysis.frames().len().max(1) as f64;
    let data = analysis.scripts();
    let all = data.total.max(1e-9);
    let scripts = data
        .scripts
        .iter()
        .map(|script| ScriptRow {
            source: script.source.clone(),
            own: ms(script.own),
            total: ms(script.total),
            native: ms(script.native),
            share: round(script.own / all),
            total_share: round(script.total / all),
            per_frame: ms(script.own / n),
            hottest: script.hottest.as_ref().map(|function| HotFunction {
                name: function.name.clone(),
                line: function.line,
            }),
        })
        .collect();
    let lines = data
        .lines
        .iter()
        .take(60)
        .map(|line| LineRow {
            source: line.source.to_owned(),
            line: line.line,
            function_name: line.function.to_owned(),
            ms: ms(line.micros),
            per_frame: ms(line.micros / n),
            share: round(line.micros / all),
        })
        .collect();
    Scripts {
        scripts,
        lines,
        total_ms: ms(all),
        per_frame: ms(all / n),
        frames: analysis.frames().len(),
    }
}

pub(super) fn scopes(analysis: &Analysis) -> Scopes {
    let n = analysis.frames().len().max(1) as f64;
    let cpu = (analysis
        .frames()
        .iter()
        .map(|frame| f64::from(frame.wire.cpu))
        .sum::<f64>()
        / n)
        .max(1e-9);
    let rows = analysis
        .scopes()
        .iter()
        .map(|scope| ScopeRow {
            label: scope.label.to_owned(),
            total: ms(scope.total),
            per_frame: ms(scope.total / n),
            per_call: ms(scope.total / scope.calls.max(1) as f64),
            calls: scope.calls,
            calls_per_frame: round(scope.calls as f64 / n),
            frames: scope.frames,
            max: ms(scope.max),
            share: round(scope.total / n / 1000.0 / cpu),
        })
        .collect();
    Scopes {
        rows,
        frames: analysis.frames().len(),
    }
}
