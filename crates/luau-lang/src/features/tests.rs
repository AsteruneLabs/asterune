use std::sync::Arc;

use super::*;
use crate::instances::InstanceTree;
use crate::types::DocId;
use crate::workspace::Workspace;
use crate::{check, parser};

const DEFS: &str = include_str!("../../testdata/test.d.astra");

const MAIN: DocId = DocId(1);
const UTIL: DocId = DocId(2);

fn open(source: &str) -> (Workspace, u32) {
    let marker = if source.contains('¦') { "¦" } else { "|" };
    let caret = source.find(marker).expect("a caret marker") as u32;
    let text = source.replacen(marker, "", 1);
    let env = Arc::new(check::build_env(&[("test.d.astra", DEFS)]));
    let mut workspace = Workspace::new(env);
    let mut tree = InstanceTree::new();
    let game = tree.add(1, "Game", "DataModel", None);
    let space = tree.add(2, "World", "World", Some(game));
    tree.add(3, "Baseplate", "Part", Some(space));
    tree.add(4, "Spawn", "Part", Some(space));
    let storage = tree.add(5, "Shared", "Shared", Some(game));
    let util = tree.add(6, "Util", "ModuleScript", Some(storage));
    let main = tree.add(7, "Main", "ModuleScript", Some(storage));
    tree.set_document(util, UTIL);
    tree.set_document(main, MAIN);
    workspace.set_tree(tree);
    workspace.set_document(
        UTIL,
        "Util",
        "local Util = {}\n--- Doubles a number.\nfunction Util.double(x: number): number\n\treturn x * 2\nend\nUtil.version = 3\nreturn Util\n",
    );
    workspace.set_document(MAIN, "Main", &text);
    (workspace, caret)
}

fn labels(completions: &completion::Completions) -> Vec<String> {
    completions
        .items
        .iter()
        .map(|item| item.label.clone())
        .collect()
}

#[test]
fn completes_class_members_after_dot() {
    let (workspace, caret) = open("local part = Instance.new('Part')\npart.|");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let names = labels(&found);
    assert_eq!(found.context, "member");
    assert!(names.contains(&"Anchored".to_owned()), "{names:?}");
    assert!(names.contains(&"Touched".to_owned()), "inherited events");
    assert!(!names.contains(&"Destroy".to_owned()), "methods need ':'");
    let anchored = found
        .items
        .iter()
        .find(|item| item.label == "Anchored")
        .unwrap();
    assert_eq!(anchored.kind, completion::CompletionKind::Property);
    assert_eq!(anchored.detail.as_deref(), Some("boolean"));
}

#[test]
fn completes_methods_after_colon() {
    let (workspace, caret) = open("local part = Instance.new('Part')\npart:Fi|");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let names = labels(&found);
    assert_eq!(found.context, "method");
    assert!(names.contains(&"FindFirstChild".to_owned()), "{names:?}");
    assert!(!names.contains(&"Anchored".to_owned()));
    let item = found
        .items
        .iter()
        .find(|item| item.label == "FindFirstChild")
        .unwrap();
    assert_eq!(item.insert, "FindFirstChild($0)");
    assert_eq!(found.start, caret - 2, "replaces what was typed");
}

#[test]
fn completes_children_of_place_instances() {
    let (workspace, caret) = open("local plate = world.|\nprint(plate)");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let names = labels(&found);
    assert!(names.contains(&"Baseplate".to_owned()), "{names:?}");
    assert!(names.contains(&"Gravity".to_owned()));
    let child = found
        .items
        .iter()
        .find(|item| item.label == "Baseplate")
        .unwrap();
    assert_eq!(child.kind, completion::CompletionKind::Child);
    assert_eq!(child.class.as_deref(), Some("Part"));
    assert!(
        names.iter().position(|n| n == "Baseplate") < names.iter().position(|n| n == "Gravity"),
        "children first"
    );
}

#[test]
fn completes_names_in_scope() {
    let (workspace, caret) = open(
        "local alpha = 1\nlocal function beta(x: number) return x end\nlocal gamma = alpha + beta(|)",
    );
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let names = labels(&found);
    assert_eq!(found.context, "name");
    assert!(names.contains(&"alpha".to_owned()));
    assert!(names.contains(&"beta".to_owned()));
    assert!(
        !names.contains(&"gamma".to_owned()),
        "not visible inside its own initializer"
    );
    assert!(names.contains(&"print".to_owned()));
    assert!(names.contains(&"local".to_owned()), "keywords");
    assert!(
        names.iter().position(|n| n == "alpha") < names.iter().position(|n| n == "print"),
        "locals before globals"
    );
}

