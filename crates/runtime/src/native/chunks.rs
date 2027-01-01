use std::any::TypeId;
use std::fmt;
use std::sync::{Arc, Mutex};

use asterune_entities::{
    ChunkView, CommandBuffer, Component, ComponentId, Entity, EntityWorld, Field, FieldKey,
    FieldType, QueryBuilder, QueryState,
};

use super::{Result, Stage, SystemId};
use crate::system_phase::SystemPhase;

#[derive(Clone, Default)]
pub struct Query {
    terms: Vec<(Term, fn(&mut EntityWorld) -> ComponentId)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Term {
    Read,
    Write,
    With,
    Without,
}

fn register<C: Component>(world: &mut EntityWorld) -> ComponentId {
    world.register::<C>()
}

impl Query {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read<C: Component>(mut self) -> Self {
        self.terms.push((Term::Read, register::<C>));
        self
    }

    pub fn write<C: Component>(mut self) -> Self {
        self.terms.push((Term::Write, register::<C>));
        self
    }

    pub fn with<C: Component>(mut self) -> Self {
        self.terms.push((Term::With, register::<C>));
        self
    }

    pub fn without<C: Component>(mut self) -> Self {
        self.terms.push((Term::Without, register::<C>));
        self
    }

    pub(crate) fn build(&self, world: &mut EntityWorld) -> QueryState {
        let ids: Vec<(Term, ComponentId)> = self
            .terms
            .iter()
            .map(|(term, register)| (*term, register(world)))
            .collect();
        let mut builder: QueryBuilder<'_> = world.query();
        for (term, id) in ids {
            builder = match term {
                Term::Read => builder.read_id(id),
                Term::Write => builder.write_id(id),
                Term::With => builder.with_id(id),
                Term::Without => builder.without_id(id),
            };
        }
        builder.build()
    }
}

pub struct Read<C, T>(pub FieldKey<C, T>);

pub struct Write<C, T>(pub FieldKey<C, T>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChunkError {
    Undeclared {
        component: &'static str,
        write: bool,
    },
    Field {
        component: &'static str,
        field: &'static str,
    },
    Missing {
        component: &'static str,
    },
}

impl fmt::Display for ChunkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Undeclared {
                component,
                write: true,
            } => {
                write!(
                    f,
                    "the query does not write {component}: add .write::<{component}>()"
                )
            }
            Self::Undeclared {
                component,
                write: false,
            } => {
                write!(
                    f,
                    "the query does not read {component}: add .read::<{component}>()"
                )
            }
            Self::Field { component, field } => {
                write!(f, "{component} has no field {field} of that type")
            }
            Self::Missing { component } => write!(f, "this chunk's entities have no {component}"),
        }
    }
}

impl std::error::Error for ChunkError {}

pub struct Reads<C>(std::marker::PhantomData<C>);
pub struct Writes<C>(std::marker::PhantomData<C>);
pub struct With<C>(std::marker::PhantomData<C>);
pub struct Without<C>(std::marker::PhantomData<C>);

pub trait ChunkQuery: 'static {
    fn query() -> Query;
}

pub trait ChunkTerm: 'static {
    fn add(query: Query) -> Query;
}

impl<C: Component> ChunkTerm for Reads<C> {
    fn add(query: Query) -> Query {
        query.read::<C>()
    }
}

impl<C: Component> ChunkTerm for Writes<C> {
    fn add(query: Query) -> Query {
        query.write::<C>()
    }
}

impl<C: Component> ChunkTerm for With<C> {
    fn add(query: Query) -> Query {
        query.with::<C>()
    }
}

impl<C: Component> ChunkTerm for Without<C> {
    fn add(query: Query) -> Query {
        query.without::<C>()
    }
}

macro_rules! chunk_query {
    ($($term:ident),*) => {
        impl<$($term: ChunkTerm),*> ChunkQuery for ($($term,)*) {
            fn query() -> Query {
                let query = Query::new();
                $(let query = $term::add(query);)*
                query
            }
        }
    };
}

chunk_query!(A);
chunk_query!(A, B);
chunk_query!(A, B, C);
chunk_query!(A, B, C, D);
chunk_query!(A, B, C, D, E);
chunk_query!(A, B, C, D, E, F);

pub struct ChunkOf<'a, Q: ChunkQuery> {
    chunk: Chunk<'a>,
    query: std::marker::PhantomData<Q>,
}

