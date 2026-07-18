//! Python boundary for the pure fare-solver engine.
//!
//! This crate contains marshaling only; fare semantics remain in the engine.

use money::{CurrencyCode, Money, MoneyError};
use policy_core::{compile_json, compile_yaml, CompileError, CompiledPolicy, IssueKind};
use pyo3::class::basic::CompareOp;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyInt, PyList, PyString, PyType};
use serde_json::Value;

const INVALID_ARGUMENT: i32 = 1;
const ARITHMETIC_OVERFLOW: i32 = 14;

/// Immutable Python wrapper around the exact Rust money primitive.
#[pyclass(name = "Money", module = "fare_solver", frozen, from_py_object)]
#[derive(Clone)]
struct PyMoney {
    inner: Money,
}

#[pymethods]
impl PyMoney {
    #[new]
    fn new(amount_minor: &Bound<'_, PyAny>, currency: &Bound<'_, PyAny>) -> PyResult<Self> {
        let py = amount_minor.py();
        if amount_minor.is_instance_of::<PyBool>() || !amount_minor.is_instance_of::<PyInt>() {
            return Err(boundary_error(
                py,
                "amount_minor must be an integer, never bool or float",
                INVALID_ARGUMENT,
            ));
        }
        let amount_minor = amount_minor.extract::<i64>().map_err(|_| {
            boundary_error(
                py,
                "amount_minor must fit in signed 64-bit minor units",
                INVALID_ARGUMENT,
            )
        })?;
        if !currency.is_instance_of::<PyString>() {
            return Err(boundary_error(
                py,
                "currency must be a three-letter uppercase string",
                INVALID_ARGUMENT,
            ));
        }
        let currency = currency.extract::<String>().map_err(|_| {
            boundary_error(
                py,
                "currency must be a three-letter uppercase string",
                INVALID_ARGUMENT,
            )
        })?;
        let currency = CurrencyCode::new(currency).map_err(|error| money_error(py, &error))?;
        Ok(Self {
            inner: Money::new(amount_minor, currency),
        })
    }

    /// Signed integer value in the currency's declared minor unit.
    #[getter]
    fn amount_minor(&self) -> i64 {
        self.inner.amount_minor()
    }

    /// Validated three-letter uppercase currency code.
    #[getter]
    fn currency(&self) -> &str {
        self.inner.currency().as_str()
    }

    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let value = PyDict::new(py);
        value.set_item("amount_minor", self.amount_minor())?;
        value.set_item("currency", self.currency())?;
        Ok(value)
    }

    /// Render the amount using an explicit minor-unit exponent and integer arithmetic only.
    #[pyo3(signature = (minor_digits=2))]
    fn format(&self, minor_digits: u8, py: Python<'_>) -> PyResult<String> {
        if minor_digits > 9 {
            return Err(boundary_error(
                py,
                "minor_digits must be in the range 0..=9",
                INVALID_ARGUMENT,
            ));
        }
        let amount = i128::from(self.amount_minor());
        let negative = amount < 0;
        let magnitude = amount.abs();
        let divisor = 10_i128.pow(u32::from(minor_digits));
        let major = magnitude / divisor;
        let minor = magnitude % divisor;
        let sign = if negative { "-" } else { "" };
        if minor_digits == 0 {
            Ok(format!("{sign}{major} {}", self.currency()))
        } else {
            Ok(format!(
                "{sign}{major}.{minor:0width$} {}",
                self.currency(),
                width = usize::from(minor_digits)
            ))
        }
    }

    fn __repr__(&self) -> String {
        format!(
            "Money(amount_minor={}, currency='{}')",
            self.amount_minor(),
            self.currency()
        )
    }

    fn __add__(&self, other: &Self, py: Python<'_>) -> PyResult<Self> {
        self.inner
            .checked_add(&other.inner)
            .map(|inner| Self { inner })
            .map_err(|error| money_error(py, &error))
    }

    fn __sub__(&self, other: &Self, py: Python<'_>) -> PyResult<Self> {
        self.inner
            .checked_sub(&other.inner)
            .map(|inner| Self { inner })
            .map_err(|error| money_error(py, &error))
    }

    fn __richcmp__(&self, other: &Self, operation: CompareOp, py: Python<'_>) -> PyResult<bool> {
        match operation {
            CompareOp::Eq => Ok(self.inner == other.inner),
            CompareOp::Ne => Ok(self.inner != other.inner),
            CompareOp::Lt | CompareOp::Le | CompareOp::Gt | CompareOp::Ge => self
                .inner
                .checked_cmp(&other.inner)
                .map(|ordering| operation.matches(ordering))
                .map_err(|error| money_error(py, &error)),
        }
    }

    fn __reduce__<'py>(slf: &Bound<'py, Self>) -> PyResult<(Bound<'py, PyAny>, (i64, String))> {
        let class = slf.getattr("__class__")?;
        let borrowed = slf.borrow();
        Ok((
            class,
            (borrowed.amount_minor(), borrowed.currency().to_owned()),
        ))
    }
}