#[test]
fn completes_services_with_import() {
    let (workspace, caret) = open("--!strict\nlocal x = Pla|");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let players = found
        .items
        .iter()
        .find(|item| item.label == "Players")
        .expect("the Players service");
    assert_eq!(players.kind, completion::CompletionKind::Service);
    assert_eq!(players.edits.len(), 1);
    assert_eq!(players.edits[0].start, 10, "after the --!strict line");
    assert!(
        players.edits[0]
            .text
            .contains("game:GetService(\"Players\")")
    );
}

#[test]
fn completes_string_arguments_of_known_functions() {
    let (workspace, caret) = open("local s = game:GetService(\"Pl|\")");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    assert_eq!(found.context, "string");
    assert!(labels(&found).contains(&"Players".to_owned()));
    let (workspace, caret) = open("local p = Instance.new('|')");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let names = labels(&found);
    assert!(
        names.contains(&"Part".to_owned()) && !names.contains(&"BasePart".to_owned()),
        "creatable only: {names:?}"
    );
    let (workspace, caret) = open("local c = world:WaitForChild('|')");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    assert_eq!(
        labels(&found),
        vec!["Baseplate".to_owned(), "Spawn".to_owned()]
    );
}

#[test]
fn completes_types_in_annotations() {
    let (workspace, caret) = open("type Point = { x: number }\nlocal p: Po|");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let names = labels(&found);
    assert_eq!(found.context, "type");
    assert!(
        names.contains(&"Point".to_owned())
            && names.contains(&"number".to_owned())
            && names.contains(&"Part".to_owned()),
        "{names:?}"
    );
    let (workspace, caret) = open("local m: Enum.|");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    assert_eq!(labels(&found), vec!["Material".to_owned()]);
}

#[test]
fn completes_module_members_across_scripts() {
    let (workspace, caret) = open("local Util = require(script.Parent.Util)\nUtil.|");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let names = labels(&found);
    assert!(
        names.contains(&"double".to_owned()) && names.contains(&"version".to_owned()),
        "{names:?}"
    );
    let double = found
        .items
        .iter()
        .find(|item| item.label == "double")
        .unwrap();
    assert_eq!(double.documentation.as_deref(), Some("Doubles a number."));
}

#[test]
fn completion_skips_comments_and_new_identifiers() {
    let (workspace, caret) = open("-- part.|");
    assert!(completion::complete(&workspace, MAIN, caret).is_none());
    let (workspace, caret) = open("local na|");
    assert!(completion::complete(&workspace, MAIN, caret).is_none());
}

#[test]
fn hovers_show_types_and_docs() {
    let (workspace, caret) = open("--- The plate.\nlocal pl|ate = world.Baseplate");
    let hover = hover::hover(&workspace, MAIN, caret).expect("a hover");
    assert_eq!(hover.code, "local plate: Part");
    assert_eq!(hover.documentation.as_deref(), Some("The plate."));
    assert_eq!(hover.path.as_deref(), Some("game.World.Baseplate"));

    let (workspace, caret) = open("local p = Instance.new('Part')\np:Destr|oy()");
    let hover = hover::hover(&workspace, MAIN, caret).expect("a hover");
    assert_eq!(hover.kind, "method");
    assert_eq!(hover.code, "function Part:Destroy()");

    let (workspace, caret) = open("local p = Instance.new('Part')\nprint(p.Cla|ssName)");
    let hover = hover::hover(&workspace, MAIN, caret).expect("a hover");
    assert_eq!(hover.code, "Part.ClassName: string");
    assert!(hover.tags.contains(&"read-only".to_owned()));

    let (workspace, caret) =
        open("local Util = require(script.Parent.Util)\nprint(Util.dou|ble(2))");
    let hover = hover::hover(&workspace, MAIN, caret).expect("a hover");
    assert_eq!(hover.code, "function Util.double(x: number): number");
    assert_eq!(hover.documentation.as_deref(), Some("Doubles a number."));
}

#[test]
fn signature_help_tracks_argument() {
    let (workspace, caret) =
        open("local function add(a: number, b: number): number return a + b end\nadd(1, |");
    let help = signature::signature_help(&workspace, MAIN, caret).expect("help");
    assert_eq!(
        help.signatures[0].label,
        "add(a: number, b: number): number"
    );
    assert_eq!(help.active_parameter, 1);
    let (workspace, caret) = open("local p = Instance.new('Part')\np:FindFirstChild(|)");
    let help = signature::signature_help(&workspace, MAIN, caret).expect("help");
    assert_eq!(
        help.signatures[0].label,
        "FindFirstChild(name: string, recursive: boolean?): Instance?"
    );
    assert_eq!(help.active_parameter, 0);
}

