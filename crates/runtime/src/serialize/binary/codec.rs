use super::{
    F_BLOB, F_BLOB_REF, F_BLOB_TABLE, F_BOOL, F_COLOR, F_DOUBLE, F_ENUM, F_FLOAT, F_INT,
    F_PHYSICAL, F_REF, F_STRING, F_TRANSFORM_QUAT, F_UDIM2, F_VECTOR2, F_VECTOR3, FORMAT_VERSION,
};
use crate::instance::InstanceId;
use crate::serialize::binary::file::{BinaryError, referent_id};
use crate::serialize::props::PropVal;

pub(super) fn read_column(
    c: &mut Reader,
    count: usize,
    ids: &[InstanceId],
    blob_budget: &mut usize,
) -> Result<Vec<PropVal>, BinaryError> {
    let format = c.u8().ok_or(BinaryError::Truncated)?;
    let out = match format {
        F_STRING => {
            let mut v = Vec::with_capacity(count);
            for _ in 0..count {
                v.push(PropVal::String(c.string().ok_or(BinaryError::Truncated)?));
            }
            v
        }
        F_BLOB => {
            let mut v = Vec::with_capacity(count);
            for _ in 0..count {
                let len = c.u32().ok_or(BinaryError::Truncated)? as usize;
                *blob_budget = blob_budget
                    .checked_sub(len)
                    .ok_or(BinaryError::Corrupt("expanded blob budget exceeded"))?;
                v.push(PropVal::Blob(
                    c.bytes(len).ok_or(BinaryError::Truncated)?.into(),
                ));
            }
            v
        }
        F_BLOB_TABLE => {
            let unique_count = c.u32().ok_or(BinaryError::Truncated)? as usize;
            if unique_count > count {
                return Err(BinaryError::Corrupt("blob table count"));
            }
            let mut unique: Vec<std::sync::Arc<[u8]>> = Vec::with_capacity(unique_count);
            for _ in 0..unique_count {
                let len = c.u32().ok_or(BinaryError::Truncated)? as usize;
                *blob_budget = blob_budget
                    .checked_sub(len)
                    .ok_or(BinaryError::Corrupt("blob budget exceeded"))?;
                unique.push(c.bytes(len).ok_or(BinaryError::Truncated)?.into());
            }
            let mut values = Vec::with_capacity(count);
            for _ in 0..count {
                let slot = c.u32().ok_or(BinaryError::Truncated)? as usize;
                let bytes = unique
                    .get(slot)
                    .ok_or(BinaryError::Corrupt("blob table reference"))?;
                values.push(PropVal::Blob(std::sync::Arc::clone(bytes)));
            }
            values
        }
        F_BLOB_REF => {
            let mut values = Vec::with_capacity(count);
            for _ in 0..count {
                let code = c.u8().ok_or(BinaryError::Truncated)?;
                let hash = c.array::<16>().ok_or(BinaryError::Truncated)?;
                let kind = crate::blobs::BlobKind::ALL
                    .get(usize::from(code))
                    .copied()
                    .ok_or(BinaryError::Corrupt("blob reference kind"))?;
                values.push(PropVal::BlobRef(kind, crate::blobs::BlobHash(hash)));
            }
            values
        }
        F_BOOL => (0..count)
            .map(|_| {
                c.u8()
                    .map(|b| PropVal::Bool(b != 0))
                    .ok_or(BinaryError::Truncated)
            })
            .collect::<Result<_, _>>()?,
        F_INT => c
            .int_vector(count)
            .ok_or(BinaryError::Truncated)?
            .into_iter()
            .map(PropVal::Int)
            .collect(),
        F_FLOAT => c
            .float_vector(count)
            .ok_or(BinaryError::Truncated)?
            .into_iter()
            .map(PropVal::Float)
            .collect(),
        F_DOUBLE => (0..count)
            .map(|_| c.f64().map(PropVal::Double).ok_or(BinaryError::Truncated))
            .collect::<Result<_, _>>()?,
        F_ENUM => c
            .uint_vector(count)
            .ok_or(BinaryError::Truncated)?
            .into_iter()
            .map(PropVal::Token)
            .collect(),
        F_COLOR => {
            let planes = read_planes(c, count, 3)?;
            (0..count)
                .map(|i| PropVal::Color([planes[0][i], planes[1][i], planes[2][i]]))
                .collect()
        }
        F_VECTOR2 => {
            let planes = read_planes(c, count, 2)?;
            (0..count)
                .map(|i| PropVal::Vector2([planes[0][i], planes[1][i]]))
                .collect()
        }
        F_VECTOR3 => {
            let planes = read_planes(c, count, 3)?;
            (0..count)
                .map(|i| PropVal::Vector3([planes[0][i], planes[1][i], planes[2][i]]))
                .collect()
        }
        F_UDIM2 => {
            let sx = c.float_vector(count).ok_or(BinaryError::Truncated)?;
            let sy = c.float_vector(count).ok_or(BinaryError::Truncated)?;
            let ox = c.int_vector(count).ok_or(BinaryError::Truncated)?;
            let oy = c.int_vector(count).ok_or(BinaryError::Truncated)?;
            (0..count)
                .map(|i| PropVal::UDim2 {
                    x: (sx[i], ox[i]),
                    y: (sy[i], oy[i]),
                })
                .collect()
        }
        F_TRANSFORM_QUAT => {
            let mut rotations = Vec::with_capacity(count);
            for _ in 0..count {
                let orient = c.u8().ok_or(BinaryError::Truncated)?;
                if orient == 0 {
                    let q = [
                        c.f32().ok_or(BinaryError::Truncated)?,
                        c.f32().ok_or(BinaryError::Truncated)?,
                        c.f32().ok_or(BinaryError::Truncated)?,
                        c.f32().ok_or(BinaryError::Truncated)?,
                    ];
                    rotations.push(q);
                } else {
                    rotations.push([0.0, 0.0, 0.0, 1.0]);
                }
            }
            let tx = c.float_vector(count).ok_or(BinaryError::Truncated)?;
            let ty = c.float_vector(count).ok_or(BinaryError::Truncated)?;
            let tz = c.float_vector(count).ok_or(BinaryError::Truncated)?;
            (0..count)
                .map(|i| PropVal::Transform {
                    position: [tx[i], ty[i], tz[i]],
                    rotation: rotations[i],
                })
                .collect()
        }
        F_REF => c
            .id_vector(count)
            .ok_or(BinaryError::Truncated)?
            .into_iter()
            .map(|r| PropVal::Ref((r >= 0).then(|| referent_id(ids, r as usize))))
            .collect(),
        F_PHYSICAL => {
            let mut v = Vec::with_capacity(count);
            for _ in 0..count {
                let enabled = c.u8().ok_or(BinaryError::Truncated)? != 0;
                if enabled {
                    let mut a = [0.0f32; 5];
                    for f in &mut a {
                        *f = c.f32().ok_or(BinaryError::Truncated)?;
                    }
                    v.push(PropVal::PhysicalProperties(Some(a)));
                } else {
                    v.push(PropVal::PhysicalProperties(None));
                }
            }
            v
        }
        _ => return Err(BinaryError::Corrupt("property format")),
    };
    Ok(out)
}

