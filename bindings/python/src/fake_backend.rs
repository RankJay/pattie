//! `FakeBackend` and `sdk_error`: only in the project's own test builds.

use pattie::backend::{Backend, Connection};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

/// The SDK's Fake backend: Devices without the driver, and the system's side
/// of them played by the test. Only in the project's own test builds.
#[pyclass(module = "pattie._testing", frozen)]
pub(crate) struct FakeBackend {
    inner: pattie::backend::FakeBackend,
    slow: Duration,
}

impl FakeBackend {
    /// What a Device reaches this backend through.
    pub(crate) fn backend(&self) -> Arc<dyn Backend> {
        let inner = self.inner.backend();
        if self.slow.is_zero() {
            return inner;
        }
        let slow = self.slow;
        Arc::new(Slow { inner, slow })
    }
}

/// A busy system's side: making a Device, and removing it, each take `slow`.
struct Slow<T> {
    inner: T,
    slow: Duration,
}

impl Backend for Slow<Arc<dyn Backend>> {
    #[expect(
        clippy::disallowed_methods,
        reason = "plays a slow system; no audio flows yet"
    )]
    fn connect(&self) -> Result<Box<dyn Connection>, pattie::Error> {
        sleep(self.slow);
        let (inner, slow) = (self.inner.connect()?, self.slow);
        Ok(Box::new(SlowConnection(Slow { inner, slow })))
    }

    fn lead_frames(&self) -> u32 {
        self.inner.lead_frames()
    }
}

struct SlowConnection(Slow<Box<dyn Connection>>);

impl Connection for SlowConnection {
    fn send(&mut self, code: u32, input: &[u8], out: &mut [u8]) -> Result<usize, pattie::Error> {
        self.0.inner.send(code, input, out)
    }
}

impl Drop for SlowConnection {
    #[expect(
        clippy::disallowed_methods,
        reason = "plays a slow system; the audio has ended"
    )]
    fn drop(&mut self) {
        sleep(self.0.slow);
    }
}

#[pymethods]
impl FakeBackend {
    /// With `slow` (seconds), making a Device and removing it each take that long.
    #[new]
    #[pyo3(signature = (*, slow = 0.0))]
    fn new(slow: f64) -> PyResult<FakeBackend> {
        Ok(FakeBackend {
            inner: pattie::backend::FakeBackend::new().map_err(super::to_py)?,
            slow: Duration::from_secs_f64(slow),
        })
    }

    /// How far ahead of the system a paced write fills the Ring, in frames.
    #[getter]
    fn lead_frames(&self) -> u32 {
        self.inner.backend().lead_frames()
    }

    /// The system takes `count` frames from a microphone: float32 bytes, or
    /// None when no live Device has that ID.
    fn system_read<'py>(
        &self,
        py: Python<'py>,
        device_id: u32,
        count: usize,
    ) -> Option<Bound<'py, PyBytes>> {
        let samples = self.inner.system_read(device_id, count)?;
        Some(PyBytes::new(py, &super::f32_bytes(&samples)))
    }

    /// The system plays float32 `data` to a speaker; False when no live Device
    /// has that ID.
    fn system_write(&self, device_id: u32, data: &[u8]) -> bool {
        self.inner
            .system_write(device_id, &super::f32_samples(data))
    }
}

/// The Python exception an SDK error becomes, by the error's name: for
/// errors only a live driver produces (tests/test_errors.py).
#[pyfunction]
pub(crate) fn sdk_error(py: Python<'_>, name: &str) -> PyResult<Py<PyAny>> {
    let error = match name {
        "DriverNotInstalled" => pattie::Error::DriverNotInstalled,
        "DriverRemoved" => pattie::Error::DriverRemoved,
        _ => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "no SDK error named {name}"
            )));
        }
    };
    Ok(super::to_py(error).into_value(py).into_any())
}
