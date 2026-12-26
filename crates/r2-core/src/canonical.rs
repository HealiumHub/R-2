use crate::error::DomainError;
use crate::id::Sha256Hash;
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// Canonicalizes a serializable value to deterministic sorted-key UTF-8 JSON bytes
/// (RFC 8785 JCS-aligned) and computes its SHA-256 digest (DEC-003, INV-12, §18.5).
pub fn canonical_json_bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, DomainError> {
    let val = serde_json::to_value(value).map_err(|e| {
        DomainError::Serialization(format!("canonical json conversion failed: {e}"))
    })?;
    let sorted = sort_value(val)?;
    serde_json::to_vec(&sorted)
        .map_err(|e| DomainError::Serialization(format!("canonical json encoding failed: {e}")))
}

pub fn canonical_sha256<T: Serialize>(value: &T) -> Result<Sha256Hash, DomainError> {
    let bytes = canonical_json_bytes(value)?;
    Ok(sha256_bytes(&bytes))
}

pub fn sha256_bytes(bytes: &[u8]) -> Sha256Hash {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    Sha256Hash(hex::encode(digest))
}

fn sort_value(val: Value) -> Result<Value, DomainError> {
    match val {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut out = Map::with_capacity(entries.len());
            for (k, v) in entries {
                out.insert(k, sort_value(v)?);
            }
            Ok(Value::Object(out))
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(sort_value(item)?);
            }
            Ok(Value::Array(out))
        }
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    return Err(DomainError::Validation(
                        "non-finite floating point value forbidden in canonical hash".into(),
                    ));
                }
            }
            Ok(Value::Number(n))
        }
        other => Ok(other),
    }
}