pub(super) fn write_planar(
    body: &mut Writer,
    column: &[&PropVal],
    planes: usize,
    pick: fn(&PropVal, usize) -> f32,
) {
    for k in 0..planes {
        let plane: Vec<f32> = column.iter().map(|v| pick(v, k)).collect();
        body.float_vector(&plane);
    }
}

fn read_planes(c: &mut Reader, count: usize, planes: usize) -> Result<Vec<Vec<f32>>, BinaryError> {
    let mut out = Vec::with_capacity(planes);
    for _ in 0..planes {
        out.push(c.float_vector(count).ok_or(BinaryError::Truncated)?);
    }
    Ok(out)
}

pub(super) fn default_like(sample: &PropVal) -> PropVal {
    match sample {
        PropVal::String(_) => PropVal::String(String::new()),
        PropVal::Blob(_) => PropVal::Blob(Default::default()),
        PropVal::BlobRef(kind, _) => PropVal::BlobRef(*kind, Default::default()),
        PropVal::Content(_) => PropVal::Content(String::new()),
        PropVal::Bool(_) => PropVal::Bool(false),
        PropVal::Int(_) => PropVal::Int(0),
        PropVal::Float(_) => PropVal::Float(0.0),
        PropVal::Double(_) => PropVal::Double(0.0),
        PropVal::Token(_) => PropVal::Token(0),
        PropVal::Color(_) => PropVal::Color([0.0; 3]),
        PropVal::Vector2(_) => PropVal::Vector2([0.0; 2]),
        PropVal::Vector3(_) => PropVal::Vector3([0.0; 3]),
        PropVal::UDim2 { .. } => PropVal::UDim2 {
            x: (0.0, 0),
            y: (0.0, 0),
        },
        PropVal::Transform { .. } => PropVal::Transform {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
        },
        PropVal::Ref(_) => PropVal::Ref(None),
        PropVal::PhysicalProperties(_) => PropVal::PhysicalProperties(None),
    }
}

