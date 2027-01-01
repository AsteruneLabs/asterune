//! Tables as binary blobs: a schema header, then each column packed.
//!
//! ```text
//! "AENT"  u16 version  u16 components
//! per component: u16 name length, name, u64 schema hash, u16 fields,
//!                per field: u16 name length, name, u8 kind, u16 size,
//!                           u16 align, u16 variants, per variant: u16
//!                           length, name
//! u32 rows
//! per column, in the saved component and field order: rows × size bytes
//! ```
//!
//! Components and fields are matched by name, never by registration order:
//! a blob loads into a build whose components gained, lost or changed
//! fields, and the [`Migration`] says what was reset to its default and
//! what had nowhere to go. Entity handles aren't saved by a table blob
//! (`save_world` saves them beside).

use std::fmt;

use glam::Vec3;

use crate::archetype::MAX_COLUMNS;
use crate::cell::Cell;
use crate::component::{ComponentId, FieldInfo, FieldKind};
use crate::entity::OwnerId;
use crate::query::QueryState;
use crate::world::{EntityWorld, TableId};

const MAGIC: &[u8; 4] = b"AENT";
const VERSION: u16 = 2;

pub struct TableBlob;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlobError {
    Truncated,
    BadMagic,
    Version(u16),
    SchemaMismatch(String),
}

impl fmt::Display for BlobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlobError::Truncated => write!(f, "the entity blob ends early"),
            BlobError::BadMagic => write!(f, "not an entity blob"),
            BlobError::Version(v) => {
                write!(f, "entity blob version {v} is not this build's ({VERSION})")
            }
            BlobError::SchemaMismatch(name) => write!(f, "{name} was saved with another layout"),
        }
    }
}

impl std::error::Error for BlobError {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Migration {
    pub reset: Vec<(String, String)>,
    pub dropped: Vec<(String, String)>,
}

impl Migration {
    pub fn is_empty(&self) -> bool {
        self.reset.is_empty() && self.dropped.is_empty()
    }

    fn reset(&mut self, what: String, why: &str) {
        if !self.reset.iter().any(|(known, _)| *known == what) {
            self.reset.push((what, why.to_owned()));
        }
    }

    fn dropped(&mut self, what: String, why: &str) {
        if !self.dropped.iter().any(|(known, _)| *known == what) {
            self.dropped.push((what, why.to_owned()));
        }
    }
}

struct SavedField {
    name: String,
    kind: FieldKind,
    variants: Vec<String>,
}

struct SavedComponent {
    name: String,
    hash: u64,
    fields: Vec<SavedField>,
}

fn put_str(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u16).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn default_value(kind: FieldKind) -> Vec<u8> {
    match kind {
        FieldKind::Quat => [0.0f32, 0.0, 0.0, 1.0]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect(),
        other => vec![0; other.size()],
    }
}

fn read_number(kind: FieldKind, bytes: &[u8]) -> Option<f64> {
    Some(match kind {
        FieldKind::F32 => f64::from(f32::from_le_bytes(bytes.try_into().ok()?)),
        FieldKind::I32 => f64::from(i32::from_le_bytes(bytes.try_into().ok()?)),
        FieldKind::U32 => f64::from(u32::from_le_bytes(bytes.try_into().ok()?)),
        FieldKind::U16 => f64::from(u16::from_le_bytes(bytes.try_into().ok()?)),
        FieldKind::U8 | FieldKind::Bool => f64::from(*bytes.first()?),
        _ => return None,
    })
}

fn write_number(kind: FieldKind, value: f64, out: &mut Vec<u8>) {
    let value = if value.is_nan() { 0.0 } else { value };
    match kind {
        FieldKind::F32 => out.extend_from_slice(&(value as f32).to_le_bytes()),
        FieldKind::I32 => out.extend_from_slice(&(value.round() as i32).to_le_bytes()),
        FieldKind::U32 => out.extend_from_slice(&(value.round() as u32).to_le_bytes()),
        FieldKind::U16 => out.extend_from_slice(&(value.round() as u16).to_le_bytes()),
        FieldKind::U8 => out.push(value.round() as u8),
        FieldKind::Bool => out.push(u8::from(value != 0.0)),
        _ => unreachable!("only number kinds"),
    }
}

fn is_number(kind: FieldKind) -> bool {
    matches!(
        kind,
        FieldKind::F32
            | FieldKind::I32
            | FieldKind::U32
            | FieldKind::U16
            | FieldKind::U8
            | FieldKind::Bool
    )
}

fn convert_column(
    saved: &SavedField,
    current: &FieldInfo,
    column: &[u8],
    rows: usize,
) -> Result<Vec<u8>, &'static str> {
    let from = saved.kind;
    let to = current.kind;
    let (from_size, to_size) = (from.size(), to.size());
    if from == to && to != FieldKind::Enum {
        return Ok(column.to_vec());
    }
    let mut out = Vec::with_capacity(to_size * rows);
    match (from, to) {
        (FieldKind::Enum, FieldKind::Enum) => {
            for row in column.chunks_exact(from_size) {
                let index = u32::from_le_bytes(row.try_into().expect("4 bytes")) as usize;
                let mapped = match saved.variants.get(index) {
                    Some(name) => current
                        .variants
                        .iter()
                        .position(|variant| variant == name)
                        .ok_or("a saved variant is gone")?,
                    None if index < current.variants.len().max(1) => index,
                    None => return Err("a saved variant is gone"),
                };
                out.extend_from_slice(&(mapped as u32).to_le_bytes());
            }
        }
        (FieldKind::Vec3, FieldKind::Color) | (FieldKind::Color, FieldKind::Vec3) => {
            out.extend_from_slice(column);
        }
        (from, to) if is_number(from) && is_number(to) => {
            for row in column.chunks_exact(from_size) {
                let value = read_number(from, row).ok_or("unreadable")?;
                write_number(to, value, &mut out);
            }
        }
        _ => return Err("its type changed"),
    }
    Ok(out)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], BlobError> {
        let end = self.at.checked_add(n).ok_or(BlobError::Truncated)?;
        let out = self.bytes.get(self.at..end).ok_or(BlobError::Truncated)?;
        self.at = end;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, BlobError> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().expect("2 bytes"),
        ))
    }

    fn u32(&mut self) -> Result<u32, BlobError> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("4 bytes"),
        ))
    }

    fn string(&mut self) -> Result<String, BlobError> {
        let length = self.u16()? as usize;
        std::str::from_utf8(self.take(length)?)
            .map(str::to_owned)
            .map_err(|_| BlobError::Truncated)
    }

    fn u64(&mut self) -> Result<u64, BlobError> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().expect("8 bytes"),
        ))
    }
}

