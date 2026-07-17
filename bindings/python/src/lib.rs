//! Python boundary for the pure fare-solver engine.
//!
//! This crate contains marshaling only; fare semantics remain in the engine.

use money::{CurrencyCode, Money, MoneyError};
use pyo3::class::basic::CompareOp;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyInt, PyString};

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
    module.add_function(wrap_pyfunction!(engine_version, module)?)?;
    Ok(())
}
