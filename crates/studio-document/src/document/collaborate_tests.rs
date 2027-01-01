use asterune_collaborate_protocol::model::RecordDiff;
use asterune_collaborate_protocol::perm::AllowAll;
use asterune_collaborate_protocol::sequencer::Outcome;
use asterune_collaborate_protocol::session::Update;
use asterune_collaborate_protocol::{
    Author, DocKey, RecordId, RegionEvent, Sequencer, Session, State,
};
use asterune_game_core::blobs::MemoryBlobs;
use asterune_game_core::instance::object::Recipe;
use asterune_game_core::instance::terrain::sculpt::{Brush, SculptOp};
use asterune_game_core::instance::terrain::shapes::Shape;
use asterune_game_core::instance::terrain::{PaletteEntry, TerrainField, TerrainMaterial};
use asterune_game_core::instance::{ClassId, InstanceId};
use asterune_game_core::reflection::{self, Variant};
use asterune_game_core::serialize::json::save_json_subtree;
use asterune_game_core::terrain::sculpt::sculpt;
use asterune_game_core::terrain::{edit, landscape, query};

use super::super::StudioDocument;

const PROJECT: &str = "collaborate-test-project";

struct Peer {
    document: StudioDocument,
    session: Session,
}

struct Collaborate {
    sequencer: Sequencer,
    blobs: MemoryBlobs,
    regions: Vec<(
        asterune_collaborate_protocol::RegionKey,
        Vec<u8>,
        RegionEvent,
    )>,
    peers: Vec<Peer>,
    now: u64,
}

fn changed_ids(update: &Update) -> Vec<RecordId> {
    update
        .diff
        .records
        .iter()
        .map(|change| match change {
            RecordDiff::Added(record) | RecordDiff::Removed(record) => record.id,
            RecordDiff::Changed { new, .. } => new.id,
        })
        .collect()
}

impl Collaborate {
    fn new(mut first: StudioDocument, joining: Vec<StudioDocument>) -> Self {
        let mut collaborate = Self {
            sequencer: Sequencer::new(State::new(0), 0),
            blobs: MemoryBlobs::default(),
            regions: Vec::new(),
            peers: Vec::new(),
            now: 1,
        };
        if !first.is_collaborate() {
            first.collaborate_start(PROJECT, None);
        }
        let shared = first.collaborate_records().unwrap();
        collaborate.join(first, false);
        collaborate.send(0, shared);
        for document in joining {
            collaborate.join(document, true);
        }
        collaborate
    }

    fn join(&mut self, mut document: StudioDocument, take: bool) {
        let index = self.peers.len() as u64;
        let me = Author {
            account: index + 1,
            device: index + 1,
            agent: None,
        };
        let state = self.sequencer.state().clone().with_text_client(index + 1);
        let mut session = Session::new(me, state, self.sequencer.seq());
        session.welcome(self.sequencer.seq(), 0);
        if !document.is_collaborate() {
            document.collaborate_start(PROJECT, None);
        }
        if take {
            document
                .collaborate_apply_all(session.view(), &self.blobs)
                .unwrap();
            document
                .collaborate_reset_regions(session.view(), &self.regions)
                .unwrap();
        }
        self.peers.push(Peer { document, session });
    }

    fn send(&mut self, index: usize, captured: super::Captured) {
        self.queue(index, captured);
        self.flush(index);
    }

    fn queue(&mut self, index: usize, captured: super::Captured) {
        for (kind, _, bytes) in captured.blobs {
            self.blobs.insert(kind, bytes);
        }
        let mut ops = captured.ops;
        let texts = captured
            .texts
            .into_iter()
            .map(|(id, text)| (DocKey::Script(id), text));
        ops.extend(self.peers[index].session.text_ops(texts, "me"));
        if ops.is_empty() {
            return;
        }
        self.now += 1;
        let now = self.now;
        for run in asterune_collaborate_protocol::op::split(
            ops,
            asterune_collaborate_protocol::op::SPLIT_BYTES,
        ) {
            self.peers[index].session.edit(run, "edit", None, now);
        }
    }

    fn flush(&mut self, index: usize) {
        let now = self.now;
        let peer = &mut self.peers[index];
        let me = peer.session.me();
        for batch in peer.session.outgoing(now) {
            let outcome = self.sequencer.submit(me, &batch, &AllowAll, now);
            let Outcome::Accepted {
                entry,
                skipped,
                clashes,
            } = outcome
            else {
                panic!("batch refused: {outcome:?}");
            };
            let seq = entry.as_ref().map(|entry| entry.seq);
            if let Some(entry) = &entry {
                for op in &entry.ops {
                    if let asterune_collaborate_protocol::Op::Region { region, delta } = op {
                        self.regions
                            .push((region.clone(), delta.clone(), RegionEvent::Remote));
                    }
                }
            }
            let update = self.peers[index]
                .session
                .ack(batch.number, seq, &skipped, clashes)
                .unwrap();
            self.bring_in(index, &update);
            let Some(entry) = entry else { continue };
            for other in 0..self.peers.len() {
                if other != index {
                    let update = self.peers[other].session.receive(&entry).unwrap();
                    self.bring_in(other, &update);
                }
            }
        }
    }

    fn bring_in(&mut self, index: usize, update: &Update) {
        let mut ids = changed_ids(update);
        ids.extend(update.texts.iter().filter_map(|(key, _)| match key {
            DocKey::Script(id) => Some(*id),
            DocKey::File(_) => None,
        }));
        let peer = &mut self.peers[index];
        peer.document
            .collaborate_apply(peer.session.view(), ids, &self.blobs)
            .unwrap();
        let view = peer.session.view();
        peer.document
            .collaborate_apply_regions(view, &update.regions)
            .unwrap();
    }

    fn sync(&mut self, index: usize) {
        let captured = self.peers[index].document.collaborate_capture().unwrap();
        self.send(index, captured);
    }

    fn document(&mut self, index: usize) -> &mut StudioDocument {
        &mut self.peers[index].document
    }

    fn find(&self, index: usize, uid: u64) -> InstanceId {
        self.peers[index]
            .document
            .arena()
            .find_by_unique_id(uid)
            .unwrap_or_else(|| panic!("peer {index} lacks {uid:016x}"))
    }
}

fn world(document: &StudioDocument) -> InstanceId {
    document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id
}

fn world_text(document: &StudioDocument) -> String {
    let mut arena = document.arena().share();
    save_json_subtree(&mut arena, world(document), &mut MemoryBlobs::default()).unwrap()
}

fn read(document: &StudioDocument, id: InstanceId, property: &str) -> Variant {
    reflection::read(document.arena(), id, property).unwrap()
}

