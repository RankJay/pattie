//! Audio in and out of Python's buffers, as bytes and as samples.

use super::*;

/// The bytes of any buffer (`bytes`, `bytearray`, `memoryview`, a NumPy array,
/// ...), copied once. The copy is made while the GIL is held, so no other Python
/// thread can change the audio while it's being written.
pub(crate) fn audio_bytes(data: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    byte_buffer(data)?.to_vec(data.py())
}

/// `audio_bytes` as Python bytes, for `pattie.aio`: a write that waits copies the
/// audio before it converts any, and refuses then what a sync write refuses.
#[pyfunction]
pub(crate) fn _audio_bytes<'py>(data: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyBytes>> {
    let (py, buffer) = (data.py(), byte_buffer(data)?);
    PyBytes::new_with(py, buffer.item_count(), |bytes| {
        buffer.copy_to_slice(py, bytes)
    })
}

/// Any buffer as plain bytes, once it's known to be audio we can read.
fn byte_buffer(data: &Bound<'_, PyAny>) -> PyResult<PyBuffer<u8>> {
    if data.is_instance_of::<pyo3::types::PyString>() {
        return Err(PyTypeError::new_err("audio must be bytes-like, not str"));
    }
    let view = PyMemoryView::from(data).map_err(|_| {
        PyTypeError::new_err("audio must be bytes-like (bytes, bytearray, memoryview, array)")
    })?;
    // Every AudioFormat is little-endian, and a buffer that says it's the other
    // way round (from some WAV and AIFF readers) would play as noise.
    let format: String = view.getattr("format")?.extract()?;
    if format.starts_with(['>', '!']) && view.getattr("itemsize")?.extract::<usize>()? > 1 {
        return Err(PyValueError::new_err(format!(
            "audio must be little-endian, not big-endian ({format:?}): with NumPy, \
             convert it with data.astype(data.dtype.newbyteorder('<'))"
        )));
    }
    // As plain bytes, whatever the buffer's own element type (a float32 array,
    // say): the AudioFormat says how to read them. What isn't one run of memory
    // (one channel of a stereo array) can't be cast, only copied out.
    let bytes = view
        .call_method1("cast", ("B",))
        .or_else(|_| view.call_method0("tobytes"))?;
    PyBuffer::get(&bytes)
}

pub(crate) fn f32_bytes(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect()
}

pub(crate) fn f32_samples(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|sample| f32::from_le_bytes(*sample))
        .collect()
}
