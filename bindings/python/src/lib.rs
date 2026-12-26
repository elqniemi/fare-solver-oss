//! Python boundary for the pure fare-solver engine.
//!
//! This crate contains marshaling only; fare semantics remain in the engine.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fare_solver_engine::{EngineError, PreparedPolicy};
use money::{CurrencyCode, Money, MoneyError};
use policy_core::{compile_json, compile_yaml, CompileError, CompiledPolicy, IssueKind};
use pyo3::class::basic::CompareOp;
use pyo3::exceptions::{PyOSError, PyValueError};
use pyo3::prelude::*;
use pyo3::pybacked::PyBackedStr;
use pyo3::types::{PyBool, PyBytes, PyDict, PyInt, PyList, PyString, PyType};
use serde::Deserialize;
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

type PolicyLoader = fn(&[u8]) -> Result<CompiledPolicy, CompileError>;
type DecisionParts = (Vec<u8>, i64, String);

#[derive(Deserialize)]
struct PolicyMetadata {
    currency: String,
    timezone: String,
    tzdb_version: String,
    resource_certificate: Value,
}

/// Immutable Python wrapper around one compiler-produced policy artifact.
#[pyclass(name = "Policy", module = "fare_solver", frozen)]
struct PyPolicy {
    compiled: CompiledPolicy,
    prepared: OnceLock<Result<PreparedPolicy, EngineError>>,
    currency: String,
    timezone: String,
    tzdb_version: String,
    certificate_json: String,
}

impl PyPolicy {
    fn load(py: Python<'_>, source: &[u8], loader: PolicyLoader) -> PyResult<Self> {
        let compiled = py
            .detach(|| loader(source))
            .map_err(|error| policy_error(py, &error))?;
        let body = compiled
            .ir()
            .strip_prefix(b"FSIR\0\x01")
            .ok_or_else(|| PyValueError::new_err("compiled IR prefix is invalid"))?;
        let metadata: PolicyMetadata = serde_json::from_slice(body)
            .map_err(|error| PyValueError::new_err(error.to_string()))?;
        let certificate_json = serde_json::to_string(&metadata.resource_certificate)
            .map_err(|error| PyValueError::new_err(error.to_string()))?;
        Ok(Self {
            compiled,
            prepared: OnceLock::new(),
            currency: metadata.currency,
            timezone: metadata.timezone,
            tzdb_version: metadata.tzdb_version,
            certificate_json,
        })
    }

    fn from_text(source: &Bound<'_, PyAny>, format: &str, loader: PolicyLoader) -> PyResult<Self> {
        if !source.is_instance_of::<PyString>() {
            return Err(boundary_error(
                source.py(),
                &format!("policy {format} must be a string"),
                INVALID_ARGUMENT,
            ));
        }
        Self::load(source.py(), source.extract::<&str>()?.as_bytes(), loader)
    }

    fn from_path(py: Python<'_>, path: &Path, loader: PolicyLoader) -> PyResult<Self> {
        let bytes = py
            .detach(|| std::fs::read(path))
            .map_err(|error| PyOSError::new_err(format!("{}: {error}", path.display())))?;
        Self::load(py, &bytes, loader)
    }

    fn prepared(&self) -> Result<&PreparedPolicy, EngineError> {
        self.prepared
            .get_or_init(|| PreparedPolicy::new(&self.compiled))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn solve(&self, events: &str, at: &str) -> Result<DecisionParts, EngineError> {
        let decision = self.prepared()?.solve(events.as_bytes(), at)?;
        Ok((
            decision.to_json()?,
            decision.total_minor(),
            decision.currency().to_owned(),
        ))
    }
}

#[pymethods]
impl PyPolicy {
    #[classmethod]
    fn from_json(_class: &Bound<'_, PyType>, source: &Bound<'_, PyAny>) -> PyResult<Self> {
        Self::from_text(source, "JSON", compile_json)
    }

    #[classmethod]
    fn from_yaml(_class: &Bound<'_, PyType>, source: &Bound<'_, PyAny>) -> PyResult<Self> {
        Self::from_text(source, "YAML", compile_yaml)
    }

    #[classmethod]
    #[allow(clippy::needless_pass_by_value)]
    fn from_json_path(class: &Bound<'_, PyType>, path: PathBuf) -> PyResult<Self> {
        Self::from_path(class.py(), &path, compile_json)
    }

