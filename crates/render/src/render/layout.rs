use std::num::NonZeroU64;

use wgpu::{
    BindGroupLayoutEntry as Entry, BindingType, BufferBindingType, SamplerBindingType,
    ShaderStages, StorageTextureAccess, TextureFormat, TextureSampleType, TextureViewDimension,
};

fn entry(binding: u32, visibility: ShaderStages, ty: BindingType) -> Entry {
    Entry {
        binding,
        visibility,
        ty,
        count: None,
    }
}

fn buffer(binding: u32, visibility: ShaderStages, ty: BufferBindingType) -> Entry {
    entry(
        binding,
        visibility,
        BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
    )
}

pub fn uniform(binding: u32, visibility: ShaderStages) -> Entry {
    buffer(binding, visibility, BufferBindingType::Uniform)
}

pub fn storage(binding: u32, visibility: ShaderStages) -> Entry {
    buffer(
        binding,
        visibility,
        BufferBindingType::Storage { read_only: true },
    )
}

pub(crate) fn storage_mut(binding: u32, visibility: ShaderStages) -> Entry {
    buffer(
        binding,
        visibility,
        BufferBindingType::Storage { read_only: false },
    )
}

fn sampled(binding: u32, visibility: ShaderStages, sample_type: TextureSampleType) -> Entry {
    entry(
        binding,
        visibility,
        BindingType::Texture {
            sample_type,
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

pub fn texture(binding: u32, visibility: ShaderStages) -> Entry {
    sampled(
        binding,
        visibility,
        TextureSampleType::Float { filterable: true },
    )
}

pub(crate) fn depth_texture(binding: u32, visibility: ShaderStages) -> Entry {
    sampled(binding, visibility, TextureSampleType::Depth)
}

pub(crate) fn storage_texture(
    binding: u32,
    visibility: ShaderStages,
    format: TextureFormat,
) -> Entry {
    entry(
        binding,
        visibility,
        BindingType::StorageTexture {
            access: StorageTextureAccess::WriteOnly,
            format,
            view_dimension: TextureViewDimension::D2,
        },
    )
}

pub fn sampler(binding: u32, visibility: ShaderStages) -> Entry {
    entry(
        binding,
        visibility,
        BindingType::Sampler(SamplerBindingType::Filtering),
    )
}

#[cfg(feature = "render-shadows")]
pub(crate) fn comparison_sampler(binding: u32, visibility: ShaderStages) -> Entry {
    entry(
        binding,
        visibility,
        BindingType::Sampler(SamplerBindingType::Comparison),
    )
}

pub trait Shape {
    fn dimension(self, dimension: TextureViewDimension) -> Self;
    fn sample_type(self, sample_type: TextureSampleType) -> Self;
    fn multisampled(self, multisampled: bool) -> Self;
    fn dynamic_offset(self) -> Self;
    fn min_size(self, size: Option<NonZeroU64>) -> Self;
    fn non_filtering(self) -> Self;

    fn array(self) -> Self
    where
        Self: Sized,
    {
        self.dimension(TextureViewDimension::D2Array)
    }
    fn cube(self) -> Self
    where
        Self: Sized,
    {
        self.dimension(TextureViewDimension::Cube)
    }
    fn cube_array(self) -> Self
    where
        Self: Sized,
    {
        self.dimension(TextureViewDimension::CubeArray)
    }
    fn d3(self) -> Self
    where
        Self: Sized,
    {
        self.dimension(TextureViewDimension::D3)
    }
    fn unfilterable(self) -> Self
    where
        Self: Sized,
    {
        self.sample_type(TextureSampleType::Float { filterable: false })
    }
    fn uint(self) -> Self
    where
        Self: Sized,
    {
        self.sample_type(TextureSampleType::Uint)
    }
}

impl Shape for Entry {
    fn dimension(mut self, dimension: TextureViewDimension) -> Self {
        match &mut self.ty {
            BindingType::Texture { view_dimension, .. }
            | BindingType::StorageTexture { view_dimension, .. } => *view_dimension = dimension,
            other => panic!("{other:?} has no view dimension"),
        }
        self
    }

    fn sample_type(mut self, sample: TextureSampleType) -> Self {
        match &mut self.ty {
            BindingType::Texture { sample_type, .. } => *sample_type = sample,
            other => panic!("{other:?} is not a sampled texture"),
        }
        self
    }

    fn multisampled(mut self, to: bool) -> Self {
        match &mut self.ty {
            BindingType::Texture { multisampled, .. } => *multisampled = to,
            other => panic!("{other:?} is not a sampled texture"),
        }
        self
    }

    fn dynamic_offset(mut self) -> Self {
        match &mut self.ty {
            BindingType::Buffer {
                has_dynamic_offset, ..
            } => *has_dynamic_offset = true,
            other => panic!("{other:?} is not a buffer"),
        }
        self
    }

    fn min_size(mut self, size: Option<NonZeroU64>) -> Self {
        match &mut self.ty {
            BindingType::Buffer {
                min_binding_size, ..
            } => *min_binding_size = size,
            other => panic!("{other:?} is not a buffer"),
        }
        self
    }

    fn non_filtering(mut self) -> Self {
        match &mut self.ty {
            BindingType::Sampler(kind) => *kind = SamplerBindingType::NonFiltering,
            other => panic!("{other:?} is not a sampler"),
        }
        self
    }
}
