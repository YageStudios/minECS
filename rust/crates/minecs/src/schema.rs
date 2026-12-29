//! Explicit equivalents of the TypeScript component and property decorators.

mod metadata;
mod overrides;
mod validate;

use crate::{NumericType, Value, value::index_key};

/// The property types accepted by @type. Logical type and actual physical
/// storage differ for entity references, enums, int64 and uint64.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldType {
    /// Unconstrained dynamic property without a specific primitive decorator.
    Any,
    /// A literal property contributed by @nullable alone. Its name is unmodified.
    Null,
    /// JavaScript number stored as IEEE 754 binary64.
    Number,
    /// Unsigned byte storage with a boolean accessor.
    Boolean,
    /// Dynamic text, including lone UTF-16 units in values.
    String,
    /// An object with unrestricted nested keys.
    Object,
    /// Dynamic numeric entity reference, distinct from the raw `eid` store type.
    Entity,
    /// An array of entity references with dynamic length.
    EntityArray,
    /// Signed byte with JS truncation and modular conversion.
    Int8,
    /// Unsigned byte with JS truncation and modular conversion.
    Uint8,
    /// Signed two-byte integer, wrapping on numeric assignment.
    Int16,
    /// Unsigned two-byte integer, wrapping on numeric assignment.
    Uint16,
    /// Signed four-byte integer with JS ToInt32 conversion.
    Int32,
    /// Unsigned four-byte integer with JS ToUint32 conversion.
    Uint32,
    /// Dynamic JavaScript number, including fractional values.
    Int64,
    /// Dynamic JavaScript number, even when a value is negative.
    Uint64,
    /// Round to IEEE 754 binary32 at the storage boundary.
    Float32,
    /// Explicit binary64 field, physically identical to Number.
    Float64,
    /// Variable-length array, with item validation on component addition.
    Array(Box<FieldType>),
    /// Array with a fixed width for supported typed elements. Other elements stay dynamic.
    Fixed(Box<FieldType>, usize),
    /// Validate a property bag against a nested schema.
    Nested(Box<Schema>),
    /// Validate each enumerable string property against the specified item type.
    Map(Box<FieldType>),
    /// Numeric enum members in declaration order, with names for editor metadata.
    Enum(Vec<(String, f64)>),
}

impl FieldType {
    /// String arguments to @type. Arrays, maps and schemas are explicit enum variants.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "number" => Some(Self::Number),
            "boolean" => Some(Self::Boolean),
            "string" => Some(Self::String),
            "object" => Some(Self::Object),
            "Entity" => Some(Self::Entity),
            "EntityArray" => Some(Self::EntityArray),
            "int8" => Some(Self::Int8),
            "uint8" => Some(Self::Uint8),
            "int16" => Some(Self::Int16),
            "uint16" => Some(Self::Uint16),
            "int32" => Some(Self::Int32),
            "uint32" => Some(Self::Uint32),
            "int64" => Some(Self::Int64),
            "uint64" => Some(Self::Uint64),
            "float32" => Some(Self::Float32),
            "float64" => Some(Self::Float64),
            _ => None,
        }
    }

    /// The minECS @type mapping. int64/uint64, enum and entity fields
    /// deliberately have no typed-column mapping in the reference.
    pub fn numeric(&self) -> Option<NumericType> {
        match self {
            Self::Number | Self::Float64 => Some(NumericType::F64),
            Self::Float32 => Some(NumericType::F32),
            Self::Int8 => Some(NumericType::I8),
            Self::Boolean | Self::Uint8 => Some(NumericType::U8),
            Self::Int16 => Some(NumericType::I16),
            Self::Uint16 => Some(NumericType::U16),
            Self::Int32 => Some(NumericType::I32),
            Self::Uint32 => Some(NumericType::U32),
            Self::Fixed(item, _) if !item.is_array() => item.numeric(),
            _ => None,
        }
    }

    /// Whether override processing should treat this field as a JS array.
    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_) | Self::Fixed(_, _) | Self::EntityArray)
    }

    fn replaces_type(&self) -> bool {
        self.is_array() || matches!(self, Self::Nested(_) | Self::Map(_))
    }

    /// Whether this field contributes to the descriptor's entity-reference list.
    pub fn is_entity(&self) -> bool {
        match self {
            Self::Entity | Self::EntityArray => true,
            Self::Array(inner) | Self::Fixed(inner, _) => **inner == Self::Entity,
            _ => false,
        }
    }

    /// JSON Schema primitive name before nullable and union alternatives are applied.
    pub fn schema_type(&self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Null => "null",
            Self::String => "string",
            Self::Boolean => "boolean",
            Self::Object | Self::Nested(_) | Self::Map(_) => "object",
            Self::Array(_) | Self::Fixed(_, _) | Self::EntityArray => "array",
            _ => "number",
        }
    }
}

