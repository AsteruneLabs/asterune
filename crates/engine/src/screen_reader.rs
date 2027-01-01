use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Live,
    Node, NodeId, Rect, Role, TextPosition, TextSelection, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use asterune_game_core::gui::access::{AccessNode, AccessTree, AccessibleRole, Checked, Expanded};
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

const ROOT: NodeId = NodeId(u64::MAX);
const ANNOUNCER: NodeId = NodeId(u64::MAX - 1);

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ReaderAction {
    Focus(u64),
    Press(u64),
    Key(u64, winit::keyboard::KeyCode),
    SetText(u64, String),
    SetNumber(u64, f64),
    Select(u64, [(usize, usize); 2]),
}

struct Shared {
    listening: AtomicBool,
    requests: Mutex<Vec<ActionRequest>>,
    window: Weak<Window>,
}

impl Shared {
    fn wake(&self) {
        if let Some(window) = self.window.upgrade() {
            window.request_redraw();
        }
    }
}

struct Activation(Arc<Shared>);
impl ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.listening.store(true, Ordering::Release);
        self.0.wake();
        None
    }
}

struct Actions(Arc<Shared>);
impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        if let Ok(mut requests) = self.0.requests.lock() {
            requests.push(request);
        }
        self.0.wake();
    }
}

struct Deactivation(Arc<Shared>);
impl DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {
        self.0.listening.store(false, Ordering::Release);
    }
}

pub(crate) struct ScreenReader {
    adapter: accesskit_winit::Adapter,
    shared: Arc<Shared>,
    speaker: Speaker,
}

#[derive(Default)]
pub(crate) struct Speaker {
    sent: HashMap<NodeId, Spoken>,
    built: Option<(u64, Option<u64>, f64)>,
    last_said: String,
}

impl ScreenReader {
    /// The bridge for `window`, which must not have been shown yet.
    pub(crate) fn new(event_loop: &ActiveEventLoop, window: &Arc<Window>) -> Self {
        let shared = Arc::new(Shared {
            listening: AtomicBool::new(false),
            requests: Mutex::new(Vec::new()),
            window: Arc::downgrade(window),
        });
        let adapter = accesskit_winit::Adapter::with_direct_handlers(
            event_loop,
            window,
            Activation(Arc::clone(&shared)),
            Actions(Arc::clone(&shared)),
            Deactivation(Arc::clone(&shared)),
        );
        Self {
            adapter,
            shared,
            speaker: Speaker::default(),
        }
    }

    pub(crate) fn listening(&self) -> bool {
        self.shared.listening.load(Ordering::Acquire)
    }

    pub(crate) fn process_event(&mut self, window: &Window, event: &WindowEvent) {
        self.adapter.process_event(window, event);
    }

    pub(crate) fn take_actions(&mut self) -> Vec<ReaderAction> {
        let requests = match self.shared.requests.lock() {
            Ok(mut requests) => std::mem::take(&mut *requests),
            Err(_) => return Vec::new(),
        };
        requests
            .into_iter()
            .filter_map(|request| reader_action(request, &self.speaker.sent))
            .collect()
    }

    pub(crate) fn update(
        &mut self,
        generation: u64,
        focus: Option<u64>,
        scale: f64,
        title: &str,
        announced: Vec<(String, bool)>,
        tree: impl FnOnce() -> AccessTree,
    ) {
        if !self.listening() {
            self.speaker = Speaker::default();
            return;
        }
        if let Some(update) = self
            .speaker
            .next(generation, focus, scale, title, announced, tree)
        {
            self.adapter.update_if_active(|| update);
        }
    }
}