#[test]
fn join_loads_shared_scene() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    first.rename(part, "Crate").unwrap();
    let uid = first.arena().unique_id(part).unwrap();
    let collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    let theirs = collaborate.find(1, uid);
    assert_eq!(
        collaborate.peers[1]
            .document
            .arena()
            .get(theirs)
            .unwrap()
            .name,
        "Crate"
    );
    assert_eq!(
        world_text(&collaborate.peers[0].document),
        world_text(&collaborate.peers[1].document)
    );
}

#[test]
fn join_at_head_applies_only_differences() {
    let mut first = StudioDocument::blank();
    let crate_ = first.insert_object(Recipe::Block, None).unwrap();
    first.rename(crate_, "Crate").unwrap();
    let barrel = first.insert_object(Recipe::Block, None).unwrap();
    first.rename(barrel, "Barrel").unwrap();
    let barrel_uid = first.arena().unique_id(barrel).unwrap();
    let collaborate = Collaborate::new(first, vec![]);
    let join = |document: StudioDocument| {
        let mut document = document;
        let me = Author {
            account: 7,
            device: 7,
            agent: None,
        };
        let mut session = Session::new(
            me,
            collaborate.sequencer.state().clone(),
            collaborate.sequencer.seq(),
        );
        session.welcome(collaborate.sequencer.seq(), 0);
        document.collaborate_start(PROJECT, None);
        let applied = document
            .collaborate_apply_all(session.view(), &collaborate.blobs)
            .unwrap();
        (document, applied.changed)
    };

    let at_head =
        StudioDocument::from_arena(collaborate.peers[0].document.arena().share()).unwrap();
    let (_, changed) = join(at_head);
    assert_eq!(changed, 0);

    let mut stale =
        StudioDocument::from_arena(collaborate.peers[0].document.arena().share()).unwrap();
    let here = stale.arena().find_by_unique_id(barrel_uid).unwrap();
    stale.rename(here, "Old barrel").unwrap();
    let (stale, changed) = join(stale);
    assert_eq!(changed, 1);
    assert_eq!(stale.arena().get(here).unwrap().name, "Barrel");
}

#[test]
fn edits_replicate_between_documents() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    let uid = first.arena().unique_id(part).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);

    collaborate.document(0).rename(part, "Crate").unwrap();
    collaborate.sync(0);
    let theirs = collaborate.find(1, uid);
    collaborate
        .document(1)
        .set_reflected_property(theirs, "Position", Variant::Vector3([4.0, 5.0, 6.0]))
        .unwrap();
    collaborate
        .document(1)
        .set_reflected_property(theirs, "Renderable.Color", Variant::Color([1.0, 0.0, 0.5]))
        .unwrap();
    collaborate.sync(1);
    let folder = collaborate
        .document(1)
        .insert_instance(ClassId::Folder, None)
        .unwrap();
    collaborate.document(1).rename(folder, "Props").unwrap();
    collaborate
        .document(1)
        .reparent(theirs, Some(folder))
        .unwrap();
    collaborate.sync(1);

    let mine = collaborate.find(0, uid);
    let document = &collaborate.peers[0].document;
    assert_eq!(document.arena().get(mine).unwrap().name, "Crate");
    assert_eq!(
        read(document, mine, "Position"),
        Variant::Vector3([4.0, 5.0, 6.0])
    );
    assert_eq!(
        read(document, mine, "Renderable.Color"),
        Variant::Color([1.0, 0.0, 0.5])
    );
    let parent = document.arena().get(mine).unwrap().parent.unwrap();
    assert_eq!(document.arena().get(parent).unwrap().name, "Props");
    assert_eq!(
        world_text(&collaborate.peers[0].document),
        world_text(&collaborate.peers[1].document)
    );
}

#[test]
fn remote_edit_keeps_instance() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    let uid = first.arena().unique_id(part).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    collaborate.document(0).set_selection([part]);
    let revision = collaborate.document(0).revision();

    let theirs = collaborate.find(1, uid);
    collaborate.document(1).rename(theirs, "Crate").unwrap();
    collaborate.sync(1);

    let document = &collaborate.peers[0].document;
    assert_eq!(document.arena().get(part).unwrap().name, "Crate");
    assert_eq!(document.selection().collect::<Vec<_>>(), vec![part]);
    assert!(!document.can_redo());
    assert_eq!(document.history().len(), 1);
    let changes = document.changes_since(revision).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, super::changes::ChangeKind::Remote);
}

#[test]
fn references_resolve_across_documents() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    let uid = first.arena().unique_id(part).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);

    let theirs = collaborate.find(1, uid);
    let weld = collaborate
        .document(1)
        .insert_instance(ClassId::Weld, None)
        .unwrap();
    collaborate
        .document(1)
        .set_reflected_property(weld, "Object0", Variant::Instance(Some(theirs)))
        .unwrap();
    collaborate
        .document(1)
        .set_attribute(weld, "Target", Variant::Instance(Some(theirs)))
        .unwrap();
    let weld_uid = collaborate.peers[1]
        .document
        .arena()
        .unique_id(weld)
        .unwrap();
    collaborate.sync(1);

    let mine = collaborate.find(0, weld_uid);
    let document = &collaborate.peers[0].document;
    assert_eq!(
        read(document, mine, "Object0"),
        Variant::Instance(Some(part))
    );
    let attribute = document
        .arena()
        .get(mine)
        .unwrap()
        .attributes
        .get("Target")
        .cloned();
    assert_eq!(attribute, Some(Variant::Instance(Some(part))));
}

#[test]
fn undo_skips_fields_others_changed() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    first.rename(part, "Crate").unwrap();
    let uid = first.arena().unique_id(part).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    let before = read(&collaborate.peers[0].document, part, "Position");

    collaborate
        .document(0)
        .edit("Move and rename", |arena| {
            arena.set_name(part, "Box".into())?;
            reflection::write(arena, part, "Position", Variant::Vector3([9.0, 9.0, 9.0]))?;
            Ok(())
        })
        .unwrap();
    collaborate.sync(0);
    let theirs = collaborate.find(1, uid);
    collaborate.document(1).rename(theirs, "Mia's box").unwrap();
    collaborate.sync(1);

    assert!(collaborate.document(0).undo().unwrap());
    assert_eq!(collaborate.peers[0].document.collaborate_skipped(), 1);
    collaborate.sync(0);
    for index in 0..2 {
        let id = collaborate.find(index, uid);
        let document = &collaborate.peers[index].document;
        assert_eq!(document.arena().get(id).unwrap().name, "Mia's box");
        assert_eq!(read(document, id, "Position"), before);
    }

    assert!(collaborate.document(0).redo().unwrap());
    collaborate.sync(0);
    let theirs = collaborate.find(1, uid);
    let document = &collaborate.peers[1].document;
    assert_eq!(document.arena().get(theirs).unwrap().name, "Mia's box");
    assert_eq!(
        read(document, theirs, "Position"),
        Variant::Vector3([9.0, 9.0, 9.0])
    );
}

