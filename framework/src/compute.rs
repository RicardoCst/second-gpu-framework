//! Runs your own code on the graphics card, as Direct3D 11 compute shaders. Works on every card and needs no extra files.
//!
//! ```no_run
//! # fn main() -> second_gpu::Result<()> {
//! use second_gpu::{compute::Compute, gpu};
//! let card = gpu::choose(gpu::list()?, "").unwrap();
//! let compute = Compute::new(&card)?;
//! let double = compute.program(
//!     "StructuredBuffer<uint> input : register(t0);
//!      RWStructuredBuffer<uint> output : register(u0);
//!      [numthreads(64, 1, 1)] void main(uint3 id : SV_DispatchThreadID) { output[id.x] = input[id.x] * 2; }",
//! )?;
//! let input = compute.buffer(&[1u32; 640])?;
//! let output = compute.empty::<u32>(640)?;
//! compute.run(&double, &(), &[&input], &[&output], [10, 1, 1])?;
//! assert_eq!(compute.read(&output)?, [2; 640]);
//! # Ok(()) }
//! ```
//!
//! Keep every run well below two seconds: Windows resets a card that is busy for longer.

use std::marker::PhantomData;

use bytemuck::{NoUninit, Pod};
use windows::Win32::{
    Foundation::HMODULE,
    Graphics::{
        Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, Fxc::*, ID3DBlob},
        Direct3D11::*,
    },
};
use windows::core::s;

use crate::{Context, Result, gpu::Gpu};

pub struct Compute {
    pub device: ID3D11Device,
    context: ID3D11DeviceContext,
}

pub struct Program(ID3D11ComputeShader);

/// Memory on the card. A shader sees it as a `StructuredBuffer` or, for output, a `RWStructuredBuffer`.
pub struct Buffer<T> {
    inside: ID3D11Buffer,
    input: ID3D11ShaderResourceView,
    output: ID3D11UnorderedAccessView,
    len: usize,
    kind: PhantomData<T>,
}

impl<T> Buffer<T> {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// A [`Buffer`] of any type.
pub trait AnyBuffer {
    fn views(&self) -> (&ID3D11ShaderResourceView, &ID3D11UnorderedAccessView);
}

impl<T> AnyBuffer for Buffer<T> {
    fn views(&self) -> (&ID3D11ShaderResourceView, &ID3D11UnorderedAccessView) {
        (&self.input, &self.output)
    }
}

fn text(blob: Option<ID3DBlob>) -> String {
    let Some(blob) = blob else { return String::new() };
    let bytes = unsafe { std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize()) };
    String::from_utf8_lossy(bytes).trim_end_matches(['\0', '\n']).to_string()
}