impl<'a, Q: ChunkQuery> std::ops::Deref for ChunkOf<'a, Q> {
    type Target = Chunk<'a>;

    fn deref(&self) -> &Chunk<'a> {
        &self.chunk
    }
}

pub trait IntoChunkSystems<Marker> {
    #[doc(hidden)]
    fn into_chunk_systems(
        self,
    ) -> std::result::Result<Vec<(SystemId, Query, ChunkRun)>, super::AppError>;
}

#[doc(hidden)]
pub struct OneChunk<Q>(std::marker::PhantomData<Q>);

impl<F, Q> IntoChunkSystems<OneChunk<Q>> for F
where
    Q: ChunkQuery,
    F: FnMut(ChunkTime, ChunkOf<'_, Q>, &mut CommandBuffer) -> Result + Send + Sync + 'static,
{
    fn into_chunk_systems(
        mut self,
    ) -> std::result::Result<Vec<(SystemId, Query, ChunkRun)>, super::AppError> {
        let id = super::derived_id::<F>()?;
        let run: ChunkRun = Box::new(move |time, chunk, commands| {
            self(
                time,
                ChunkOf {
                    chunk,
                    query: std::marker::PhantomData,
                },
                commands,
            )
        });
        Ok(vec![(id, Q::query(), run)])
    }
}

macro_rules! many_chunks {
    ($(($system:ident, $marker:ident)),*) => {
        impl<$($system: IntoChunkSystems<$marker>, $marker),*> IntoChunkSystems<($($marker,)*)> for ($($system,)*) {
            #[allow(non_snake_case)]
            fn into_chunk_systems(self) -> std::result::Result<Vec<(SystemId, Query, ChunkRun)>, super::AppError> {
                let ($($system,)*) = self;
                let mut all = Vec::new();
                $(all.extend($system.into_chunk_systems()?);)*
                Ok(all)
            }
        }
    };
}

many_chunks!((A, Ma), (B, Mb));
many_chunks!((A, Ma), (B, Mb), (C, Mc));
many_chunks!((A, Ma), (B, Mb), (C, Mc), (D, Md));

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChunkTime {
    dt: f32,
    tick: u64,
}

impl ChunkTime {
    pub fn dt(&self) -> f32 {
        self.dt
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }
}

#[derive(Default)]
struct Fields {
    resolved: Vec<(TypeId, &'static str, ComponentId, u16)>,
}

pub struct Chunk<'a> {
    view: ChunkView<'a>,
    world: &'a EntityWorld,
    fields: &'a std::cell::RefCell<Fields>,
}

impl<'a> Chunk<'a> {
    pub fn len(&self) -> usize {
        self.view.len()
    }

    pub fn is_empty(&self) -> bool {
        self.view.is_empty()
    }

    pub fn entities(&self) -> &'a [Entity] {
        self.view.entities()
    }

    pub fn columns<S: ColumnSet<'a>>(&self, set: S) -> std::result::Result<S::Columns, ChunkError> {
        set.fetch(self)
    }

    fn field<C: Component, T: FieldType>(
        &self,
        key: &FieldKey<C, T>,
        write: bool,
    ) -> std::result::Result<Field<T>, ChunkError> {
        let type_id = TypeId::of::<C>();
        let cached = self
            .fields
            .borrow()
            .resolved
            .iter()
            .find(|(id, name, ..)| *id == type_id && std::ptr::eq(*name, key.name))
            .map(|(_, _, component, index)| (*component, *index));
        let (component, index) = match cached {
            Some(found) => found,
            None => {
                let component = self
                    .world
                    .component_id::<C>()
                    .ok_or(ChunkError::Undeclared {
                        component: C::NAME,
                        write,
                    })?;
                let index = self
                    .world
                    .registry()
                    .info(component)
                    .field_index_of_key(key.name)
                    .ok_or(ChunkError::Field {
                        component: C::NAME,
                        field: key.name,
                    })? as u16;
                self.fields
                    .borrow_mut()
                    .resolved
                    .push((type_id, key.name, component, index));
                (component, index)
            }
        };
        let field = self
            .world
            .registry()
            .field_by_index::<T>(component, usize::from(index))
            .map_err(|_| ChunkError::Field {
                component: C::NAME,
                field: key.name,
            })?;
        Ok(field)
    }
}

