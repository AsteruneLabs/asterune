use super::{Handle, Instance, WorldError};
use crate::instance::InstanceId;
use crate::world::{EventLog, World};

super::engine_enum::engine_enum! {
    BubbleColor = "BubbleColor", crate::enums::BUBBLE_COLORS {
        Blue = 0,
        Green = 1,
        Red = 2,
        White = 3,
    }
}

pub const BUBBLE_ANCHOR: &str = "ChatAnchor";

#[derive(Clone, Debug, PartialEq)]
pub struct Bubble {
    pub origin: Handle<Instance>,
    pub message: String,
    pub color: BubbleColor,
}

impl World {
    pub fn say_bubble(
        &mut self,
        origin: InstanceId,
        message: &str,
        color: BubbleColor,
    ) -> Result<(), WorldError> {
        let invalid = |reason: &str| WorldError::Invalid {
            property: "Chat",
            reason: reason.into(),
        };
        if !self
            .instances()
            .is_descendant_of(origin, self.world_root_id())
        {
            return Err(invalid("needs an Object in the world"));
        }
        if self.object(origin).is_none() {
            return Err(invalid("needs an Object"));
        }
        if message.is_empty() {
            return Err(invalid("needs a message that is not empty"));
        }
        let origin = Handle::new(self.scene_id(), origin);
        self.bubbles.push(Bubble {
            origin,
            message: message.to_owned(),
            color,
        });
        Ok(())
    }

    pub fn human_bone(
        &self,
        root: InstanceId,
        bone: crate::animation::HumanBone,
    ) -> Option<InstanceId> {
        let instances = self.instances();
        let mut queue = std::collections::VecDeque::from(instances.children(root));
        while let Some(id) = queue.pop_front() {
            if let Some(node) = instances.get(id) {
                if instances.object(id).is_some()
                    && crate::animation::character::bone_of(&node.name) == Some(bone)
                {
                    return Some(id);
                }
                queue.extend(node.children.iter().copied());
            }
        }
        None
    }

    pub fn bubble_anchor(&self, origin: InstanceId) -> Option<(InstanceId, f32)> {
        let instances = self.instances();
        if let Some(anchor) = instances
            .find_first_child(origin, BUBBLE_ANCHOR, true)
            .filter(|id| instances.object(*id).is_some())
        {
            return Some((anchor, 0.0));
        }
        if let Some(head) = self.human_bone(origin, crate::animation::HumanBone::Head) {
            let (_, size) = instances.object_bounding_box(head)?;
            return Some((head, size.y * 0.5));
        }
        let (pose, size) = instances.object_bounding_box(origin)?;
        let centre = self.world_pose(origin)?.position;
        Some((origin, pose.position.y + size.y * 0.5 - centre.y))
    }

    pub fn bubbles(&self) -> &EventLog<Bubble> {
        &self.bubbles
    }
}

super::component_view::component_view!(ChatRef, ChatMut, crate::instance::ChatComponent, "Chat");

impl ChatRef<'_> {
    pub fn bubble(&self) -> String {
        self.component.bubble.clone()
    }
}

#[asterune_macros::api(class = "Chat", family = "chat.bubbles", read = ChatRef)]
impl ChatMut<'_> {
    /// The UI scene a bubble is drawn from, in place of the engine's own
    /// (empty: the engine's). Its root is a GUI object; a `TextLabel` named
    /// `Message` in it gets the words, and the root's `Color` attribute
    /// the bubble's colour name.
    #[api(
        property = "Bubble", get = bubble, replicate, changed,
        reflect = property("Bubble", Variant::String(String::new())).in_category(PropertyCategory::Appearance)
    )]
    pub fn set_bubble(&mut self, scene: String) -> Result<(), WorldError> {
        self.set("Bubble", scene, |chat| &mut chat.bubble)
    }

    /// Where a bubble over `origin` hangs: the Object it follows (its
    /// `ChatAnchor`, else its head by the humanoid bone map, else itself)
    /// and how far above that Object's centre (to the head's or the bounds'
    /// top). Nil when `origin` is no Object.
    #[api(
        method = "GetBubbleAnchor", args = "origin", arg_types = "Instance",
        returns = "(Object?, number)", parallel = "SerialOnly",
        reflect = method("GetBubbleAnchor")
    )]
    pub fn bubble_anchor(
        &mut self,
        origin: crate::world_api::Handle<crate::world_api::Instance>,
    ) -> Result<
        (
            Option<crate::world_api::Handle<crate::world_api::Object>>,
            f32,
        ),
        WorldError,
    > {
        let scene = self.world.scene_id();
        Ok(match self.world.bubble_anchor(origin.id()) {
            Some((anchor, lift)) => (Some(Handle::new(scene, anchor)), lift),
            None => (None, 0.0),
        })
    }

    /// `partOrCharacter` says `message` in a bubble (`color`: Blue when
    /// none).
    #[api(
        method = "Chat", args = "partOrCharacter, message, color",
        arg_types = "Instance, string, EnumItem?", parallel = "SerialOnly",
        reflect = method("Chat")
    )]
    pub fn chat(
        &mut self,
        origin: crate::world_api::Handle<crate::world_api::Instance>,
        message: String,
        color: Option<crate::world_api::BubbleColor>,
    ) -> Result<(), WorldError> {
        self.world.say_bubble(
            origin.id(),
            &message,
            color.unwrap_or(crate::world_api::BubbleColor::Blue),
        )
    }

    /// A part or character said something.
    #[api(
        event = "Chatted", args = "part, message, color",
        arg_types = "Instance, string, EnumItem", reflect = event("Chatted")
    )]
    pub fn chatted(
        bubble: &crate::world_api::Bubble,
    ) -> Option<(
        crate::world_api::Handle<crate::world_api::Instance>,
        String,
        crate::world_api::BubbleColor,
    )> {
        Some((bubble.origin, bubble.message.clone(), bubble.color))
    }
}

impl super::WorldRead<'_> {
    pub fn bubbles_since(&self, cursor: u64) -> (Vec<Bubble>, u64) {
        let log = self.world.bubbles();
        (log.since(cursor).cloned().collect(), log.end())
    }

    pub fn bubble_anchor<C: super::Class>(
        &self,
        origin: Handle<C>,
    ) -> Option<(Handle<super::Object>, f32)> {
        let id = super::handle::resolve(self.world, origin).ok()?;
        let (anchor, lift) = self.world.bubble_anchor(id)?;
        Some((Handle::new(self.world.scene_id(), anchor), lift))
    }

    pub fn chat_bubble_scene(&self) -> String {
        self.world
            .data_model
            .get_service(crate::instance::ClassId::Chat)
            .and_then(|id| ChatRef::of(self.world, id).ok())
            .map(|chat| chat.bubble())
            .unwrap_or_default()
    }
}

impl super::WorldEdit<'_> {
    pub fn say_bubble(
        &mut self,
        origin: Handle<Instance>,
        message: &str,
        color: BubbleColor,
    ) -> Result<(), WorldError> {
        let id = super::handle::resolve(self.world, origin)?;
        self.world.say_bubble(id, message, color)
    }
}

#[cfg(test)]
#[path = "chat_service_tests.rs"]
mod tests;
