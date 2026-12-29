//! Field accessors use physical indices already checked by bind().
use super::Property;
use std::fmt::{self, Write};

pub fn methods(out: &mut String, field: &Property) -> fmt::Result {
    let ident = &field.ident;
    let column = field.column.filter(|_| !field.reserved);
    if let (Some(index), Some(native)) = (column, field.native) {
        let input = field.input();
        let (get, set) = if native == "bool" {
            (
                format!("world.get(self.handle_{ident}(), eid)"),
                format!("world.set(self.handle_{ident}(), eid, value)"),
            )
        } else {
            (
                format!("world.number(self.id(), eid, {index})"),
                format!("world.set_number(self.id(), eid, {index}, value)"),
            )
        };
        return writeln!(
            out,
            "
    /// Typed address of the underlying scalar.
    pub const fn handle_{ident}(self) -> ecs::FieldHandle<{native}> {{
        ecs::FieldHandle::new(self.id(), {index})
    }}

    /// Read the accessor value from an allocated slot.
    pub fn get_{ident}(self, world: &ecs::World, eid: u32) -> {input} {{
        {get}
    }}

    /// Apply the column conversion and mark the slot dirty.
    pub fn set_{ident}(self, world: &mut ecs::World, eid: u32, value: {input}) {{
        {set};
    }}"
        );
    }
    let key = &field.key;
    let (get, set) = match column {
        Some(index) => (
            format!("world.read(self.id(), eid, {index})"),
            format!("world.write(self.id(), eid, {index}, value)"),
        ),
        None => (
            format!("world.accessor(self.id(), eid)?.read_named(world, {key})"),
            format!(
                "world\n            .accessor(self.id(), eid)?\n            .write_named(world, {key}, value)"
            ),
        ),
    };
    writeln!(
        out,
        "
    /// Read through the tracked component accessor.
    pub fn get_{ident}(self, world: &mut ecs::World, eid: u32) -> ecs::Result<ecs::Value> {{
        {get}
    }}

    /// Write through the tracked component accessor.
    pub fn set_{ident}(
        self,
        world: &mut ecs::World,
        eid: u32,
        value: &ecs::Value,
    ) -> ecs::Result<()> {{
        {set}
    }}"
    )
}
