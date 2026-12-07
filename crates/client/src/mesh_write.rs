//! Writing the vertices of a mesh that is redrawn every frame only when they changed.
//!
//! `Assets::get_mut` marks a mesh modified whether or not anything in it changes, and a modified
//! mesh is extracted again: the render world frees its place in the mesh slabs, allocates a new
//! one and uploads all of it (`allocate_and_free_meshes`). Most of the particle, mark and
//! wheel meshes are the same from one frame to the next (empty, or of a kart standing
//! still), so reading them first and leaving them be is far cheaper than writing them.

use bevy::mesh::{Indices, Mesh, MeshVertexAttribute, VertexAttributeValues};
use bevy::prelude::*;

/// Sets `attributes` of the mesh `handle`, unless it has every one of them as they are already.
pub(crate) fn set_attributes<const N: usize>(
    meshes: &mut Assets<Mesh>,
    handle: &Handle<Mesh>,
    attributes: [(MeshVertexAttribute, VertexAttributeValues); N],
) {
    let Some(mesh) = meshes.get(handle) else {
        return;
    };
    let same = attributes.iter().all(|(attribute, values)| {
        mesh.try_attribute_option(attribute.id)
            .is_ok_and(|now| now == Some(values))
    });
    if same {
        return;
    }
    let Some(mut mesh) = meshes.get_mut(handle) else {
        return;
    };
    for (attribute, values) in attributes {
        mesh.insert_attribute(attribute, values);
    }
}

/// The indices of `quads` quads of four vertices each (two triangles, as the corners go: across,
/// then along).
pub(crate) fn quad_indices(quads: usize) -> Indices {
    Indices::U32(
        (0..quads as u32)
            .flat_map(|q| [0, 2, 1, 1, 2, 3].map(|i| q * 4 + i))
            .collect(),
    )
}

/// [`set_attributes`] of a mesh of quads ([`quad_indices`]), whose count of quads may change: the
/// indices follow the vertices' count.
pub(crate) fn set_quads<const N: usize>(
    meshes: &mut Assets<Mesh>,
    handle: &Handle<Mesh>,
    attributes: [(MeshVertexAttribute, VertexAttributeValues); N],
) {
    let quads = attributes.first().map_or(0, |(_, values)| values.len() / 4);
    if meshes
        .get(handle)
        .is_some_and(|mesh| mesh.indices().map_or(0, Indices::len) != quads * 6)
        && let Some(mut mesh) = meshes.get_mut(handle)
    {
        mesh.insert_indices(quad_indices(quads));
    }
    set_attributes(meshes, handle, attributes);
}