#[test]
fn delete_undo_restores_original_ids() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    let child = first.insert_instance(ClassId::Folder, Some(part)).unwrap();
    let uid = first.arena().unique_id(part).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    let child_uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(child)
        .unwrap();
    collaborate.find(1, child_uid);

    collaborate.document(0).delete([part]).unwrap();
    collaborate.sync(0);
    assert!(
        collaborate.peers[1]
            .document
            .arena()
            .find_by_unique_id(uid)
            .is_none()
    );

    collaborate.document(0).undo().unwrap();
    collaborate.sync(0);
    let theirs = collaborate.find(1, uid);
    let theirs_child = collaborate.find(1, child_uid);
    let arena = collaborate.peers[1].document.arena();
    assert_eq!(arena.get(theirs_child).unwrap().parent, Some(theirs));
}

#[test]
fn insert_redo_replicates_to_all_peers() {
    let mut collaborate = Collaborate::new(StudioDocument::blank(), vec![StudioDocument::blank()]);
    let lamp = collaborate
        .document(0)
        .insert_object(Recipe::Block, None)
        .unwrap();
    collaborate.document(0).rename(lamp, "Lamp").unwrap();
    collaborate.sync(0);
    let uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(lamp)
        .unwrap();
    collaborate.find(1, uid);

    for _ in 0..2 {
        assert!(collaborate.document(0).undo().unwrap());
    }
    collaborate.sync(0);
    assert!(
        collaborate.peers[1]
            .document
            .arena()
            .find_by_unique_id(uid)
            .is_none()
    );
    for _ in 0..2 {
        assert!(collaborate.document(0).redo().unwrap());
    }
    collaborate.sync(0);
    let theirs = collaborate.find(1, uid);
    assert_eq!(
        collaborate.peers[1]
            .document
            .arena()
            .get(theirs)
            .unwrap()
            .name,
        "Lamp"
    );
}

#[test]
fn replaced_record_keeps_subtree() {
    let mut collaborate = Collaborate::new(StudioDocument::blank(), vec![StudioDocument::blank()]);
    let outer = collaborate
        .document(0)
        .insert_instance(ClassId::Folder, None)
        .unwrap();
    let child = collaborate
        .document(0)
        .insert_instance(ClassId::Folder, Some(outer))
        .unwrap();
    let grandchild = collaborate
        .document(0)
        .insert_instance(ClassId::Folder, Some(child))
        .unwrap();
    collaborate.sync(0);
    let arena = collaborate.peers[0].document.arena();
    let (child_uid, grandchild_uid) = (
        arena.unique_id(child).unwrap(),
        arena.unique_id(grandchild).unwrap(),
    );

    let fresh = asterune_game_core::instance::fresh_unique_id();
    collaborate
        .document(0)
        .arena
        .set_unique_id(outer, Some(fresh))
        .unwrap();
    collaborate.document(0).rename(child, "Inner").unwrap();
    collaborate.sync(0);

    let theirs_outer = collaborate.find(1, fresh);
    let theirs_child = collaborate.find(1, child_uid);
    let theirs_grandchild = collaborate.find(1, grandchild_uid);
    let arena = collaborate.peers[1].document.arena();
    assert_eq!(arena.get(theirs_child).unwrap().parent, Some(theirs_outer));
    assert_eq!(arena.get(theirs_child).unwrap().name, "Inner");
    assert_eq!(
        arena.get(theirs_grandchild).unwrap().parent,
        Some(theirs_child)
    );
}

#[test]
fn undo_and_redo_between_captures_send_nothing() {
    let mut collaborate = Collaborate::new(StudioDocument::blank(), vec![StudioDocument::blank()]);
    let lamp = collaborate
        .document(0)
        .insert_object(Recipe::Block, None)
        .unwrap();
    collaborate.sync(0);
    let uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(lamp)
        .unwrap();
    collaborate.find(1, uid);

    assert!(collaborate.document(0).undo().unwrap());
    assert!(collaborate.document(0).redo().unwrap());
    let captured = collaborate.document(0).collaborate_capture().unwrap();
    assert!(captured.ops.is_empty(), "{:?}", captured.ops);
    collaborate.sync(0);
    assert!(
        collaborate.peers[1]
            .document
            .arena()
            .find_by_unique_id(uid)
            .is_some()
    );
}

#[test]
fn insert_undo_skips_remotely_modified_subtree() {
    let mut collaborate = Collaborate::new(StudioDocument::blank(), vec![StudioDocument::blank()]);
    let folder = collaborate
        .document(0)
        .insert_instance(ClassId::Folder, None)
        .unwrap();
    collaborate.sync(0);
    let uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(folder)
        .unwrap();
    let theirs = collaborate.find(1, uid);
    collaborate
        .document(1)
        .insert_instance(ClassId::Folder, Some(theirs))
        .unwrap();
    collaborate.sync(1);

    collaborate.document(0).undo().unwrap();
    assert_eq!(collaborate.peers[0].document.collaborate_skipped(), 1);
    collaborate.sync(0);
    assert!(
        collaborate.peers[1]
            .document
            .arena()
            .find_by_unique_id(uid)
            .is_some()
    );
}

#[test]
fn open_session_defers_remote_changes() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    let other = first.insert_object(Recipe::Block, None).unwrap();
    let uid = first.arena().unique_id(part).unwrap();
    let other_uid = first.arena().unique_id(other).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);

    collaborate
        .document(0)
        .preview_begin("Tune", "test")
        .unwrap();
    collaborate
        .document(0)
        .preview_apply(false, |document| document.rename(part, "Preview"))
        .unwrap();
    assert!(
        collaborate
            .document(0)
            .collaborate_capture()
            .unwrap()
            .ops
            .is_empty()
    );

    let theirs = collaborate.find(1, other_uid);
    collaborate.document(1).rename(theirs, "Remote").unwrap();
    collaborate.sync(1);
    assert_ne!(
        collaborate.peers[0]
            .document
            .arena()
            .get(other)
            .unwrap()
            .name,
        "Remote"
    );

    assert!(!collaborate.peers[0].document.collaborate_waiting());
    collaborate.document(0).preview_commit().unwrap();
    assert!(collaborate.peers[0].document.collaborate_waiting());
    let blobs = MemoryBlobs::default();
    let peer = &mut collaborate.peers[0];
    assert!(
        peer.document
            .collaborate_apply(peer.session.view(), [], &blobs)
            .is_err()
    );
    collaborate.sync(0);
    let peer = &mut collaborate.peers[0];
    peer.document
        .collaborate_apply(peer.session.view(), [], &blobs)
        .unwrap();
    assert_eq!(
        collaborate.peers[0]
            .document
            .arena()
            .get(other)
            .unwrap()
            .name,
        "Remote"
    );
    assert!(!collaborate.peers[0].document.collaborate_waiting());
    let theirs = collaborate.find(1, uid);
    assert_eq!(
        collaborate.peers[1]
            .document
            .arena()
            .get(theirs)
            .unwrap()
            .name,
        "Preview"
    );
}

