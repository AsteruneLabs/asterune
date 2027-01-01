use super::*;
use asterune_game_core::gui::access::{AccessNode, AccessTree, AccessibleRole, Checked, Expanded};

fn node(id: u64, role: AccessibleRole, name: &str, parent: Option<usize>) -> AccessNode {
    AccessNode {
        id,
        element: name.to_owned(),
        role,
        name: name.to_owned(),
        description: String::new(),
        bounds: [10.0, 20.0, 30.0, 40.0],
        focusable: false,
        focused: false,
        disabled: false,
        checked: Checked::None,
        expanded: Expanded::None,
        selected: false,
        value: None,
        range: None,
        text: None,
        caret: None,
        active_descendant: None,
        children: Vec::new(),
        parent,
    }
}

fn screen() -> AccessTree {
    let mut root = node(0, AccessibleRole::Group, "", None);
    root.children = vec![1, 3];
    let mut tree = node(7, AccessibleRole::Tree, "Explorer", Some(0));
    tree.focusable = true;
    tree.focused = true;
    tree.active_descendant = Some(8);
    tree.children = vec![2];
    let mut row = node(8, AccessibleRole::TreeItem, "Workspace", Some(1));
    row.expanded = Expanded::Expanded;
    row.selected = true;
    let mut switch = node(9, AccessibleRole::Switch, "Show grid", Some(0));
    switch.focusable = true;
    switch.checked = Checked::On;
    AccessTree {
        nodes: vec![root, tree, row, switch],
    }
}

#[test]
fn window_hosts_accesskit_tree() {
    let spoken = spoken_nodes(&screen(), 2.0);
    let root = &spoken[&ROOT];
    assert_eq!(root.role, Role::Window);
    assert_eq!(root.children, vec![NodeId(7), NodeId(9), ANNOUNCER]);
    let row = &spoken[&NodeId(8)];
    assert_eq!(
        (row.role, row.expanded, row.selected),
        (Role::TreeItem, Some(true), Some(true))
    );
    assert!(row.actions.contains(&Action::Expand) && row.actions.contains(&Action::Click));
    let switch = &spoken[&NodeId(9)];
    assert_eq!(
        (switch.role, switch.toggled),
        (Role::Switch, Some(Toggled::True))
    );
    assert_eq!(switch.bounds, [20.0, 40.0, 60.0, 80.0], "in window pixels");
    assert!(switch.actions.contains(&Action::Focus));
}

#[test]
fn focused_list_targets_active_row() {
    assert_eq!(focus_node(&screen()), NodeId(8));
    let mut nothing = screen();
    for node in &mut nothing.nodes {
        node.focused = false;
    }
    assert_eq!(focus_node(&nothing), ROOT, "no focus: the window has it");
}

#[test]
fn accessibility_actions_match_keyboard() {
    use winit::keyboard::KeyCode;
    let mut tree = screen();
    let mut choice = node(10, AccessibleRole::ComboBox, "Theme", Some(0));
    choice.focusable = true;
    choice.expanded = Expanded::Collapsed;
    let at = tree.nodes.len();
    tree.nodes[0].children.push(at);
    tree.nodes.push(choice);
    let told = spoken_nodes(&tree, 1.0);
    let ask = |action, target| {
        reader_action(
            ActionRequest {
                action,
                target_tree: TreeId::ROOT,
                target_node: NodeId(target),
                data: None,
            },
            &told,
        )
    };
    assert_eq!(ask(Action::Focus, 9), Some(ReaderAction::Focus(9)));
    assert_eq!(ask(Action::Click, 9), Some(ReaderAction::Press(9)));
    assert_eq!(
        ask(Action::Collapse, 8),
        Some(ReaderAction::Key(8, KeyCode::ArrowLeft))
    );
    assert_eq!(
        ask(Action::Increment, 4),
        Some(ReaderAction::Key(4, KeyCode::ArrowRight))
    );
    assert_eq!(
        ask(Action::Expand, 10),
        Some(ReaderAction::Press(10)),
        "a closed combo box opens on a press"
    );
    assert_eq!(ask(Action::Collapse, 10), None, "it is not open");
    let set = |target, data| {
        reader_action(
            ActionRequest {
                action: Action::SetValue,
                target_tree: TreeId::ROOT,
                target_node: NodeId(target),
                data: Some(data),
            },
            &told,
        )
    };
    assert_eq!(
        set(5, ActionData::Value("hello".into())),
        Some(ReaderAction::SetText(5, "hello".into()))
    );
    assert_eq!(
        set(4, ActionData::NumericValue(0.5)),
        Some(ReaderAction::SetNumber(4, 0.5))
    );
    assert_eq!(
        set(4, ActionData::NumericValue(f64::NAN)),
        None,
        "only a real number"
    );
    assert_eq!(
        ask(Action::Click, ROOT.0),
        None,
        "the window is not pressed"
    );
    assert_eq!(ask(Action::Click, ANNOUNCER.0), None);
}

