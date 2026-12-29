use crate::query::{QueryDefinitions, QueryInstance};
use crate::{Result, Schema, SystemDescriptor, World};
use std::cell::Cell;
use std::cmp::Ordering;

/// JavaScript relational comparison and Array.sort compare UTF-16 code units.
pub(crate) fn compare_names(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

pub(crate) fn query_key(mut names: Vec<&str>) -> String {
    names.sort_by(|a, b| compare_names(a, b));
    names.join("|")
}

/// A set of component definitions and system factories. Each game can own one
/// registry, avoiding any process-global mutable state.
#[derive(Default)]
pub struct Registry {
    schemas: Vec<Schema>,
    systems: Vec<SystemDescriptor>,
    definitions: QueryDefinitions,
    frozen: Cell<bool>,
}

/// Omission selects every component and every compatible system.
/// An explicit empty list selects none.
#[derive(Clone, Debug, Default)]
pub struct WorldOptions {
    /// Allowed type names. Local bits are allocated in frozen registry order.
    pub components: Option<Vec<String>>,
    /// Allowed system names. Explicitly selecting an incompatible system returns an error.
    pub systems: Option<Vec<String>>,
}

impl Registry {
    /// Start an independent namespace for a game and its worlds.
    pub fn new() -> Self {
        Self::default()
    }

    /// The first schema registered for a name supplies the canonical definition.
    pub fn register(&mut self, schema: Schema) -> Result<()> {
        let index = match self
            .schemas
            .binary_search_by(|s| compare_names(&s.name, &schema.name))
        {
            Ok(_) => return Ok(()),
            Err(index) => index,
        };
        if self.frozen.get() {
            return Err(
                "minECS - Cannot define a component after the world has been created.".into(),
            );
        }
        self.schemas.insert(index, schema);
        Ok(())
    }

    /// Descriptors in UTF-16 name order. Indices stabilize on first nonempty world creation.
    pub fn component_list(&self) -> &[Schema] {
        &self.schemas
    }

    /// Find a descriptor by its decorated name before or after world creation.
    pub fn get_component_by_type(&self, name: &str) -> Option<&Schema> {
        self.schemas.iter().find(|s| s.name == name)
    }

    /// Definitions may precede world creation. Component ordinals are
    /// resolved later so registering another schema cannot shift a handle.
    pub fn define_query(&self, names: &[&str]) -> Result<QueryInstance> {
        for &name in names {
            if self.get_component_by_type(name).is_none() {
                return Err(format!("minECS - component {name} is not defined"));
            }
        }
        Ok(self.definitions.define(names))
    }

    /// Register a per-world factory. Its name is the native system identity.
    pub fn system(&mut self, mut descriptor: SystemDescriptor) -> Result<()> {
        if self.systems.iter().any(|s| s.name == descriptor.name) {
            return Err(format!("minECS - duplicate system {}", descriptor.name));
        }
        descriptor.query_key =
            query_key(descriptor.components.iter().map(String::as_str).collect());
        // defineSystem shares the most recently supplied component order for the key.
        for s in &mut self.systems {
            if s.query_key == descriptor.query_key {
                s.components.clone_from(&descriptor.components);
            }
        }
        self.systems.push(descriptor);
        Ok(())
    }

    /// Allocate fixed-capacity stores and bind systems compatible with the selected subset.
    pub fn create_world(&self, size: u32, options: WorldOptions) -> Result<World> {
        if !self.schemas.is_empty() {
            self.frozen.set(true);
        }
        if let Some(wanted) = &options.components {
            for name in wanted {
                if self.get_component_by_type(name).is_none() {
                    return Err(format!(
                        "minECS - createWorld: {name} is not a defined component (decorate it with @Component)"
                    ));
                }
            }
        }
        if let Some(wanted) = &options.systems {
            for name in wanted {
                if !self.systems.iter().any(|s| s.name == *name) {
                    return Err(format!(
                        "minECS - createWorld: system {name} is not a defined system (decorate it with @System)"
                    ));
                }
            }
        }
        let mut world = World::empty(size, self.schemas.clone(), self.definitions.clone());
        for (cid, s) in self.schemas.iter().enumerate() {
            if options
                .components
                .as_ref()
                .is_none_or(|names| names.contains(&s.name))
            {
                world.register_component(cid)?;
            }
        }
        let mut selected = Vec::new();
        for s in &self.systems {
            if options
                .systems
                .as_ref()
                .is_some_and(|names| !names.contains(&s.name))
            {
                continue;
            }
            if let Some(missing) = s
                .components
                .iter()
                .find(|name| !world.is_component_registered_by_name(name))
            {
                if options.systems.is_some() || options.components.is_none() {
                    return Err(format!(
                        "minECS - createWorld: system {} queries {missing}, which is not in this world's components",
                        s.name
                    ));
                }
                continue;
            }
            selected.push(s);
        }
        selected.sort_by(|a, b| {
            a.phase()
                .cmp(&b.phase())
                .then_with(|| a.depth.partial_cmp(&b.depth).unwrap_or(Ordering::Equal))
                .then_with(|| compare_names(&a.query_key, &b.query_key))
        });
        for s in selected {
            world.bind_system(s)?;
        }
        world.sort_component_queries();
        Ok(world)
    }

    /// Create a 1,000-slot world using all defined components and compatible systems.
    pub fn world(&self) -> Result<World> {
        self.create_world(1000, WorldOptions::default())
    }
}