impl Compute {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        let levels = [D3D_FEATURE_LEVEL_11_0];
        unsafe {
            D3D11CreateDevice(
                &gpu.adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .context(&format!("opening {}", gpu.name))?;
        Ok(Self { device: device.unwrap(), context: context.unwrap() })
    }

    /// Compiles HLSL, cs_5_0, with `main` as its start.
    pub fn program(&self, code: &str) -> Result<Program> {
        let (mut compiled, mut errors) = (None, None);
        let result = unsafe {
            D3DCompile(
                code.as_ptr() as _,
                code.len(),
                None,
                None,
                None,
                s!("main"),
                s!("cs_5_0"),
                D3DCOMPILE_OPTIMIZATION_LEVEL3,
                0,
                &mut compiled,
                Some(&mut errors),
            )
        };
        result.map_err(|e| format!("compiling a shader: {e} {}", text(errors)))?;
        let compiled: ID3DBlob = compiled.unwrap();
        let bytes = unsafe { std::slice::from_raw_parts(compiled.GetBufferPointer() as *const u8, compiled.GetBufferSize()) };
        let mut out = None;
        unsafe { self.device.CreateComputeShader(bytes, None, Some(&mut out)) }.context("loading a shader")?;
        Ok(Program(out.unwrap()))
    }

    fn raw(&self, about: D3D11_BUFFER_DESC, data: Option<&[u8]>) -> Result<ID3D11Buffer> {
        let data = data.map(|d| D3D11_SUBRESOURCE_DATA { pSysMem: d.as_ptr() as _, ..Default::default() });
        let mut out = None;
        unsafe { self.device.CreateBuffer(&about, data.as_ref().map(|d| d as *const _), Some(&mut out)) }
            .context(&format!("reserving {} bytes on the graphics card", about.ByteWidth))?;
        Ok(out.unwrap())
    }

    fn make<T: Pod>(&self, len: usize, data: Option<&[u8]>) -> Result<Buffer<T>> {
        let size = size_of::<T>();
        if len == 0 || size == 0 || !size.is_multiple_of(4) || size > 2048 {
            return Err(format!("a buffer can't hold {len} items of {size} bytes; items need 4 to 2048 bytes, in steps of 4"));
        }
        let bytes = len.checked_mul(size).and_then(|b| u32::try_from(b).ok()).ok_or("a buffer can't be larger than 4 GB")?;
        let about = D3D11_BUFFER_DESC {
            ByteWidth: bytes,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: size as u32,
        };
        let inside = self.raw(about, data)?;
        let (mut input, mut output) = (None, None);
        unsafe {
            self.device.CreateShaderResourceView(&inside, None, Some(&mut input)).context("sharing a buffer with shaders")?;
            self.device.CreateUnorderedAccessView(&inside, None, Some(&mut output)).context("sharing a buffer with shaders")?;
        }
        Ok(Buffer { inside, input: input.unwrap(), output: output.unwrap(), len, kind: PhantomData })
    }

    pub fn buffer<T: Pod>(&self, data: &[T]) -> Result<Buffer<T>> {
        self.make(data.len(), Some(bytemuck::cast_slice(data)))
    }

    /// A buffer of zeros.
    pub fn empty<T: Pod>(&self, len: usize) -> Result<Buffer<T>> {
        let buffer = self.make(len, None)?;
        unsafe { self.context.ClearUnorderedAccessViewUint(&buffer.output, &[0; 4]) };
        Ok(buffer)
    }

    /// Replaces the start of a buffer.
    pub fn write<T: Pod>(&self, buffer: &Buffer<T>, data: &[T]) -> Result<()> {
        if data.len() > buffer.len {
            return Err(format!("{} items don't fit in a buffer of {}", data.len(), buffer.len));
        }
        if !data.is_empty() {
            let area = D3D11_BOX { left: 0, right: size_of_val(data) as u32, top: 0, bottom: 1, front: 0, back: 1 };
            unsafe { self.context.UpdateSubresource(&buffer.inside, 0, Some(&area), data.as_ptr() as _, 0, 0) };
        }
        Ok(())
    }

    /// Starts `groups` groups of the program. Inputs are `t0`, `t1`, and so on, outputs `u0`, `u1`, and so on.
    /// `constants` is the `cbuffer` at `b0`: a `#[repr(C)]` struct with fields as HLSL packs them, or `&()` for none.
    pub fn run<C: NoUninit>(&self, program: &Program, constants: &C, inputs: &[&dyn AnyBuffer], outputs: &[&dyn AnyBuffer], groups: [u32; 3]) -> Result<()> {
        if inputs.len() > 128 || outputs.len() > 8 || groups.iter().any(|g| *g > 65535) {
            return Err("a shader can have 128 inputs, 8 outputs, and 65535 groups in each direction".into());
        }
        let mut bytes = bytemuck::bytes_of(constants).to_vec();
        bytes.resize(bytes.len().next_multiple_of(16), 0);
        let constants = match bytes.len() {
            0 => None,
            n => {
                let about = D3D11_BUFFER_DESC { ByteWidth: n as u32, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
                Some(self.raw(about, Some(&bytes))?)
            }
        };
        let views: Vec<_> = inputs.iter().map(|b| Some(b.views().0.clone())).collect();
        let targets: Vec<_> = outputs.iter().map(|b| Some(b.views().1.clone())).collect();
        unsafe {
            self.context.CSSetShader(&program.0, None);
            self.context.CSSetConstantBuffers(0, Some(&[constants]));
            self.context.CSSetShaderResources(0, Some(&views));
            self.context.CSSetUnorderedAccessViews(0, targets.len() as u32, Some(targets.as_ptr()), None);
            self.context.Dispatch(groups[0], groups[1], groups[2]);
            // Otherwise the next run can't use an output of this one as its input.
            self.context.ClearState();
        }
        Ok(())
    }

    /// Waits for the card and copies a buffer back.
    pub fn read<T: Pod>(&self, buffer: &Buffer<T>) -> Result<Vec<T>> {
        self.read_first(buffer, buffer.len)
    }

    /// Like [`Compute::read`], for only the first `len` items.
    pub fn read_first<T: Pod>(&self, buffer: &Buffer<T>, len: usize) -> Result<Vec<T>> {
        let len = len.min(buffer.len);
        if len == 0 {
            return Ok(Vec::new());
        }
        let bytes = len * size_of::<T>();
        let about = D3D11_BUFFER_DESC { ByteWidth: bytes as u32, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
        let copy = self.raw(about, None)?;
        let area = D3D11_BOX { left: 0, right: bytes as u32, top: 0, bottom: 1, front: 0, back: 1 };
        let mut out = vec![T::zeroed(); len];
        unsafe {
            self.context.CopySubresourceRegion(&copy, 0, 0, 0, 0, &buffer.inside, 0, Some(&area));
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map)).context("reading from the graphics card")?;
            std::ptr::copy_nonoverlapping(map.pData as *const u8, out.as_mut_ptr() as *mut u8, bytes);
            self.context.Unmap(&copy, 0);
        }
        Ok(out)
    }
}