impl EntityWorld {
    pub fn save_table(&self, table: TableId, out: &mut Vec<u8>) {
        let t = &self.tables[table.0 as usize];
        let archetype = &self.archetypes[t.archetype.0 as usize];
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(archetype.components.len() as u16).to_le_bytes());
        for &c in archetype.components.iter() {
            let info = self.registry.info(c);
            put_str(out, &info.name);
            out.extend_from_slice(&info.schema_hash.to_le_bytes());
            out.extend_from_slice(&(info.fields.len() as u16).to_le_bytes());
            for field in &info.fields {
                put_str(out, &field.name);
                out.push(field.kind.code());
                out.extend_from_slice(&(field.kind.size() as u16).to_le_bytes());
                out.extend_from_slice(&(field.kind.align() as u16).to_le_bytes());
                out.extend_from_slice(&(field.variants.len() as u16).to_le_bytes());
                for variant in &field.variants {
                    put_str(out, variant);
                }
            }
        }
        out.extend_from_slice(&t.len.to_le_bytes());
        let total: usize = archetype
            .columns
            .iter()
            .map(|c| c.size as usize)
            .sum::<usize>()
            * t.len as usize;
        out.reserve(total);
        for (i, column) in archetype.columns.iter().enumerate() {
            for chunk in &t.chunks {
                let bytes = column.size as usize * chunk.len as usize;
                // SAFETY: the first `len` elements of the column are written.
                out.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(chunk.column_ptr(archetype, i), bytes)
                });
            }
        }
    }

    pub fn save_query(&self, query: &mut QueryState, out: &mut Vec<u8>) -> usize {
        query.count(self);
        let mut tables = 0;
        let size = self.cell_size();
        for archetype in &self.archetypes {
            if !query.terms_match(archetype) {
                continue;
            }
            for &t in &archetype.tables {
                let table = &self.tables[t.0 as usize];
                if table.len > 0 && query.region().admits(table.cell, size) {
                    self.save_table(t, out);
                    tables += 1;
                }
            }
        }
        tables
    }

    pub fn load_table(
        &mut self,
        owner: OwnerId,
        bytes: &[u8],
        migration: &mut Migration,
    ) -> Result<(usize, usize), BlobError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != MAGIC {
            return Err(BlobError::BadMagic);
        }
        let version = r.u16()?;
        if version != VERSION {
            return Err(BlobError::Version(version));
        }
        let count = r.u16()? as usize;
        let mut saved = Vec::with_capacity(count);
        for _ in 0..count {
            let name = r.string()?;
            let hash = r.u64()?;
            let field_count = r.u16()? as usize;
            let mut fields = Vec::with_capacity(field_count);
            for _ in 0..field_count {
                let field_name = r.string()?;
                let code = r.take(1)?[0];
                let size = r.u16()?;
                let align = r.u16()?;
                let kind = FieldKind::from_code(code, size, align)
                    .filter(|kind| kind.size() == size as usize)
                    .ok_or_else(|| BlobError::SchemaMismatch(name.clone()))?;
                let variant_count = r.u16()? as usize;
                let mut variants = Vec::with_capacity(variant_count);
                for _ in 0..variant_count {
                    variants.push(r.string()?);
                }
                fields.push(SavedField {
                    name: field_name,
                    kind,
                    variants,
                });
            }
            saved.push(SavedComponent { name, hash, fields });
        }
        let rows = r.u32()? as usize;
        let mut saved_columns: Vec<Vec<&[u8]>> = Vec::with_capacity(saved.len());
        for component in &saved {
            let mut columns = Vec::with_capacity(component.fields.len());
            for field in &component.fields {
                let length = field
                    .kind
                    .size()
                    .checked_mul(rows)
                    .ok_or(BlobError::Truncated)?;
                columns.push(r.take(length)?);
            }
            saved_columns.push(columns);
        }
        let mut known: Vec<(ComponentId, usize)> = Vec::new();
        let mut names = std::collections::HashSet::new();
        for (index, component) in saved.iter().enumerate() {
            if !names.insert(component.name.as_str()) {
                return Err(BlobError::SchemaMismatch(component.name.clone()));
            }
            match self.registry.by_name(&component.name) {
                Some(id) => known.push((id, index)),
                None => migration.dropped(
                    component.name.clone(),
                    "the component is not registered in this build",
                ),
            }
        }
        known.sort_unstable_by_key(|(id, _)| *id);
        let ids: Vec<ComponentId> = known.iter().map(|(id, _)| *id).collect();
        let columns: usize = ids
            .iter()
            .map(|&id| self.registry.info(id).fields.len())
            .sum();
        if columns > MAX_COLUMNS {
            return Err(BlobError::SchemaMismatch(format!(
                "{columns} fields, more than an archetype holds"
            )));
        }
        let mut converted: Vec<std::borrow::Cow<'_, [u8]>> = Vec::with_capacity(columns);
        for &(id, index) in &known {
            let info = self.registry.info(id);
            let component = &saved[index];
            let same = component.hash == info.schema_hash;
            for field in &info.fields {
                let found = component
                    .fields
                    .iter()
                    .position(|candidate| candidate.name == field.name);
                let what = format!("{}.{}", info.name, field.name);
                let column = match found {
                    Some(position) if same => {
                        std::borrow::Cow::Borrowed(saved_columns[index][position])
                    }
                    Some(position) => {
                        match convert_column(
                            &component.fields[position],
                            field,
                            saved_columns[index][position],
                            rows,
                        ) {
                            Ok(column) => std::borrow::Cow::Owned(column),
                            Err(why) => {
                                migration.reset(what, why);
                                std::borrow::Cow::Owned(default_value(field.kind).repeat(rows))
                            }
                        }
                    }
                    None => {
                        migration.reset(what, "the field is new in this build");
                        std::borrow::Cow::Owned(default_value(field.kind).repeat(rows))
                    }
                };
                converted.push(column);
            }
            for saved_field in &component.fields {
                if info.field_index(&saved_field.name).is_none() {
                    migration.dropped(
                        format!("{}.{}", info.name, saved_field.name),
                        "the field is not in this build",
                    );
                }
            }
        }
        let probe = self.table_for_components(&ids, Cell::NONE, owner);
        let archetype_id = self.tables[probe.0 as usize].archetype;
        let columns: Vec<(ComponentId, u16, usize, bool)> = self.archetypes
            [archetype_id.0 as usize]
            .columns
            .iter()
            .map(|c| {
                (
                    c.component,
                    c.field,
                    c.size as usize,
                    c.kind == FieldKind::Bool,
                )
            })
            .collect();
        let sources: Vec<&[u8]> = converted.iter().map(|column| &column[..]).collect();
        let spatial = self.spatial_field().and_then(|(component, field)| {
            columns
                .iter()
                .position(|&(c, f, _, _)| c == component && f == field)
        });
        let mut start = 0;
        while start < rows {
            let (cell, end) = match spatial {
                None => (Cell::NONE, rows),
                Some(column) => {
                    let position = |i: usize| {
                        // SAFETY: a Vec3 column, `rows` long.
                        unsafe {
                            sources[column]
                                .as_ptr()
                                .cast::<Vec3>()
                                .add(i)
                                .read_unaligned()
                        }
                    };
                    let cell = self.cell_for(position(start));
                    let mut end = start + 1;
                    while end < rows && self.cell_for(position(end)) == cell {
                        end += 1;
                    }
                    (cell, end)
                }
            };
            let table = self.table_for_components(&ids, cell, owner);
            self.append_rows(table, end - start, |archetype, base, slot, n, done| {
                for (column, source) in sources.iter().enumerate() {
                    let (_, _, size, boolean) = columns[column];
                    let from = (start + done) * size;
                    let to = archetype.columns[column].offset as usize + slot * size;
                    if boolean {
                        for (i, &byte) in source[from..from + n].iter().enumerate() {
                            // SAFETY: the chunk has room for `n` rows at `slot`.
                            unsafe { *base.add(to + i) = (byte != 0) as u8 };
                        }
                        continue;
                    }
                    // SAFETY: the chunk has room for `n` rows at `slot`; the
                    // source holds them.
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            source.as_ptr().add(from),
                            base.add(to),
                            n * size,
                        )
                    };
                }
            });
            start = end;
        }
        Ok((rows, r.at))
    }

    pub fn load_tables(
        &mut self,
        owner: OwnerId,
        mut bytes: &[u8],
        migration: &mut Migration,
    ) -> Result<usize, BlobError> {
        let mut total = 0;
        while !bytes.is_empty() {
            let (rows, read) = self.load_table(owner, bytes, migration)?;
            total += rows;
            bytes = &bytes[read..];
        }
        Ok(total)
    }
}

