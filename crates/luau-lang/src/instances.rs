use std::collections::HashMap;

use crate::types::{DocId, NodeId};

thread_local! {
    static READS: std::cell::RefCell<Vec<Vec<u32>>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(crate) fn recording_reads<T>(work: impl FnOnce() -> T) -> (T, Box<[u32]>) {
    READS.with(|reads| reads.borrow_mut().push(Vec::new()));
    let value = work();
    let mut read = READS
        .with(|reads| reads.borrow_mut().pop())
        .unwrap_or_default();
    read.sort_unstable();
    read.dedup();
    (value, read.into_boxed_slice())
}

fn note_read(id: NodeId) {
    READS.with(|reads| {
        if let Some(innermost) = reads.borrow_mut().last_mut() {
            innermost.push(id.0);
        }
    });
}

#[derive(Clone, Debug, Default)]
pub struct InstanceNode {
    pub name: String,
    pub class: String,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub document: Option<DocId>,
}

#[derive(Clone, Debug, Default)]
pub struct InstanceTree {
    nodes: Vec<InstanceNode>,
    root: Option<NodeId>,
    by_document: HashMap<DocId, NodeId>,
    external: Vec<u64>,
    by_external: HashMap<u64, NodeId>,
    detached: usize,
    changed: Vec<u64>,
    clock: u64,
}

impl InstanceTree {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(
        &mut self,
        external: u64,
        name: impl Into<String>,
        class: impl Into<String>,
        parent: Option<NodeId>,
    ) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(InstanceNode {
            name: name.into(),
            class: class.into(),
            parent,
            children: Vec::new(),
            document: None,
        });
        self.external.push(external);
        self.by_external.insert(external, id);
        self.clock += 1;
        self.changed.push(self.clock);
        match parent {
            Some(parent) => {
                if let Some(entry) = self.nodes.get_mut(parent.0 as usize) {
                    entry.children.push(id);
                    self.touch(parent);
                }
            }
            None => {
                if self.root.is_none() {
                    self.root = Some(id);
                }
            }
        }
        id
    }

    pub fn add_loose(
        &mut self,
        external: u64,
        name: impl Into<String>,
        class: impl Into<String>,
    ) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(InstanceNode {
            name: name.into(),
            class: class.into(),
            parent: None,
            children: Vec::new(),
            document: None,
        });
        self.external.push(external);
        self.by_external.insert(external, id);
        self.clock += 1;
        self.changed.push(self.clock);
        id
    }

    pub fn clock(&self) -> u64 {
        self.clock
    }

    pub fn changed_since(&self, nodes: &[u32], clock: u64) -> bool {
        self.clock != clock
            && nodes.iter().any(|node| {
                self.changed
                    .get(*node as usize)
                    .is_none_or(|at| *at > clock)
            })
    }

    fn touch(&mut self, node: NodeId) {
        self.clock += 1;
        if let Some(at) = self.changed.get_mut(node.0 as usize) {
            *at = self.clock;
        }
    }

    pub fn detach(&mut self, external: u64) {
        let Some(id) = self.by_external.remove(&external) else {
            return;
        };
        self.touch(id);
        if let Some(node) = self.nodes.get_mut(id.0 as usize) {
            if let Some(document) = node.document.take() {
                self.by_document.remove(&document);
            }
            node.parent = None;
            node.children = Vec::new();
            node.name = String::new();
            node.class = String::new();
        }
        self.detached += 1;
    }

    pub fn detached(&self) -> usize {
        self.detached
    }

    pub fn set_name(&mut self, node: NodeId, name: &str) {
        if let Some(entry) = self.nodes.get_mut(node.0 as usize)
            && entry.name != name
        {
            entry.name = name.to_owned();
            self.touch(node);
        }
    }

    pub fn set_class(&mut self, node: NodeId, class: &str) {
        if let Some(entry) = self.nodes.get_mut(node.0 as usize)
            && entry.class != class
        {
            entry.class = class.to_owned();
            self.touch(node);
        }
    }

    pub fn set_parent(&mut self, node: NodeId, parent: Option<NodeId>) {
        if let Some(entry) = self.nodes.get_mut(node.0 as usize)
            && entry.parent != parent
        {
            entry.parent = parent;
            self.touch(node);
        }
    }

    pub fn set_children(&mut self, node: NodeId, children: Vec<NodeId>) {
        if let Some(entry) = self.nodes.get_mut(node.0 as usize)
            && entry.children != children
        {
            entry.children = children;
            self.touch(node);
        }
    }

    pub fn set_document(&mut self, node: NodeId, document: DocId) {
        if let Some(entry) = self.nodes.get_mut(node.0 as usize)
            && entry.document != Some(document)
        {
            entry.document = Some(document);
            self.by_document.insert(document, node);
            self.touch(node);
        }
    }

    pub fn root(&self) -> Option<NodeId> {
        self.root
    }

    pub fn get(&self, id: NodeId) -> Option<&InstanceNode> {
        note_read(id);
        self.nodes.get(id.0 as usize)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn external(&self, id: NodeId) -> Option<u64> {
        self.external.get(id.0 as usize).copied()
    }

    pub fn by_external(&self, external: u64) -> Option<NodeId> {
        self.by_external.get(&external).copied()
    }

    pub fn node_of_document(&self, document: DocId) -> Option<NodeId> {
        let node = self.by_document.get(&document).copied();
        if let Some(node) = node {
            note_read(node);
        }
        node
    }

    pub fn child(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.get(parent)?
            .children
            .iter()
            .copied()
            .find(|child| self.get(*child).is_some_and(|node| node.name == name))
    }

    pub fn children(&self, parent: NodeId) -> &[NodeId] {
        self.get(parent)
            .map(|node| node.children.as_slice())
            .unwrap_or(&[])
    }

    pub fn find_descendant(
        &self,
        parent: NodeId,
        test: &dyn Fn(&InstanceNode) -> bool,
    ) -> Option<NodeId> {
        for child in self.children(parent) {
            if self.get(*child).is_some_and(test) {
                return Some(*child);
            }
            if let Some(found) = self.find_descendant(*child, test) {
                return Some(found);
            }
        }
        None
    }

    pub fn find_ancestor(
        &self,
        node: NodeId,
        test: &dyn Fn(&InstanceNode) -> bool,
    ) -> Option<NodeId> {
        let mut at = self.get(node)?.parent;
        while let Some(id) = at {
            let entry = self.get(id)?;
            if test(entry) {
                return Some(id);
            }
            at = entry.parent;
        }
        None
    }

    pub fn path(&self, id: NodeId) -> String {
        let mut names = Vec::new();
        let mut at = Some(id);
        while let Some(node) = at.and_then(|id| self.get(id)) {
            if node.parent.is_none() {
                names.push("game".to_owned());
                break;
            }
            names.push(node.name.clone());
            at = node.parent;
        }
        names.reverse();
        names.join(".")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_children() {
        let mut tree = InstanceTree::new();
        let game = tree.add(1, "Game", "DataModel", None);
        let world = tree.add(2, "World", "World", Some(game));
        let part = tree.add(3, "Baseplate", "Part", Some(world));
        assert_eq!(tree.child(world, "Baseplate"), Some(part));
        assert_eq!(tree.path(part), "game.World.Baseplate");
        assert_eq!(tree.by_external(3), Some(part));
        assert_eq!(
            tree.find_ancestor(part, &|node| node.class == "DataModel"),
            Some(game)
        );
    }
}
