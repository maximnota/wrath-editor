//! Python scripts, run by a Python interpreter embedded in the editor. A script defines
//! `start(obj)` and `update(obj, dt)`; it's run once per object in its own globals, so each
//! object gets its own copy of the script's variables.

use std::ffi::CString;
use std::path::Path;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyModule};

use super::{Field, Level};
use crate::scene::EntityId;

type V3 = (f32, f32, f32);
type V4 = (f32, f32, f32, f32);

fn read_color(v: &Bound<'_, PyAny>) -> PyResult<glam::Vec4> {
    if let Ok(code) = v.extract::<String>() {
        return wrath_game_engine::color::hex(&code).ok_or_else(|| err(format!("{code:?} isn't a colour code; use one like \"#ff8000\"")));
    }
    if let Ok(c) = v.extract::<V4>() {
        return Ok(glam::Vec4::new(c.0, c.1, c.2, c.3) / 255.0);
    }
    match v.extract::<V3>() {
        Ok(c) => Ok(glam::Vec4::new(c.0, c.1, c.2, 255.0) / 255.0),
        Err(_) => Err(err("Use a colour like (255, 128, 0) or \"#ff8000\"".into())),
    }
}

fn gone() -> PyErr {
    PyRuntimeError::new_err("This object has been destroyed")
}

fn err(e: String) -> PyErr {
    PyRuntimeError::new_err(e)
}

/// An object in the running scene.
#[pyclass(frozen, from_py_object, module = "wrath", name = "Object")]
#[derive(Clone)]
struct Obj {
    id: EntityId,
}

fn get3(id: EntityId, field: Field) -> PyResult<V3> {
    let v = super::get(id, field).ok_or_else(gone)?;
    Ok((v.x, v.y, v.z))
}

fn set3(id: EntityId, field: Field, v: V3) -> PyResult<()> {
    if super::set(id, field, glam::Vec4::new(v.0, v.1, v.2, 0.0)) { Ok(()) } else { Err(gone()) }
}

#[pymethods]
impl Obj {
    #[getter]
    fn id(&self) -> EntityId {
        self.id
    }

    #[getter]
    fn name(&self) -> PyResult<String> {
        super::name(self.id).ok_or_else(gone)
    }
    #[setter]
    fn set_name(&self, name: &str) {
        super::set_name(self.id, name);
    }

    #[getter]
    fn position(&self) -> PyResult<V3> {
        get3(self.id, Field::Position)
    }
    #[setter]
    fn set_position(&self, v: V3) -> PyResult<()> {
        set3(self.id, Field::Position, v)
    }

    /// Euler angles in degrees.
    #[getter]
    fn rotation(&self) -> PyResult<V3> {
        get3(self.id, Field::Rotation)
    }
    #[setter]
    fn set_rotation(&self, v: V3) -> PyResult<()> {
        set3(self.id, Field::Rotation, v)
    }

    #[getter]
    fn scale(&self) -> PyResult<V3> {
        get3(self.id, Field::Scale)
    }
    #[setter]
    fn set_scale(&self, v: V3) -> PyResult<()> {
        set3(self.id, Field::Scale, v)
    }

    /// (r, g, b, a) from 0 to 255, like the inspector.
    #[getter]
    fn color(&self) -> PyResult<V4> {
        let v = super::get(self.id, Field::Color).ok_or_else(gone)? * 255.0;
        let r = |x: f32| (x * 100.0).round() / 100.0;
        Ok((r(v.x), r(v.y), r(v.z), r(v.w)))
    }
    /// Set with 3 or 4 numbers from 0 to 255, or a hex code like "#ff8000".
    #[setter]
    fn set_color(&self, v: &Bound<'_, PyAny>) -> PyResult<()> {
        let c = read_color(v)?;
        if super::set(self.id, Field::Color, c) { Ok(()) } else { Err(gone()) }
    }

    #[getter]
    fn active(&self) -> PyResult<bool> {
        Ok(super::get(self.id, Field::Active).ok_or_else(gone)?.x != 0.0)
    }
    #[setter]
    fn set_active(&self, v: bool) -> PyResult<()> {
        if super::set(self.id, Field::Active, glam::Vec4::splat(if v { 1.0 } else { 0.0 })) { Ok(()) } else { Err(gone()) }
    }

    #[getter]
    fn exists(&self) -> bool {
        super::exists(self.id)
    }

    fn overlaps(&self, other: Obj) -> bool {
        super::overlaps(self.id, other.id)
    }

    fn destroy(&self) {
        super::destroy(self.id);
    }

    fn __eq__(&self, other: Obj) -> bool {
        self.id == other.id
    }

    fn __hash__(&self) -> u64 {
        self.id
    }

    fn __repr__(&self) -> String {
        format!("<Object {:?}>", super::name(self.id).unwrap_or_default())
    }
}

