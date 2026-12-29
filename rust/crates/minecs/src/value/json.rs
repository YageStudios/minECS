use super::{Node, Value};
use crate::Result;
use serde_json::{Map, Value as Json};
use std::collections::HashSet;

impl Value {
    /// Convert a JSON data tree to JS values, widening all numbers to f64.
    pub fn from_json(json: &Json) -> Self {
        match json {
            Json::Null => Self::Null,
            Json::Bool(v) => Self::Bool(*v),
            Json::String(s) => Self::String(s.clone()),
            Json::Number(n) => Self::Number(n.as_f64().unwrap_or(f64::NAN)),
            Json::Array(items) => Self::array(items.iter().map(Self::from_json)),
            Json::Object(props) => Self::object(props.iter().map(|(k, v)| (k, Self::from_json(v)))),
        }
    }

    /// JSON text projection for display. Cycles or bigint are not JSON data
    /// and give null here. Use [Value::try_to_json] to detect that error.
    pub fn to_json(&self) -> Json {
        self.try_to_json().unwrap_or(Json::Null)
    }

    /// JSON.stringify-style projection. For a lossless in-memory representation
    /// keep the [Value], including its object identities, holes and non-finite numbers.
    pub fn try_to_json(&self) -> Result<Json> {
        self.json_inner(&mut HashSet::new())
    }

    fn json_inner(&self, active: &mut HashSet<usize>) -> Result<Json> {
        match self {
            Self::Undefined | Self::Hole | Self::Null => Ok(Json::Null),
            Self::Bool(value) => Ok(Json::Bool(*value)),
            Self::Number(value) => {
                if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
                    Ok(Json::from(*value as i64))
                } else {
                    Ok(Json::from(*value))
                }
            }
            Self::String(value) => Ok(Json::String(value.clone())),
            Self::Wtf16(_) => Err("minECS - unpaired surrogate in JSON string".into()),
            Self::BigInt(_) => Err("Do not know how to serialize a BigInt".into()),
            Self::Object(object) => {
                if !active.insert(object.id()) {
                    return Err("Converting circular structure to JSON".into());
                }
                let result = match &*object.read() {
                    Node::Array(items) => Json::Array(
                        items
                            .iter()
                            .map(|v| v.json_inner(active))
                            .collect::<Result<_>>()?,
                    ),
                    Node::Object(entries) => {
                        let mut map = Map::new();
                        for (key, value) in entries {
                            value.json_property(active, |value, active| {
                                map.insert(key.to_string(), value.json_inner(active)?);
                                Ok(())
                            })?;
                        }
                        Json::Object(map)
                    }
                    Node::Map(_) | Node::Set(_) => Json::Object(Map::new()),
                    Node::Typed(items) => {
                        let mut map = Map::new();
                        for i in 0..items.len() {
                            map.insert(i.to_string(), items.get(i).json_inner(active)?);
                        }
                        Json::Object(map)
                    }
                    Node::Date(ms) => date_string(*ms).map_or(Json::Null, Json::String),
                    Node::Projected { source, to_json } => {
                        to_json(source)?.json_replacement().json_inner(active)?
                    }
                };
                active.remove(&object.id());
                Ok(result)
            }
        }
    }

    /// JSON.stringify decides whether to emit a key after invoking toJSON.
    /// Keep the wrapper on the active path while visiting its replacement.
    pub(crate) fn json_property(
        &self,
        active: &mut HashSet<usize>,
        emit: impl FnOnce(&Self, &mut HashSet<usize>) -> Result<()>,
    ) -> Result<()> {
        if matches!(self, Self::Undefined | Self::Hole) {
            return Ok(());
        }
        if let Self::Object(object) = self {
            if let Node::Projected { source, to_json } = &*object.read() {
                if !active.insert(object.id()) {
                    return Err("Converting circular structure to JSON".into());
                }
                let projected = to_json(source)?.json_replacement();
                if !matches!(projected, Self::Undefined | Self::Hole) {
                    emit(&projected, active)?;
                }
                active.remove(&object.id());
                return Ok(());
            }
        }
        emit(self, active)
    }

    /// At one key JavaScript calls toJSON once. If the replacement is
    /// another class instance, only its enumerable data properties remain.
    pub(crate) fn json_replacement(self) -> Self {
        if let Self::Object(object) = &self {
            match &*object.read() {
                Node::Projected {
                    source: Self::Object(state),
                    ..
                } if matches!(&*state.read(), Node::Object(_)) => {
                    return Self::Object(state.clone());
                }
                Node::Projected { .. } | Node::Date(_) => return Node::Object(Vec::new()).into(),
                _ => {}
            }
        }
        self
    }

    /// `addComponent` calls toJSON on each top-level override value. Nested
    /// values retain their identity until serialization.
    pub(crate) fn projection(&self) -> Result<Option<Self>> {
        let Self::Object(object) = self else {
            return Ok(None);
        };
        match &*object.read() {
            Node::Projected { source, to_json } => to_json(source).map(Some),
            Node::Date(ms) => Ok(Some(date_string(*ms).map_or(Self::Null, Self::String))),
            _ => Ok(None),
        }
    }
}

// Decompose UTC days into 400-year Gregorian eras beginning in March, so
// leap day is always the final day of a year. Day zero is March 1, year 0.
fn date_string(ms: f64) -> Option<String> {
    if !ms.is_finite() || ms.abs() > 8_640_000_000_000_000.0 {
        return None;
    }
    let ms = ms as i64;
    let days = ms.div_euclid(86_400_000) + 719_468;
    let clock = ms.rem_euclid(86_400_000);
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year_in_era = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day_in_year = day - (365 * year_in_era + year_in_era / 4 - year_in_era / 100);
    let march_month = (5 * day_in_year + 2) / 153;
    let date = day_in_year - (153 * march_month + 2) / 5 + 1;
    let month = if march_month < 10 {
        march_month + 3
    } else {
        march_month - 9
    };
    let year = era * 400 + year_in_era + i64::from(month <= 2);
    let year = if (0..10_000).contains(&year) {
        format!("{year:04}")
    } else {
        format!("{year:+07}")
    };
    Some(format!(
        "{year}-{month:02}-{date:02}T{:02}:{:02}:{:02}.{:03}Z",
        clock / 3_600_000,
        clock / 60_000 % 60,
        clock / 1000 % 60,
        clock % 1000
    ))
}
