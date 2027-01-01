use std::marker::PhantomData;
use std::ops::{Add, Mul, Neg, Sub};

use crate::abi::{AbiBytes, AbiHost};
use crate::{FromAstra, IntoAstra, Value, decode, encode};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vector3 {
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub const fn from_array([x, y, z]: [f32; 3]) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub const fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }

    #[inline]
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    #[inline]
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }

    #[inline]
    pub fn normalized(self) -> Self {
        let length = self.length();
        if length > 0.0 {
            self * (1.0 / length)
        } else {
            Self::ZERO
        }
    }
}

impl Add for Vector3 {
    type Output = Self;
    #[inline]
    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y, self.z + other.z)
    }
}

impl Sub for Vector3 {
    type Output = Self;
    #[inline]
    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y, self.z - other.z)
    }
}

impl Mul<f32> for Vector3 {
    type Output = Self;
    #[inline]
    fn mul(self, by: f32) -> Self {
        Self::new(self.x * by, self.y * by, self.z * by)
    }
}

impl Neg for Vector3 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub position: Vector3,
    pub rotation: [f32; 4],
}

impl Transform {
    pub const IDENTITY: Self = Self::at(Vector3::ZERO);

    #[inline]
    pub const fn at(position: Vector3) -> Self {
        Self {
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

impl Default for Transform {
    #[inline]
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Instance(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Handle(pub u64);

fn expected(what: &str, value: &Value) -> String {
    format!("expects {what}, got {}", crate::convert::kind(value))
}

macro_rules! engine_values {
    ($($ty:ident => $variant:ident, $astra:literal;)*) => {$(
        impl FromAstra for $ty {
            fn from_astra(value: Value) -> Result<Self, String> {
                match value {
                    Value::$variant(value) => Ok(value),
                    other => Err(expected($astra, &other)),
                }
            }
            fn astra_type() -> String {
                $astra.into()
            }
        }

        impl IntoAstra for $ty {
            fn into_astra(self) -> Value {
                Value::$variant(self)
            }
            fn astra_type() -> String {
                $astra.into()
            }
        }

        impl From<$ty> for Value {
            fn from(value: $ty) -> Value {
                Value::$variant(value)
            }
        }
    )*};
}

engine_values! {
    Vector3 => Vector, "Vector3";
    Transform => Transform, "Transform";
    Color => Color, "Color";
    Instance => Instance, "Instance";
    Handle => Handle, "any";
}

pub trait IntoArgs {
    fn into_args(self) -> Vec<Value>;
}

impl IntoArgs for Vec<Value> {
    fn into_args(self) -> Vec<Value> {
        self
    }
}

macro_rules! tuple_args {
    ($(($($name:ident),*)),*) => {$(
        impl<$($name: IntoAstra),*> IntoArgs for ($($name,)*) {
            #[allow(non_snake_case)]
            fn into_args(self) -> Vec<Value> {
                let ($($name,)*) = self;
                vec![$($name.into_astra()),*]
            }
        }
    )*};
}

tuple_args!(
    (),
    (A),
    (A, B),
    (A, B, C),
    (A, B, C, D),
    (A, B, C, D, E),
    (A, B, C, D, E, F),
    (A, B, C, D, E, F, G),
    (A, B, C, D, E, F, G, H)
);

pub struct Game<'a> {
    host: &'a AbiHost,
    _frame: PhantomData<*mut ()>,
}

impl<'a> Game<'a> {
    #[doc(hidden)]
    pub fn new(host: &'a AbiHost) -> Self {
        Self {
            host,
            _frame: PhantomData,
        }
    }

    fn request(&mut self, operation: &str, mut parts: Vec<Value>) -> Result<Value, String> {
        parts.insert(0, operation.into_astra());
        let request = encode(&Value::Array(parts));
        let mut failed = false;
        let answer = (self.host.request)(self.host.context, AbiBytes::of(&request), &mut failed);
        // SAFETY: the engine's answer, valid until it is freed below.
        let bytes = unsafe {
            AbiBytes {
                ptr: answer.ptr,
                len: answer.len,
            }
            .as_slice()
        }
        .to_vec();
        (self.host.free)(answer);
        if failed {
            return Err(String::from_utf8_lossy(&bytes).into_owned());
        }
        decode(&bytes)
    }

    pub fn world(&mut self) -> Result<Instance, String> {
        Instance::from_astra(self.request("world", Vec::new())?)
    }

    pub fn service(&mut self, name: &str) -> Result<Instance, String> {
        Instance::from_astra(self.request("service", vec![name.into_astra()])?)
    }

    pub fn global<T: FromAstra>(&mut self, name: &str) -> Result<T, String> {
        T::from_astra(self.request("global", vec![name.into_astra(), false.into_astra()])?)
            .map_err(|error| format!("{name} {error}"))
    }

    pub fn global_handle(&mut self, name: &str) -> Result<Handle, String> {
        Handle::from_astra(self.request("global", vec![name.into_astra(), true.into_astra()])?)
    }

    pub fn get<T: FromAstra>(&mut self, target: impl IntoAstra, name: &str) -> Result<T, String> {
        T::from_astra(self.request(
            "get",
            vec![target.into_astra(), name.into_astra(), false.into_astra()],
        )?)
        .map_err(|error| format!("{name} {error}"))
    }

    pub fn get_handle(&mut self, target: impl IntoAstra, name: &str) -> Result<Handle, String> {
        Handle::from_astra(self.request(
            "get",
            vec![target.into_astra(), name.into_astra(), true.into_astra()],
        )?)
    }

    pub fn new_instance(&mut self, class: &str) -> Result<Instance, String> {
        let library = self.global_handle("Instance")?;
        let new = self.get_handle(library, "new")?;
        self.call(new, (class,))
            .map_err(|error| format!("Instance.new(\"{class}\"): {error}"))
    }

    pub fn set(
        &mut self,
        target: impl IntoAstra,
        name: &str,
        value: impl IntoAstra,
    ) -> Result<(), String> {
        self.request(
            "set",
            vec![target.into_astra(), name.into_astra(), value.into_astra()],
        )
        .map(drop)
    }

    pub fn method<T: FromAstra>(
        &mut self,
        target: impl IntoAstra,
        name: &str,
        args: impl IntoArgs,
    ) -> Result<T, String> {
        let results = self.method_all(target, name, args)?;
        T::from_astra(results.into_iter().next().unwrap_or(Value::Nil))
            .map_err(|error| format!("{name} {error}"))
    }

    pub fn method_all(
        &mut self,
        target: impl IntoAstra,
        name: &str,
        args: impl IntoArgs,
    ) -> Result<Vec<Value>, String> {
        let args = Value::Array(args.into_args());
        match self.request("method", vec![target.into_astra(), name.into_astra(), args])? {
            Value::Array(results) => Ok(results),
            other => Err(format!(
                "{name}: the engine answered {}",
                crate::convert::kind(&other)
            )),
        }
    }

    pub fn call<T: FromAstra>(
        &mut self,
        function: impl IntoAstra,
        args: impl IntoArgs,
    ) -> Result<T, String> {
        let results = self.call_all(function, args)?;
        T::from_astra(results.into_iter().next().unwrap_or(Value::Nil))
    }

    pub fn call_all(
        &mut self,
        function: impl IntoAstra,
        args: impl IntoArgs,
    ) -> Result<Vec<Value>, String> {
        let args = Value::Array(args.into_args());
        match self.request("call", vec![function.into_astra(), args])? {
            Value::Array(results) => Ok(results),
            other => Err(format!(
                "the engine answered {}",
                crate::convert::kind(&other)
            )),
        }
    }

    pub fn get_many<T: FromAstra>(
        &mut self,
        targets: &[Instance],
        name: &str,
    ) -> Result<Vec<T>, String> {
        let targets = targets
            .iter()
            .map(|target| Value::Instance(*target))
            .collect();
        let Value::Array(values) =
            self.request("get_many", vec![Value::Array(targets), name.into_astra()])?
        else {
            return Err(format!("{name}: the engine's answer is not an array"));
        };
        values
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                T::from_astra(value).map_err(|error| format!("[{}].{name} {error}", index + 1))
            })
            .collect()
    }

    pub fn set_many<T: IntoAstra>(
        &mut self,
        targets: &[Instance],
        name: &str,
        values: impl IntoIterator<Item = T>,
    ) -> Result<(), String> {
        let targets: Vec<Value> = targets
            .iter()
            .map(|target| Value::Instance(*target))
            .collect();
        let values: Vec<Value> = values.into_iter().map(IntoAstra::into_astra).collect();
        if values.len() != targets.len() {
            return Err(format!(
                "{name}: {} targets but {} values",
                targets.len(),
                values.len()
            ));
        }
        self.request(
            "set_many",
            vec![
                Value::Array(targets),
                name.into_astra(),
                Value::Array(values),
            ],
        )
        .map(drop)
    }
}