/// Immutable Python wrapper around one compiler-produced policy artifact.
#[pyclass(name = "Policy", module = "fare_solver", frozen, from_py_object)]
#[derive(Clone)]
struct PyPolicy {
    compiled: CompiledPolicy,
    currency: String,
    timezone: String,
    tzdb_version: String,
    certificate_json: String,
}

impl PyPolicy {
    fn from_compiled(compiled: CompiledPolicy) -> PyResult<Self> {
        let body = compiled.ir().strip_prefix(b"FSIR\0\x01").ok_or_else(|| {
            PyErr::new::<pyo3::exceptions::PyValueError, _>("compiled IR prefix is invalid")
        })?;
        let ir: Value = serde_json::from_slice(body)
            .map_err(|error| PyErr::new::<pyo3::exceptions::PyValueError, _>(error.to_string()))?;
        let required = |name: &str| -> PyResult<String> {
            ir.get(name)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    PyErr::new::<pyo3::exceptions::PyValueError, _>(format!(
                        "compiled IR is missing {name}"
                    ))
                })
        };
        let certificate_json =
            serde_json::to_string(ir.get("resource_certificate").ok_or_else(|| {
                PyErr::new::<pyo3::exceptions::PyValueError, _>(
                    "compiled IR is missing resource_certificate",
                )
            })?)
            .map_err(|error| PyErr::new::<pyo3::exceptions::PyValueError, _>(error.to_string()))?;
        Ok(Self {
            compiled,
            currency: required("currency")?,
            timezone: required("timezone")?,
            tzdb_version: required("tzdb_version")?,
            certificate_json,
        })
    }
}

#[pymethods]
impl PyPolicy {
    #[classmethod]
    fn from_json(_class: &Bound<'_, PyType>, source: &Bound<'_, PyAny>) -> PyResult<Self> {
        if !source.is_instance_of::<PyString>() {
            return Err(boundary_error(
                source.py(),
                "policy JSON must be a string",
                INVALID_ARGUMENT,
            ));
        }
        let text = source.extract::<String>()?;
        compile_json(text.as_bytes())
            .map_err(|error| policy_error(source.py(), &error))
            .and_then(Self::from_compiled)
    }

    #[classmethod]
    fn from_yaml(_class: &Bound<'_, PyType>, source: &Bound<'_, PyAny>) -> PyResult<Self> {
        if !source.is_instance_of::<PyString>() {
            return Err(boundary_error(
                source.py(),
                "policy YAML must be a string",
                INVALID_ARGUMENT,
            ));
        }
        let text = source.extract::<String>()?;
        compile_yaml(text.as_bytes())
            .map_err(|error| policy_error(source.py(), &error))
            .and_then(Self::from_compiled)
    }