/// One field's metadata. Defaults imply a required key; the validator fills
/// that key when absent or explicitly undefined, before checking its type.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// JS property name after decorator normalization.
    pub name: String,
    /// Primary type used to determine physical storage.
    pub kind: FieldType,
    /// Validation default. Object defaults are copied separately for each entity.
    pub default: Option<Value>,
    /// Reject an absent or undefined field after defaults have been applied.
    pub required: bool,
    /// Permit null during validation. Numeric storage still coerces null to zero.
    pub nullable: bool,
    /// Whether @nullable was applied before @type when generating metadata.
    pub nullable_applied_first: bool,
    /// Additional accepted logical types, without changing the column layout.
    pub secondary: Vec<FieldType>,
    // The raw @required and @nullable keys can differ from the @type key.
    source_underscore: bool,
    literal_required: bool,
    null_before_default: bool,
}

impl Field {
    /// @type and @defaultValue strip one leading underscore.
    pub fn new(name: impl Into<String>, kind: FieldType) -> Self {
        let mut name = name.into();
        let source_underscore = name.starts_with('_') && kind != FieldType::Null;
        if source_underscore {
            name.remove(0);
        }
        Self {
            name,
            kind,
            default: None,
            required: false,
            nullable: false,
            nullable_applied_first: false,
            secondary: Vec::new(),
            source_underscore,
            literal_required: false,
            null_before_default: false,
        }
    }

    fn default_type(&self) -> Option<FieldType> {
        if self.kind.replaces_type() {
            return None;
        }
        match self.default.as_ref()? {
            Value::Number(_) => Some(FieldType::Number),
            Value::Bool(_) => Some(FieldType::Boolean),
            Value::String(_) | Value::Wtf16(_) => Some(FieldType::String),
            Value::Object(_) => Some(FieldType::Object),
            _ => None,
        }
    }

    /// Fill missing or undefined inputs during validation and require the resulting key.
    pub fn default_value(mut self, value: impl Into<Value>) -> Self {
        self.default = Some(value.into());
        if let Some(kind) = self.default_type() {
            self = self.or_type(kind);
        }
        self.required = true;
        self
    }

    /// Include another logical schema type, preserving the primary storage kind.
    pub fn or_type(mut self, kind: FieldType) -> Self {
        if self.kind.schema_type() != kind.schema_type()
            && !self
                .secondary
                .iter()
                .any(|alt| alt.schema_type() == kind.schema_type())
        {
            self.secondary.push(kind);
        }
        self
    }

    /// Apply @required to the original property name, including any underscore.
    pub fn required(mut self) -> Self {
        self.required = true;
        self.literal_required = self.source_underscore;
        self
    }

    /// Request nullable validation, as in `@nullable() @type(T)`.
    /// Numeric enum member constraints still apply.
    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self.nullable_applied_first = false;
        self
    }

    /// Model `@type(T) @nullable()`. Decorators execute bottom to top.
    /// Array, nested schema and map setters overwrite any preceding type.
    /// Scalar setters merge it, preserving the order contributed by a default.
    pub fn nullable_before_type(mut self) -> Self {
        self.nullable = !self.kind.replaces_type();
        self.nullable_applied_first = true;
        self
    }
}

// Component.createStore skips a dynamic "type" property, but its validator
// still processes it in declaration order. Typed "type" columns stay physical.
#[derive(Clone, Debug, PartialEq)]
enum TypeProperty {
    Implicit,
    Column,
    Dynamic { position: usize, field: Box<Field> },
}

/// The equivalent of a decorated class definition. `fields` is in wire
/// column order, typed columns first then dynamic columns. Nested defaults
/// are still applied in property declaration order.
#[derive(Clone, Debug, PartialEq)]
pub struct Schema {
    /// Stable name used by generated code, queries and wire layouts.
    pub name: String,
    /// User metadata carried by the component decorator.
    pub category: f64,
    /// Whether to include the component's implicit type property.
    pub is_component: bool,
    /// Column order, with typed fields before dynamic values. Modify via `add_field`.
    pub fields: Vec<Field>,
    declaration_order: Vec<usize>,
    type_property: TypeProperty,
    // AJV's required list is independent of properties and keeps decorator
    // insertion order, even for integer names and keys with no matching field.
    required_keys: Vec<String>,
    unbound_requirements: usize,
}

