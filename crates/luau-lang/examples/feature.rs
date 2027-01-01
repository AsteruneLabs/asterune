use std::sync::Arc;

use asterune_luau_lang::features::*;
use asterune_luau_lang::*;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a file");
    let what = args.next().unwrap_or_else(|| "hover".into());
    let raw = std::fs::read_to_string(path).expect("readable");
    let mut carets = Vec::new();
    let mut text = String::new();
    for ch in raw.chars() {
        if ch == '¦' {
            carets.push(text.len() as u32);
        } else {
            text.push(ch);
        }
    }
    let mut workspace = Workspace::new(Arc::new(api::engine_env()));
    let mut tree = InstanceTree::new();
    let game = tree.add(1, "Game", "DataModel", None);
    let space = tree.add(2, "World", "World", Some(game));
    tree.add(3, "Baseplate", "Part", Some(space));
    let storage = tree.add(5, "Shared", "Shared", Some(game));
    let main = tree.add(7, "Main", "ModuleScript", Some(storage));
    tree.set_document(main, DocId(1));
    tree.add(8, "Players", "Players", Some(game));
    workspace.set_tree(tree);
    workspace.set_document(DocId(1), "Main", &text);
    let lines = LineIndex::new(&text);
    for caret in carets {
        let at = lines.position(caret);
        let mut from = caret.saturating_sub(12) as usize;
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        println!(
            "== {}:{} [{}]",
            at.line + 1,
            at.column + 1,
            text[from..caret as usize].replace('\n', "⏎")
        );
        match what.as_str() {
            "hover" => println!("{:#?}", hover::hover(&workspace, DocId(1), caret)),
            "complete" => match completion::complete(&workspace, DocId(1), caret) {
                Some(found) => {
                    println!(
                        "context={} start={} n={}",
                        found.context,
                        found.start,
                        found.items.len()
                    );
                    for item in found.items.iter().take(14) {
                        println!(
                            "  {:?} {} | {:?} | {:?} | sort={}",
                            item.kind, item.label, item.detail, item.insert, item.sort
                        );
                    }
                }
                None => println!("none"),
            },
            "signature" => println!(
                "{:#?}",
                signature::signature_help(&workspace, DocId(1), caret)
            ),
            "def" => println!("{:?}", navigation::definition(&workspace, DocId(1), caret)),
            "refs" => println!(
                "{:?}",
                navigation::references(&workspace, DocId(1), caret, true)
            ),
            "highlights" => println!("{:?}", navigation::highlights(&workspace, DocId(1), caret)),
            "rename" => println!(
                "{:?}",
                navigation::rename(&workspace, DocId(1), caret, "renamed")
            ),
            _ => println!("unknown feature"),
        }
    }
}