    #[classmethod]
    #[allow(clippy::needless_pass_by_value)]
    fn from_json_path(_class: &Bound<'_, PyType>, path: std::path::PathBuf) -> PyResult<Self> {
        let source = std::fs::read(&path).map_err(|error| {
            PyErr::new::<pyo3::exceptions::PyOSError, _>(format!("{}: {error}", path.display()))
        })?;
        compile_json(&source)
            .map_err(|error| Python::attach(|py| policy_error(py, &error)))
            .and_then(Self::from_compiled)
    }

    #[classmethod]
    #[allow(clippy::needless_pass_by_value)]
    fn from_yaml_path(_class: &Bound<'_, PyType>, path: std::path::PathBuf) -> PyResult<Self> {
        let source = std::fs::read(&path).map_err(|error| {
            PyErr::new::<pyo3::exceptions::PyOSError, _>(format!("{}: {error}", path.display()))
        })?;
        compile_yaml(&source)
            .map_err(|error| Python::attach(|py| policy_error(py, &error)))
            .and_then(Self::from_compiled)
    }

    #[classmethod]
    fn from_ir(_class: &Bound<'_, PyType>, ir: &Bound<'_, PyAny>) -> PyResult<Self> {
        let bytes = ir.extract::<Vec<u8>>().map_err(|_| {
            boundary_error(ir.py(), "compiled IR must be bytes-like", INVALID_ARGUMENT)
        })?;
        CompiledPolicy::from_ir(&bytes)
            .map_err(|error| policy_error(ir.py(), &error))
            .and_then(Self::from_compiled)
    }

    #[classmethod]
    #[allow(clippy::needless_pass_by_value)]
    fn from_ir_path(_class: &Bound<'_, PyType>, path: std::path::PathBuf) -> PyResult<Self> {
        let bytes = std::fs::read(&path).map_err(|error| {
            PyErr::new::<pyo3::exceptions::PyOSError, _>(format!("{}: {error}", path.display()))
        })?;
        CompiledPolicy::from_ir(&bytes)
            .map_err(|error| Python::attach(|py| policy_error(py, &error)))
            .and_then(Self::from_compiled)
    }

    #[classmethod]
    fn from_dict(_class: &Bound<'_, PyType>, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        if !value.is_instance_of::<PyDict>() {
            return Err(boundary_error(
                value.py(),
                "policy value must be a dict",
                INVALID_ARGUMENT,
            ));
        }
        let text = PyModule::import(value.py(), "json")?
            .call_method1("dumps", (value,))?
            .extract::<String>()?;
        compile_json(text.as_bytes())
            .map_err(|error| policy_error(value.py(), &error))
            .and_then(Self::from_compiled)
    }

    #[getter]
    fn digest(&self) -> &str {
        self.compiled.authored_policy_digest()
    }

    #[getter]
    fn ir_digest(&self) -> &str {
        self.compiled.compiled_ir_digest()
    }

    #[getter]
    fn currency(&self) -> &str {
        &self.currency
    }

    #[getter]
    fn timezone(&self) -> &str {
        &self.timezone
    }

    #[getter]
    fn tzdb_version(&self) -> &str {
        &self.tzdb_version
    }

    #[getter]
    fn certificate<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        PyModule::import(py, "json")?.call_method1("loads", (&self.certificate_json,))
    }

    #[getter]
    fn ir<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, self.compiled.ir())
    }

    #[allow(clippy::needless_pass_by_value)]
    fn save_ir(&self, path: std::path::PathBuf) -> PyResult<()> {
        std::fs::write(&path, self.compiled.ir()).map_err(|error| {
            PyErr::new::<pyo3::exceptions::PyOSError, _>(format!("{}: {error}", path.display()))
        })
    }

    fn __repr__(&self) -> String {
        format!(
            "Policy(digest='{}', currency='{}', timezone='{}')",
            self.digest(),
            self.currency(),
            self.timezone()
        )
    }

    fn __richcmp__(&self, other: &Self, operation: CompareOp) -> bool {
        match operation {
            CompareOp::Eq => self.compiled == other.compiled,
            CompareOp::Ne => self.compiled != other.compiled,
            CompareOp::Lt | CompareOp::Le | CompareOp::Gt | CompareOp::Ge => false,
        }
    }
}