impl Schema {
    /// Start a component descriptor. An empty descriptor represents a tag.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            category: 0.0,
            is_component: true,
            fields: Vec::new(),
            declaration_order: Vec::new(),
            type_property: TypeProperty::Implicit,
            required_keys: Vec::new(),
            unbound_requirements: 0,
        }
    }

    /// A nested class with property decorators and no @Component decorator.
    pub fn plain(mut self) -> Self {
        self.is_component = false;
        if let TypeProperty::Dynamic { position, field } =
            std::mem::replace(&mut self.type_property, TypeProperty::Implicit)
        {
            // A plain nested class has no reserved property. Restore its
            // position among the other dynamic keys, after typed columns.
            let later = self.declaration_order[position..]
                .iter()
                .filter(|&&i| self.fields[i].kind.numeric().is_none())
                .count();
            self.insert_column(*field, position, self.fields.len() - later);
        }
        self
    }

    pub(crate) fn is_tag(&self) -> bool {
        self.is_component && self.fields.is_empty() && self.type_property == TypeProperty::Implicit
    }

    pub(crate) fn needs_full_validation(&self) -> bool {
        self.unbound_requirements > 0 || self.type_property != TypeProperty::Implicit
    }

    pub(crate) fn is_type_column(&self, field: usize) -> bool {
        self.type_property == TypeProperty::Column
            && self.fields.get(field).is_some_and(|f| f.name == "type")
    }

    /// Attach the decorator's numeric category without changing registration order.
    pub fn category(mut self, category: impl Into<f64>) -> Self {
        self.category = category.into();
        self
    }

    /// Builder form of `add_field` for generated schema literals.
    pub fn field(mut self, field: Field) -> Self {
        self.add_field(field);
        self
    }

    /// Add or replace a field while maintaining declaration and physical column indices.
    pub fn add_field(&mut self, mut field: Field) {
        if field.default.is_some() || (field.required && !field.literal_required) {
            self.require_key(&field.name);
        }
        if field.source_underscore {
            let literal = format!("_{}", field.name);
            if field.literal_required {
                self.require_key(&literal);
            }
            field.literal_required = false;
            field.source_underscore = false;
            if field.nullable || field.nullable_applied_first {
                // @defaultValue has already declared the stripped key if present.
                let first = field.nullable_applied_first && field.default.is_none();
                field.nullable = false;
                field.nullable_applied_first = false;
                let null = Field::new(literal, FieldType::Null);
                let (a, b) = if first { (null, field) } else { (field, null) };
                self.insert_property(a);
                self.insert_property(b);
                return;
            }
        }
        self.insert_property(field);
    }

    fn require_key(&mut self, name: &str) {
        if self.required_keys.iter().any(|key| key == name) {
            return;
        }
        self.required_keys.push(name.to_owned());
        if let Some(i) = self.field_index(name) {
            self.fields[i].required = true;
            return;
        }
        if name == "type" {
            if let TypeProperty::Dynamic { field, .. } = &mut self.type_property {
                field.required = true;
                return;
            }
        }
        self.unbound_requirements += 1;
    }

    fn insert_property(&mut self, mut field: Field) {
        field.required = self.required_keys.contains(&field.name);
        let previous = self.field_index(&field.name);
        let reserved = self.is_component && field.name == "type";
        let dynamic_position = match self.type_property {
            TypeProperty::Dynamic { position, .. } if reserved => Some(position),
            _ => None,
        };
        if let Some(i) = previous {
            // Two different source properties such as _v and __v may apply
            // @nullable and @type, respectively, to the same literal key.
            let old = &mut self.fields[i];
            if field.kind == FieldType::Null {
                if old.kind != FieldType::Null {
                    old.nullable = true;
                    old.nullable_applied_first = false;
                }
                return;
            }
            if old.kind == FieldType::Null {
                field = field.nullable_before_type();
                field.null_before_default = true;
            }
            if field.kind.numeric().is_some() == old.kind.numeric().is_some() {
                *old = field;
                return;
            }
        } else if field.required && dynamic_position.is_none() {
            self.unbound_requirements -= 1;
        }
        let position = previous.map(|old| {
            self.fields.remove(old);
            let at = self
                .declaration_order
                .iter()
                .position(|&i| i == old)
                .expect("declared field");
            self.declaration_order.remove(at);
            for index in &mut self.declaration_order {
                if *index > old {
                    *index -= 1;
                }
            }
            at
        });
        let typed = field.kind.numeric().is_some();
        let key = index_key(&field.name).unwrap_or(usize::MAX);
        let slot = self.fields.partition_point(|old| {
            let old_typed = old.kind.numeric().is_some();
            if old_typed == typed {
                index_key(&old.name).unwrap_or(usize::MAX) <= key
            } else {
                old_typed
            }
        });
        let at = position.or(dynamic_position).unwrap_or_else(|| {
            self.declaration_order
                .partition_point(|&i| index_key(&self.fields[i].name).unwrap_or(usize::MAX) <= key)
        });
        if reserved {
            if !typed {
                self.type_property = TypeProperty::Dynamic {
                    position: at,
                    field: Box::new(field),
                };
                return;
            }
            self.type_property = TypeProperty::Column;
        } else if position.is_none() && key != usize::MAX {
            // Integer keys are always enumerated before the string "type".
            if let TypeProperty::Dynamic { position, .. } = &mut self.type_property {
                *position += 1;
            }
        }
        self.insert_column(field, at, slot);
    }

    fn insert_column(&mut self, field: Field, at: usize, slot: usize) {
        for index in &mut self.declaration_order {
            if *index >= slot {
                *index += 1;
            }
        }
        self.declaration_order.insert(at, slot);
        self.fields.insert(slot, field);
    }

    /// Resolve a property name to its physical column index. The accessor's
    /// read-only `type` property usually has no backing column.
    pub fn field_index(&self, name: &str) -> Option<usize> {
        self.fields.iter().position(|field| field.name == name)
    }

    /// Physical column indices in JavaScript `Object.keys(store)` order.
    /// Integer keys precede ordinary names even if a dynamic column was
    /// appended after every typed column in the physical and wire layouts.
    pub fn store_indices(&self) -> impl Iterator<Item = usize> {
        let indexed = self
            .declaration_order
            .iter()
            .take_while(|&&i| index_key(&self.fields[i].name).is_some())
            .count();
        self.declaration_order[..indexed].iter().copied().chain(
            (0..self.fields.len())
                .filter(move |&i| indexed == 0 || index_key(&self.fields[i].name).is_none()),
        )
    }

    pub(crate) fn declared_columns(&self) -> &[usize] {
        &self.declaration_order
    }

    /// Visit properties in JS enumeration order before storage grouping.
    pub fn declared_fields(&self) -> impl Iterator<Item = &Field> {
        let (at, extra) = match &self.type_property {
            TypeProperty::Dynamic { position, field } => (*position, Some(field.as_ref())),
            _ => (self.declaration_order.len(), None),
        };
        let (before, after) = self.declaration_order.split_at(at);
        let column = |&i: &usize| &self.fields[i];
        before
            .iter()
            .map(column)
            .chain(extra)
            .chain(after.iter().map(column))
    }

    /// Visit entity reference and reference-array property names in declaration order.
    pub fn entity_types(&self) -> impl Iterator<Item = &str> {
        self.declared_fields()
            .filter(|f| f.kind.is_entity())
            .map(|f| f.name.as_str())
    }
}