impl Speaker {
    pub(crate) fn next(
        &mut self,
        generation: u64,
        focus: Option<u64>,
        scale: f64,
        title: &str,
        announced: Vec<(String, bool)>,
        tree: impl FnOnce() -> AccessTree,
    ) -> Option<TreeUpdate> {
        let said = (!announced.is_empty()).then(|| {
            let assertive = announced.iter().any(|(_, assertive)| *assertive);
            let text: Vec<String> = announced.into_iter().map(|(text, _)| text).collect();
            (text.join(". "), assertive)
        });
        if self.built == Some((generation, focus, scale)) && said.is_none() {
            return None;
        }
        self.built = Some((generation, focus, scale));
        let tree = tree();
        let mut spoken = spoken_nodes(&tree, scale);
        if let Some(root) = spoken.get_mut(&ROOT) {
            root.label = title.to_owned();
        }
        let mut announcer = Spoken::announcer(&self.last_said);
        if let Some((text, assertive)) = said {
            let text = if self.last_said == text {
                format!("{text}\u{200B}")
            } else {
                text
            };
            announcer = Spoken {
                label: text.clone(),
                live: Some(assertive),
                ..announcer
            };
            self.last_said = text;
        }
        spoken.insert(ANNOUNCER, announcer);
        let focus = focus_node(&tree);
        let whole = self.sent.is_empty();
        let mut nodes = Vec::new();
        for (id, node) in &spoken {
            if whole || self.sent.get(id) != Some(node) {
                nodes.push((*id, node.to_node()));
            }
        }
        self.sent = spoken;
        Some(TreeUpdate {
            nodes,
            tree: Some(TreeInfo {
                root: ROOT,
                toolkit_name: Some("Asterune".to_owned()),
                toolkit_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
            tree_id: TreeId::ROOT,
            focus,
        })
    }
}

pub(crate) fn turn(
    reader: &mut ScreenReader,
    gui: &mut crate::gui_host::GuiRouter,
    cx: &crate::gui_host::GuiFrame<'_>,
    scale: f64,
) {
    for action in reader.take_actions() {
        gui.reader_action(cx, action);
    }
    let listening = reader.listening();
    let (announced, focus) = {
        let mut world = cx.world.borrow_mut();
        world.set_screen_reader(listening);
        let announced: Vec<(String, bool)> = world
            .take_announcements()
            .into_iter()
            .map(|said| (said.text, said.assertive))
            .collect();
        (announced, world.gui_focus())
    };
    let generation = gui.layout_generation();
    let title = if listening {
        cx.window.map(|window| window.title()).unwrap_or_default()
    } else {
        String::new()
    };
    reader.update(generation, focus, scale, &title, announced, || {
        gui.access_tree(cx)
    });
}

fn reader_action(request: ActionRequest, told: &HashMap<NodeId, Spoken>) -> Option<ReaderAction> {
    use winit::keyboard::KeyCode;
    if let Action::SetTextSelection = request.action {
        let Some(ActionData::SetTextSelection(selection)) = request.data else {
            return None;
        };
        let place = |position: TextPosition| {
            let owner = run_owner(position.node)?;
            Some((owner, run_index(position.node), position.character_index))
        };
        let (owner, anchor_run, anchor) = place(selection.anchor)?;
        let (focus_owner, focus_run, focus) = place(selection.focus)?;
        return (owner == focus_owner).then_some(ReaderAction::Select(
            owner,
            [(anchor_run, anchor), (focus_run, focus)],
        ));
    }
    let id = run_owner(request.target_node).unwrap_or(request.target_node.0);
    if id >= ANNOUNCER.0 {
        return None;
    }
    Some(match request.action {
        Action::Focus => ReaderAction::Focus(id),
        Action::Click => ReaderAction::Press(id),
        Action::Increment => ReaderAction::Key(id, KeyCode::ArrowRight),
        Action::Decrement => ReaderAction::Key(id, KeyCode::ArrowLeft),
        Action::Expand | Action::Collapse => {
            let opening = request.action == Action::Expand;
            let node = told.get(&NodeId(id))?;
            match node.role {
                Role::TreeItem | Role::MenuItem => ReaderAction::Key(
                    id,
                    if opening {
                        KeyCode::ArrowRight
                    } else {
                        KeyCode::ArrowLeft
                    },
                ),
                _ if node.expanded == Some(!opening) => ReaderAction::Press(id),
                _ => return None,
            }
        }
        Action::ScrollIntoView => ReaderAction::Focus(id),
        Action::SetValue => match request.data {
            Some(ActionData::Value(text)) => ReaderAction::SetText(id, text.into()),
            Some(ActionData::NumericValue(value)) if value.is_finite() => {
                ReaderAction::SetNumber(id, value)
            }
            _ => return None,
        },
        _ => return None,
    })
}

fn focus_node(tree: &AccessTree) -> NodeId {
    let Some(focused) = tree.nodes.iter().skip(1).find(|node| node.focused) else {
        return ROOT;
    };
    let target = focused
        .active_descendant
        .filter(|row| tree.find(*row).is_some())
        .unwrap_or(focused.id);
    NodeId(target)
}

#[derive(Clone, Debug, PartialEq)]
struct Spoken {
    role: Role,
    label: String,
    description: String,
    value: Option<String>,
    bounds: [f64; 4],
    focusable: bool,
    disabled: bool,
    toggled: Option<Toggled>,
    expanded: Option<bool>,
    selected: Option<bool>,
    numeric: Option<(f64, f64, f64)>,
    live: Option<bool>,
    actions: Vec<Action>,
    children: Vec<NodeId>,
    run: Option<(Vec<u8>, Vec<u8>)>,
    selection: Option<[(NodeId, usize); 2]>,
}

impl Spoken {
    fn announcer(text: &str) -> Self {
        Self {
            role: Role::Status,
            label: text.to_owned(),
            description: String::new(),
            value: None,
            bounds: [0.0; 4],
            focusable: false,
            disabled: false,
            toggled: None,
            expanded: None,
            selected: None,
            numeric: None,
            live: Some(false),
            actions: Vec::new(),
            children: Vec::new(),
            run: None,
            selection: None,
        }
    }

    fn to_node(&self) -> Node {
        let mut node = Node::new(self.role);
        if self.role == Role::Label {
            node.set_value(self.label.clone());
        } else if !self.label.is_empty() {
            node.set_label(self.label.clone());
        }
        if !self.description.is_empty() {
            node.set_description(self.description.clone());
        }
        if let Some(value) = &self.value {
            node.set_value(value.clone());
        }
        let [x, y, w, h] = self.bounds;
        node.set_bounds(Rect {
            x0: x,
            y0: y,
            x1: x + w,
            y1: y + h,
        });
        if self.disabled {
            node.set_disabled();
        }
        if let Some(toggled) = self.toggled {
            node.set_toggled(toggled);
        }
        if let Some(expanded) = self.expanded {
            node.set_expanded(expanded);
        }
        if let Some(selected) = self.selected {
            node.set_selected(selected);
        }
        if let Some((value, min, max)) = self.numeric {
            node.set_numeric_value(value);
            node.set_min_numeric_value(min);
            node.set_max_numeric_value(max);
        }
        if let Some(assertive) = self.live {
            node.set_live(if assertive {
                Live::Assertive
            } else {
                Live::Polite
            });
        }
        for action in &self.actions {
            node.add_action(*action);
        }
        if !self.children.is_empty() {
            node.set_children(self.children.clone());
        }
        if let Some((lengths, words)) = &self.run {
            node.set_character_lengths(lengths.clone());
            node.set_word_starts(words.clone());
        }
        if let Some([anchor, focus]) = self.selection {
            let at = |(node, character_index): (NodeId, usize)| TextPosition {
                node,
                character_index,
            };
            node.set_text_selection(TextSelection {
                anchor: at(anchor),
                focus: at(focus),
            });
        }
        node
    }
}

const TEXT_RUNS: u64 = 1 << 63;
const RUN_CHARACTERS: usize = 255;
const RUN_INDEX_BITS: u32 = 24;

fn run_id(owner: u64, index: usize) -> Option<NodeId> {
    (owner < 1 << 38 && index < 1 << RUN_INDEX_BITS)
        .then_some(NodeId(TEXT_RUNS | owner << RUN_INDEX_BITS | index as u64))
}

fn run_owner(NodeId(id): NodeId) -> Option<u64> {
    (TEXT_RUNS..ANNOUNCER.0)
        .contains(&id)
        .then_some((id & !TEXT_RUNS) >> RUN_INDEX_BITS)
}

fn run_index(NodeId(id): NodeId) -> usize {
    (id & ((1 << RUN_INDEX_BITS) - 1)) as usize
}

fn word_kind(character: char) -> u8 {
    if character.is_whitespace() {
        0
    } else if character.is_alphanumeric() || character == '_' {
        1
    } else {
        2
    }
}

pub(crate) struct Runs {
    runs: Vec<(String, Vec<u8>, Vec<u8>)>,
    starts: Vec<usize>,
}

impl Runs {
    pub(crate) fn byte(&self, run: usize, character: usize) -> Option<usize> {
        let start = *self.starts.get(run)?;
        let lengths = &self.runs[run].1;
        Some(
            start
                + lengths
                    .iter()
                    .take(character)
                    .map(|length| usize::from(*length))
                    .sum::<usize>(),
        )
    }

    pub(crate) fn of(text: &str) -> Self {
        let mut runs = Vec::new();
        let mut starts = Vec::new();
        let mut current = (String::new(), Vec::new(), Vec::new());
        let mut start = 0;
        let mut previous: Option<char> = None;
        for (at, character) in text.char_indices() {
            if current.1.len() == RUN_CHARACTERS {
                starts.push(start);
                runs.push(std::mem::take(&mut current));
                start = at;
            }
            let index = current.1.len() as u8;
            let starts_word = match previous {
                None | Some('\n') => false,
                Some(before) => {
                    !character.is_whitespace() && word_kind(before) != word_kind(character)
                }
            };
            if starts_word {
                current.2.push(index);
            }
            current.0.push(character);
            current.1.push(character.len_utf8() as u8);
            previous = Some(character);
            if character == '\n' {
                starts.push(start);
                runs.push(std::mem::take(&mut current));
                start = at + 1;
            }
        }
        if !current.1.is_empty() || runs.is_empty() || text.ends_with('\n') {
            starts.push(start);
            runs.push(current);
        }
        Self { runs, starts }
    }

    pub(crate) fn position(&self, at: usize) -> (usize, usize) {
        let run = self
            .starts
            .partition_point(|start| *start <= at)
            .saturating_sub(1);
        let mut byte = self.starts[run];
        let lengths = &self.runs[run].1;
        let mut character = 0;
        while character < lengths.len() && byte + usize::from(lengths[character]) <= at {
            byte += usize::from(lengths[character]);
            character += 1;
        }
        (run, character)
    }
}

fn role(role: AccessibleRole) -> Role {
    match role {
        AccessibleRole::Auto | AccessibleRole::None | AccessibleRole::Group => Role::Group,
        AccessibleRole::Button => Role::Button,
        AccessibleRole::CheckBox => Role::CheckBox,
        AccessibleRole::Switch => Role::Switch,
        AccessibleRole::RadioButton => Role::RadioButton,
        AccessibleRole::Tab => Role::Tab,
        AccessibleRole::TabList => Role::TabList,
        AccessibleRole::TabPanel => Role::TabPanel,
        AccessibleRole::List => Role::List,
        AccessibleRole::ListItem => Role::ListItem,
        AccessibleRole::Tree => Role::Tree,
        AccessibleRole::TreeItem => Role::TreeItem,
        AccessibleRole::Grid => Role::Grid,
        AccessibleRole::GridCell => Role::GridCell,
        AccessibleRole::Menu => Role::Menu,
        AccessibleRole::MenuBar => Role::MenuBar,
        AccessibleRole::MenuItem => Role::MenuItem,
        AccessibleRole::Toolbar => Role::Toolbar,
        AccessibleRole::Slider => Role::Slider,
        AccessibleRole::ComboBox => Role::ComboBox,
        AccessibleRole::TextInput => Role::TextInput,
        AccessibleRole::Label => Role::Label,
        AccessibleRole::Heading => Role::Heading,
        AccessibleRole::Image => Role::Image,
        AccessibleRole::Link => Role::Link,
        AccessibleRole::ProgressBar => Role::ProgressIndicator,
        AccessibleRole::Region => Role::Region,
        AccessibleRole::Dialog => Role::Dialog,
        AccessibleRole::Status => Role::Status,
        AccessibleRole::Splitter => Role::Splitter,
    }
}

fn pressable(role: AccessibleRole) -> bool {
    matches!(
        role,
        AccessibleRole::Button
            | AccessibleRole::CheckBox
            | AccessibleRole::Switch
            | AccessibleRole::RadioButton
            | AccessibleRole::Tab
            | AccessibleRole::ListItem
            | AccessibleRole::TreeItem
            | AccessibleRole::GridCell
            | AccessibleRole::MenuItem
            | AccessibleRole::Link
            | AccessibleRole::ComboBox
    )
}

fn spoken(node: &AccessNode, scale: f64, children: Vec<NodeId>) -> Spoken {
    let mut actions = Vec::new();
    if node.focusable {
        actions.push(Action::Focus);
    }
    if pressable(node.role) && !node.disabled {
        actions.push(Action::Click);
    }
    if node.expanded != Expanded::None {
        actions.push(Action::Expand);
        actions.push(Action::Collapse);
    }
    if node.range.is_some() && node.role == AccessibleRole::Slider {
        actions.push(Action::Increment);
        actions.push(Action::Decrement);
    }
    if !node.disabled
        && (node.role == AccessibleRole::TextInput
            || (node.range.is_some() && node.role == AccessibleRole::Slider))
    {
        actions.push(Action::SetValue);
    }
    let [x, y, w, h] = node.bounds;
    Spoken {
        role: role(node.role),
        label: node.name.clone(),
        description: node.description.clone(),
        value: node.text.clone(),
        bounds: [
            f64::from(x) * scale,
            f64::from(y) * scale,
            f64::from(w) * scale,
            f64::from(h) * scale,
        ],
        focusable: node.focusable,
        disabled: node.disabled,
        toggled: match node.checked {
            Checked::None => None,
            Checked::Off => Some(Toggled::False),
            Checked::On => Some(Toggled::True),
            Checked::Mixed => Some(Toggled::Mixed),
        },
        expanded: match node.expanded {
            Expanded::None => None,
            Expanded::Collapsed => Some(false),
            Expanded::Expanded => Some(true),
        },
        selected: node.selected.then_some(true),
        numeric: match (node.value, node.range) {
            (Some(value), Some((min, max))) => Some((value, min, max)),
            _ => None,
        },
        live: (node.role == AccessibleRole::Status).then_some(false),
        actions,
        children,
        run: None,
        selection: None,
    }
}

fn spoken_nodes(tree: &AccessTree, scale: f64) -> HashMap<NodeId, Spoken> {
    let id_of = |index: usize| {
        if index == 0 {
            ROOT
        } else {
            NodeId(tree.nodes[index].id)
        }
    };
    let mut out = HashMap::with_capacity(tree.nodes.len() + 1);
    for (index, node) in tree.nodes.iter().enumerate() {
        let mut children: Vec<NodeId> = node.children.iter().map(|&child| id_of(child)).collect();
        if index == 0 {
            children.push(ANNOUNCER);
            let mut root = spoken(node, scale, children);
            root.role = Role::Window;
            out.insert(ROOT, root);
            continue;
        }
        let mut spoken = spoken(node, scale, children);
        if let (Some(text), AccessibleRole::TextInput) = (&node.text, node.role) {
            let runs = Runs::of(text);
            let ids: Vec<NodeId> = (0..runs.runs.len())
                .map_while(|run| run_id(node.id, run))
                .collect();
            if ids.len() == runs.runs.len() {
                if text.contains('\n') {
                    spoken.role = Role::MultilineTextInput;
                }
                spoken.value = None;
                if node.caret.is_some() && !node.disabled {
                    spoken.actions.push(Action::SetTextSelection);
                }
                spoken.selection = node.caret.map(|(anchor, caret)| {
                    let at = |byte: usize| {
                        let (run, character) = runs.position(byte);
                        (ids[run], character)
                    };
                    [at(anchor), at(caret)]
                });
                spoken.children.extend(ids.iter().copied());
                for ((value, lengths, words), id) in runs.runs.into_iter().zip(&ids) {
                    out.insert(
                        *id,
                        Spoken {
                            role: Role::TextRun,
                            value: Some(value),
                            run: Some((lengths, words)),
                            bounds: spoken.bounds,
                            live: None,
                            ..Spoken::announcer("")
                        },
                    );
                }
            }
        }
        out.insert(id_of(index), spoken);
    }
    out
}

#[cfg(test)]
mod tests;