/// Where print() goes: the editor's console.
#[pyclass(module = "wrath")]
struct ConsoleWriter {
    level: Level,
    line: String,
}

#[pymethods]
impl ConsoleWriter {
    fn write(&mut self, text: &str) -> usize {
        self.line.push_str(text);
        while let Some(i) = self.line.find('\n') {
            let line: String = self.line.drain(..=i).collect();
            super::log(self.level, line.trim_end_matches('\n'));
        }
        text.len()
    }

    fn flush(&mut self) {
        if !self.line.is_empty() {
            super::log(self.level, std::mem::take(&mut self.line));
        }
    }
}

#[pyfunction]
#[pyo3(signature = (*args))]
fn log(args: &Bound<'_, pyo3::types::PyTuple>) -> PyResult<()> {
    let parts: Vec<String> = args.iter().map(|a| a.str().map(|s| s.to_string())).collect::<PyResult<_>>()?;
    super::log(Level::Info, parts.join(" "));
    Ok(())
}

#[pyfunction]
fn find(name: &str) -> Option<Obj> {
    super::find(name).map(|id| Obj { id })
}

#[pyfunction]
#[pyo3(signature = (shape = ""))]
fn spawn(shape: &str) -> PyResult<Obj> {
    super::spawn(shape).map(|id| Obj { id }).map_err(err)
}

#[pyfunction]
fn instantiate(obj: Obj) -> PyResult<Obj> {
    super::instantiate(obj.id).map(|id| Obj { id }).ok_or_else(gone)
}

#[pyfunction]
fn destroy(obj: Obj) {
    super::destroy(obj.id);
}

#[pyfunction]
fn overlaps(a: Obj, b: Obj) -> bool {
    super::overlaps(a.id, b.id)
}

#[pyfunction]
fn key_held(key: &str) -> PyResult<bool> {
    super::key(key, false).map_err(err)
}

#[pyfunction]
fn key_pressed(key: &str) -> PyResult<bool> {
    super::key(key, true).map_err(err)
}

#[pyfunction]
#[pyo3(signature = (button = "left"))]
fn mouse_held(button: &str) -> PyResult<bool> {
    Ok(super::mouse(super::mouse_button(button).map_err(err)?, false))
}

#[pyfunction]
#[pyo3(signature = (button = "left"))]
fn mouse_pressed(button: &str) -> PyResult<bool> {
    Ok(super::mouse(super::mouse_button(button).map_err(err)?, true))
}

#[pyfunction]
fn mouse_position() -> (f32, f32) {
    let p = super::mouse_position();
    (p.x, p.y)
}

/// The point of the game world under the mouse, on the z = 0 plane (where a 2D game is).
#[pyfunction]
fn mouse_world() -> V3 {
    let p = super::mouse_world();
    (p.x, p.y, p.z)
}

#[pyfunction]
fn hex(code: &str) -> PyResult<V4> {
    let c = wrath_game_engine::color::hex(code).ok_or_else(|| err(format!("{code:?} isn't a colour code; use one like \"#ff8000\"")))? * 255.0;
    Ok((c.x.round(), c.y.round(), c.z.round(), c.w.round()))
}

#[pyfunction]
#[pyo3(signature = (r, g, b, a = 255.0))]
fn rgb(r: f32, g: f32, b: f32, a: f32) -> V4 {
    (r, g, b, a)
}

#[pyfunction]
fn time() -> f32 {
    super::time()
}

#[pyfunction]
#[pyo3(signature = (path, volume = 1.0))]
fn play_sound(path: &str, volume: f32) {
    super::play_sound(path, volume);
}

/// Keeps a number, text or True/False between runs of the game (None forgets it).
#[pyfunction]
fn save(key: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
    let json = if value.is_none() {
        serde_json::Value::Null
    } else if let Ok(b) = value.cast::<pyo3::types::PyBool>() {
        b.is_true().into()
    } else if let Ok(i) = value.extract::<i64>() {
        i.into()
    } else if let Ok(f) = value.extract::<f64>() {
        serde_json::Number::from_f64(f).map_or(serde_json::Value::Null, serde_json::Value::Number)
    } else if let Ok(t) = value.extract::<String>() {
        t.into()
    } else {
        return Err(err("wrath.save keeps numbers, text and True/False".into()));
    };
    super::save(key, json).map_err(err)
}

#[pyfunction]
#[pyo3(signature = (key, default = None))]
fn load<'py>(py: Python<'py>, key: &str, default: Option<Bound<'py, PyAny>>) -> PyResult<Bound<'py, PyAny>> {
    let none = || py.None().into_bound(py);
    Ok(match super::load(key) {
        Some(serde_json::Value::Bool(b)) => pyo3::types::PyBool::new(py, b).to_owned().into_any(),
        Some(serde_json::Value::Number(n)) => match n.as_i64() {
            Some(i) => i.into_pyobject(py)?.into_any(),
            None => n.as_f64().unwrap_or(0.0).into_pyobject(py)?.into_any(),
        },
        Some(serde_json::Value::String(t)) => t.into_pyobject(py)?.into_any(),
        _ => default.unwrap_or_else(none),
    })
}