pub(super) fn as_string(v: &PropVal) -> &str {
    match v {
        PropVal::String(s) | PropVal::Content(s) => s,
        _ => "",
    }
}
pub(super) fn as_bool(v: &PropVal) -> bool {
    matches!(v, PropVal::Bool(true))
}
pub(super) fn as_i32(v: &PropVal) -> i32 {
    match v {
        PropVal::Int(x) => *x,
        _ => 0,
    }
}
pub(super) fn as_u32(v: &PropVal) -> u32 {
    match v {
        PropVal::Token(x) => *x,
        _ => 0,
    }
}
pub(super) fn as_f32(v: &PropVal) -> f32 {
    match v {
        PropVal::Float(x) => *x,
        _ => 0.0,
    }
}
pub(super) fn as_f64(v: &PropVal) -> f64 {
    match v {
        PropVal::Double(x) => *x,
        _ => 0.0,
    }
}
pub(super) fn as_color(v: &PropVal) -> [f32; 3] {
    match v {
        PropVal::Color(x) => *x,
        _ => [0.0; 3],
    }
}
pub(super) fn as_vector2(v: &PropVal) -> [f32; 2] {
    match v {
        PropVal::Vector2(x) => *x,
        _ => [0.0; 2],
    }
}
pub(super) fn as_vector3(v: &PropVal) -> [f32; 3] {
    match v {
        PropVal::Vector3(x) => *x,
        _ => [0.0; 3],
    }
}
pub(super) fn as_udim2(v: &PropVal) -> ((f32, i32), (f32, i32)) {
    match v {
        PropVal::UDim2 { x, y } => (*x, *y),
        _ => ((0.0, 0), (0.0, 0)),
    }
}
pub(super) fn as_transform(v: &PropVal) -> ([f32; 3], [f32; 4]) {
    match v {
        PropVal::Transform { position, rotation } => (*position, *rotation),
        _ => ([0.0; 3], [0.0, 0.0, 0.0, 1.0]),
    }
}

pub(super) fn write_header(out: &mut Vec<u8>, types: u32, objects: u32) {
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&types.to_le_bytes());
    out.extend_from_slice(&objects.to_le_bytes());
}

pub(super) fn write_chunk(out: &mut Vec<u8>, name: [u8; 4], body: &[u8]) {
    out.extend_from_slice(&name);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
}

pub(super) fn read_chunk(r: &mut Reader) -> Result<([u8; 4], Vec<u8>), BinaryError> {
    let name = r.array::<4>().ok_or(BinaryError::Truncated)?;
    let size = r.u32().ok_or(BinaryError::Truncated)? as usize;
    let body = r.bytes(size).ok_or(BinaryError::Truncated)?.to_vec();
    Ok((name, body))
}

#[derive(Default)]
pub(super) struct Writer(pub(super) Vec<u8>);
impl Writer {
    pub(super) fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    pub(super) fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub(super) fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub(super) fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    pub(super) fn raw(&mut self, v: &[u8]) {
        self.0.extend_from_slice(v);
    }
    pub(super) fn string(&mut self, v: &str) {
        self.u32(v.len() as u32);
        self.0.extend_from_slice(v.as_bytes());
    }
    pub(super) fn int_vector(&mut self, values: &[i32]) {
        self.transpose(values.iter().map(|v| zigzag_encode(*v)));
    }
    pub(super) fn uint_vector(&mut self, values: &[u32]) {
        self.transpose(values.iter().copied());
    }
    pub(super) fn float_vector(&mut self, values: &[f32]) {
        self.transpose(values.iter().map(|v| float_encode(*v)));
    }
    pub(super) fn id_vector(&mut self, values: &[i32]) {
        let mut deltas = Vec::with_capacity(values.len());
        let mut last = 0;
        for &v in values {
            deltas.push(v.wrapping_sub(last));
            last = v;
        }
        self.int_vector(&deltas);
    }
    fn transpose(&mut self, values: impl Iterator<Item = u32> + Clone) {
        for shift in [24u32, 16, 8, 0] {
            for v in values.clone() {
                self.0.push((v >> shift) as u8);
            }
        }
    }
}

