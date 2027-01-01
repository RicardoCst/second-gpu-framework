//! Runs ONNX models on the graphics card through DirectML.
//!
//! The app needs `onnxruntime.dll` (Microsoft.ML.OnnxRuntime.DirectML 1.24.4) and `DirectML.dll`
//! (Microsoft.AI.DirectML 1.15.4) in its `files` folder.

use std::{path::Path, sync::Mutex};

pub use ort;
use ort::{environment::Environment, session::Session};

use crate::{Context, Result, gpu::Gpu, system};

/// There can be only one, for as long as the app runs.
fn environment() -> Result<&'static Environment> {
    static ONE: Mutex<Option<&'static Environment>> = Mutex::new(None);
    let mut one = ONE.lock().unwrap();
    if one.is_none() {
        let library = system::program_folder().join("onnxruntime.dll");
        let made = ort::init_from(library).context("loading onnxruntime.dll")?.with_telemetry(false).build().context("starting onnxruntime")?;
        *one = Some(Box::leak(Box::new(made)));
    }
    Ok(one.unwrap())
}

/// Opens a model on a card, or on the processor. `sizes` fixes dimensions that the model leaves open, like
/// `("batch_size", 32)`. Do that and always send exactly that much: the card is much quicker when it never changes.
pub fn open(model: &Path, gpu: Option<&Gpu>, sizes: &[(&str, i64)]) -> Result<Session> {
    let what = "starting a model";
    let mut builder = Session::builder(environment()?).context(what)?;
    for (name, size) in sizes {
        builder = builder.with_dimension_override(*name, *size).context(what)?;
    }
    if let Some(gpu) = gpu {
        builder = builder
            .with_memory_pattern(false)
            .context(what)?
            .with_parallel_execution(false)
            .context(what)?
            .with_execution_providers([ort::ep::DirectML::default().with_device_id(gpu.index as i32).build().error_on_failure()])
            .context("starting a model on the graphics card")?;
    }
    builder.commit_from_file(model).context(what)
}