#[test]
fn whole_sync_waits_for_open_session() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    let other = first.insert_object(Recipe::Block, None).unwrap();
    let other_uid = first.arena().unique_id(other).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    let theirs = collaborate.find(1, other_uid);
    collaborate.document(1).rename(theirs, "Remote").unwrap();
    collaborate.sync(1);

    collaborate
        .document(0)
        .preview_begin("Tune", "test")
        .unwrap();
    collaborate
        .document(0)
        .preview_apply(false, |document| document.rename(part, "Preview"))
        .unwrap();
    let blobs = MemoryBlobs::default();
    let peer = &mut collaborate.peers[0];
    let applied = peer
        .document
        .collaborate_apply_all(peer.session.view(), &blobs)
        .unwrap();
    assert!(applied.deferred);
    peer.document.preview_cancel().unwrap();
    assert!(peer.document.collaborate_capture().unwrap().ops.is_empty());
    assert!(peer.document.collaborate_waiting());
    let applied = peer
        .document
        .collaborate_apply(peer.session.view(), [], &blobs)
        .unwrap();
    assert!(applied.all);
    assert_eq!(
        collaborate.peers[0]
            .document
            .arena()
            .get(other)
            .unwrap()
            .name,
        "Remote"
    );
    assert!(
        collaborate.peers[0]
            .document
            .collaborate_capture()
            .unwrap()
            .ops
            .is_empty()
    );
}

#[test]
fn remote_delete_ends_target_session() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    let uid = first.arena().unique_id(part).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);

    collaborate
        .document(0)
        .preview_begin("Tune", "test")
        .unwrap();
    collaborate
        .document(0)
        .preview_apply(false, |document| document.rename(part, "Preview"))
        .unwrap();
    let theirs = collaborate.find(1, uid);
    collaborate.document(1).delete([theirs]).unwrap();
    collaborate.sync(1);

    let document = &collaborate.peers[0].document;
    assert!(document.preview().is_none());
    assert!(document.arena().find_by_unique_id(uid).is_none());
}

#[test]
fn unchanged_document_skips_capture() {
    let mut collaborate = Collaborate::new(StudioDocument::blank(), vec![StudioDocument::blank()]);
    assert!(
        collaborate
            .document(0)
            .collaborate_capture()
            .unwrap()
            .ops
            .is_empty()
    );
    assert!(
        collaborate
            .document(1)
            .collaborate_capture()
            .unwrap()
            .ops
            .is_empty()
    );
    let folder = collaborate
        .document(0)
        .insert_instance(ClassId::Folder, None)
        .unwrap();
    collaborate.document(0).rename(folder, "Level").unwrap();
    collaborate.sync(0);
    let captured = collaborate.document(1).collaborate_capture().unwrap();
    assert!(captured.ops.is_empty(), "{:?}", captured.ops);
}

#[test]
fn scenes_use_independent_worlds() {
    let mut first = StudioDocument::blank();
    let part = first.insert_object(Recipe::Block, None).unwrap();
    let part_uid = first.arena().unique_id(part).unwrap();
    first.collaborate_start(PROJECT, Some("arena"));
    let mut second = StudioDocument::blank();
    let world_uid = first.arena().unique_id(world(&first)).unwrap();
    let second_world = world(&second);
    second
        .arena
        .set_unique_id(second_world, Some(world_uid))
        .unwrap();
    second.collaborate_start(PROJECT, Some("lobby"));
    let mut collaborate = Collaborate::new(first, vec![second]);
    assert!(
        collaborate.peers[1]
            .document
            .arena()
            .find_by_unique_id(part_uid)
            .is_none()
    );

    let server = {
        let arena = collaborate.peers[0].document.arena();
        arena
            .iter()
            .find(|node| {
                node.name == "Server" && node.parent == Some(collaborate.peers[0].document.root())
            })
            .expect("a Server root")
            .id
    };
    let script = collaborate
        .document(0)
        .insert_instance(ClassId::ModuleScript, Some(server))
        .unwrap();
    collaborate.document(0).rename(script, "Rules").unwrap();
    collaborate.sync(0);
    let uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(script)
        .unwrap();
    let theirs = collaborate.find(1, uid);
    let arena = collaborate.peers[1].document.arena();
    assert_eq!(arena.get(theirs).unwrap().name, "Rules");
    let parent = arena.get(theirs).unwrap().parent.unwrap();
    assert_eq!(arena.get(parent).unwrap().name, "Server");

    collaborate
        .document(1)
        .insert_instance(ClassId::Folder, None)
        .unwrap();
    collaborate.sync(1);
    assert!(
        collaborate
            .document(0)
            .collaborate_capture()
            .unwrap()
            .ops
            .is_empty()
    );
    assert_eq!(
        collaborate.peers[0]
            .document
            .arena()
            .find_by_unique_id(part_uid),
        Some(part)
    );
}

#[test]
fn records_exclude_adjacent_scene() {
    let mut first = StudioDocument::blank();
    let piece = first.insert_instance(ClassId::Folder, None).unwrap();
    let part = first.insert_object(Recipe::Block, Some(piece)).unwrap();
    let mut link = asterune_game_core::scene::SceneLink::new("vault");
    link.beside = true;
    first.arena.get_mut(piece).unwrap().scene = Some(Box::new(link));
    let piece_uid = asterune_game_core::instance::fresh_unique_id();
    first.arena.set_unique_id(piece, Some(piece_uid)).unwrap();
    let part_uid = first.arena().unique_id(part).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    let theirs = collaborate.peers[1].document.arena();
    assert!(theirs.find_by_unique_id(piece_uid).is_none());
    assert!(theirs.find_by_unique_id(part_uid).is_none());

    collaborate.document(0).rename(part, "Guard").unwrap();
    assert!(
        collaborate
            .document(0)
            .collaborate_capture()
            .unwrap()
            .ops
            .is_empty()
    );
    assert_eq!(
        collaborate.peers[0]
            .document
            .arena()
            .find_by_unique_id(part_uid),
        Some(part)
    );
}

fn source(document: &StudioDocument, id: InstanceId) -> String {
    match &document.arena().get(id).unwrap().component {
        asterune_game_core::instance::InstanceComponent::Script(script) => script.source.clone(),
        _ => panic!("not a script"),
    }
}

