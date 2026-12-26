//! Strict v1 JSON decoding and canonical serialization.
use std::fmt::{self, Formatter};

use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{map::Entry, Map, Number, Value};

use crate::MAX_SAFE_INTEGER;

/// Parse the strict, integer-only JSON profile used by both policies and edge inputs.
///
/// # Errors
///
/// Rejects invalid JSON, duplicate keys and numbers outside the I-JSON integer range.
pub fn parse_strict(source: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice::<StrictValue>(source).map(|value| value.0)
}

struct StrictValue(Value);

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(StrictValueVisitor)
    }
}

struct StrictValueVisitor;

impl<'de> Visitor<'de> for StrictValueVisitor {
    type Value = StrictValue;

    fn expecting(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("strict integer-only JSON data")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value) {
            Ok(StrictValue(Value::Number(Number::from(value))))
        } else {
            Err(E::custom("integer lies outside the I-JSON safe range"))
        }
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        if value > MAX_SAFE_INTEGER as u64 {
            Err(E::custom("integer lies outside the I-JSON safe range"))
        } else {
            Ok(StrictValue(Value::Number(Number::from(value))))
        }
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Err(E::custom("floating-point numbers are forbidden"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(StrictValue(Value::String(value.to_owned())))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::String(value)))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Null))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Null))
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<StrictValue>()? {
            values.push(value.0);
        }
        Ok(StrictValue(Value::Array(values)))
    }

    fn visit_map<A>(self, mut mapping: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut values = Map::new();
        while let Some(key) = mapping.next_key::<String>()? {
            match values.entry(key) {
                Entry::Vacant(slot) => {
                    slot.insert(mapping.next_value::<StrictValue>()?.0);
                }
                Entry::Occupied(slot) => {
                    let key = slot.key();
                    return Err(de::Error::custom(format!("duplicate object name {key:?}")));
                }
            }
        }
        Ok(StrictValue(Value::Object(values)))
    }
}

// RFC 8785 orders object names by UTF-16, including at nested levels.
pub(super) struct Canonical<'a>(pub(super) &'a Value);

impl Serialize for Canonical<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Object(object) => {
                let entries = object.iter().map(|(key, value)| (key, Canonical(value)));
                if object
                    .keys()
                    .is_sorted_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()).is_le())
                {
                    serializer.collect_map(entries)
                } else {
                    let mut entries: Vec<_> = entries.collect();
                    entries
                        .sort_unstable_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
                    serializer.collect_map(entries)
                }
            }
            Value::Array(values) => serializer.collect_seq(values.iter().map(Canonical)),
            primitive => primitive.serialize(serializer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Canonical;

    #[test]
    fn canonical_keys_use_utf16_order_recursively() -> Result<(), serde_json::Error> {
        let value = serde_json::json!([{"\u{e000}": 1, "🚟": 2, "a": 3}]);
        let expected = "[{\"a\":3,\"🚟\":2,\"\u{e000}\":1}]";
        assert_eq!(
            crate::digest_json(&value)?,
            crate::digest_bytes(expected.as_bytes())
        );
        assert_eq!(serde_json::to_string(&Canonical(&value))?, expected);
        Ok(())
    }
}