#[test]
fn definitions_and_references() {
    let (workspace, caret) = open("local value = 1\nlocal other = val|ue + value\nvalue = 3");
    let targets = navigation::definition(&workspace, MAIN, caret);
    assert_eq!(
        targets,
        vec![Target::Source {
            doc: 1,
            start: 6,
            end: 11
        }]
    );
    let references = navigation::references(&workspace, MAIN, caret, true);
    assert_eq!(references.len(), 4, "{references:?}");
    assert_eq!(
        references.iter().filter(|r| r.write).count(),
        2,
        "the declaration and the assignment"
    );

    let (workspace, caret) =
        open("local Util = require(script.Parent.Util)\nprint(Util.dou|ble(2))");
    let targets = navigation::definition(&workspace, MAIN, caret);
    assert!(
        matches!(targets.as_slice(), [Target::Source { doc: 2, .. }]),
        "{targets:?}"
    );
    let references = navigation::references(&workspace, MAIN, caret, true);
    assert!(
        references.iter().any(|r| r.doc == 2) && references.iter().any(|r| r.doc == 1),
        "{references:?}"
    );

    let (workspace, caret) = open("local u = script.Parent.Ut|il");
    assert_eq!(
        navigation::definition(&workspace, MAIN, caret),
        vec![Target::Source {
            doc: 2,
            start: 0,
            end: 0
        }]
    );
    let (workspace, caret) = open("local b = world.Basep|late");
    assert_eq!(
        navigation::definition(&workspace, MAIN, caret),
        vec![Target::Instance { id: 3 }]
    );
}

#[test]
fn renames_locals_and_module_members() {
    let (workspace, caret) = open("local count = 1\ncount += 1\nprint(cou|nt)");
    let edits = navigation::rename(&workspace, MAIN, caret, "total").expect("renamed");
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].edits.len(), 3);

    let (workspace, caret) =
        open("local Util = require(script.Parent.Util)\nprint(Util.dou|ble(2))");
    let edits = navigation::rename(&workspace, MAIN, caret, "twice").expect("renamed");
    let docs: Vec<u32> = edits.iter().map(|edit| edit.doc).collect();
    assert_eq!(docs, vec![1, 2], "both scripts change");

    let (workspace, caret) = open("local p = Instance.new('Part')\np:Destr|oy()");
    assert!(
        navigation::rename(&workspace, MAIN, caret, "Gone").is_err(),
        "engine members are not ours to rename"
    );
    let (workspace, caret) = open("local a = 1\nlocal b = 2\nprint(a|, b)");
    assert!(
        navigation::rename(&workspace, MAIN, caret, "b").is_err(),
        "clashes with b"
    );
    assert!(
        navigation::rename(&workspace, MAIN, caret, "end").is_err(),
        "a keyword"
    );
}

#[test]
fn highlights_classify_names() {
    let (workspace, _) = open(
        "local part = Instance.new('Part')\npart.Anchored = true\npart:Destroy()\nlocal function f(x) return x end\nprint(f(1), unknownThing)|",
    );
    let highlights = highlight::highlights(&workspace, MAIN);
    let source = workspace.document(MAIN).unwrap().source.clone();
    let kind_of = |text: &str, nth: usize| {
        let at = source.match_indices(text).nth(nth).unwrap().0 as u32;
        highlights
            .iter()
            .find(|h| h.start == at)
            .map(|h| (h.kind, h.modifiers))
            .unwrap()
    };
    assert_eq!(kind_of("part", 0).0, highlight::HighlightKind::Local);
    assert_eq!(
        kind_of("part", 0).1 & highlight::DECLARATION,
        highlight::DECLARATION
    );
    assert_eq!(kind_of("Anchored", 0).0, highlight::HighlightKind::Property);
    assert_eq!(kind_of("Destroy", 0).0, highlight::HighlightKind::Method);
    assert_eq!(kind_of("Instance", 0).0, highlight::HighlightKind::Library);
    assert_eq!(kind_of("x", 0).0, highlight::HighlightKind::Parameter);
    assert_eq!(kind_of("f", 1).0, highlight::HighlightKind::Function);
    assert_eq!(kind_of("print", 0).0, highlight::HighlightKind::Function);
    assert_eq!(
        kind_of("unknownThing", 0).0,
        highlight::HighlightKind::Unresolved
    );
    assert_eq!(kind_of("true", 0).0, highlight::HighlightKind::Literal);
    assert_eq!(kind_of("'Part'", 0).0, highlight::HighlightKind::String);
}