#[test]
fn fields_and_sliders_accept_direct_values() {
    let mut tree = screen();
    let mut field = node(10, AccessibleRole::TextInput, "Search", Some(0));
    field.focusable = true;
    let mut slider = node(11, AccessibleRole::Slider, "Speed", Some(0));
    slider.range = Some((0.0, 10.0));
    slider.value = Some(4.0);
    tree.nodes.extend([field, slider]);
    tree.nodes[0].children.extend([4, 5]);
    let spoken = spoken_nodes(&tree, 1.0);
    assert!(spoken[&NodeId(10)].actions.contains(&Action::SetValue));
    assert!(spoken[&NodeId(11)].actions.contains(&Action::SetValue));
    assert!(
        !spoken[&NodeId(9)].actions.contains(&Action::SetValue),
        "a switch is pressed"
    );
}

#[test]
fn accesskit_reports_focus_names_and_announcements() {
    use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler as ChangeHandler};

    #[derive(Default)]
    struct Heard {
        focus: Vec<NodeId>,
        updated: Vec<NodeId>,
    }
    impl ChangeHandler for Heard {
        fn node_added(&mut self, _: &NodeRef) {}
        fn node_updated(&mut self, _: &NodeRef, node: &NodeRef) {
            self.updated.push(node.locate().0);
        }
        fn focus_moved(&mut self, _: Option<&NodeRef>, node: Option<&NodeRef>) {
            self.focus.extend(node.map(|node| node.locate().0));
        }
        fn node_removed(&mut self, _: &NodeRef) {}
    }

    let mut first = screen();
    first.nodes[1].focused = false;
    first.nodes[3].focused = true;
    let mut speaker = Speaker::default();
    let update = speaker
        .next(1, Some(9), 1.0, "Asterune Studio", Vec::new(), || {
            first.clone()
        })
        .expect("the whole tree, first");
    assert_eq!(
        update.nodes.len(),
        5,
        "window, tree, row, switch, announcer"
    );
    let mut tree = Tree::new(update, true);
    let focus = tree.state().focus().expect("focus is somewhere");
    assert_eq!(focus.locate().0, NodeId(9));
    assert_eq!(focus.label().as_deref(), Some("Show grid"));
    assert_eq!(focus.role(), Role::Switch);
    let window = tree.state().root();
    assert_eq!(
        (window.role(), window.label().as_deref()),
        (Role::Window, Some("Asterune Studio"))
    );

    assert!(
        speaker
            .next(1, Some(9), 1.0, "Asterune Studio", Vec::new(), || first
                .clone())
            .is_none()
    );

    let mut second = screen();
    second.nodes[2].name = "Workspace (2)".into();
    let update = speaker
        .next(2, Some(7), 1.0, "Asterune Studio", Vec::new(), || {
            second.clone()
        })
        .expect("what changed");
    assert!(
        update.nodes.len() < 5,
        "only what changed: {:?}",
        update.nodes.iter().map(|(id, _)| *id).collect::<Vec<_>>()
    );
    let mut heard = Heard::default();
    tree.update_and_process_changes(update, &mut heard);
    assert_eq!(
        heard.focus,
        vec![NodeId(8)],
        "the reader lands on the active row"
    );
    assert_eq!(
        tree.state()
            .focus()
            .and_then(|node| node.label())
            .as_deref(),
        Some("Workspace (2)")
    );

    for _ in 0..2 {
        let mut heard = Heard::default();
        let update = speaker
            .next(
                2,
                Some(7),
                1.0,
                "Asterune Studio",
                vec![("Saved".into(), false)],
                || second.clone(),
            )
            .expect("the announcement");
        tree.update_and_process_changes(update, &mut heard);
        assert!(heard.updated.contains(&ANNOUNCER), "{:?}", heard.updated);
    }
    let announcer = tree
        .state()
        .node_by_id(tree.state().root().children().last().unwrap().id())
        .unwrap();
    assert_eq!(announcer.live(), Live::Polite);
    assert!(
        announcer
            .label()
            .is_some_and(|said| said.starts_with("Saved"))
    );
}