fn set_source(collaborate: &mut Collaborate, index: usize, id: InstanceId, text: &str) {
    collaborate
        .document(index)
        .set_script_property(id, super::super::ScriptProperty::Source(text.into()))
        .unwrap();
}

fn shared_script(text: &str) -> (Collaborate, InstanceId, InstanceId) {
    let mut collaborate = Collaborate::new(StudioDocument::blank(), vec![StudioDocument::blank()]);
    let server = collaborate.peers[0]
        .document
        .arena()
        .iter()
        .find(|node| {
            node.name == "Server" && node.parent == Some(collaborate.peers[0].document.root())
        })
        .unwrap()
        .id;
    let script = collaborate
        .document(0)
        .insert_instance(ClassId::ModuleScript, Some(server))
        .unwrap();
    collaborate.document(0).rename(script, "Rules").unwrap();
    set_source(&mut collaborate, 0, script, text);
    collaborate.sync(0);
    let uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(script)
        .unwrap();
    let theirs = collaborate.find(1, uid);
    (collaborate, script, theirs)
}

#[test]
fn script_source_travels_as_text() {
    let (collaborate, _, theirs) = shared_script("return 1\n");
    assert_eq!(source(&collaborate.peers[1].document, theirs), "return 1\n");
    let uid = collaborate.peers[1]
        .document
        .arena()
        .unique_id(theirs)
        .unwrap();
    let record = collaborate.peers[1].session.view().record(uid).unwrap();
    assert!(
        !record
            .fields
            .contains_key(&asterune_collaborate_protocol::Field::Property(
                "Source".into()
            )),
        "the source is no record field"
    );
}

#[test]
fn concurrent_source_edits_merge() {
    let (mut collaborate, mine, theirs) = shared_script("local a = 1\nlocal b = 2\n");
    set_source(&mut collaborate, 0, mine, "local a = 10\nlocal b = 2\n");
    set_source(&mut collaborate, 1, theirs, "local a = 1\nlocal b = 20\n");
    let first = collaborate.document(0).collaborate_capture().unwrap();
    let second = collaborate.document(1).collaborate_capture().unwrap();
    collaborate.queue(0, first);
    collaborate.queue(1, second);
    collaborate.flush(0);
    collaborate.flush(1);
    let merged = "local a = 10\nlocal b = 20\n";
    assert_eq!(source(&collaborate.peers[0].document, mine), merged);
    assert_eq!(source(&collaborate.peers[1].document, theirs), merged);
}

#[test]
fn source_undo_preserves_subsequent_edits() {
    let (mut collaborate, mine, theirs) = shared_script("local a = 1\n");
    set_source(&mut collaborate, 1, theirs, "local a = 2\n");
    collaborate.sync(1);
    assert_eq!(
        source(&collaborate.peers[0].document, mine),
        "local a = 2\n"
    );
    collaborate.document(1).undo().unwrap();
    collaborate.sync(1);
    assert_eq!(
        source(&collaborate.peers[0].document, mine),
        "local a = 1\n",
        "undone for everyone"
    );
    assert_eq!(
        source(&collaborate.peers[1].document, theirs),
        "local a = 1\n"
    );

    collaborate.document(1).redo().unwrap();
    collaborate.sync(1);
    set_source(&mut collaborate, 0, mine, "local a = 2\nlocal b = 3\n");
    collaborate.sync(0);
    collaborate.document(1).undo().unwrap();
    assert_eq!(collaborate.peers[1].document.collaborate_skipped(), 1);
    collaborate.sync(1);
    assert_eq!(
        source(&collaborate.peers[0].document, mine),
        "local a = 2\nlocal b = 3\n"
    );
}

#[test]
fn script_delete_undo_restores_source() {
    let (mut collaborate, mine, _) = shared_script("return 42\n");
    let uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(mine)
        .unwrap();
    collaborate.document(0).delete([mine]).unwrap();
    collaborate.sync(0);
    assert!(collaborate.document(0).undo().unwrap());
    collaborate.sync(0);
    let back = collaborate.find(0, uid);
    let theirs = collaborate.find(1, uid);
    assert_eq!(source(&collaborate.peers[0].document, back), "return 42\n");
    assert_eq!(
        source(&collaborate.peers[1].document, theirs),
        "return 42\n"
    );
}

#[test]
fn renaming_script_keeps_source() {
    let (mut collaborate, mine, theirs) = shared_script("print('hi')\n");
    collaborate.document(1).rename(theirs, "Laws").unwrap();
    collaborate.sync(1);
    assert_eq!(
        collaborate.peers[0]
            .document
            .arena()
            .get(mine)
            .unwrap()
            .name,
        "Laws"
    );
    assert_eq!(
        source(&collaborate.peers[0].document, mine),
        "print('hi')\n"
    );
    collaborate.document(1).undo().unwrap();
    collaborate.sync(1);
    assert_eq!(
        collaborate.peers[0]
            .document
            .arena()
            .get(mine)
            .unwrap()
            .name,
        "Rules"
    );
    assert_eq!(
        source(&collaborate.peers[0].document, mine),
        "print('hi')\n"
    );
    assert_eq!(
        source(&collaborate.peers[1].document, theirs),
        "print('hi')\n"
    );
}

fn field(document: &StudioDocument) -> &TerrainField {
    &document.terrain().expect("terrain").field
}

fn assert_same_ground(collaborate: &Collaborate) {
    let [first, second] = [0, 1].map(|index| field(&collaborate.peers[index].document));
    assert!(!first.is_empty());
    assert_eq!(first.differing_tiles(second), []);
}

fn shared_terrain() -> Collaborate {
    let mut first = StudioDocument::blank();
    first
        .terrain_edit("Fill", |field| {
            landscape::flat(
                field,
                glam::IVec2::splat(-16),
                glam::IVec2::splat(16),
                1.0,
                TerrainMaterial::GRASS,
            );
            Ok(())
        })
        .unwrap();
    let collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    assert_same_ground(&collaborate);
    collaborate
}

fn dab(collaborate: &mut Collaborate, index: usize, op: SculptOp, material: TerrainMaterial) {
    let brush = Brush {
        center: glam::Vec3::Y,
        radius: 6.0,
        strength: 1.0,
        material,
        ..Brush::default()
    };
    collaborate
        .document(index)
        .terrain_edit("Dab", |field| {
            sculpt(field, op, &brush);
            Ok(())
        })
        .unwrap();
}

fn dab_together(collaborate: &mut Collaborate, op: SculptOp, materials: [TerrainMaterial; 2]) {
    for (index, material) in materials.into_iter().enumerate() {
        dab(collaborate, index, op, material);
    }
    let first = collaborate.document(0).collaborate_capture().unwrap();
    let second = collaborate.document(1).collaborate_capture().unwrap();
    collaborate.queue(0, first);
    collaborate.queue(1, second);
    collaborate.flush(0);
    collaborate.flush(1);
}

