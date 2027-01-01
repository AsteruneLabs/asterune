use std::any::{Any, TypeId};
use std::marker::PhantomData;

use rustc_hash::FxHashMap;

use crate::world::EntityWorld;

pub struct EventStream<T> {
    index: u32,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Clone for EventStream<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for EventStream<T> {}

impl<T> EventStream<T> {
    pub(crate) const fn from_index(index: u32) -> Self {
        EventStream {
            index,
            _marker: PhantomData,
        }
    }

    pub const fn index(self) -> u32 {
        self.index
    }
}

struct Stream {
    name: String,
    type_id: TypeId,
    events: Box<dyn Any + Send + Sync>,
    clear: fn(&mut (dyn Any + Send + Sync)),
    len: fn(&(dyn Any + Send + Sync)) -> usize,
}

#[derive(Default)]
pub(crate) struct EventStore {
    streams: Vec<Stream>,
    by_name: FxHashMap<String, u32>,
}

impl EventStore {
    pub fn push<T: 'static>(&mut self, stream: EventStream<T>, event: T) {
        self.streams[stream.index as usize]
            .events
            .downcast_mut::<Vec<T>>()
            .expect("the stream's type")
            .push(event);
    }
}

pub type EventReader<'a, T> = &'a [T];
pub type EventWriter<'a, T> = &'a mut Vec<T>;

impl EntityWorld {
    /// The stream named `name`, made on first use.
    ///
    /// # Panics
    ///
    /// If a stream of that name carries another type.
    pub fn event_stream<T: Copy + Send + Sync + 'static>(&mut self, name: &str) -> EventStream<T> {
        if let Some(&index) = self.events.by_name.get(name) {
            assert_eq!(
                self.events.streams[index as usize].type_id,
                TypeId::of::<T>(),
                "event stream {name} carries another type"
            );
            return EventStream::from_index(index);
        }
        let index = self.events.streams.len() as u32;
        self.events.streams.push(Stream {
            name: name.to_owned(),
            type_id: TypeId::of::<T>(),
            events: Box::new(Vec::<T>::new()),
            clear: |events| {
                events
                    .downcast_mut::<Vec<T>>()
                    .expect("the stream's type")
                    .clear()
            },
            len: |events| {
                events
                    .downcast_ref::<Vec<T>>()
                    .expect("the stream's type")
                    .len()
            },
        });
        self.events.by_name.insert(name.to_owned(), index);
        EventStream::from_index(index)
    }

    pub fn find_event_stream(&self, name: &str) -> Option<u32> {
        self.events.by_name.get(name).copied()
    }

    pub fn events<T: 'static>(&self, stream: EventStream<T>) -> &[T] {
        self.events.streams[stream.index as usize]
            .events
            .downcast_ref::<Vec<T>>()
            .expect("the stream's type")
    }

    pub fn send_event<T: 'static>(&mut self, stream: EventStream<T>, event: T) {
        self.events.push(stream, event);
    }

    pub fn clear_stream<T: 'static>(&mut self, stream: EventStream<T>) {
        let s = &mut self.events.streams[stream.index as usize];
        (s.clear)(s.events.as_mut());
    }

    pub fn clear_events(&mut self) {
        for s in &mut self.events.streams {
            (s.clear)(s.events.as_mut());
        }
    }

    pub fn event_counts(&self) -> impl Iterator<Item = (&str, usize)> + '_ {
        self.events
            .streams
            .iter()
            .map(|s| (s.name.as_str(), (s.len)(s.events.as_ref())))
    }
}