fn make_module(py: Python<'_>) -> PyResult<Bound<'_, PyModule>> {
    let m = PyModule::new(py, "wrath")?;
    m.add_class::<Obj>()?;
    m.add_function(wrap_pyfunction!(log, &m)?)?;
    m.add_function(wrap_pyfunction!(hex, &m)?)?;
    m.add_function(wrap_pyfunction!(rgb, &m)?)?;
    m.add_function(wrap_pyfunction!(find, &m)?)?;
    m.add_function(wrap_pyfunction!(spawn, &m)?)?;
    m.add_function(wrap_pyfunction!(instantiate, &m)?)?;
    m.add_function(wrap_pyfunction!(destroy, &m)?)?;
    m.add_function(wrap_pyfunction!(overlaps, &m)?)?;
    m.add_function(wrap_pyfunction!(key_held, &m)?)?;
    m.add_function(wrap_pyfunction!(key_pressed, &m)?)?;
    m.add_function(wrap_pyfunction!(mouse_held, &m)?)?;
    m.add_function(wrap_pyfunction!(mouse_pressed, &m)?)?;
    m.add_function(wrap_pyfunction!(mouse_position, &m)?)?;
    m.add_function(wrap_pyfunction!(mouse_world, &m)?)?;
    m.add_function(wrap_pyfunction!(time, &m)?)?;
    m.add_function(wrap_pyfunction!(play_sound, &m)?)?;
    m.add_function(wrap_pyfunction!(save, &m)?)?;
    m.add_function(wrap_pyfunction!(load, &m)?)?;
    Ok(m)
}

/// A Python error with its traceback, as text.
fn describe(py: Python<'_>, e: PyErr) -> String {
    let formatted = py.import("traceback")
        .and_then(|tb| tb.call_method1("format_exception", (e.value(py),)))
        .and_then(|lines| lines.extract::<Vec<String>>());
    match formatted {
        Ok(lines) => lines.concat().trim_end().to_string(),
        Err(_) => e.to_string(),
    }
}

pub struct PyScripts {
    /// Each object's script globals.
    instances: Vec<Py<PyDict>>,
}

impl PyScripts {
    pub fn new() -> Result<Self, String> {
        Python::attach(|py| {
            let setup = || -> PyResult<()> {
                let module = make_module(py)?;
                py.import("sys")?.getattr("modules")?.set_item("wrath", module)?;
                let sys = py.import("sys")?;
                sys.setattr("stdout", Py::new(py, ConsoleWriter { level: Level::Info, line: String::new() })?)?;
                sys.setattr("stderr", Py::new(py, ConsoleWriter { level: Level::Error, line: String::new() })?)?;
                Ok(())
            };
            setup().map_err(|e| describe(py, e))
        })?;
        Ok(Self { instances: Vec::new() })
    }

    pub fn load(&mut self, path: &Path, _entity: EntityId) -> Result<usize, String> {
        let source = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Python::attach(|py| {
            let run = || -> PyResult<Py<PyDict>> {
                let globals = PyDict::new(py);
                globals.set_item("__builtins__", py.import("builtins")?)?;
                globals.set_item("__name__", &name)?;
                globals.set_item("__file__", path.to_string_lossy().as_ref())?;
                //compile with the file name so tracebacks point at the right file and line
                let code = CString::new(source.as_str()).map_err(|e| err(e.to_string()))?;
                let file = CString::new(path.to_string_lossy().as_ref()).map_err(|e| err(e.to_string()))?;
                let compiled = py.import("builtins")?.getattr("compile")?.call1((code.to_str().unwrap_or(""), file.to_str().unwrap_or(""), "exec"))?;
                py.import("builtins")?.getattr("exec")?.call1((compiled, &globals))?;
                Ok(globals.unbind())
            };
            run().map_err(|e| describe(py, e))
        })
        .map(|globals| {
            self.instances.push(globals);
            self.instances.len() - 1
        })
    }

    pub fn call(&mut self, handle: usize, entity: EntityId, dt: Option<f32>) -> Result<(), String> {
        Python::attach(|py| {
            let globals = self.instances[handle].bind(py);
            let name = if dt.is_some() { "update" } else { "start" };
            let func = match globals.get_item(name) {
                Ok(Some(f)) => f,
                _ => return Ok(()),
            };
            let obj = Obj { id: entity };
            let result = match dt {
                Some(dt) => func.call1((obj, dt)),
                None => func.call1((obj,)),
            };
            result.map(drop).map_err(|e| describe(py, e))
        })
    }
}