fn top(document: &StudioDocument, x: f32) -> f32 {
    query::surface_height(field(document), x, 0.0, 10.0, -10.0).expect("ground")
}

#[test]
fn concurrent_terrain_sculpts_accumulate() {
    let mut alone = shared_terrain();
    dab(&mut alone, 0, SculptOp::Grow, TerrainMaterial::GRASS);
    let raised = top(&alone.peers[0].document, 0.0) - 1.0;
    assert!(raised > 0.1, "{raised}");

    let mut collaborate = shared_terrain();
    dab_together(
        &mut collaborate,
        SculptOp::Grow,
        [TerrainMaterial::GRASS; 2],
    );
    assert_same_ground(&collaborate);
    let document = &collaborate.peers[1].document;
    let both = top(document, 0.0) - 1.0;
    assert!(
        (both - raised * 2.0).abs() < 0.03,
        "{both} of twice {raised}"
    );
    assert_eq!(top(document, 9.0), 1.0);
}

#[test]
fn concurrent_paint_converges_in_server_order() {
    let mut collaborate = shared_terrain();
    dab_together(
        &mut collaborate,
        SculptOp::Paint,
        [TerrainMaterial::SLATE, TerrainMaterial::SAND],
    );
    assert_same_ground(&collaborate);
    let painted = query::sample(field(&collaborate.peers[0].document), glam::Vec3::Y);
    assert_eq!(painted.material, TerrainMaterial::SAND);
}

#[test]
fn concurrent_palette_edits_keep_both_peers_layers() {
    let mut collaborate = shared_terrain();
    let entry = |name: &str| PaletteEntry {
        name: Some(name.to_owned()),
        material: Some(TerrainMaterial::GRAVEL),
        ..PaletteEntry::default()
    };
    let edits = [(128, entry("River bed")), (129, entry("Track"))];
    for (index, (layer, entry)) in edits.iter().enumerate() {
        collaborate
            .document(index)
            .terrain_edit("Layer", |field| {
                field.edit_palette(|palette| {
                    palette.entries.insert(*layer, entry.clone());
                });
                Ok(())
            })
            .unwrap();
    }
    let first = collaborate.document(0).collaborate_capture().unwrap();
    let second = collaborate.document(1).collaborate_capture().unwrap();
    collaborate.queue(0, first);
    collaborate.queue(1, second);
    collaborate.flush(0);
    collaborate.flush(1);
    assert_same_ground(&collaborate);
    let entries = &field(&collaborate.peers[0].document).palette().entries;
    assert_eq!(*entries, edits.into_iter().collect());
}

#[test]
fn refused_stroke_preserves_remote_changes() {
    let mut collaborate = shared_terrain();
    dab(&mut collaborate, 1, SculptOp::Paint, TerrainMaterial::SAND);
    let mine = collaborate.document(1).collaborate_capture().unwrap();
    dab(&mut collaborate, 0, SculptOp::Paint, TerrainMaterial::SLATE);
    collaborate.sync(0);
    let refused: Vec<_> = mine
        .ops
        .iter()
        .filter_map(|op| match op {
            asterune_collaborate_protocol::Op::Region { region, delta } => {
                Some((region.clone(), delta.clone(), RegionEvent::Refused))
            }
            _ => None,
        })
        .collect();
    assert!(!refused.is_empty());
    let peer = &mut collaborate.peers[1];
    peer.document
        .collaborate_apply_regions(peer.session.view(), &refused)
        .unwrap();
    assert_same_ground(&collaborate);
}

#[test]
fn region_deltas_wait_for_owner_creation() {
    use asterune_game_core::instance::foliage_brush::{FoliageBrush, FoliageBrushOp};
    let mut first = StudioDocument::blank();
    let slab = first.insert_object(Recipe::Block, None).unwrap();
    first
        .set_reflected_property(slab, "Geometry.Size", Variant::Vector3([200.0, 1.0, 200.0]))
        .unwrap();
    first
        .set_reflected_property(slab, "Position", Variant::Vector3([0.0, -0.5, 0.0]))
        .unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    let foliage = collaborate
        .document(0)
        .insert_instance(ClassId::Foliage, None)
        .unwrap();
    let uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(foliage)
        .unwrap();
    let brush = FoliageBrush {
        centre: glam::Vec3::ZERO,
        radius: 20.0,
        strength: 1.0,
        seed: 3,
    };
    collaborate
        .document(0)
        .begin_foliage_stroke(foliage, "Paint")
        .unwrap();
    collaborate
        .document(0)
        .foliage_stroke(FoliageBrushOp::Paint { kind: 0 }, brush)
        .unwrap();
    collaborate.document(0).end_foliage_stroke().unwrap();
    let painted = collaborate.peers[0]
        .document
        .foliage(foliage)
        .unwrap()
        .count();
    assert!(painted > 0);
    let captured = collaborate.document(0).collaborate_capture().unwrap();
    collaborate.queue(0, captured);
    let me = collaborate.peers[0].session.me();
    let mut updates = Vec::new();
    for batch in collaborate.peers[0].session.outgoing(collaborate.now) {
        let Outcome::Accepted {
            entry: Some(entry), ..
        } = collaborate
            .sequencer
            .submit(me, &batch, &AllowAll, collaborate.now)
        else {
            panic!("refused");
        };
        updates.push(collaborate.peers[1].session.receive(&entry).unwrap());
    }
    let regions: Vec<_> = updates
        .iter()
        .flat_map(|update| update.regions.clone())
        .collect();
    assert!(!regions.is_empty());
    let peer = &mut collaborate.peers[1];
    let view = peer.session.view();
    let applied = peer
        .document
        .collaborate_apply_regions(view, &regions)
        .unwrap();
    assert_eq!(applied.taken, 0);
    let ids: Vec<RecordId> = updates.iter().flat_map(changed_ids).collect();
    peer.document
        .collaborate_apply(view, ids, &collaborate.blobs)
        .unwrap();
    let applied = peer
        .document
        .collaborate_apply_regions(view, &regions)
        .unwrap();
    assert_eq!(applied.taken, regions.len());
    let theirs = collaborate.find(1, uid);
    assert_eq!(
        collaborate.peers[1]
            .document
            .foliage(theirs)
            .unwrap()
            .count(),
        painted
    );
}

