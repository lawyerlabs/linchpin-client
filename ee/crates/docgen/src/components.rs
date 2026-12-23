//! Component library and assembly snapshots.
//!
//! A component is a versioned element of a template (headnote, body
//! section, backpage). Assembly records the component ID *and version*
//! used per instance: an assembled document keeps its snapshot when a
//! component changes upstream. Upstream updates never rewrite an
//! assembled document.

use serde::{Deserialize, Serialize};

/// Kind of template element. `Other` covers kinds not yet enumerated
/// upstream; it is not a catch-all for whole documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComponentKind {
    Headnote,
    Body,
    Backpage,
    Other,
}

/// A versioned component as published by the library's source of truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Component {
    pub id: String,
    pub version: String,
    pub kind: ComponentKind,
    pub template_id: String,
    /// Editable fields declared by the component definition.
    pub fields: Vec<String>,
}

impl Component {
    pub fn validate(&self) -> Result<(), ComponentError> {
        if self.id.trim().is_empty() || self.version.trim().is_empty() || self.template_id.trim().is_empty() {
            return Err(ComponentError::MissingIdentity);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentError {
    MissingIdentity,
    UnknownComponent,
    DuplicateInstance,
}

/// Read-only view over the components currently published. Fetching is
/// the caller's job (via [`McpTool::ListComponents`]); this type only
/// holds and queries what was fetched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentLibrary {
    components: Vec<Component>,
}

impl ComponentLibrary {
    pub fn from_fetched(components: Vec<Component>) -> Result<Self, ComponentError> {
        for c in &components {
            c.validate()?;
        }
        Ok(Self { components })
    }

    pub fn by_kind(&self, kind: ComponentKind) -> Vec<&Component> {
        self.components.iter().filter(|c| c.kind == kind).collect()
    }

    pub fn get(&self, id: &str, version: &str) -> Option<&Component> {
        self.components.iter().find(|c| c.id == id && c.version == version)
    }

    /// The current version of a component, if the library has one.
    pub fn current(&self, id: &str) -> Option<&Component> {
        self.components.iter().filter(|c| c.id == id).next_back()
    }
}

/// One component instance placed in an assembly, pinned to the version
/// used at assembly time. This pin is the snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentInstance {
    pub component_id: String,
    pub version: String,
    pub kind: ComponentKind,
    /// Order within the assembled document.
    pub position: usize,
}

/// An assembled document's component record. Once created, instances
/// are immutable: upstream component updates do not alter them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssemblyRecord {
    pub document_id: String,
    pub instances: Vec<ComponentInstance>,
}

impl AssemblyRecord {
    /// Assemble from the library's current versions, pinning each.
    /// Rejects unknown components and duplicate instances.
    pub fn assemble(document_id: &str, library: &ComponentLibrary, ids: &[&str]) -> Result<Self, ComponentError> {
        let mut instances = Vec::with_capacity(ids.len());
        for (position, id) in ids.iter().enumerate() {
            let Some(component) = library.current(id) else {
                return Err(ComponentError::UnknownComponent);
            };
            if instances.iter().any(|i: &ComponentInstance| i.component_id.as_str() == *id) {
                return Err(ComponentError::DuplicateInstance);
            }
            instances.push(ComponentInstance {
                component_id: component.id.clone(),
                version: component.version.clone(),
                kind: component.kind,
                position,
            });
        }
        Ok(Self { document_id: document_id.to_string(), instances })
    }
}