#[test]
fn outline_groups_module_functions() {
    let (workspace, _) = open(
        "local M = {}\nM.count = 0\nfunction M.add(a: number) end\nfunction M:reset() end\ntype Shape = { sides: number }\nlocal function helper() end\nreturn M|",
    );
    let symbols = symbols::document_symbols(&workspace, MAIN);
    let names: Vec<&str> = symbols.iter().map(|symbol| symbol.name.as_str()).collect();
    assert_eq!(names, vec!["M", "Shape", "helper"]);
    let children: Vec<&str> = symbols[0]
        .children
        .iter()
        .map(|symbol| symbol.name.as_str())
        .collect();
    assert_eq!(children, vec!["count", "add", "reset"]);
    assert_eq!(symbols[0].kind, symbols::SymbolKind::Module);
}

#[test]
fn folds_blocks_tables_and_regions() {
    let source = "--#region Setup\nlocal t = {\n\t1,\n\t2,\n}\n--#endregion\nlocal function f()\n\tif x then\n\t\tprint(1)\n\tend\nend\n";
    let parsed = parser::parse(source);
    let folds = folding::folding_ranges(source, &parsed);
    let ranges: Vec<(u32, u32, &str)> = folds
        .iter()
        .map(|fold| (fold.start, fold.end, fold.kind))
        .collect();
    assert!(ranges.contains(&(1, 3, "table")), "{ranges:?}");
    assert!(ranges.contains(&(6, 9, "block")), "{ranges:?}");
    assert!(ranges.contains(&(7, 8, "block")), "{ranges:?}");
    assert!(ranges.contains(&(0, 5, "region")), "{ranges:?}");
}

#[test]
fn references_on_one_line_keep_own_spans() {
    let source = "local |Room = {}\nRoom.__index = Room\nreturn Room\n";
    let (workspace, caret) = open(source);
    let text = source.replacen('|', "", 1);
    let found = navigation::references(&workspace, MAIN, caret, true);
    let spans: Vec<&str> = found
        .iter()
        .map(|reference| &text[reference.start as usize..reference.end as usize])
        .collect();
    assert_eq!(spans, vec!["Room"; 4], "{found:?}");
}

#[test]
fn signature_help_skips_implicit_receiver() {
    let (workspace, caret) = open("local s = 'x'\nprint(s:rep(|))");
    let help = signature::signature_help(&workspace, MAIN, caret).expect("help");
    assert_eq!(help.signatures[0].label, "rep(n: number): string");
    assert_eq!(help.active_parameter, 0);
    let (workspace, caret) = open("print(string.rep('x', |))");
    let help = signature::signature_help(&workspace, MAIN, caret).expect("help");
    assert_eq!(
        help.signatures[0].label,
        "rep(s: string, n: number): string"
    );
    assert_eq!(help.active_parameter, 1);
}

#[test]
fn signature_help_counts_only_top_level_commas() {
    let (workspace, caret) = open(
        "local function f(a: any, b: number) end\nf(function() if true then end local x, y = 1, 2 print(x, y) end, |)",
    );
    let help = signature::signature_help(&workspace, MAIN, caret).expect("help");
    assert_eq!(help.active_parameter, 1);
    let (workspace, caret) = open("local function f(a: number) end\nf(1\nprint(|)");
    let help = signature::signature_help(&workspace, MAIN, caret).expect("help");
    assert!(
        help.signatures[0].label.starts_with("print("),
        "{:?}",
        help.signatures[0].label
    );
}

#[test]
fn completion_filters_by_expected_type() {
    let (workspace, caret) = open("local part = Instance.new('Part')\npart.Material = |");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    assert_eq!(
        found.items[0].label,
        "Enum.Material.Plastic",
        "{:?}",
        labels(&found)
    );
    assert_eq!(found.items[0].filter.as_deref(), Some("Plastic"));

    let (workspace, caret) = open("local side: \"left\" | \"right\" = \"¦\"");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    assert_eq!(found.context, "string");
    assert_eq!(labels(&found), vec!["left".to_owned(), "right".to_owned()]);

    let (workspace, caret) = open("local function f(side: \"top\" | \"bottom\") end\nf(¦)");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    assert_eq!(
        &labels(&found)[..2],
        &["\"bottom\"".to_owned(), "\"top\"".to_owned()]
    );
}