/// Immutable wrapper around canonical Decision bytes returned by the Rust engine.
#[pyclass(
    name = "_Decision",
    module = "fare_solver._fare_solver",
    frozen,
    from_py_object
)]
#[derive(Clone)]
struct PyDecision {
    canonical_json: Vec<u8>,
    total: Money,
}

impl PyDecision {
    fn from_bytes(bytes: Vec<u8>) -> PyResult<Self> {
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|error| PyErr::new::<pyo3::exceptions::PyValueError, _>(error.to_string()))?;
        let amount = value
            .pointer("/settlement_instruction/amount/minor_units")
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                PyErr::new::<pyo3::exceptions::PyValueError, _>(
                    "Decision settlement amount is missing",
                )
            })?;
        let currency = value
            .pointer("/settlement_instruction/amount/currency")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                PyErr::new::<pyo3::exceptions::PyValueError, _>(
                    "Decision settlement currency is missing",
                )
            })?;
        let currency = CurrencyCode::new(currency)
            .map_err(|error| PyErr::new::<pyo3::exceptions::PyValueError, _>(error.to_string()))?;
        Ok(Self {
            canonical_json: bytes,
            total: Money::new(amount, currency),
        })
    }
}

#[pymethods]
impl PyDecision {
    #[classmethod]
    fn from_json(_class: &Bound<'_, PyType>, source: &str) -> PyResult<Self> {
        Self::from_bytes(source.as_bytes().to_vec())
    }

    #[getter]
    fn total(&self) -> PyMoney {
        PyMoney {
            inner: self.total.clone(),
        }
    }

    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let text = std::str::from_utf8(&self.canonical_json)
            .map_err(|error| PyErr::new::<pyo3::exceptions::PyValueError, _>(error.to_string()))?;
        PyModule::import(py, "json")?.call_method1("loads", (text,))
    }

    fn canonical_json(&self) -> PyResult<&str> {
        std::str::from_utf8(&self.canonical_json)
            .map_err(|error| PyErr::new::<pyo3::exceptions::PyValueError, _>(error.to_string()))
    }

    fn __repr__(&self) -> String {
        format!("Decision(total={})", self.total.amount_minor())
    }
}

fn policy_error(py: Python<'_>, error: &CompileError) -> PyErr {
    let result = (|| -> PyResult<Bound<'_, PyAny>> {
        let module = PyModule::import(py, "fare_solver")?;
        let issue_class = module.getattr("Issue")?;
        let issues = PyList::empty(py);
        let unsupported = error
            .issues()
            .iter()
            .any(|issue| issue.kind() == IssueKind::UnsupportedFeature);
        for issue in error.issues() {
            issues.append(issue_class.call1((
                issue.code(),
                issue.message(),
                issue.json_pointer(),
                issue.taxonomy_id(),
            ))?)?;
        }
        module
            .getattr(if unsupported {
                "UnsupportedFeatureError"
            } else {
                "PolicyError"
            })?
            .call1((error.to_string(), issues))
    })();
    result.map_or_else(|failure| failure, PyErr::from_value)
}

fn timestamp_text(value: &Bound<'_, PyAny>) -> PyResult<String> {
    if value.is_instance_of::<PyString>() {
        return value.extract::<String>();
    }
    let offset = value.call_method0("utcoffset").map_err(|_| {
        boundary_error(
            value.py(),
            "timestamp must be an RFC 3339 string or aware datetime",
            INVALID_ARGUMENT,
        )
    })?;
    if offset.is_none() {
        return Err(event_error(
            value.py(),
            "naive datetime is forbidden; an explicit UTC offset is required",
        ));
    }
    value.call_method0("isoformat")?.extract::<String>()
}

