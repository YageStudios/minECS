use super::Value;
use std::ops::Deref;

/// An object key in enumeration order. Short names fit into the same
/// footprint as a String on 64-bit platforms, without a separate allocation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PropertyName(Name);

// Leave space for the enum discriminant and byte count on both WASM32 and native.
const CAPACITY: usize = size_of::<String>() - 2;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Name {
    Inline { len: u8, bytes: [u8; CAPACITY] },
    Long(Box<str>),
}

impl PropertyName {
    /// Get the original name as a UTF-8 string.
    pub fn as_str(&self) -> &str {
        match &self.0 {
            Name::Inline { len, bytes } => std::str::from_utf8(&bytes[..*len as usize])
                .expect("inline property names are copied from whole strings"),
            Name::Long(s) => s,
        }
    }

    pub(super) fn index(&self) -> Option<usize> {
        if self.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            index_key(self)
        } else {
            None
        }
    }

    /// Compare names without having to revalidate inline UTF-8.
    pub fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            Name::Inline { len, bytes } => &bytes[..*len as usize],
            Name::Long(s) => s.as_bytes(),
        }
    }
}

impl From<&str> for PropertyName {
    #[inline]
    fn from(text: &str) -> Self {
        if text.len() > CAPACITY {
            return Self(Name::Long(text.into()));
        }
        let mut bytes = [0; CAPACITY];
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        Self(Name::Inline {
            len: text.len() as u8,
            bytes,
        })
    }
}

impl From<String> for PropertyName {
    #[inline]
    fn from(text: String) -> Self {
        if text.len() > CAPACITY {
            Self(Name::Long(text.into_boxed_str()))
        } else {
            Self::from(text.as_str())
        }
    }
}

impl From<&String> for PropertyName {
    #[inline]
    fn from(text: &String) -> Self {
        Self::from(text.as_str())
    }
}

impl PartialEq<str> for PropertyName {
    fn eq(&self, rhs: &str) -> bool {
        self.as_bytes() == rhs.as_bytes()
    }
}

impl Deref for PropertyName {
    type Target = str;
    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl std::fmt::Display for PropertyName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self)
    }
}

/// Canonical array-index keys precede string keys in Object.keys, in ascending order.
pub(crate) fn index_key(key: &str) -> Option<usize> {
    if key.is_empty()
        || !key.as_bytes()[0].is_ascii_digit()
        || (key.starts_with('0') && key.len() > 1)
    {
        return None;
    }
    let i = key.parse::<u32>().ok()?;
    (i != u32::MAX).then_some(i as usize)
}

pub(super) fn ordered_properties(
    mut fields: Vec<(PropertyName, Value)>,
) -> Vec<(PropertyName, Value)> {
    // Stable sorting keeps ordinary names in declaration order. Removing
    // adjacent repeated indices before scanning names keeps an entity
    // snapshot linear after sorting even with thousands of numeric keys.
    let start = if fields.iter().any(|(key, _)| key.index().is_some()) {
        fields.sort_by_key(|(key, _)| key.index().unwrap_or(usize::MAX));
        fields.dedup_by(|later, first| {
            if later.0 != first.0 {
                return false;
            }
            std::mem::swap(&mut first.1, &mut later.1);
            true
        });
        fields.partition_point(|(key, _)| key.index().is_some())
    } else {
        0
    };
    // Duplicate keys keep their first position and their last value.
    for i in start..fields.len() {
        if fields[start..i].iter().any(|(key, _)| key == &fields[i].0) {
            for (key, value) in fields.split_off(i) {
                set_property(&mut fields, key, value);
            }
            break;
        }
    }
    fields
}

pub(super) fn set_property(
    fields: &mut Vec<(PropertyName, Value)>,
    key: PropertyName,
    value: Value,
) {
    if let Some((_, v)) = fields.iter_mut().find(|(k, _)| *k == key) {
        *v = value;
    } else if let Some(i) = key.index() {
        let position = fields.partition_point(|(k, _)| k.index().is_some_and(|x| x < i));
        fields.insert(position, (key, value));
    } else {
        fields.push((key, value));
    }
}