#[test]
fn zero_argument_method_completion_inserts_call() {
    let (workspace, caret) = open("local s = 'x'\nprint(s:|)");
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    let len = found
        .items
        .iter()
        .find(|item| item.label == "len")
        .expect("len");
    assert_eq!(len.insert, "len()$0");
    let rep = found
        .items
        .iter()
        .find(|item| item.label == "rep")
        .expect("rep");
    assert_eq!(rep.insert, "rep($0)");
    assert_eq!(rep.detail.as_deref(), Some("rep(n: number): string"));
}

#[test]
fn hovers_name_generics_and_string_methods() {
    let (workspace, caret) = open("local function id<T>(x: T|): T return x end");
    let hover = hover::hover(&workspace, MAIN, caret).expect("a hover");
    assert_eq!(hover.code, "(generic) T");
    let (workspace, caret) = open("local s = 'x'\nprint(s:upp|er())");
    let hover = hover::hover(&workspace, MAIN, caret).expect("a hover");
    assert_eq!(hover.code, "function string:upper(): string");
}

#[test]
fn generic_renames_with_uses() {
    let (workspace, caret) =
        open("local function id<T|>(x: T): T\n\tlocal y: T = x\n\treturn y\nend");
    let edits = navigation::rename(&workspace, MAIN, caret, "Value").expect("renamed");
    assert_eq!(edits[0].edits.len(), 4);
    let highlights = navigation::highlights(&workspace, MAIN, caret);
    assert_eq!(highlights.len(), 4, "the declaration once: {highlights:?}");
}

#[test]
fn require_offers_packages() {
    let (mut workspace, _) = open("local x = 1|");
    workspace.set_package(DocId(9), "@asterune/runtime", "return {}");
    workspace.set_document(MAIN, "Main", "local runtime = require(\"\")");
    let caret = "local runtime = require(\"".len() as u32;
    let found = completion::complete(&workspace, MAIN, caret).expect("completions");
    assert_eq!(found.context, "string");
    assert_eq!(labels(&found), vec!["@asterune/runtime".to_owned()]);
}

#[test]
fn highlighting_respects_contextual_keywords() {
    let (workspace, _) = open(
        "opaque type Id = number\nlocal Host = { try = 1 }\nlocal function f(r: any): any return try r end\nlocal n = Host.try|",
    );
    let highlights = highlight::highlights(&workspace, MAIN);
    let source = workspace.document(MAIN).unwrap().source.clone();
    let kind_of = |text: &str, nth: usize| {
        let at = source.match_indices(text).nth(nth).unwrap().0 as u32;
        highlights
            .iter()
            .find(|h| h.start == at)
            .map(|h| h.kind)
            .unwrap()
    };
    assert_eq!(kind_of("opaque", 0), highlight::HighlightKind::Keyword);
    assert_eq!(kind_of("try", 1), highlight::HighlightKind::Keyword);
    assert_eq!(kind_of("try", 2), highlight::HighlightKind::Field);
}

#[test]
fn native_module_declaration_types_calls() {
    let (mut workspace, _) = open("local x = 1|");
    workspace.set_package(
        DocId(9),
        "@native/noise",
        "--!strict\nlocal module: { perlin: (x: number, y: number) -> number } = nil :: any\nreturn module\n",
    );
    workspace.set_document(
        MAIN,
        "Main",
        "--!strict\nlocal noise = require(\"@native/noise\")\nlocal n: number = noise.perlin(1, 2)\nreturn n + noise.perlin(\"a\", 2)\n",
    );
    let analysis = workspace.analysis(MAIN).expect("analysed");
    let messages: Vec<&str> = analysis
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(
        messages.len(),
        1,
        "only the string argument is wrong: {messages:?}"
    );
    assert!(messages[0].contains("into 'number'"), "{messages:?}");
}

#[test]
fn native_module_declaration_types_engine_values() {
    let (mut workspace, _) = open("local x = 1|");
    workspace.set_package(
        DocId(9),
        "@native/crowd",
        "--!strict\nlocal module: { spread: (objects: { Instance }, at: Vector3) -> Vector3 } = nil :: any\nreturn module\n",
    );
    workspace.set_document(
        MAIN,
        "Main",
        "--!strict\nlocal crowd = require(\"@native/crowd\")\nlocal at: Vector3 = crowd.spread({ world }, Vector3.new(1, 2, 3))\nreturn at + crowd.spread({ world }, 5)\n",
    );
    let analysis = workspace.analysis(MAIN).expect("analysed");
    let messages: Vec<&str> = analysis
        .diagnostics
        .iter()
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(
        messages.len(),
        1,
        "only the number for a Vector3 is wrong: {messages:?}"
    );
    assert!(messages[0].contains("Vector3"), "{messages:?}");
}