/// Solve one event history through the exact Rust engine.
#[pyfunction(name = "_solve")]
#[pyo3(signature = (policy, events, *, at))]
fn solve(
    policy: &PyPolicy,
    events: &Bound<'_, PyAny>,
    at: &Bound<'_, PyAny>,
) -> PyResult<PyDecision> {
    let py = events.py();
    let events_json = events_json(events)?;
    let evaluation_time = timestamp_text(at)?;
    fare_solver_engine::solve_json(&policy.compiled, &events_json, &evaluation_time)
        .map_err(|error| event_error(py, &error.to_string()))
        .and_then(PyDecision::from_bytes)
}

fn events_json(events: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    let py = events.py();
    let values = PyList::empty(py);
    for event in events.try_iter()? {
        values.append(event?.call_method0("to_dict")?)?;
    }
    PyModule::import(py, "json")?
        .call_method1("dumps", (values,))?
        .extract::<String>()
        .map(String::into_bytes)
}

/// Solve independent histories while the Python GIL is detached.
#[pyfunction(name = "_simulate")]
#[pyo3(signature = (policy, histories, *, at))]
fn simulate(
    py: Python<'_>,
    policy: &PyPolicy,
    histories: &Bound<'_, PyAny>,
    at: &Bound<'_, PyAny>,
) -> PyResult<Vec<PyDecision>> {
    let histories = histories
        .try_iter()?
        .map(|history| events_json(&history?))
        .collect::<PyResult<Vec<_>>>()?;
    let evaluation_time = timestamp_text(at)?;
    let compiled = policy.compiled.clone();
    let solved = py.detach(move || {
        histories
            .into_iter()
            .map(|events| fare_solver_engine::solve_json(&compiled, &events, &evaluation_time))
            .collect::<Result<Vec<_>, _>>()
    });
    solved
        .map_err(|error| event_error(py, &error.to_string()))?
        .into_iter()
        .map(PyDecision::from_bytes)
        .collect()
}

/// Execute one on-disk conformance contract through the exact Rust engine.
#[pyfunction(name = "_solve_contract")]
fn solve_contract(
    policy_json: &[u8],
    compiled_ir: &[u8],
    events_json: &[u8],
    evaluation_time: &str,
) -> PyResult<PyDecision> {
    fare_solver_engine::solve_authored_json(
        policy_json,
        compiled_ir,
        events_json,
        evaluation_time,
    )
    .map_err(|error| Python::attach(|py| event_error(py, &error.to_string())))
    .and_then(PyDecision::from_bytes)
}

fn event_error(py: Python<'_>, message: &str) -> PyErr {
    PyModule::import(py, "fare_solver")
        .and_then(|module| module.getattr("EventError"))
        .and_then(|class| class.call1((message,)))
        .map_or_else(|error| error, PyErr::from_value)
}

fn money_error(py: Python<'_>, error: &MoneyError) -> PyErr {
    let code = match error {
        MoneyError::Overflow { .. } => ARITHMETIC_OVERFLOW,
        MoneyError::InvalidCurrency { .. }
        | MoneyError::CurrencyMismatch { .. }
        | MoneyError::ZeroRoundingIncrement => INVALID_ARGUMENT,
    };
    boundary_error(py, &error.to_string(), code)
}

fn boundary_error(py: Python<'_>, message: &str, code: i32) -> PyErr {
    let instance = PyModule::import(py, "fare_solver")
        .and_then(|module| module.getattr("Error"))
        .and_then(|class| class.call1((message, code)));
    match instance {
        Ok(instance) => PyErr::from_value(instance),
        Err(error) => error,
    }
}

/// Return the engine version linked into this extension.
#[pyfunction]
#[must_use]
fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}

#[pymodule]
fn _fare_solver(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyMoney>()?;
    module.add_class::<PyPolicy>()?;
    module.add_class::<PyDecision>()?;
    module.add_function(wrap_pyfunction!(engine_version, module)?)?;
    module.add_function(wrap_pyfunction!(solve, module)?)?;
    module.add_function(wrap_pyfunction!(simulate, module)?)?;
    module.add_function(wrap_pyfunction!(solve_contract, module)?)?;
    Ok(())
}