pub trait ColumnSet<'a> {
    type Columns;

    fn fetch(self, chunk: &Chunk<'a>) -> std::result::Result<Self::Columns, ChunkError>;
}

impl<'a, C: Component, T: FieldType> ColumnSet<'a> for Read<C, T> {
    type Columns = &'a [T];

    fn fetch(self, chunk: &Chunk<'a>) -> std::result::Result<&'a [T], ChunkError> {
        let field = chunk.field(&self.0, false)?;
        if !chunk.view.reads_component(field.component) {
            return Err(ChunkError::Undeclared {
                component: C::NAME,
                write: false,
            });
        }
        chunk
            .view
            .try_read(field)
            .ok_or(ChunkError::Missing { component: C::NAME })
    }
}

impl<'a, C: Component, T: FieldType> ColumnSet<'a> for Write<C, T> {
    type Columns = &'a mut [T];

    fn fetch(self, chunk: &Chunk<'a>) -> std::result::Result<&'a mut [T], ChunkError> {
        let field = chunk.field(&self.0, true)?;
        if !chunk.view.writes_component(field.component) {
            return Err(ChunkError::Undeclared {
                component: C::NAME,
                write: true,
            });
        }
        chunk
            .view
            .try_write(field)
            .ok_or(ChunkError::Missing { component: C::NAME })
    }
}

macro_rules! column_tuple {
    ($($set:ident),*) => {
        impl<'a, $($set: ColumnSet<'a>),*> ColumnSet<'a> for ($($set,)*) {
            type Columns = ($($set::Columns,)*);

            #[allow(non_snake_case)]
            fn fetch(self, chunk: &Chunk<'a>) -> std::result::Result<Self::Columns, ChunkError> {
                let ($($set,)*) = self;
                Ok(($($set.fetch(chunk)?,)*))
            }
        }
    };
}

column_tuple!(A);
column_tuple!(A, B);
column_tuple!(A, B, C);
column_tuple!(A, B, C, D);
column_tuple!(A, B, C, D, E);
column_tuple!(A, B, C, D, E, F);

pub(crate) type ChunkRun =
    Box<dyn FnMut(ChunkTime, Chunk<'_>, &mut CommandBuffer) -> Result + Send + Sync>;

pub(crate) struct PendingChunk {
    pub(crate) id: SystemId,
    pub(crate) phase: SystemPhase,
    pub(crate) query: Query,
    pub(crate) run: ChunkRun,
}

#[derive(Default)]
pub(crate) struct ChunkReports {
    pub(crate) outcomes: Vec<(SystemId, Result)>,
    pub(crate) paused: std::collections::HashSet<SystemId>,
}

pub(crate) type ChunkErrors = Arc<Mutex<ChunkReports>>;

pub(crate) fn phase_of(stage: Stage) -> Option<SystemPhase> {
    match stage {
        Stage::BeforeAnimation => Some(SystemPhase::BeforeAnimation),
        Stage::BeforeSimulation => Some(SystemPhase::BeforeSimulation),
        Stage::Parallel => Some(SystemPhase::Parallel),
        Stage::Update => Some(SystemPhase::Update),
        Stage::Render => Some(SystemPhase::Render),
        _ => None,
    }
}

pub(crate) fn install(
    entities: &mut crate::entities::Entities,
    pending: PendingChunk,
    errors: ChunkErrors,
) {
    let query = pending.query.build(entities.world_mut());
    let PendingChunk {
        id, phase, mut run, ..
    } = pending;
    let fields = std::sync::Mutex::new(std::cell::RefCell::new(Fields::default()));
    entities.add_native_system(id.as_str(), phase, vec![query], move |context| {
        if errors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .paused
            .contains(&id)
        {
            return;
        }
        let time = ChunkTime {
            dt: context.dt,
            tick: context.tick(),
        };
        let world: *const EntityWorld = context.world();
        let fields = fields
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut failure = None;
        context.for_each_chunk(0, |view, commands| {
            if failure.is_some() {
                return;
            }
            // SAFETY: the entity world is not changed while its systems run
            // (structural changes wait in command buffers), and the system's
            // queries are its declared access.
            let world = unsafe { &*world };
            let chunk = Chunk {
                view,
                world,
                fields: &fields,
            };
            if let Err(error) = super::guarded(|| run(time, chunk, commands)) {
                failure = Some(error);
            }
        });
        errors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .outcomes
            .push((id, failure.map_or(Ok(()), Err)));
    });
}