pub(super) struct Reader<'a> {
    data: &'a [u8],
    pub(super) offset: usize,
}
impl<'a> Reader<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }
    fn bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.offset.checked_add(len)?;
        let slice = self.data.get(self.offset..end)?;
        self.offset = end;
        Some(slice)
    }
    pub(super) fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        Some(self.bytes(N)?.try_into().unwrap())
    }
    pub(super) fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }
    pub(super) fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }
    pub(super) fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.array()?))
    }
    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.array()?))
    }
    pub(super) fn string(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        let raw = self.bytes(len)?;
        Some(String::from_utf8_lossy(raw).into_owned())
    }
    fn transposed(&mut self, count: usize) -> Option<Vec<u32>> {
        let raw = self.bytes(count.checked_mul(4)?)?;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let b0 = raw[i] as u32;
            let b1 = raw[count + i] as u32;
            let b2 = raw[2 * count + i] as u32;
            let b3 = raw[3 * count + i] as u32;
            out.push((b0 << 24) | (b1 << 16) | (b2 << 8) | b3);
        }
        Some(out)
    }
    fn int_vector(&mut self, count: usize) -> Option<Vec<i32>> {
        Some(
            self.transposed(count)?
                .into_iter()
                .map(zigzag_decode)
                .collect(),
        )
    }
    fn uint_vector(&mut self, count: usize) -> Option<Vec<u32>> {
        self.transposed(count)
    }
    fn float_vector(&mut self, count: usize) -> Option<Vec<f32>> {
        Some(
            self.transposed(count)?
                .into_iter()
                .map(float_decode)
                .collect(),
        )
    }
    pub(super) fn id_vector(&mut self, count: usize) -> Option<Vec<i32>> {
        let deltas = self.int_vector(count)?;
        let mut out = Vec::with_capacity(count);
        let mut last = 0i32;
        for d in deltas {
            last = last.wrapping_add(d);
            out.push(last);
        }
        Some(out)
    }
}

fn zigzag_encode(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}
fn zigzag_decode(v: u32) -> i32 {
    ((v >> 1) as i32) ^ -((v & 1) as i32)
}
fn float_encode(v: f32) -> u32 {
    let bits = v.to_bits();
    bits.rotate_left(1)
}
fn float_decode(v: u32) -> f32 {
    f32::from_bits(v.rotate_right(1))
}

#[cfg(test)]
mod blob_tests {
    use super::*;

    #[test]
    fn shared_blob_references_are_checked_before_expansion() {
        let mut column = Writer::default();
        column.u8(F_BLOB_TABLE);
        column.u32(1);
        column.u32(4);
        column.raw(b"mesh");
        column.u32(0);
        column.u32(0);
        let mut budget = 3;
        let error = read_column(&mut Reader::new(&column.0), 2, &[], &mut budget).unwrap_err();
        assert!(error.to_string().contains("budget"));
        let mut budget = 4;
        let values = read_column(&mut Reader::new(&column.0), 2, &[], &mut budget).unwrap();
        assert_eq!(values.len(), 2);
        assert_eq!(budget, 0);
        let (PropVal::Blob(a), PropVal::Blob(b)) = (&values[0], &values[1]) else {
            panic!("blobs");
        };
        assert!(std::sync::Arc::ptr_eq(a, b));
        let last = column.0.len() - 4;
        column.0[last..].copy_from_slice(&1u32.to_le_bytes());
        assert!(
            read_column(&mut Reader::new(&column.0), 2, &[], &mut 8)
                .unwrap_err()
                .to_string()
                .contains("reference")
        );
    }
}