    #[classmethod]
    #[allow(clippy::needless_pass_by_value)]
    fn from_yaml_path(class: &Bound<'_, PyType>, path: PathBuf) -> PyResult<Self> {
        Self::from_path(class.py(), &path, compile_yaml)
    }

    #[classmethod]
    fn from_ir(_class: &Bound<'_, PyType>, ir: &Bound<'_, PyAny>) -> PyResult<Self> {
        let bytes = ir.extract::<Vec<u8>>().map_err(|_| {
            boundary_error(ir.py(), "compiled IR must be bytes-like", INVALID_ARGUMENT)
        })?;
        Self::load(ir.py(), &bytes, CompiledPolicy::from_ir)
    }

    #[classmethod]
    #[allow(clippy::needless_pass_by_value)]
    fn from_ir_path(class: &Bound<'_, PyType>, path: PathBuf) -> PyResult<Self> {
        Self::from_path(class.py(), &path, CompiledPolicy::from_ir)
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
        let text = PyModule::import(value.py(), "json")?.call_method1("dumps", (value,))?;
        Self::from_text(&text, "JSON", compile_json)
    }

    /// Prepare a stateless worker before admitting boarding requests.
    fn prepare_requests(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| self.prepared()?.prepare_requests())
            .map_err(|error| request_error(py, &error))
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
    fn save_ir(&self, path: PathBuf) -> PyResult<()> {
        std::fs::write(&path, self.compiled.ir())
            .map_err(|error| PyOSError::new_err(format!("{}: {error}", path.display())))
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

/// Solve one event history through the exact Rust engine.
#[pyfunction(name = "_solve", signature = (policy, events, *, at))]
fn solve(py: Python<'_>, policy: &PyPolicy, events: &str, at: &str) -> PyResult<DecisionParts> {
    py.detach(|| policy.solve(events, at))
        .map_err(|error| event_error(py, &error))
}

/// Validate an edge request and return canonical provisional Decision bytes.
#[pyfunction]
fn solve_request(py: Python<'_>, policy: &PyPolicy, request: &[u8]) -> PyResult<Vec<u8>> {
    py.detach(|| policy.prepared()?.solve_request(request))
        .map_err(|error| request_error(py, &error))
}

fn request_error(py: Python<'_>, error: &EngineError) -> PyErr {
    boundary_error(py, error.code(), error.boundary_code().into())
}

/// Solve independent histories while the Python GIL is detached.
#[pyfunction(name = "_simulate", signature = (policy, histories, *, at))]
fn simulate(
    py: Python<'_>,
    policy: &PyPolicy,
    histories: &Bound<'_, PyList>,
    at: &str,
) -> PyResult<Vec<DecisionParts>> {
    let histories = histories.extract::<Vec<PyBackedStr>>()?;
    py.detach(|| {
        histories
            .iter()
            .map(|events| policy.solve(events, at))
            .collect::<Result<_, _>>()
    })
    .map_err(|error| event_error(py, &error))
}

/// Execute one on-disk conformance contract through the exact Rust engine.
#[pyfunction(name = "_solve_contract")]
fn solve_contract(
    py: Python<'_>,
    policy_json: &[u8],
    compiled_ir: &[u8],
    events_json: &[u8],
    evaluation_time: &str,
) -> PyResult<Vec<u8>> {
    py.detach(|| {
        fare_solver_engine::solve_authored_json(
            policy_json,
            compiled_ir,
            events_json,
            evaluation_time,
        )
    })
    .map_err(|error| event_error(py, &error))
}

fn event_error(py: Python<'_>, error: &EngineError) -> PyErr {
    PyModule::import(py, "fare_solver")
        .and_then(|module| module.getattr("EventError"))
        .and_then(|class| class.call1((error.to_string(),)))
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
    module.add_function(wrap_pyfunction!(engine_version, module)?)?;
    module.add_function(wrap_pyfunction!(solve, module)?)?;
    module.add_function(wrap_pyfunction!(solve_request, module)?)?;
    module.add_function(wrap_pyfunction!(simulate, module)?)?;
    module.add_function(wrap_pyfunction!(solve_contract, module)?)?;
    Ok(())
}
