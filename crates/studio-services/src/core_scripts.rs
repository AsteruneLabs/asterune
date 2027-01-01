use crate::i18n::tr;
pub use asterune_studio_document::core_scripts::*;

pub fn unified_diff(from_label: &str, from: &str, to_label: &str, to: &str) -> String {
    use crate::text_merge::{Line, diff, lines};
    if from == to {
        return String::new();
    }
    const CONTEXT: usize = 3;
    let (a, b) = (lines(from), lines(to));
    let rows = diff(&a, &b);
    let changed: Vec<bool> = rows
        .iter()
        .map(|row| !matches!(row, Line::Same(_)))
        .collect();
    let near: Vec<bool> = (0..rows.len())
        .map(|index| {
            let low = index.saturating_sub(CONTEXT);
            let high = (index + CONTEXT).min(rows.len().saturating_sub(1));
            changed[low..=high].iter().any(|flag| *flag)
        })
        .collect();
    let mut out = format!("--- {from_label}\n+++ {to_label}\n");
    let mut elided = 0usize;
    for (index, row) in rows.iter().enumerate() {
        if !near[index] {
            elided += 1;
            continue;
        }
        if elided > 0 {
            out.push_str(&unchanged(elided));
            elided = 0;
        }
        let (mark, text) = match row {
            Line::Same(text) => (' ', *text),
            Line::Left(text) => ('-', *text),
            Line::Right(text) => ('+', *text),
        };
        out.push(mark);
        out.push_str(text.strip_suffix('\n').unwrap_or(text));
        out.push('\n');
    }
    if elided > 0 {
        out.push_str(&unchanged(elided));
    }
    out
}

fn unchanged(count: usize) -> String {
    let said = tr!("shell.counts.unchanged_lines", count = count);
    format!("@@ {said} @@\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_source_diff_formats_changed_and_equal_sources() {
        let mut document = crate::StudioDocument::blank();
        let topbar = document
            .arena()
            .iter()
            .find(|node| node.name == "TopbarController")
            .unwrap()
            .id;
        document
            .set_script_property(
                topbar,
                crate::ScriptProperty::Source("return 'mine'".into()),
            )
            .unwrap();
        let diff = document.core_default_diff(topbar).unwrap();
        let text = super::unified_diff("a", &diff.current_default, "b", &diff.current);
        assert!(text.contains("+return 'mine'"), "{text}");
        assert!(super::unified_diff("a", "same\n", "b", "same\n").is_empty());
    }
}