#[test]
fn text_runs_include_line_word_and_caret_positions() {
    let runs = Runs::of("local x = 1\n  print(x)\n");
    let values: Vec<&str> = runs.runs.iter().map(|run| run.0.as_str()).collect();
    assert_eq!(
        values,
        ["local x = 1\n", "  print(x)\n", ""],
        "the last empty line is a run"
    );
    assert_eq!(runs.runs[0].2, vec![6, 8, 10], "x, =, 1 start words");
    assert_eq!(
        runs.runs[1].2,
        vec![2, 7, 8, 9],
        "after the indent: print ( x )"
    );
    assert_eq!(runs.position(0), (0, 0));
    assert_eq!(runs.position(11), (0, 11), "on the first line's break");
    assert_eq!(runs.position(12), (1, 0), "the next line");
    assert_eq!(runs.position(23), (2, 0), "past the last break");
    assert_eq!(runs.byte(1, 2), Some(14));

    let long = "a".repeat(300);
    let runs = Runs::of(&long);
    assert_eq!(
        runs.runs.iter().map(|run| run.1.len()).collect::<Vec<_>>(),
        [255, 45]
    );
    assert!(runs.runs[1].2.is_empty());
    assert_eq!(runs.position(260), (1, 5));
    let runs = Runs::of("héllo wörld");
    assert_eq!(runs.position("héllo ".len()), (0, 6));
    assert_eq!(runs.runs[0].1[1], 2);
}

#[test]
fn reader_tracks_lines_words_and_caret() {
    let mut tree = screen();
    let mut editor = node(12, AccessibleRole::TextInput, "Script Main", Some(0));
    editor.focusable = true;
    editor.focused = true;
    editor.text = Some("local x = 1\nprint(x)".into());
    editor.caret = Some((18, 18));
    tree.nodes[1].focused = false;
    tree.nodes.push(editor);
    tree.nodes[0].children.push(4);
    let mut speaker = Speaker::default();
    let update = speaker
        .next(1, Some(12), 1.0, "Studio", Vec::new(), || tree.clone())
        .unwrap();
    let state = accesskit_consumer::Tree::new(update, true);
    let field = state.state().focus().expect("the editor has focus");
    assert_eq!(field.role(), Role::MultilineTextInput);
    assert!(field.supports_text_ranges());
    assert_eq!(field.document_range().text(), "local x = 1\nprint(x)");
    let caret = field.text_selection_focus().expect("a caret");
    assert_eq!(caret.to_line_index(), 1, "on the second line");
    assert_eq!(caret.to_global_usv_index(), 18);
    let line = field.line_range_from_index(1).unwrap();
    assert_eq!(line.text(), "print(x)");
    let word = caret.backward_to_word_start();
    assert_eq!(
        word.to_global_usv_index(),
        17,
        "the word before the caret is ("
    );
    assert!(field.data().supports_action(Action::SetTextSelection));

    let ask = reader_action(
        ActionRequest {
            action: Action::SetTextSelection,
            target_tree: TreeId::ROOT,
            target_node: NodeId(12),
            data: Some(ActionData::SetTextSelection(TextSelection {
                anchor: TextPosition {
                    node: run_id(12, 0).unwrap(),
                    character_index: 6,
                },
                focus: TextPosition {
                    node: run_id(12, 1).unwrap(),
                    character_index: 2,
                },
            })),
        },
        &HashMap::new(),
    );
    assert_eq!(ask, Some(ReaderAction::Select(12, [(0, 6), (1, 2)])));
    let runs = Runs::of("local x = 1\nprint(x)");
    assert_eq!((runs.byte(0, 6), runs.byte(1, 2)), (Some(6), Some(14)));
}