#[test]
fn foliage_paint_replicates_between_documents() {
    use asterune_game_core::instance::foliage_brush::{FoliageBrush, FoliageBrushOp};
    let mut first = StudioDocument::blank();
    let slab = first.insert_object(Recipe::Block, None).unwrap();
    first
        .set_reflected_property(slab, "Geometry.Size", Variant::Vector3([200.0, 1.0, 200.0]))
        .unwrap();
    first
        .set_reflected_property(slab, "Position", Variant::Vector3([0.0, -0.5, 0.0]))
        .unwrap();
    let foliage = first.insert_instance(ClassId::Foliage, None).unwrap();
    let uid = first.arena().unique_id(foliage).unwrap();
    let mut collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    let theirs = collaborate.find(1, uid);
    let brush = FoliageBrush {
        centre: glam::Vec3::ZERO,
        radius: 20.0,
        strength: 1.0,
        seed: 3,
    };
    collaborate
        .document(0)
        .begin_foliage_stroke(foliage, "Paint")
        .unwrap();
    collaborate
        .document(0)
        .foliage_stroke(FoliageBrushOp::Paint { kind: 0 }, brush)
        .unwrap();
    collaborate.document(0).end_foliage_stroke().unwrap();
    let painted = collaborate.peers[0]
        .document
        .foliage(foliage)
        .unwrap()
        .count();
    assert!(painted > 0);
    collaborate.sync(0);
    assert_eq!(
        collaborate.peers[1]
            .document
            .foliage(theirs)
            .unwrap()
            .count(),
        painted
    );
    collaborate
        .document(1)
        .begin_foliage_stroke(theirs, "Erase")
        .unwrap();
    collaborate
        .document(1)
        .foliage_stroke(FoliageBrushOp::Erase { kind: None }, brush)
        .unwrap();
    collaborate.document(1).end_foliage_stroke().unwrap();
    let left = collaborate.peers[1]
        .document
        .foliage(theirs)
        .unwrap()
        .count();
    assert!(left < painted);
    collaborate.sync(1);
    assert_eq!(
        collaborate.peers[0]
            .document
            .foliage(foliage)
            .unwrap()
            .count(),
        left
    );
}

#[test]
fn renaming_terrain_keeps_ground() {
    let mut collaborate = shared_terrain();
    let terrain = collaborate.peers[0].document.terrain_id().unwrap();
    collaborate.document(0).rename(terrain, "Ground").unwrap();
    collaborate.sync(0);
    let theirs = &collaborate.peers[1].document;
    let id = theirs.terrain_id().unwrap();
    assert_eq!(theirs.arena().get(id).unwrap().name, "Ground");
    assert_eq!(top(theirs, 0.0), 1.0);
    assert_same_ground(&collaborate);
}

#[test]
fn opening_rebuilds_terrain_from_workspace_not_files() {
    let ball = |document: &mut StudioDocument, radius: f32, material| {
        let shape = Shape::Ball {
            center: glam::Vec3::ZERO,
            radius,
        };
        document
            .terrain_edit("Fill", |field| {
                edit::fill(field, &shape, Some(material));
                Ok(())
            })
            .unwrap();
    };
    let mut first = StudioDocument::blank();
    ball(&mut first, 2.0, TerrainMaterial::GRASS);
    let stale = StudioDocument::from_arena(first.arena().share()).unwrap();
    ball(&mut first, 4.0, TerrainMaterial::ROCK);
    let collaborate = Collaborate::new(first, vec![stale]);
    let theirs = &collaborate.peers[1].document;
    assert!((top(theirs, 0.0) - 4.0).abs() < 0.05);
    let seen = query::sample(field(theirs), glam::Vec3::Y * 4.0);
    assert_eq!(seen.material, TerrainMaterial::ROCK);
    assert_same_ground(&collaborate);
}

fn shared_pair(
    make: impl FnOnce(&mut StudioDocument) -> InstanceId,
) -> (Collaborate, InstanceId, InstanceId) {
    let mut first = StudioDocument::blank();
    first.collaborate_start(PROJECT, None);
    let made = make(&mut first);
    let uid = first.arena().unique_id(made).unwrap();
    let collaborate = Collaborate::new(first, vec![StudioDocument::blank()]);
    let theirs = collaborate.find(1, uid);
    (collaborate, made, theirs)
}

