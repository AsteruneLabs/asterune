use std::path::Path;
use std::sync::Arc;

use crate::analysis::DeclKind;
use crate::ast::{Expr, Visitor, walk_block};
use crate::types::{ANY, ERROR};
use crate::{DocId, Mode, ProgramBuilder, Workspace, api, escapes};

fn packages() -> (ProgramBuilder, Vec<(String, DocId)>) {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../engine/assets/scripts");
    let mut builder = ProgramBuilder::new();
    let shared = builder.folder(builder.root(), "Shared", "Shared");
    let packages = builder.folder(shared, "Asterune", "Folder");
    let mut astrux = Vec::new();
    for (directory, name) in [("runtime", "Runtime"), ("astrux", "Astrux")] {
        let path = assets.join(directory);
        let module = path.join("init.astra");
        let source = std::fs::read_to_string(&module).unwrap();
        let doc = builder.script(
            packages,
            name,
            "ModuleScript",
            &module.to_string_lossy(),
            &source,
        );
        builder.package(&format!("@asterune/{directory}"), doc);
        let parent = builder.node_of(doc);
        if name == "Astrux" {
            astrux.push((name.to_owned(), doc));
        }
        let mut modules: Vec<_> = std::fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        modules.sort();
        for module in modules {
            let file = module.file_name().unwrap().to_str().unwrap();
            let Some(leaf) = file.strip_suffix(".astra") else {
                continue;
            };
            if leaf == "init" || leaf.ends_with(".spec") {
                continue;
            }
            let source = std::fs::read_to_string(&module).unwrap();
            let doc = builder.script(
                parent,
                leaf,
                "ModuleScript",
                &module.to_string_lossy(),
                &source,
            );
            if name == "Astrux" && leaf != "Legacy" {
                astrux.push((leaf.to_owned(), doc));
            }
        }
    }
    (builder, astrux)
}

fn inferred_escapes(analysis: &crate::Analysis) -> Vec<String> {
    struct Finder<'a>(&'a crate::Analysis, Vec<String>);
    impl Visitor for Finder<'_> {
        fn expr(&mut self, expr: &Expr) -> bool {
            let analysis = self.0;
            let ty = analysis.expr_type(expr.id);
            if ty == ANY || ty == ERROR {
                let at = analysis.parsed.lines.position(expr.span.start);
                let source = &analysis.source[expr.span.start as usize..expr.span.end as usize];
                self.1.push(format!(
                    "{}:{} {} {source}",
                    at.line + 1,
                    at.column + 1,
                    if ty == ANY { "any" } else { "error" }
                ));
            }
            true
        }
    }
    let mut found = Finder(analysis, Vec::new());
    walk_block(&mut found, &analysis.parsed.chunk.block);
    for decl in &analysis.decls {
        if matches!(decl.ty, ANY | ERROR)
            && !matches!(decl.kind, DeclKind::TypeAlias | DeclKind::Generic)
        {
            let at = analysis.parsed.lines.position(decl.span.start);
            found.1.push(format!(
                "{}:{} untyped binding {}",
                at.line + 1,
                at.column + 1,
                decl.name
            ));
        }
    }
    found.1
}

fn problems(workspace: &Workspace, doc: DocId) -> Vec<String> {
    let analysis = workspace.analysis(doc).unwrap();
    analysis
        .diagnostics
        .iter()
        .map(|problem| {
            let at = analysis.parsed.lines.position(problem.span.start);
            format!(
                "{}:{} {}: {}",
                at.line + 1,
                at.column + 1,
                problem.code,
                problem.message
            )
        })
        .collect()
}

#[test]
fn astrux_passes_strict_type_check() {
    let (builder, astrux) = packages();
    let workspace = builder.build(Arc::new(api::engine_env()));
    let mut found = Vec::new();
    for (name, doc) in astrux {
        let analysis = workspace.analysis(doc).unwrap();
        assert_eq!(analysis.mode, Mode::Strict, "{name}");
        for problem in problems(&workspace, doc) {
            found.push(format!("{name}:{problem}"));
        }
        for problem in inferred_escapes(&analysis) {
            found.push(format!("{name}:{problem}"));
        }
        for (span, escape) in escapes::escapes(&analysis.parsed) {
            let at = analysis.parsed.lines.position(span.start);
            found.push(format!(
                "{name}:{}:{} {}",
                at.line + 1,
                at.column + 1,
                escape.code()
            ));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn astrux_components_keep_own_props_types() {
    let (mut builder, _) = packages();
    let spec = builder.script(
        builder.root(),
        "Setup",
        "ModuleScript",
        "astrux_setup.astra",
        include_str!("../../scripting/src/scripting/packages/astrux_setup.astra"),
    );
    let bad = builder.script(
        builder.root(),
        "BadProps",
        "ModuleScript",
        "astrux_bad_props.astra",
        r#"--!strict
local Astrux = require("@asterune/astrux")
type Props = { read text: string }
local Label = Astrux.view<<Props>>("Label", function(props)
    return Astrux.h("TextLabel", { Text = props.text })
end)
Label({ text = 10 })
Astrux.h(Label, { text = "hello" })
Astrux.h("Frame", nil, { function() end })
"#,
    );
    let workspace = builder.build(Arc::new(api::engine_env()));
    let good = problems(&workspace, spec);
    assert!(good.is_empty(), "{}", good.join("\n"));

    let mut bad = problems(&workspace, bad);
    bad.sort();
    for line in 7..=9 {
        assert!(
            bad.iter().any(|diagnostic| {
                diagnostic.starts_with(&format!("{line}:")) && diagnostic.contains("type-mismatch")
            }),
            "{bad:?}"
        );
    }
}
