// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The reader of `assets/`: unit vectors of the deployed implementation's libraries, one file per
//! function (`{"function", "vectors": [{"in", "out" | "revert"}]}`), each vector's inputs and
//! outputs by Solidity name, an integer as a decimal string, a struct as an object of its fields.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// A JSON value of a vector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            Self::Null | Self::Bool(_) | Self::Number(_) | Self::Array(_) | Self::Object(_) => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Null | Self::Number(_) | Self::String(_) | Self::Array(_) | Self::Object(_) => {
                None
            }
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, Value>> {
        match self {
            Self::Object(o) => Some(o),
            Self::Null | Self::Bool(_) | Self::Number(_) | Self::String(_) | Self::Array(_) => None,
        }
    }

    fn from_json(v: &serde_json::Value) -> Self {
        match v {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(b) => Self::Bool(*b),
            serde_json::Value::Number(n) => Self::Number(n.to_string()),
            serde_json::Value::String(s) => Self::String(s.clone()),
            serde_json::Value::Array(a) => Self::Array(a.iter().map(Self::from_json).collect()),
            serde_json::Value::Object(o) => Self::Object(
                o.iter()
                    .map(|(k, x)| (k.clone(), Self::from_json(x)))
                    .collect(),
            ),
        }
    }
}

/// A revert the deployed code answered: the error's name, its selector and its full revert data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertData {
    pub name: String,
    pub selector: String,
    pub data: String,
}

/// One call of the function: its inputs, and its outputs or its revert.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitVector {
    pub input: BTreeMap<String, Value>,
    pub out: Option<BTreeMap<String, Value>>,
    pub revert: Option<RevertData>,
    pub note: Option<String>,
}

/// The vectors of one function.
#[derive(Clone, Debug)]
pub struct UnitFile {
    pub vectors: Vec<UnitVector>,
}

/// The directory `assets/` under this module.
pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/evm/protocol/unipool_v3/pair/tests/assets")
}

fn object(
    v: Option<&serde_json::Value>,
    what: &str,
) -> Result<Option<BTreeMap<String, Value>>, String> {
    match v.map(Value::from_json) {
        None => Ok(None),
        Some(Value::Object(o)) => Ok(Some(o)),
        Some(other) => Err(format!("{what}: not an object: {other:?}")),
    }
}

fn text(v: &serde_json::Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{key}: not a string"))
}

/// Reads one unit file: every vector has its inputs and exactly one of its outputs or its revert.
pub fn load_unit(path: impl AsRef<Path>) -> Result<UnitFile, String> {
    let path = path.as_ref();
    let raw = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let doc: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
    text(&doc, "function")?;
    let mut vectors = Vec::new();
    for v in doc["vectors"]
        .as_array()
        .ok_or("vectors: not an array")?
    {
        let input = object(v.get("in"), "in")?.ok_or("a vector without inputs")?;
        let out = object(v.get("out"), "out")?;
        let revert = match v.get("revert") {
            None => None,
            Some(r) => Some(RevertData {
                name: text(r, "name")?,
                selector: text(r, "selector")?,
                data: text(r, "data")?,
            }),
        };
        if out.is_some() == revert.is_some() {
            return Err(format!("{}: a vector needs exactly one of out and revert", path.display()));
        }
        vectors.push(UnitVector { input, out, revert, note: None });
    }
    Ok(UnitFile { vectors })
}