#[test]
fn keyframe_events_replicate_between_documents() {
    let (mut collaborate, sequence, theirs) = shared_pair(|document| {
        document
            .insert_instance(ClassId::KeyframeSequence, None)
            .unwrap()
    });
    collaborate
        .document(0)
        .add_animation_event(sequence, 0.5, "Footstep", "left")
        .unwrap();
    collaborate.sync(0);
    let arena = collaborate.peers[1].document.arena();
    let marker = arena
        .descendants(theirs)
        .into_iter()
        .filter_map(|id| arena.get(id))
        .find(|node| node.class == ClassId::KeyframeMarker)
        .expect("the event's marker");
    assert_eq!(marker.name, "Footstep");
    match &marker.component {
        asterune_game_core::instance::InstanceComponent::KeyframeMarker(event) => {
            assert_eq!(event.value, "left")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn curve_points_replicate_between_documents() {
    let (mut collaborate, curve, theirs) = shared_pair(|document| {
        document
            .curve_through("Road", &[glam::Vec3::ZERO, glam::Vec3::new(10.0, 0.0, 0.0)])
            .unwrap()
    });
    collaborate
        .document(0)
        .edit_curve(curve, "Move Point", |shape| {
            shape.points[1].position = glam::Vec3::new(10.0, 3.0, -2.0);
            Ok(())
        })
        .unwrap();
    collaborate.sync(0);
    let shape = collaborate.peers[1].document.curve(theirs).unwrap();
    assert_eq!(shape.points.len(), 2);
    assert_eq!(shape.points[1].position, glam::Vec3::new(10.0, 3.0, -2.0));
}

#[test]
fn animation_graph_edits_replicate_between_documents() {
    use asterune_game_core::animation::graph::{GraphDef, ParameterDef, ParameterKind};
    let empty: GraphDef = serde_json::from_value(serde_json::json!({})).unwrap();
    let start = empty.clone();
    let (mut collaborate, graph, theirs) =
        shared_pair(move |document| document.create_graph(None, "Locomotion", start).unwrap());
    let mut next = empty;
    next.parameters
        .push(ParameterDef::new("Speed", ParameterKind::Float));
    collaborate
        .document(0)
        .set_graph(graph, next.clone(), "Add Parameter", false)
        .unwrap();
    collaborate.sync(0);
    assert_eq!(
        collaborate.peers[1].document.graph(theirs).as_deref(),
        Some(&next)
    );
}

#[test]
fn material_variants_replicate_between_documents() {
    use asterune_game_core::instance::InstanceComponent;
    let (mut collaborate, part, theirs) =
        shared_pair(|document| document.insert_object(Recipe::Block, None).unwrap());
    let variant = collaborate.document(0).new_material_variant(part).unwrap();
    collaborate
        .document(0)
        .set_reflected_property(variant, "Roughness", Variant::Float(0.3))
        .unwrap();
    collaborate.sync(0);
    let uid = collaborate.peers[0]
        .document
        .arena()
        .unique_id(variant)
        .unwrap();
    let copy = collaborate.find(1, uid);
    let made = |document: &StudioDocument, id| match &document.arena().get(id).unwrap().component {
        InstanceComponent::MaterialVariant(variant) => variant.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        made(&collaborate.peers[1].document, copy),
        made(&collaborate.peers[0].document, variant)
    );
    assert!((made(&collaborate.peers[1].document, copy).roughness - 0.3).abs() < 1e-6);
    let worn = |document: &StudioDocument, id| {
        document
            .arena()
            .object(id)
            .unwrap()
            .renderable
            .as_ref()
            .unwrap()
            .material_variant()
            .to_owned()
    };
    let name = worn(&collaborate.peers[0].document, part);
    assert!(!name.is_empty());
    assert_eq!(worn(&collaborate.peers[1].document, theirs), name);
}

#[test]
#[ignore = "manual: the Collaborate performance gates"]
fn collaborate_bench() {
    use asterune_game_core::instance::InstanceComponent;
    use asterune_game_core::instance::object::{ObjectComponent, Pose};
    use std::time::Instant;

    let count: usize = std::env::var("COLLABORATE_BENCH_INSTANCES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1_000_000);
    let made = Instant::now();
    let blank = StudioDocument::blank();
    let world = world(&blank);
    let mut arena = blank.arena().share();
    let mut parts = Vec::with_capacity(count);
    let mut folder = world;
    for index in 0..count {
        if index % 1000 == 0 {
            folder = arena.allocate(
                ClassId::Folder,
                format!("Block{}", index / 1000),
                InstanceComponent::None,
            );
            arena.set_parent(folder, Some(world)).unwrap();
        }
        let pose = Pose::at(glam::Vec3::new(index as f32, 0.0, 0.0));
        let block = ObjectComponent::block(pose, glam::Vec3::ONE, [0.5, 0.5, 0.5, 1.0]);
        let id = arena.allocate(
            ClassId::Object,
            format!("Brick{index}"),
            InstanceComponent::Object(block),
        );
        arena.note_component_replaced(id);
        arena.set_parent(id, Some(folder)).unwrap();
        parts.push(id);
    }
    let first = StudioDocument::from_arena(arena.share()).unwrap();
    let second = StudioDocument::from_arena(arena).unwrap();
    let mut collaborate = Collaborate::new(first, vec![second]);
    eprintln!(
        "COLLABORATE_BENCH setup instances={count} s={:.1}",
        made.elapsed().as_secs_f64()
    );
    let median = |mut samples: Vec<f64>| {
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    };
    let report = |name: &str, ms: f64, gate: f64| {
        let verdict = if ms <= gate { "ok" } else { "OVER" };
        eprintln!("COLLABORATE_BENCH {name} ms={ms:.3} gate={gate} {verdict}");
    };

    let mut samples = Vec::new();
    for round in 0..21 {
        let part = parts[(round * 7919) % count];
        collaborate
            .document(0)
            .rename(part, format!("Renamed{round}"))
            .unwrap();
        let started = Instant::now();
        let captured = collaborate.document(0).collaborate_capture().unwrap();
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(captured.ops.len(), 1);
        collaborate.send(0, captured);
    }
    report("capture.one_edit", median(samples), 0.5);

    let mut samples = Vec::new();
    for _ in 0..101 {
        let started = Instant::now();
        let captured = collaborate.document(0).collaborate_capture().unwrap();
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        assert!(captured.ops.is_empty());
    }
    report("capture.idle_frame", median(samples), 0.33);

    let moved: Vec<InstanceId> = parts
        .iter()
        .step_by(count / 10_000)
        .copied()
        .take(10_000)
        .collect();
    let mut samples = Vec::new();
    for round in 0..5 {
        collaborate.document(0).batched("Move", |document| {
            for (index, id) in moved.iter().enumerate() {
                let at = Variant::Vector3([index as f32, round as f32 + 1.0, 0.0]);
                document
                    .set_reflected_property(*id, "Position", at)
                    .unwrap();
            }
        });
        let started = Instant::now();
        let captured = collaborate.document(0).collaborate_capture().unwrap();
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(captured.ops.len(), moved.len());
        collaborate.send(0, captured);
    }
    report("capture.move_10000", median(samples), 20.0);

    let mut samples = Vec::new();
    for round in 0..11 {
        for index in 0..100 {
            let id = parts[(round * 100 + index) * 13 % count];
            let at = Variant::Vector3([0.0, round as f32, index as f32]);
            collaborate
                .document(0)
                .set_reflected_property(id, "Position", at)
                .unwrap();
        }
        let captured = collaborate.document(0).collaborate_capture().unwrap();
        assert_eq!(captured.ops.len(), 100);
        collaborate.queue(0, captured);
        let now = collaborate.now;
        let me = collaborate.peers[0].session.me();
        let batch = collaborate.peers[0].session.outgoing(now).pop().unwrap();
        let Outcome::Accepted {
            entry: Some(entry),
            skipped,
            clashes,
        } = collaborate.sequencer.submit(me, &batch, &AllowAll, now)
        else {
            panic!("refused");
        };
        collaborate.peers[0]
            .session
            .ack(batch.number, Some(entry.seq), &skipped, clashes)
            .unwrap();
        let started = Instant::now();
        let peer = &mut collaborate.peers[1];
        let update = peer.session.receive(&entry).unwrap();
        peer.document
            .collaborate_apply(
                peer.session.view(),
                changed_ids(&update),
                &collaborate.blobs,
            )
            .unwrap();
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    report("apply.remote_100_sets", median(samples), 1.0);

    let packed =
        zstd::encode_all(&collaborate.sequencer.state().to_snapshot().encode()[..], 3).unwrap();
    let opened = StudioDocument::from_arena(collaborate.peers[1].document.arena().share()).unwrap();
    let started = Instant::now();
    let raw = zstd::decode_all(&packed[..]).unwrap();
    let snapshot = asterune_collaborate_protocol::model::Snapshot::decode(&raw).unwrap();
    let state = State::from_snapshot_owned(snapshot, 9).unwrap();
    let decoded = started.elapsed().as_secs_f64() * 1000.0;
    let me = Author {
        account: 9,
        device: 9,
        agent: None,
    };
    let mut session = Session::new(me, state, collaborate.sequencer.seq());
    session.welcome(collaborate.sequencer.seq(), 0);
    let mut document = opened;
    document.collaborate_start(PROJECT, None);
    let changed = document
        .collaborate_apply_all(session.view(), &collaborate.blobs)
        .unwrap()
        .changed;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "COLLABORATE_BENCH join.snapshot ms={decoded:.0} bytes={} changed={changed}",
        packed.len()
    );
    report("join.mirror_at_head", ms, 2000.0);
}