/// Case-insensitive lookup. Unrecognized strings, numbers and undefined
/// pass through unchanged, as in StringToEnum.
pub fn string_to_enum(value: &Value, variants: &[(String, f64)]) -> Value {
    if let Value::String(key) = value {
        let key = key.to_lowercase();
        if let Some((_, n)) = variants.iter().find(|(name, _)| name.to_lowercase() == key) {
            return Value::Number(*n);
        }
        // A TypeScript numeric enum also has a reverse property per value.
        // Repeated values overwrite that property with the last name.
        let numeric_key = key.parse::<f64>().ok().filter(|&n| {
            if n.is_finite() {
                Value::Number(n).stringify().as_deref() == Ok(key.as_str())
            } else {
                matches!(key.as_str(), "infinity" | "-infinity" | "nan")
            }
        });
        if let Some((name, _)) = variants.iter().rev().find(|(_, value)| {
            numeric_key.is_some_and(|n| n == *value || (n.is_nan() && value.is_nan()))
        }) {
            return Value::String(name.clone());
        }
    }
    value.clone()
}

/// Return the first name with the requested numeric enum value.
pub fn enum_to_string(value: f64, variants: &[(String, f64)]) -> Option<&str> {
    variants
        .iter()
        .find(|(_, n)| *n == value)
        .map(|(name, _)| name.as_str())
}

/// Structural test for a JS query-like object. Native queries have a static type.
pub fn is_query(value: &Value) -> bool {
    value.get("toRemove").is_some_and(|v| v != Value::Undefined)
}