impl QueryState {
    pub(crate) fn terms_match(&self, archetype: &crate::Archetype) -> bool {
        self.terms.required.iter().all(|&c| archetype.contains(c))
            && !self.terms.without.iter().any(|&c| archetype.contains(c))
    }
}

const WORLD_MAGIC: &[u8; 4] = b"AEWD";

impl EntityWorld {
    /// The whole world as one blob, every entity with its handle and its
    /// owner:
    ///
    /// ```text
    /// "AEWD" u16 version
    /// u32 indices, per index u32 generation; u32 free, per free u32 index
    /// u32 tables, per table: u32 owner, u32 rows, rows × u64 handle,
    ///                        u32 blob length, the table blob
    /// ```
    pub fn save_world(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(WORLD_MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        let (generations, free) = self.entities.generations();
        out.extend_from_slice(&(generations.len() as u32).to_le_bytes());
        for generation in generations {
            out.extend_from_slice(&generation.to_le_bytes());
        }
        out.extend_from_slice(&(free.len() as u32).to_le_bytes());
        for index in free {
            out.extend_from_slice(&index.to_le_bytes());
        }
        let tables: Vec<usize> = (0..self.tables.len())
            .filter(|&index| self.tables[index].len > 0)
            .collect();
        out.extend_from_slice(&(tables.len() as u32).to_le_bytes());
        for index in tables {
            let table = &self.tables[index];
            let archetype = &self.archetypes[table.archetype.0 as usize];
            out.extend_from_slice(&table.owner.0.to_le_bytes());
            out.extend_from_slice(&table.len.to_le_bytes());
            for chunk in &table.chunks {
                for entity in chunk.entities(archetype) {
                    out.extend_from_slice(&entity.to_bits().to_le_bytes());
                }
            }
            let mut blob = Vec::new();
            self.save_table(TableId(index as u32), &mut blob);
            out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
            out.extend_from_slice(&blob);
        }
        out
    }

    pub fn load_world(&mut self, bytes: &[u8]) -> Result<(usize, Migration), BlobError> {
        let mut r = Reader { bytes, at: 0 };
        if r.take(4)? != WORLD_MAGIC {
            return Err(BlobError::BadMagic);
        }
        let version = r.u16()?;
        if version != VERSION {
            return Err(BlobError::Version(version));
        }
        let count = r.u32()? as usize;
        let mut generations = Vec::with_capacity(count.min(1 << 24));
        for _ in 0..count {
            generations.push(r.u32()?);
        }
        let free_count = r.u32()? as usize;
        let mut free = Vec::with_capacity(free_count.min(1 << 24));
        for _ in 0..free_count {
            free.push(r.u32()?);
        }
        let tables = r.u32()? as usize;
        let mut runs = Vec::with_capacity(tables.min(1 << 20));
        let mut order = Vec::new();
        for _ in 0..tables {
            let owner = OwnerId(r.u32()?);
            let rows = r.u32()? as usize;
            for _ in 0..rows {
                order.push(crate::Entity::from_bits(r.u64()?));
            }
            let length = r.u32()? as usize;
            runs.push((owner, r.take(length)?));
        }
        self.entities.seed(&generations, &free, &order);
        let mut loaded = 0;
        let mut migration = Migration::default();
        for (owner, blob) in runs {
            loaded += self.load_table(owner, blob, &mut migration)?.0;
        }
        Ok((loaded, migration))
    }
}
