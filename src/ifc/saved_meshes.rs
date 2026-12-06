//! Family-instance bodies from the meshes Revit saves for display (#255).
//!
//! A Revit file keeps the graphics it last drew for each element. rosejn's
//! native reader (#255: `native_saved_scene`, `native_saved_mesh` and the
//! schema, graph and identity code under them) decodes them in document
//! feet. Where rvt-rs has only an element record's bounding box, as for
//! doors, windows and furniture, [`attach`] replaces that box with the
//! element's saved mesh.
//!
//! On RE1's four models (Revit 2025) 207 of the 214 bodies replaced are
//! within 0.01 ft of Revit's export (Measure run 37231768480).
//!
//! On Core Interior the saved meshes coincide with the bodies rvt-rs already
//! draws exactly (walls 351 of 360, columns 256 of 256, slabs 80 of 80), and
//! a door's mesh is its panel and frame, 3.50 × 0.83 × 8.25 ft, where its
//! record box is 3.75 ft deep because it includes the swing: the 2.92 ft
//! difference #227 measured against Revit's own export.
//!
//! Every element drawn as its record's box is drawn from its saved mesh by
//! default on Revit 2023 to 2027 ([`default_scope`], [`SavedMeshScope::All`]:
//! the maintainer, 2026-11-09, #1191), as doors and windows were from
//! 2026-10-29 for the CLIs and 2026-10-30 for Python and the viewer, and only
//! where all of the mesh decodes (RE-224). Of the bodies scored on 31 models
//! (Measure run 42612357300), the meshes of 17 classes have every vertex of
//! Revit's export within 0.001 ft ("ref on ours"), windows among them; doors
//! are 675 of 681, sanitary terminals 68 of 94, flow fittings 71 of 89, flow
//! terminals 30 of 35 and walls 14 of 18. The cost is reading the saved
//! graphics of every boxed element: against 0.17.0 the BIM4LCA office as built
//! goes from 21.2 s and 913 MiB to 24.3 s and 944 MiB, with its IFC 114 MB
//! against 68, Core Interior from 4.2 s and 305 MiB to 4.4 s and 327 MiB and
//! Snowdon Towers Architectural from 28.3 s and 1,073 MiB to 39.2 s and 1,114
//! MiB, with its IFC 258 MB against 37 (Measure run 43152271314, the median of
//! three exports on one runner per file; the IFC sizes are 0.17.0's from
//! 0.18.0's notes and run 43152139337's); #1690 and #1694 stopped holding every
//! owner's graph at once and made a graph's fields a sixth of their size, and
//! the inflated partitions the handle keeps are now what is left of the peak.
//!
//! A roof drawn as the level block of its sketch outline at its record box's
//! full height is replaced too (#1612): the record box holds the roof's
//! reference surface, not its slope or its thickness, and its saved mesh is
//! what Revit drew. The outline's own properties (`ProfileSource`,
//! `ProfileVertexCount`, `ProfileVoidCount`) and the `SlabShapeRefusal` of
//! any body replaced go with the body they described.
//!
//! One kind of wall is drawn from its saved mesh in every scope that reads
//! graphics, on Revit 2024 to 2027, the releases whose wall records name what
//! embeds in them: a wall that embeds a curtain wall (`WallEmbedWallGStep`,
//! RE-335) whose saved mesh starts at least half a foot above the wall's base
//! (#1385, RE-340). Revit draws such a wall less the curtain wall's prism and less the
//! volumes of the elements that cut its end stubs, which no record read so far
//! tells apart from a wall that keeps them; the mesh Revit last drew is the
//! body, and its lowest vertex is Revit's lowest point on all 113 walls
//! measured. A wall with an opening hosted in it, a Tag shared with another
//! entity, a body that is neither a plain extrusion nor one with a stepped top
//! (RE-320) or a mesh that did not decode whole keeps the body it had, as does
//! one whose mesh starts at its base.

use super::IfcModel;
use super::entities::{
    BrepTriangle, IfcEntity, ProfileDef, Property, PropertySet, PropertyValue, SolidShape,
};
use super::export_content::{
    BEAM_AXIS_BODY_SOURCE, BEAM_BOX_BODY_SOURCE, INSTANCE_ORIENTED_BODY_SOURCE,
    INSTANCE_TURNED_BODY_SOURCE, RECORD_BBOX_BODY_SOURCE, SAVED_MESH_COARSE_FAILED_PREFIX,
    SAVED_MESH_ELEMENT_ID_SHARED, SAVED_MESH_NO_GRAPHICS, SAVED_MESH_NO_MESH,
    SAVED_MESH_NO_TRIANGLES, SAVED_MESH_NOT_CANDIDATE_PREFIX, SAVED_MESH_NOT_OFFERED_PREFIX,
    SAVED_MESH_PARTIAL_PREFIX, SAVED_MESH_PARTIAL_PROPERTY, SAVED_MESH_REFUSAL_PROPERTY,
    SLAB_SHAPE_REFUSAL_PROPERTY, SPACE_OUTLINE_SAVED_MESH, SPACE_OUTLINE_SOURCE_PROPERTY,
    WALL_BASE_SOURCE_PROPERTY, WALL_TOP_SLOPED_BODY_HEIGHT_SOURCE,
    WALL_TOP_STEPPED_BODY_HEIGHT_SOURCE,
};
use super::mesh_volume::{
    BeamQuantities, ColumnQuantities, MESH_LENGTH_REACH, Placed, Prism, all_faces_flat,
    beam_quantities, box_plan_width, closed_mesh_volume, column_quantities, mullion_surface_area,
    partner_ends, partners_the_boxes_missed, prism_along,
};
use super::mesh_wall_quantities::{
    OpeningBox, WallFrame, WallMeshQuantities, wall_mesh_quantities,
};
use crate::native_saved_mesh::{GraphicsMeshes, Primitive};
use crate::native_wall_cuts::WallCutKind;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;

/// `BodySource` of a body drawn from the element's saved graphics.
pub const SAVED_MESH_BODY_SOURCE: &str = "saved_graphics_mesh";
/// `BodySource` of a body drawn from a saved mesh some faces of which did not
/// decode, accepted because it covers the element's box (RE-224 relaxed by
/// `SavedMeshFidelity::accept_partial_coverage`).
pub const SAVED_MESH_PARTIAL_BODY_SOURCE: &str = "saved_graphics_mesh_partial";
/// The property naming the detail level a saved-mesh body was read at, set
/// only on a body read below the export's level 3.
pub const SAVED_MESH_DETAIL_PROPERTY: &str = "SavedMeshDetail";
/// [`SAVED_MESH_DETAIL_PROPERTY`] of rendered content (planting, entourage)
/// read at native detail 1 because its detail-3 graphics draw nothing
/// ([`SavedMeshFidelity::rendered_content_coarse`]).
pub const SAVED_MESH_DETAIL_COARSE: &str = "coarse";

/// The record-geometry property that says an element of the Roofs category is
/// written as another entity than `IfcRoof` by its "Export to IFC As" value
/// (#1713: the BIM4LCA timber office's 8 roofs written as `IfcSlab`). It is the
/// element's category kept past the redirect, which the record's schema class
/// (`ProfileRoof` for a footprint roof, RE-76) names for only some roofs.
pub const REDIRECTED_ROOF_PROPERTY: &str = "RedirectedRoof";

/// RE-443: only duct fittings meet the measured native-reference body bound.
const COLLAPSED_RULED_CATEGORY_REFUSAL: &str =
    "collapsed ruled profile outside the measured duct fittings";

/// How far above its base a wall's saved mesh must start, and below its top,
/// for [`attach_scoped_with_control`] to draw a wall that embeds a curtain
/// wall from it, feet (#1385, RE-340). On the BIM4LCA office as built and at
/// building permit the lowest vertex of such a wall's saved mesh is Revit's
/// lowest point within 0.003 ft on 113 of 113 walls: 14 stand 8.2021 or
/// 9.514 ft above their base, the curtain wall's height, and the other 99 on
/// it to within 0.001 ft.
const EMBED_RAISE_MIN_FEET: f64 = 0.5;

/// The releases whose walls' native records name what embeds in them, and so
/// the releases a wall that embeds a curtain wall is drawn from its saved mesh
/// on (RE-340): the walls' records of 2023 name no embed step, so the rule
/// found none there and the scope's 2023 was never exercised (#1945).
const EMBED_HOST_REVIT_VERSIONS: std::ops::RangeInclusive<u32> = 2024..=2027;

/// What [`attach`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct SavedMeshReport {
    /// Elements whose body was the record's bounding box.
    pub candidates: usize,
    /// Of those, elements now drawn from their saved mesh.
    pub replaced: usize,
    /// Of those, elements keeping their box because part of their saved
    /// graphics did not decode (RE-224) or is outside the measured category (RE-443).
    pub partial: usize,
    /// Of those that would have been `partial`, elements drawn from their
    /// partly decoded mesh because it covers their box (`accept_partial_coverage`).
    pub partial_accepted: usize,
    /// Triangles written in all.
    pub triangles: usize,
    /// Walls that embed a curtain wall, drawn as plain or stepped extrusions with nothing
    /// hosted in them (#1385, RE-340).
    pub embed_hosts: usize,
    /// Of those, walls now drawn from their saved mesh, Revit having raised
    /// their base to the top of the curtain wall.
    pub embed_raised: usize,
    /// Of those, walls keeping their body because part of their saved
    /// graphics did not decode (RE-224) or is outside the measured category (RE-443).
    pub embed_partial: usize,
    /// Why the walls' native records were not read, where they were not: no
    /// wall that embeds a curtain wall is then drawn from its mesh.
    pub embed_error: Option<String>,
}

/// Whether a mesh spanning `mesh_min..mesh_max` covers at least `ratio` of the
/// box `box_min..box_max` on every axis. An axis on which the box has no extent
/// is ignored.
fn covers_box(
    mesh_min: [f64; 3],
    mesh_max: [f64; 3],
    box_min: [f64; 3],
    box_max: [f64; 3],
    ratio: f64,
) -> bool {
    (0..3).all(|axis| {
        let wanted = box_max[axis] - box_min[axis];
        wanted <= 0.0 || mesh_max[axis] - mesh_min[axis] >= ratio * wanted
    })
}

/// The extents of `vertices` as `(min, max)`; None where there is none.
fn vertex_bounds(vertices: &[[f64; 3]]) -> Option<([f64; 3], [f64; 3])> {
    let first = *vertices.first()?;
    Some(
        vertices
            .iter()
            .fold((first, first), |(mut low, mut high), v| {
                for axis in 0..3 {
                    low[axis] = low[axis].min(v[axis]);
                    high[axis] = high[axis].max(v[axis]);
                }
                (low, high)
            }),
    )
}

/// Whether the partial mesh `primitives` covers the box body of `entity` by
/// `ratio` on each axis, both in the element's local frame. The box is the
/// element's rectangular extrusion; no such box means no coverage.
fn partial_covers_box(entity: &IfcEntity, primitives: &[Primitive], ratio: f64) -> bool {
    let IfcEntity::BuildingElement {
        location_feet: Some(origin),
        rotation_radians,
        extrusion: Some(extrusion),
        ..
    } = entity
    else {
        return false;
    };
    if extrusion.profile_override.is_some() {
        return false;
    }
    let (vertices, _) = local_mesh(primitives, *origin, *rotation_radians);
    let Some((low, high)) = vertex_bounds(&vertices) else {
        return false;
    };
    let (half_x, half_y) = (extrusion.width_feet / 2.0, extrusion.depth_feet / 2.0);
    covers_box(
        low,
        high,
        [-half_x, -half_y, 0.0],
        [half_x, half_y, extrusion.height_feet],
        ratio,
    )
}

/// Whether some face or branch of `meshes` did not decode (RE-224): on the
/// BIM4LCA office 357 such meshes, none of them Revit's body. Only branches
/// left out for their view semantics leave a mesh whole.
fn is_partial(meshes: &GraphicsMeshes) -> bool {
    meshes
        .diagnostics
        .iter()
        .any(|diagnostic| leaves_partial(diagnostic))
}

/// Whether a decoder diagnostic leaves its mesh partial (see [`is_partial`]).
/// The Revit classes of the hosts drawn from their saved mesh by
/// `SavedMeshFidelity::slabs_from_saved_mesh`.
const SLAB_BODY_CLASSES: [&str; 3] = ["Floor", "Ceiling", "Roof"];

fn leaves_partial(diagnostic: &str) -> bool {
    !diagnostic.ends_with(crate::native_graphics_traversal::NESTED_DETAIL_FILTER_DIAGNOSTIC)
        && !diagnostic.ends_with(crate::native_graphics_traversal::VIEW_COMPONENT_DIAGNOSTIC)
}

/// Whether a wall, floor, ceiling or roof is drawn from its saved mesh rather
/// than its record's extrusion: where the fidelity asks for it (`asked`) and the
/// mesh decoded whole, with something to draw (Scenoptic lot 2b). Its faces
/// before the cut (`GraphicsMeshes::uncut_faces`) are not a fault of the decode.
fn draws_from_whole_mesh(asked: bool, meshes: &GraphicsMeshes) -> bool {
    asked && !meshes.primitives.is_empty() && partial_refusal(meshes).is_none()
}

/// Whether a wall's saved mesh failed to decode in a way that can leave out part
/// of the wall, so its quantities are not read from it (#1947): any diagnostic
/// [`leaves_partial`] counts but a view-resolved instance, which on every
/// measured wall leaves the wall's own solid whole (#2020). Bodies, beams and
/// columns keep [`partial_refusal`]'s wider test.
fn wall_mesh_partial(meshes: &GraphicsMeshes) -> bool {
    meshes.diagnostics.iter().any(|diagnostic| {
        leaves_partial(diagnostic)
            && !diagnostic
                .ends_with(crate::native_graphics_traversal::VIEW_RESOLVED_INSTANCE_DIAGNOSTIC)
    })
}

/// A decoder diagnostic as [`SAVED_MESH_REFUSAL_PROPERTY`] says it: without the
/// object it names (the text before its first `: `) and with its digits written
/// as `#`, so that two elements with the same fault say it alike.
fn diagnostic_kind(message: &str) -> String {
    let text = message.split_once(": ").map_or(message, |(_, rest)| rest);
    text.chars()
        .map(|c| if c.is_ascii_digit() { '#' } else { c })
        .collect()
}

/// What [`SAVED_MESH_REFUSAL_PROPERTY`] says of a mesh that did not decode
/// whole: [`SAVED_MESH_PARTIAL_PREFIX`] and the distinct kinds of the
/// diagnostics that left it partial, in order, joined by `; `. None where
/// [`is_partial`] is false.
fn partial_refusal(meshes: &GraphicsMeshes) -> Option<String> {
    let kinds: BTreeSet<String> = meshes
        .diagnostics
        .iter()
        .filter(|diagnostic| leaves_partial(diagnostic))
        .map(|diagnostic| diagnostic_kind(diagnostic))
        .collect();
    (!kinds.is_empty()).then(|| {
        format!(
            "{SAVED_MESH_PARTIAL_PREFIX}{}",
            kinds.into_iter().collect::<Vec<_>>().join("; ")
        )
    })
}

/// Whether an element of `ifc_type` with `properties` is drawn as a box that
/// the pass can replace with its saved mesh: its record's box, a beam's box
/// (RE-328), a family instance's box turned to its angle (RE-87) or a curtain
/// mullion's box along its own axes (RE-106, RE-421: 327 mullions of the BIM4LCA
/// timber office at permit, whose Revit solids have mitred ends), each a
/// stand-in for the mesh; and a roof's level block, whose record box holds the
/// reference surface and not the slope or thickness (#1612), whatever entity the
/// roof is exported as: a roof whose "Export to IFC As" says `IfcSlab` is the
/// same element with the same record box and the same mesh, and carries
/// [`REDIRECTED_ROOF_PROPERTY`] (#1713). A resolved
/// outline is the body of any other class (a floor's plan, a ceiling's).
fn is_replaceable_box(ifc_type: &str, properties: &[Property]) -> bool {
    let source = properties
        .iter()
        .find_map(|property| match &property.value {
            PropertyValue::Text(text) if property.name == "BodySource" => Some(text.as_str()),
            _ => None,
        });
    let profile_resolved = properties.iter().any(|property| {
        property.name == "ProfileResolved" && matches!(property.value, PropertyValue::Boolean(true))
    });
    let roof = ifc_type == "IFCROOF"
        || properties.iter().any(|property| {
            property.name == REDIRECTED_ROOF_PROPERTY
                && matches!(property.value, PropertyValue::Boolean(true))
        });
    matches!(
        source,
        Some(
            RECORD_BBOX_BODY_SOURCE
                | BEAM_BOX_BODY_SOURCE
                | INSTANCE_TURNED_BODY_SOURCE
                | INSTANCE_ORIENTED_BODY_SOURCE
        )
    ) && !(profile_resolved && !roof)
}

/// Say on each box body that no pass offered a saved mesh why none did
/// (#1645): `why` follows [`SAVED_MESH_NOT_OFFERED_PREFIX`]. Returns how many
/// elements it said it on.
pub fn note_not_offered(model: &mut IfcModel, why: &str) -> usize {
    let boxed: Vec<usize> = model
        .entities
        .iter()
        .enumerate()
        .filter_map(|(index, entity)| match entity {
            IfcEntity::BuildingElement {
                ifc_type,
                property_set: Some(set),
                ..
            } if is_replaceable_box(ifc_type, &set.properties) => Some(index),
            _ => None,
        })
        .collect();
    for &index in &boxed {
        note_refusal(
            model,
            index,
            format!("{SAVED_MESH_NOT_OFFERED_PREFIX}{why}"),
        );
    }
    boxed.len()
}

/// Say on the element at `index` why its box was not replaced by the mesh Revit
/// saved for it (#1645).
fn note_refusal(model: &mut IfcModel, index: usize, reason: String) {
    let Some(IfcEntity::BuildingElement {
        property_set: Some(set),
        ..
    }) = model.entities.get_mut(index)
    else {
        return;
    };
    set.properties
        .retain(|property| property.name != SAVED_MESH_REFUSAL_PROPERTY);
    set.properties.push(Property {
        name: SAVED_MESH_REFUSAL_PROPERTY.into(),
        value: PropertyValue::Text(reason),
    });
}

/// The vertices and triangles of `primitives`, in the frame of an element at
/// `origin` turned `rotation_radians`, feet.
fn local_mesh(
    primitives: &[Primitive],
    origin: [f64; 3],
    rotation_radians: Option<f64>,
) -> (Vec<[f64; 3]>, Vec<BrepTriangle>) {
    let (sin, cos) = (-rotation_radians.unwrap_or(0.0)).sin_cos();
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for primitive in primitives {
        let base = vertices.len() as u32;
        vertices.extend(primitive.vertices.iter().map(|p| {
            let (dx, dy) = (p[0] - origin[0], p[1] - origin[1]);
            [dx * cos - dy * sin, dx * sin + dy * cos, p[2] - origin[2]]
        }));
        triangles.extend(
            primitive
                .triangles
                .iter()
                .filter(|t| t.iter().all(|&v| (v as usize) < primitive.vertices.len()))
                .map(|t| BrepTriangle(base + t[0], base + t[1], base + t[2])),
        );
    }
    (vertices, triangles)
}

/// Releases on which a saved part's render style is read as a material's
/// ElementId (#2112): 2024, the release of the BIM4LCA files that measured it
/// (42,020 of the office's 42,068 door, window and light parts).
const DEFAULT_PART_STYLE_RELEASES: &[u32] = &[2024];

/// What the Saved mesh pass reads beyond what upstream measured on public
/// files. The default is upstream's behaviour, byte for byte; each switch is
/// off (or at its measured value) until a front end asks for it, so a
/// consumer that wants more fidelity opts in without changing the others'
/// output. [`SavedMeshFidelity::viewer`] is what the web viewer asks for.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SavedMeshFidelity {
    /// Read again at native detail 1 the planting and entourage candidates
    /// whose detail-3 graphics draw nothing, walking the shapes of their
    /// `GImposter` filters (RE-300); each body so drawn carries
    /// [`SAVED_MESH_DETAIL_PROPERTY`] = [`SAVED_MESH_DETAIL_COARSE`].
    pub rendered_content_coarse: bool,
    /// Read again at detail 3, walking the shapes of their `GImposter`
    /// filters, the planting and entourage candidates whose detail-3 graphics
    /// draw nothing, before any coarse reading: the shape Revit draws at Fine
    /// for rendered content is the mesh beside its imposter (a tree's
    /// silhouette, where detail 1 draws a crown and a trunk). A candidate this
    /// reading leaves empty goes on to the coarse one.
    pub rendered_content_fine: bool,
    /// Style every saved part of every element by its own material, opaque
    /// bodies included, not only the see-through parts of doors, windows and
    /// light fixtures (the parts' style is read on `part_style_releases`).
    pub part_materials_all: bool,
    /// Releases on which a saved part's render style is read as a material's
    /// ElementId. Defaults to the one release that measured it.
    pub part_style_releases: Vec<u32>,
    /// Coverage (0 to 1, on each axis) above which a partly decoded mesh
    /// replaces the box; `None` keeps the box whenever the mesh is partial
    /// (no effect yet).
    pub accept_partial_coverage: Option<f64>,
    /// Mesh the faces on a `HermiteSurf` with the fork's reader (RE-460),
    /// with the strict trim joins only (not the relaxed ones of
    /// `SavedMeshRecovery::SharedBoundary`), each face aiming at
    /// `HERMITE_TARGET_TRIANGLES_PER_FACE` (2,048) triangles with a chord of at
    /// most `HERMITE_MAX_CHORD` (0.032 ft), and kept above the target where that
    /// chord or the trim's own points ask more. Off, such a face is refused as an
    /// unsupported surface, as upstream does.
    pub hermite_surfaces: bool,
    /// Draw a wall from the mesh Revit saved for it wherever that mesh decodes
    /// whole, in place of the extrusion of its record: the mesh is the wall as
    /// Revit last drew it, cut by its openings and joins, slanted or bent as it
    /// is (Scenoptic lot 2b: 1,034 of Snowdon Towers Architectural's 1,078
    /// walls). Its IFC export would cut the openings a second time: viewer only.
    pub walls_from_saved_mesh: bool,
    /// Draw a floor, ceiling or roof from the mesh Revit saved for it wherever
    /// that mesh decodes whole, in place of the extrusion of its sketch outline:
    /// the mesh carries its shape edits (sloped or warped slabs), its openings
    /// and its joins (Scenoptic lot 2b). Viewer only, as for walls.
    pub slabs_from_saved_mesh: bool,
    /// Read the instances of the Site category (sculptures, benches,
    /// bollards) with the other products: no export of Revit's was scored for
    /// it, so the IFC export leaves them out (Scenoptic lot 2b).
    pub site_components: bool,
}

impl Default for SavedMeshFidelity {
    fn default() -> Self {
        Self {
            rendered_content_coarse: false,
            rendered_content_fine: false,
            part_materials_all: false,
            part_style_releases: DEFAULT_PART_STYLE_RELEASES.to_vec(),
            accept_partial_coverage: None,
            hermite_surfaces: false,
            walls_from_saved_mesh: false,
            slabs_from_saved_mesh: false,
            site_components: false,
        }
    }
}

impl SavedMeshFidelity {
    /// The settings the viewer's reader enables. Filled in as each switch
    /// gains an effect. The part style is read on 2024 and 2026, the releases
    /// where at least 99 % of the parts measured carry a `MaterialElem` style.
    #[must_use]
    pub fn viewer() -> Self {
        Self {
            rendered_content_coarse: true,
            rendered_content_fine: true,
            part_materials_all: true,
            part_style_releases: vec![2024, 2026],
            accept_partial_coverage: Some(0.8),
            hermite_surfaces: true,
            walls_from_saved_mesh: true,
            slabs_from_saved_mesh: true,
            site_components: true,
        }
    }
}

/// Each material's index in the model's materials, by its ElementId, where the
/// model holds a material of that name whose colour it read (#2112), as the glTF
/// writer takes a type's one material only where its colour was read.
fn part_style_materials(
    rf: &mut crate::RevitFile,
    model: &IfcModel,
    fidelity: &SavedMeshFidelity,
) -> BTreeMap<i64, usize> {
    let Some(release) = model
        .global_ids
        .revit_version
        .filter(|release| fidelity.part_style_releases.contains(release))
    else {
        return BTreeMap::new();
    };
    let Ok(records) = crate::elem_table::parse_records(rf) else {
        return BTreeMap::new();
    };
    let declared = crate::elem_table::declared_ids(&records);
    let Ok(names) = crate::partition_materials::scan_material_names(rf, release, &declared) else {
        return BTreeMap::new();
    };
    let by_name: BTreeMap<&str, usize> = model
        .materials
        .iter()
        .enumerate()
        .filter(|(_, m)| m.color_packed.is_some())
        .map(|(index, m)| (m.name.as_str(), index))
        .collect();
    names
        .iter()
        .filter_map(|(id, name)| Some((i64::from(*id), *by_name.get(name.as_str())?)))
        .collect()
}

/// The runs of a body's triangles part by part, as [`local_mesh`] lays them
/// out, a see-through part's run naming its material; with `all_parts`, every
/// part's run names its style's material (opaque ones too, a body of one style
/// giving one run) and the result is `None` only for a body with no triangles.
/// Otherwise `None` unless at least
/// one part is see-through and at least one is not, where one alpha for the
/// whole body would draw it all glass or none. An opaque part names no
/// material and keeps the element's: on the BIM4LCA files a door's opaque
/// parts name materials Revit's own export does not style that door with
/// (steel on 66 of the office's doors, pine on 11 of the housing's windows),
/// while every see-through part's name is one it does (RE-500, row 6).
fn part_material_runs(
    primitives: &[Primitive],
    styles: &BTreeMap<i64, usize>,
    materials: &[super::MaterialInfo],
    all_parts: bool,
) -> Option<Vec<super::PartRun>> {
    let runs: Vec<super::PartRun> = primitives
        .iter()
        .map(|primitive| {
            let count = primitive
                .triangles
                .iter()
                .filter(|t| t.iter().all(|&v| (v as usize) < primitive.vertices.len()))
                .count();
            super::PartRun {
                triangles: count,
                material_index: styles.get(&primitive.render_style_id).copied(),
            }
        })
        .filter(|run| run.triangles > 0)
        .collect();
    // See-through as the glTF writer draws it: an alpha below 1 in f32, so that a
    // transparency of 2.35e-38 (the "Render Material" ones) is opaque.
    let clear = |run: &super::PartRun| {
        run.material_index
            .and_then(|index| materials.get(index)?.transparency)
            .is_some_and(|t| t.is_finite() && ((1.0 - t.clamp(0.0, 1.0)) as f32) < 1.0)
    };
    if all_parts {
        // Every part keeps its own style's material, see-through or not; a part
        // whose style names no material read keeps the element's.
        return (!runs.is_empty()).then_some(runs);
    }
    if !(runs.iter().any(clear) && !runs.iter().all(clear)) {
        return None;
    }
    Some(
        runs.into_iter()
            .map(|run| super::PartRun {
                material_index: if clear(&run) {
                    run.material_index
                } else {
                    None
                },
                ..run
            })
            .collect(),
    )
}

/// Which bounding-box bodies [`attach_scoped_with_control`] replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SavedMeshScope {
    /// Every element drawn as its record's box: the default on Revit 2023 to
    /// 2027 ([`default_scope`]), and `rvt-ifc --saved-meshes` on any release.
    All,
    /// Doors and windows only, which `rvt-ifc` and `rvt-gltf` drew by default
    /// before #1191. No switch selects it now; a caller of the library asks
    /// for it with [`attach_scoped_with_control`].
    DoorsAndWindows,
}

impl SavedMeshScope {
    fn includes(self, ifc_type: &str) -> bool {
        match self {
            Self::All => true,
            Self::DoorsAndWindows => matches!(ifc_type, "IFCDOOR" | "IFCWINDOW"),
        }
    }
}

/// The bodies drawn from saved graphics by default, by `rvt-ifc`, `rvt-gltf`,
/// the Python package and the viewer alike: every boxed element on Revit 2023
/// to 2027, the releases whose saved graphics are read, and none on any
/// other release.
pub fn default_scope(rf: &mut crate::RevitFile) -> Option<SavedMeshScope> {
    let release = rf.basic_file_info().ok()?.version;
    (2023..=2027)
        .contains(&release)
        .then_some(SavedMeshScope::All)
}

#[cfg(not(feature = "unstable-research"))]
use crate::native_saved_mesh::recovery::SavedMeshRecovery;
#[cfg(feature = "unstable-research")]
pub use crate::native_saved_mesh::recovery::SavedMeshRecovery;

/// Resource limits for reading Saved graphics when attaching meshes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedMeshLimits {
    max_graph_values: NonZeroUsize,
}

impl Default for SavedMeshLimits {
    fn default() -> Self {
        Self {
            max_graph_values: NonZeroUsize::new(1_000_000).unwrap(),
        }
    }
}

impl SavedMeshLimits {
    /// Set the maximum number of field values read from one Saved graphics
    /// graph. A graph beyond the limit remains unavailable to the attach pass.
    /// The object, depth, and file budgets do not depend on this setting.
    pub fn with_max_graph_values(mut self, maximum: NonZeroUsize) -> Self {
        self.max_graph_values = maximum;
        self
    }
}

/// Replace each bounding-box body with the element's saved mesh, where the
/// file holds one and all of it decodes.
pub fn attach(rf: &mut crate::RevitFile, model: &mut IfcModel) -> anyhow::Result<SavedMeshReport> {
    attach_with_control(rf, model, &crate::control::WalkerControl::default())
}

/// Same as [`attach`], reading the saved graphics through
/// `research::native_saved_scene::extract_at_detail_with_control`.
pub fn attach_with_control(
    rf: &mut crate::RevitFile,
    model: &mut IfcModel,
    control: &crate::control::WalkerControl,
) -> anyhow::Result<SavedMeshReport> {
    attach_scoped_with_control(rf, model, SavedMeshScope::All, control)
}

/// Same as [`attach_with_control`], for the bodies `scope` names only, and
/// for the walls that embed a curtain wall whatever the scope (see the
/// module).
pub fn attach_scoped_with_control(
    rf: &mut crate::RevitFile,
    model: &mut IfcModel,
    scope: SavedMeshScope,
    control: &crate::control::WalkerControl,
) -> anyhow::Result<SavedMeshReport> {
    attach_scoped_with_limits_and_control(rf, model, scope, SavedMeshLimits::default(), control)
}

/// Same as [`attach_scoped_with_control`], with a caller-supplied Saved
/// graphics resource limit. A graph that does not fit keeps the normal
/// per-element Saved refusal and fallback.
pub fn attach_scoped_with_limits_and_control(
    rf: &mut crate::RevitFile,
    model: &mut IfcModel,
    scope: SavedMeshScope,
    limits: SavedMeshLimits,
    control: &crate::control::WalkerControl,
) -> anyhow::Result<SavedMeshReport> {
    attach_impl(
        rf,
        model,
        scope,
        limits,
        None,
        &SavedMeshFidelity::default(),
        control,
    )
}

/// Same as [`attach_scoped_with_limits_and_control`], with the fidelity
/// switches of [`SavedMeshFidelity`].
pub fn attach_scoped_with_fidelity_and_control(
    rf: &mut crate::RevitFile,
    model: &mut IfcModel,
    scope: SavedMeshScope,
    limits: SavedMeshLimits,
    fidelity: &SavedMeshFidelity,
    control: &crate::control::WalkerControl,
) -> anyhow::Result<SavedMeshReport> {
    attach_impl(rf, model, scope, limits, None, fidelity, control)
}

/// Attach Saved meshes with an explicit experimental recovery policy.
/// Available with `unstable-research`. The policy overrides the five Hermite
/// trim and shared-edge environment switches and `RVT_AGREEING_STRIP_PLAN`
/// on the threads doing the meshing. Only
/// [`SavedMeshRecovery::SharedBoundaryWithAgreeingStrip`] enables the strip
/// planner for an explicit request.
/// Graph limits, cancellation, progress reporting, and other meshing controls
/// work as in [`attach_scoped_with_limits_and_control`].
#[cfg(feature = "unstable-research")]
pub fn attach_scoped_with_limits_recovery_and_control(
    rf: &mut crate::RevitFile,
    model: &mut IfcModel,
    scope: SavedMeshScope,
    limits: SavedMeshLimits,
    recovery: SavedMeshRecovery,
    control: &crate::control::WalkerControl,
) -> anyhow::Result<SavedMeshReport> {
    attach_impl(
        rf,
        model,
        scope,
        limits,
        Some(recovery),
        &SavedMeshFidelity::default(),
        control,
    )
}

fn attach_impl(
    rf: &mut crate::RevitFile,
    model: &mut IfcModel,
    scope: SavedMeshScope,
    limits: SavedMeshLimits,
    recovery: Option<SavedMeshRecovery>,
    fidelity: &SavedMeshFidelity,
    control: &crate::control::WalkerControl,
) -> anyhow::Result<SavedMeshReport> {
    let mut report = SavedMeshReport::default();
    // Read the source record's category, never the possibly overridden IFC class.
    // An attach without a production walk cannot qualify a collapsed body.
    let categories = rf.walked_builtin_categories();

    let mut by_id: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    // A stair or curtain wall is drawn by its parts; its own saved graphics
    // would draw it twice. A ramp is not: its body is drawn on the ramp here,
    // and a container ramp's moves to its flight afterwards (#2007), beside the
    // railings that are its other parts (#1988).
    let wholes: BTreeSet<usize> = model
        .entities
        .iter()
        .filter_map(|entity| match entity {
            IfcEntity::Aggregate { whole, .. } => Some(*whole),
            _ => None,
        })
        .filter(|&whole| {
            !matches!(
                model.entities.get(whole),
                Some(IfcEntity::BuildingElement { ifc_type, .. }) if ifc_type == "IFCRAMP"
            )
        })
        .collect();
    // #1645: why each box that keeps its box does; a box the pass does not take
    // as a candidate says so before it looks at any saved graphics.
    let mut refusals: Vec<(usize, String)> = Vec::new();
    for (index, entity) in model.entities.iter().enumerate() {
        let IfcEntity::BuildingElement {
            ifc_type,
            type_guid,
            property_set: Some(set),
            location_feet,
            ..
        } = entity
        else {
            continue;
        };
        // On Snowdon Towers Electrical 116 of 130 receptacles, outlets, conduit
        // elbows and pendants drawn as a turned box have a whole saved mesh.
        if !is_replaceable_box(ifc_type, &set.properties) {
            continue;
        }
        let id = type_guid.as_deref().and_then(|tag| tag.parse::<u64>().ok());
        let not_taken = if wholes.contains(&index) {
            Some("whole_drawn_by_its_parts")
        } else if location_feet.is_none() {
            Some("no_location")
        } else if id.is_none() {
            Some("no_element_id")
        } else if !scope.includes(ifc_type) {
            Some("class_not_in_scope")
        } else {
            None
        };
        match (id, not_taken) {
            (Some(id), None) => {
                report.candidates += 1;
                by_id.entry(id).or_default().push(index);
            }
            (_, Some(why)) => {
                refusals.push((index, format!("{SAVED_MESH_NOT_CANDIDATE_PREFIX}{why}")));
            }
            (None, None) => {}
        }
    }
    // RE-388: the walls whose quantities their saved mesh gives, whether or not
    // the wall's own body is drawn from it.
    let mut walls: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, entity) in model.entities.iter().enumerate() {
        if wholes.contains(&index) {
            continue;
        }
        let IfcEntity::BuildingElement {
            ifc_type,
            type_guid: Some(tag),
            ..
        } = entity
        else {
            continue;
        };
        if !matches!(ifc_type.as_str(), "IFCWALL" | "IFCWALLSTANDARDCASE")
            || !scope.includes(ifc_type)
        {
            continue;
        }
        if let Ok(id) = tag.parse::<u64>() {
            walls.entry(id).or_default().push(index);
        }
    }
    // Lot 2b: the floors, ceilings and roofs no other rule takes, drawn from
    // their whole saved mesh where the viewer asks. A Tag carried by several
    // entities (a slab's pieces) is left as it is.
    let mut slab_bodies: BTreeMap<u64, usize> = BTreeMap::new();
    if fidelity.slabs_from_saved_mesh {
        let mut shared: BTreeSet<u64> = BTreeSet::new();
        for (index, entity) in model.entities.iter().enumerate() {
            if wholes.contains(&index) {
                continue;
            }
            let IfcEntity::BuildingElement {
                ifc_type,
                type_guid: Some(tag),
                property_set: Some(set),
                location_feet: Some(_),
                ..
            } = entity
            else {
                continue;
            };
            if !SLAB_BODY_CLASSES
                .iter()
                .any(|class| has_text_property(set, "RevitClass", class))
                || !scope.includes(ifc_type)
            {
                continue;
            }
            let Ok(id) = tag.parse::<u64>() else {
                continue;
            };
            if by_id.contains_key(&id) || shared.contains(&id) {
                continue;
            }
            if slab_bodies.insert(id, index).is_some() {
                slab_bodies.remove(&id);
                shared.insert(id);
            }
        }
    }
    // RE-423: the beams drawn along their location line, whose base quantities
    // their saved mesh gives, whether or not the beam's own body is drawn from
    // it: that body is the extrusion of a resolved section and stays so, as a
    // wall's does.
    let mut beam_lines: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, entity) in model.entities.iter().enumerate() {
        if wholes.contains(&index) {
            continue;
        }
        let IfcEntity::BuildingElement {
            ifc_type,
            type_guid: Some(tag),
            property_set: Some(set),
            ..
        } = entity
        else {
            continue;
        };
        let along_its_line = set.properties.iter().any(|property| {
            property.name == "BodySource"
                && matches!(&property.value, PropertyValue::Text(text) if text == BEAM_AXIS_BODY_SOURCE)
        });
        if !ifc_type.eq_ignore_ascii_case("IFCBEAM") || !along_its_line || !scope.includes(ifc_type)
        {
            continue;
        }
        if let Ok(id) = tag.parse::<u64>() {
            beam_lines.entry(id).or_default().push(index);
        }
    }
    // RE-425: the columns whose body is the rectangle their type's section gives
    // over the record's height (a resolved profile, which the pass leaves alone:
    // `is_replaceable_box`), whose base quantities their saved mesh gives all the
    // same. That body is Revit's own form for a plain section and stays so, as a
    // beam's does, unless the mesh shows another section (#1710).
    let mut column_rectangles: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, entity) in model.entities.iter().enumerate() {
        if wholes.contains(&index) {
            continue;
        }
        let IfcEntity::BuildingElement {
            ifc_type,
            type_guid: Some(tag),
            property_set: Some(set),
            ..
        } = entity
        else {
            continue;
        };
        let boxed = set.properties.iter().any(|property| {
            property.name == "BodySource"
                && matches!(&property.value, PropertyValue::Text(source) if source == RECORD_BBOX_BODY_SOURCE)
        });
        let resolved = set.properties.iter().any(|property| {
            property.name == "ProfileResolved"
                && matches!(property.value, PropertyValue::Boolean(true))
        });
        if !ifc_type.eq_ignore_ascii_case("IFCCOLUMN")
            || !resolved
            || !boxed
            || !scope.includes(ifc_type)
        {
            continue;
        }
        if let Ok(id) = tag.parse::<u64>() {
            column_rectangles.entry(id).or_default().push(index);
        }
    }
    // #1209: the ceilings with no `GrossArea`, which their saved mesh's face
    // gives where it is one piece, and the family instances Revit writes as
    // coverings (`ROOFING` units), which it gives where the mesh is one part.
    let ceilings = coverings_without_area(model, &wholes, scope, "Ceiling");
    let instances = coverings_without_area(model, &wholes, scope, "FamilyInstance");
    let hosts = match embed_hosts(rf, model, &by_id) {
        Ok(hosts) => hosts,
        Err(error) => {
            report.embed_error = Some(error);
            BTreeMap::new()
        }
    };
    report.embed_hosts = hosts.len();
    if by_id.is_empty()
        && hosts.is_empty()
        && walls.is_empty()
        && slab_bodies.is_empty()
        && beam_lines.is_empty()
        && column_rectangles.is_empty()
        && ceilings.is_empty()
        && instances.is_empty()
    {
        for (index, reason) in refusals {
            note_refusal(model, index, reason);
        }
        return Ok(report);
    }
    let options = crate::native_document::Options {
        selected_ids: by_id
            .keys()
            .chain(hosts.keys())
            .chain(walls.keys())
            .chain(slab_bodies.keys())
            .chain(beam_lines.keys())
            .chain(column_rectangles.keys())
            .chain(ceilings.keys())
            .chain(instances.keys())
            .copied()
            .collect::<BTreeSet<_>>(),
        max_graph_values: limits.max_graph_values.get(),
        max_graph_objects: 1_000_000,
        value_source: Some("saved_graphics"),
        ..Default::default()
    };
    // RE-387: the volume of each body drawn from a mesh of flat faces.
    let mut volumes: Vec<(usize, f64)> = Vec::new();
    // RE-418, RE-404: each curtain mullion's mesh read as a prism along its own axis.
    let mut members: Vec<MemberMesh> = Vec::new();
    // RE-418: the axis each curtain mullion runs along, by ElementId, in the model's frame.
    let mullion_axes = rf.mullion_axes();
    // RE-404: the end faces each curtain mullion's solid keeps, by ElementId.
    let kept_ends = rf.mullion_kept_ends();
    // RE-423: what each beam's mesh gives of its base quantities.
    let mut beams: Vec<(usize, BeamQuantities)> = Vec::new();
    // RE-424: what each column's mesh gives of its base quantities.
    let mut columns: Vec<(usize, ColumnQuantities)> = Vec::new();
    // RE-416: the volume of each column's mesh, whatever its faces.
    let mut column_volumes: Vec<(usize, f64)> = Vec::new();
    // #1801: the height of each column's mesh, whatever its faces.
    let mut column_heights: Vec<(usize, f64)> = Vec::new();
    // RE-388: what the mesh of each wall gives of its quantities.
    let mut wall_quantities: Vec<(usize, WallMeshQuantities)> = Vec::new();
    // #1046: what a wall's mesh needs besides itself to be read as a vertical
    // prism less the openings rvt-rs cuts in it, the wall's own axes and the
    // boxes of those openings, and whether its base is joined to a roof, floor
    // or footing, which takes the areas away.
    let wall_openings = wall_frame_and_openings(model);
    let wall_ids: BTreeSet<u64> = walls.keys().copied().collect();
    let no_base_join =
        crate::native_wall_cuts::walls_with_no_base_join(rf, &wall_ids).unwrap_or_default();
    // RE-396: the width of each curtain panel drawn from a mesh that is a vertical box.
    let mut plate_widths: Vec<(usize, f64)> = Vec::new();
    // #1209: the area of each covering's one-piece saved face.
    let mut covering_areas: Vec<(usize, f64)> = Vec::new();
    // #1645: the candidates the scene held graphics for.
    let mut seen: BTreeSet<u64> = BTreeSet::new();
    // #2112: each saved part's render style is a material's ElementId; its
    // transparency is that material's, as the model read it by name.
    let style_materials = part_style_materials(rf, model, fidelity);
    let part_material_info = model.materials.clone();
    let mut part_runs: Vec<(usize, Vec<super::PartRun>)> = Vec::new();
    // The planting and entourage candidates (rendered content: trees, shrubs,
    // people) whose detail-3 graphics draw nothing, read again at detail 1
    // when `rendered_content_coarse` asks for them. On Snowdon Towers
    // Architectural 2026 all 127 have no detail-3 primitive: a tree's shapes
    // sit under detail-level filters that reject level 3, a person's under a
    // `GImposter` filter (RE-300), and both decode at detail 1.
    let coarse_retry = std::cell::RefCell::new(BTreeSet::<u64>::new());
    // One element's placement, shared by the detail-3 pass and the coarse
    // pass (`coarse`), so an element the coarse pass draws is drawn exactly
    // as any other and keeps no refusal from the first.
    let mut place = |element: crate::native_saved_scene::SavedElement,
                     coarse: bool|
     -> anyhow::Result<()> {
        if by_id.contains_key(&element.identity.element_id) {
            seen.insert(element.identity.element_id);
        }
        let category = u32::try_from(element.identity.element_id)
            .ok()
            .and_then(|id| categories.get(&id).copied().flatten());
        if !coarse
            && (fidelity.rendered_content_coarse || fidelity.rendered_content_fine)
            && element.meshes.primitives.is_empty()
            && by_id.contains_key(&element.identity.element_id)
            && !hosts.contains_key(&element.identity.element_id)
            && matches!(
                category,
                Some(
                    crate::partition_element_records::OST_PLANTING
                        | crate::partition_element_records::OST_ENTOURAGE
                )
            )
        {
            // No refusal noted yet: the coarse pass notes its own.
            coarse_retry
                .borrow_mut()
                .insert(element.identity.element_id);
            return Ok(());
        }
        if element.meshes.has_collapsed_ruled_profile
            && category != Some(crate::partition_element_records::OST_DUCT_FITTING)
        {
            // Preserve an existing decoder refusal for a body already partial.
            // Complete bodies outside the measured category keep their boxes;
            // their meshes must not supply quantities or raised wall bodies either.
            let reason = partial_refusal(&element.meshes)
                .unwrap_or_else(|| COLLAPSED_RULED_CATEGORY_REFUSAL.into());
            if let Some(indices) = by_id.get(&element.identity.element_id) {
                report.partial += indices.len();
                refusals.extend(indices.iter().map(|index| (*index, reason.clone())));
            }
            if let Some(&index) = hosts.get(&element.identity.element_id) {
                report.embed_partial += 1;
                refusals.push((index, reason));
            }
            return Ok(());
        }
        let mut wall_body: Option<usize> = None;
        if let Some([index]) = walls.get(&element.identity.element_id).map(Vec::as_slice) {
            // Lot 2b: the wall drawn from its whole mesh, where the viewer asks.
            if draws_from_whole_mesh(fidelity.walls_from_saved_mesh, &element.meshes) {
                report.candidates += 1;
                wall_body = Some(*index);
            }
            let held = wall_openings.get(index);
            let frame = held.map_or(WallFrame { turn: 0.0 }, |held| held.frame);
            let boxes: &[OpeningBox] = held.map_or(&[], |held| held.boxes.as_slice());
            // A mesh that decoded only in part can still hold one closed
            // solid (another of its solids is what failed), and its
            // quantities would be that solid's alone: refused, as a
            // beam's and a column's are (#1947), unless all that failed is
            // a view-resolved instance (#2020).
            let found = (!wall_mesh_partial(&element.meshes))
                .then(|| {
                    wall_mesh_quantities(
                        &element.meshes.primitives,
                        &frame,
                        boxes,
                        !no_base_join.contains(&element.identity.element_id),
                    )
                })
                .flatten();
            if let Some(found) = found {
                wall_quantities.push((*index, found));
            }
        }
        let mut mesh_body: Option<[usize; 1]> = wall_body.map(|index| [index]);
        // Lot 2b: a floor, ceiling or roof drawn from its whole mesh.
        if let Some(&index) = slab_bodies.get(&element.identity.element_id) {
            if draws_from_whole_mesh(fidelity.slabs_from_saved_mesh, &element.meshes) {
                report.candidates += 1;
                mesh_body = Some([index]);
            }
        }
        if let Some([index]) = beam_lines
            .get(&element.identity.element_id)
            .map(Vec::as_slice)
        {
            let whole = partial_refusal(&element.meshes).is_none();
            // #2158: a body many times the beam's own mesh across its line
            // is a record box that holds more than the beam: drawn from its
            // mesh, as a box is.
            if whole && box_section_holds_more(&model.entities[*index], &element.meshes.primitives)
            {
                report.candidates += 1;
                mesh_body = Some([*index]);
            } else if let Some(found) = whole
                .then(|| beam_mesh_quantities(&element.meshes.primitives))
                .flatten()
            {
                beams.push((*index, found));
            }
        }
        // #1710: a column whose mesh is a vertical prism of another section
        // than its type's rectangle is drawn from its mesh, as a box is.
        if let Some([index]) = column_rectangles
            .get(&element.identity.element_id)
            .map(Vec::as_slice)
        {
            let found = partial_refusal(&element.meshes)
                .is_none()
                .then(|| column_mesh_quantities(&element.meshes.primitives))
                .flatten();
            if let Some(found) = found {
                if section_not_rectangle(&model.entities[*index], found.cross_section_area) {
                    report.candidates += 1;
                    mesh_body = Some([*index]);
                } else {
                    columns.push((*index, found));
                }
            }
        }
        if let Some(&index) = ceilings
            .get(&element.identity.element_id)
            .and_then(|indices| indices.first())
        {
            let primitives = &element.meshes.primitives;
            let found = partial_refusal(&element.meshes)
                .is_none()
                .then(|| {
                    one_piece_face_area(primitives).or_else(|| first_piece_face_area(primitives))
                })
                .flatten();
            if let Some(area) = found {
                covering_areas.push((index, area));
            }
        }
        if let Some([index]) = instances
            .get(&element.identity.element_id)
            .map(Vec::as_slice)
        {
            let found = (partial_refusal(&element.meshes).is_none()
                && one_part(&element.meshes.primitives))
            .then(|| one_piece_face_area(&element.meshes.primitives))
            .flatten();
            if let Some(area) = found {
                covering_areas.push((*index, area));
            }
        }
        // A wall that embeds a curtain wall is drawn from its whole mesh too
        // where the viewer asks: the mesh is already less the curtain wall.
        if let Some(&index) = hosts
            .get(&element.identity.element_id)
            .filter(|&&index| wall_body != Some(index))
        {
            raise_embed_host(model, index, &element.meshes, &mut report);
            return Ok(());
        }
        let indices: &[usize] = match &mesh_body {
            Some(index) => index,
            None => match by_id.get(&element.identity.element_id) {
                Some(indices) => indices,
                None => return Ok(()),
            },
        };
        // A Tag carried by several entities (a slab's pieces) is ambiguous:
        // leave them as they are.
        let [index] = indices else {
            refusals.extend(
                indices
                    .iter()
                    .map(|index| (*index, SAVED_MESH_ELEMENT_ID_SHARED.to_string())),
            );
            return Ok(());
        };
        let primitives = &element.meshes.primitives;
        let partial = partial_refusal(&element.meshes);
        if primitives.is_empty() {
            refusals.push((
                *index,
                partial.unwrap_or_else(|| SAVED_MESH_NO_MESH.to_string()),
            ));
            return Ok(());
        }
        // A partial mesh that covers the element's box is drawn as a whole
        // one is, and says why it was partial rather than refused.
        let mut accepted_partial = None;
        if let Some(partial) = partial {
            let covers = fidelity.accept_partial_coverage.is_some_and(|ratio| {
                partial_covers_box(&model.entities[*index], primitives, ratio)
            });
            if !covers {
                report.partial += 1;
                refusals.push((*index, partial));
                return Ok(());
            }
            accepted_partial = Some(partial);
        }
        let IfcEntity::BuildingElement {
            ifc_type,
            location_feet: Some(origin),
            rotation_radians,
            solid_shape,
            property_set: Some(set),
            ..
        } = &mut model.entities[*index]
        else {
            return Ok(());
        };
        let (vertices, triangles) = local_mesh(primitives, *origin, *rotation_radians);
        if triangles.is_empty() {
            refusals.push((*index, SAVED_MESH_NO_TRIANGLES.to_string()));
            return Ok(());
        }
        let has_parts = fidelity.part_materials_all
            || matches!(
                ifc_type.to_ascii_uppercase().as_str(),
                "IFCDOOR" | "IFCWINDOW" | "IFCLIGHTFIXTURE"
            );
        if let Some(runs) = has_parts
            .then(|| {
                part_material_runs(
                    primitives,
                    &style_materials,
                    &part_material_info,
                    fidelity.part_materials_all,
                )
            })
            .flatten()
        {
            part_runs.push((*index, runs));
        }
        let BodyQuantities {
            volume,
            plate_width,
            column_volume,
            column_height,
        } = body_quantities(
            ifc_type,
            primitives,
            &vertices,
            &triangles,
            *origin,
            accepted_partial.is_some(),
        );
        // RE-418: the mullion's own axis, from its record, turned into the
        // element's frame as its mesh is.
        let member = volume
            .filter(|_| ifc_type.eq_ignore_ascii_case("IFCMEMBER"))
            .and_then(|_| {
                let id = u32::try_from(element.identity.element_id).ok()?;
                let axis = *mullion_axes.as_deref()?.get(&id)?;
                let turn = (*rotation_radians).unwrap_or(0.0);
                let (sin, cos) = (-turn).sin_cos();
                let local = [
                    axis[0] * cos - axis[1] * sin,
                    axis[0] * sin + axis[1] * cos,
                    axis[2],
                ];
                let prism = prism_along(&vertices, &triangles, local)?;
                // The end faces' centres in the model's frame, where mullions
                // are compared with one another.
                let (sin, cos) = turn.sin_cos();
                let world = |p: [f64; 3]| {
                    [
                        origin[0] + p[0] * cos - p[1] * sin,
                        origin[1] + p[0] * sin + p[1] * cos,
                        origin[2] + p[2],
                    ]
                };
                let placed = Placed {
                    axis,
                    ends: prism.ends.map(|end| world(end.centre)),
                    areas: prism.ends.map(|end| end.area),
                };
                let kept = kept_ends.as_deref().and_then(|kept| kept.get(&id).copied());
                Some(MemberMesh {
                    index: *index,
                    kept,
                    prism,
                    placed,
                })
            });
        // RE-423: a beam's mesh, where it is a closed solid of flat faces, as
        // the prism Revit's export extrudes its profile into.
        let beam = volume
            .filter(|_| ifc_type.eq_ignore_ascii_case("IFCBEAM"))
            .and_then(|_| beam_quantities(&vertices, &triangles));
        // RE-424: a column's mesh, where it is a closed solid of flat faces, as
        // the vertical prism Revit's export extrudes its profile into.
        let column = volume
            .filter(|_| ifc_type.eq_ignore_ascii_case("IFCCOLUMN"))
            .and_then(|_| column_quantities(&vertices, &triangles));
        let triangle_count = triangles.len();
        *solid_shape = Some(SolidShape::TriangulatedFaceSet {
            vertices_feet: vertices,
            triangles,
        });
        if let Some(volume) = volume {
            volumes.push((*index, volume));
        }
        if let Some(member) = member {
            members.push(member);
        }
        if let Some(beam) = beam {
            beams.push((*index, beam));
        }
        if let Some(column) = column {
            columns.push((*index, column));
        }
        if let Some(volume) = column_volume {
            column_volumes.push((*index, volume));
        }
        if let Some(height) = column_height {
            column_heights.push((*index, height));
        }
        if let Some(width) = plate_width {
            plate_widths.push((*index, width));
        }
        mark_saved_body(&mut report, set, triangle_count, accepted_partial, coarse);
        Ok(())
    };
    // Each element is taken as it is meshed and its decoded graphs freed with
    // its batch of shared symbols, rather than all held until the last one is
    // meshed (#1075).
    crate::native_saved_scene::extract_in_batches_with_recovery(
        rf,
        &options,
        3,
        control,
        recovery,
        false,
        fidelity.hermite_surfaces,
        |element| place(element, false),
    )?;
    // Lot 2b: the candidates read again at detail 3 with their imposters'
    // shapes; one this reading leaves empty is set aside again by `place` for
    // the coarse reading, as is every candidate it does not reach.
    let fine_ids = coarse_retry.take();
    if fidelity.rendered_content_fine && !fine_ids.is_empty() {
        let fine_options = crate::native_document::Options {
            selected_ids: fine_ids.clone(),
            ..options.clone()
        };
        let mut visited = BTreeSet::new();
        let fine = crate::native_saved_scene::extract_in_batches_with_recovery(
            rf,
            &fine_options,
            3,
            control,
            recovery,
            true,
            fidelity.hermite_surfaces,
            |element| {
                visited.insert(element.identity.element_id);
                place(element, false)
            },
        );
        if let Err(error) = fine {
            let cancelled = control.check().is_err()
                || matches!(
                    error.downcast_ref::<crate::Error>(),
                    Some(crate::Error::Cancelled)
                );
            if cancelled {
                return Err(error);
            }
        }
        coarse_retry
            .borrow_mut()
            .extend(fine_ids.difference(&visited).copied());
    } else {
        coarse_retry.borrow_mut().extend(fine_ids);
    }
    let mut coarse_ids = coarse_retry.take();
    // Without the coarse reading, the candidates left keep their boxes as at
    // detail 3 (no primitive).
    let unread = if fidelity.rendered_content_coarse {
        BTreeSet::new()
    } else {
        std::mem::take(&mut coarse_ids)
    };
    if !coarse_ids.is_empty() {
        let coarse_options = crate::native_document::Options {
            selected_ids: coarse_ids.clone(),
            ..options.clone()
        };
        let mut visited = BTreeSet::new();
        let coarse = crate::native_saved_scene::extract_in_batches_with_recovery(
            rf,
            &coarse_options,
            1,
            control,
            recovery,
            true,
            fidelity.hermite_surfaces,
            |element| {
                visited.insert(element.identity.element_id);
                place(element, true)
            },
        );
        let mut failure = None;
        if let Err(error) = coarse {
            // A cancellation ends the attach as the first pass's does. Any
            // other failure of this optional pass leaves the first pass's
            // bodies as they are and the export goes on; the coarse candidates
            // it did not reach keep their boxes and say why.
            let cancelled = control.check().is_err()
                || matches!(
                    error.downcast_ref::<crate::Error>(),
                    Some(crate::Error::Cancelled)
                );
            if cancelled {
                return Err(error);
            }
            failure = Some(format!("{error:#}"));
        }
        // A candidate the coarse pass never handed back is refused as it was
        // at detail 3 (no primitive), or with the error that stopped the pass.
        let reason = coarse_unreached_reason(failure.as_deref());
        for id in coarse_ids.difference(&visited) {
            if let Some(indices) = by_id.get(id) {
                refusals.extend(indices.iter().map(|index| (*index, reason.clone())));
            }
        }
    }
    for id in &unread {
        if let Some(indices) = by_id.get(id) {
            refusals.extend(
                indices
                    .iter()
                    .map(|index| (*index, SAVED_MESH_NO_MESH.to_string())),
            );
        }
    }
    drop_column_box_quantities(model, &column_volumes);
    shorten_column_box_lengths(model, &column_heights);
    model.part_materials.extend(part_runs);
    let moved = add_mesh_volumes(model, &volumes, &members);
    follow_mesh_span(model, &moved);
    add_mullion_surface_areas(model, &members);
    add_beam_quantities(model, &mut beams);
    add_column_quantities(model, &mut columns);
    add_wall_quantities(model, &wall_quantities);
    add_plate_widths(model, &plate_widths);
    add_covering_areas(model, &covering_areas);
    // #1645: a candidate the scene held no graphics for keeps its box too.
    for (id, indices) in &by_id {
        if !seen.contains(id) {
            refusals.extend(
                indices
                    .iter()
                    .map(|index| (*index, SAVED_MESH_NO_GRAPHICS.to_string())),
            );
        }
    }
    for (index, reason) in refusals {
        note_refusal(model, index, reason);
    }
    Ok(report)
}

/// Why a candidate of the coarse pass that the pass never handed back keeps
/// its box: [`SAVED_MESH_NO_MESH`] as at detail 3, or, where the pass stopped
/// on `failure`, [`SAVED_MESH_COARSE_FAILED_PREFIX`] and that error.
fn coarse_unreached_reason(failure: Option<&str>) -> String {
    match failure {
        Some(error) => format!("{SAVED_MESH_COARSE_FAILED_PREFIX}{error}"),
        None => SAVED_MESH_NO_MESH.to_string(),
    }
}

/// What a saved mesh gives of its element's body besides its shape: the
/// volume of a closed mesh of flat faces, a curtain panel's width, a column's
/// volume and height. The beam, column and mullion readings follow `volume`.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct BodyQuantities {
    volume: Option<f64>,
    plate_width: Option<f64>,
    column_volume: Option<f64>,
    column_height: Option<f64>,
}

/// The [`BodyQuantities`] of an element of `ifc_type` drawn from `primitives`
/// (`vertices` and `triangles` in its frame, at `origin`). A `partial` mesh,
/// accepted because it covers the element's box, gives none: what it left out
/// would be missing from them.
fn body_quantities(
    ifc_type: &str,
    primitives: &[Primitive],
    vertices: &[[f64; 3]],
    triangles: &[BrepTriangle],
    origin: [f64; 3],
    partial: bool,
) -> BodyQuantities {
    if partial {
        return BodyQuantities::default();
    }
    let volume = all_faces_flat(primitives)
        .then(|| closed_mesh_volume(vertices, triangles))
        .flatten();
    let plate_width = volume
        .filter(|_| ifc_type.eq_ignore_ascii_case("IFCPLATE"))
        .and_then(|volume| box_plan_width(vertices, triangles, volume));
    let column = ifc_type.eq_ignore_ascii_case("IFCCOLUMN");
    let column_volume = column
        .then(|| oriented_mesh_volume(primitives, origin))
        .flatten();
    let column_height = column
        .then(|| {
            let (low, high) = vertices
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
                    (low.min(v[2]), high.max(v[2]))
                });
            high - low
        })
        .filter(|height| height.is_finite() && *height > 0.0);
    BodyQuantities {
        volume,
        plate_width,
        column_volume,
        column_height,
    }
}

/// Count in `report` the body drawn from a saved mesh of `triangles`
/// triangles and say so on its `set`: its `BodySource`, the partial mesh's
/// reason where `accepted_partial` is one (and no refusal), and the coarse
/// detail it was read at (`coarse`). What described its box goes.
fn mark_saved_body(
    report: &mut SavedMeshReport,
    set: &mut PropertySet,
    triangles: usize,
    accepted_partial: Option<String>,
    coarse: bool,
) {
    report.replaced += 1;
    if accepted_partial.is_some() {
        report.partial_accepted += 1;
    }
    report.triangles += triangles;
    for property in &mut set.properties {
        if property.name == "BodySource" {
            let source = if accepted_partial.is_some() {
                SAVED_MESH_PARTIAL_BODY_SOURCE
            } else {
                SAVED_MESH_BODY_SOURCE
            };
            property.value = PropertyValue::Text(source.into());
        } else if property.name == SPACE_OUTLINE_SOURCE_PROPERTY {
            property.value = PropertyValue::Text(SPACE_OUTLINE_SAVED_MESH.into());
        } else if property.name == "ProfileResolved" {
            property.value = PropertyValue::Boolean(false);
        }
    }
    // What describes a body that is no longer the outline block or the
    // box: where its outline came from and why its shape was not drawn.
    set.properties.retain(|property| {
        !matches!(
            property.name.as_str(),
            "ProfileSource"
                | "ProfileVertexCount"
                | "ProfileVoidCount"
                | SLAB_SHAPE_REFUSAL_PROPERTY
                | SAVED_MESH_DETAIL_PROPERTY
        )
    });
    if let Some(reason) = accepted_partial {
        set.properties
            .retain(|property| property.name != SAVED_MESH_REFUSAL_PROPERTY);
        set.properties.push(Property {
            name: SAVED_MESH_PARTIAL_PROPERTY.into(),
            value: PropertyValue::Text(reason),
        });
    }
    if coarse {
        set.properties.push(Property {
            name: SAVED_MESH_DETAIL_PROPERTY.into(),
            value: PropertyValue::Text(SAVED_MESH_DETAIL_COARSE.into()),
        });
    }
}

/// How far, relative to the rectangle's, the section of a column's mesh may
/// differ from its type's rectangle and the rectangle still be the column's
/// section (#1710): the mesh's single-precision corners move a section's area
/// by far less, and the BIM4LCA housing's chamfered columns are 0.3% and 1.1%
/// under their rectangles.
const COLUMN_SECTION_TOLERANCE: f64 = 1e-3;

/// Whether `entity`, a column drawn as its type's rectangle, has a mesh whose
/// section, of area `mesh_area` (square feet), is not that rectangle (#1710):
/// a chamfered or thin-walled section, which the mesh draws and the rectangle
/// does not. False where the body is not a rectangle's extrusion.
fn section_not_rectangle(entity: &IfcEntity, mesh_area: f64) -> bool {
    let IfcEntity::BuildingElement {
        extrusion: Some(extrusion),
        ..
    } = entity
    else {
        return false;
    };
    let (width, depth) = match &extrusion.profile_override {
        None => (extrusion.width_feet, extrusion.depth_feet),
        Some(ProfileDef::Rectangle {
            width_feet,
            depth_feet,
        }) => (*width_feet, *depth_feet),
        Some(_) => return false,
    };
    let area = width * depth;
    area.is_finite()
        && area > 0.0
        && mesh_area.is_finite()
        && (mesh_area - area).abs() > COLUMN_SECTION_TOLERANCE * area
}

/// How many times a beam's body drawn along its line may be as wide or as deep
/// as its own saved mesh across the line before the record box it was solved
/// from is taken to hold more than the beam (#2158). The census of
/// `probe_re328_beam_meshes` over the 101 models Measure reads (Autodesk's
/// samples of Revit 2015 to 2027, Snowdon Towers, BIM4LCA, RE1 and puzzbobb's
/// 2025 models; run 45997957951) puts every such body at most 4.425 times its
/// mesh's depth (16 of Snowdon Towers Structural's 923 beams are over 3, its
/// other beams and every other model's at most 2.125) and 2.365 times its
/// width. The nine beams reported on #2158, solved 8.3 m deep from their record
/// box, are 0.29 to 0.60 m deep by their types' names: 14 to 29 times.
const BEAM_BOX_SECTION_MESH_RATIO: f64 = 5.0;

/// Whether `entity`, a beam drawn along its line ([`BEAM_AXIS_BODY_SOURCE`]),
/// is more than [`BEAM_BOX_SECTION_MESH_RATIO`] times as wide or as deep as the
/// mesh `primitives` across its line (#2158). Its width and depth are its
/// `SectionWidth` and `SectionDepth`; its line runs along its swept body's
/// directrix, its I or tube section's extrusion axis, or, for a level
/// rectangle, at its rotation in plan. False where any of these is missing,
/// the body is another shape, or the mesh has no extent across the line.
fn box_section_holds_more(entity: &IfcEntity, primitives: &[Primitive]) -> bool {
    let IfcEntity::BuildingElement {
        rotation_radians,
        solid_shape,
        property_set: Some(set),
        ..
    } = entity
    else {
        return false;
    };
    let length = |name: &str| {
        set.properties
            .iter()
            .find(|property| property.name == name)
            .and_then(|property| match property.value {
                PropertyValue::LengthFeet(value) => Some(value),
                _ => None,
            })
    };
    let (Some(width), Some(depth)) = (length("SectionWidth"), length("SectionDepth")) else {
        return false;
    };
    let unit = |v: [f64; 3]| {
        let norm = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        (norm.is_finite() && norm > 0.0).then(|| [v[0] / norm, v[1] / norm, v[2] / norm])
    };
    // A sloped beam is swept along its centreline, an I or tube section is
    // extruded along its line, and a level rectangle is the extrusion turned
    // to its line in plan; any other body is not one this solves.
    let d = match solid_shape {
        Some(SolidShape::SweptPath {
            directrix_points_feet,
            ..
        }) => match directrix_points_feet.as_slice() {
            [a, b] => unit([b[0] - a[0], b[1] - a[1], b[2] - a[2]]),
            _ => None,
        },
        Some(SolidShape::PlacedExtrusion { axis, .. }) => unit(*axis),
        Some(_) => None,
        None => {
            let (sin, cos) = rotation_radians.unwrap_or(0.0).sin_cos();
            Some([cos, sin, 0.0])
        }
    };
    let Some(d) = d else {
        return false;
    };
    let plan = d[0].hypot(d[1]);
    if !plan.is_finite() || plan <= 0.0 {
        return false;
    }
    // The axes `beam_body` solves the section on: across the line level, and
    // across it in its vertical plane.
    let across = [-d[1] / plan, d[0] / plan, 0.0];
    let up = [-d[2] * d[0] / plan, -d[2] * d[1] / plan, plan];
    let extent = |axis: [f64; 3]| {
        let (low, high) = primitives
            .iter()
            .flat_map(|primitive| primitive.vertices.iter())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
                let along = v[0] * axis[0] + v[1] * axis[1] + v[2] * axis[2];
                (low.min(along), high.max(along))
            });
        high - low
    };
    let exceeds = |size: f64, mesh: f64| {
        mesh.is_finite() && mesh > 0.0 && size > BEAM_BOX_SECTION_MESH_RATIO * mesh
    };
    exceeds(width, extent(across)) || exceeds(depth, extent(up))
}

/// How far a column's box volume may differ from the volume of the mesh Revit
/// saved for it, as a fraction of the mesh's, and still be its solid (RE-416):
/// the mesh of a cylinder drawn with chords is within 1% of it, and a round
/// column's box (the circle's bounding square) is 27% over it.
const COLUMN_BOX_MESH_TOLERANCE: f64 = 0.02;

/// The volume, cubic feet, of the surface `primitives` make, each triangle
/// turned outward by its vertices' normals and measured from `origin`, or none
/// where a primitive has no normals for its vertices or the volume is not
/// positive. It does not need the surface closed or its faces flat, so it reads
/// the chord-drawn side of a cylinder to the accuracy of its chords.
fn oriented_mesh_volume(primitives: &[Primitive], origin: [f64; 3]) -> Option<f64> {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut total = 0.0;
    for primitive in primitives {
        if primitive.normals.len() != primitive.vertices.len() {
            return None;
        }
        for triangle in &primitive.triangles {
            let [i, j, k] = triangle.map(|index| index as usize);
            let a = sub(*primitive.vertices.get(i)?, origin);
            let mut b = sub(*primitive.vertices.get(j)?, origin);
            let mut c = sub(*primitive.vertices.get(k)?, origin);
            let outward = [i, j, k].map(|index| primitive.normals[index]);
            let sum = [
                outward[0][0] + outward[1][0] + outward[2][0],
                outward[0][1] + outward[1][1] + outward[2][1],
                outward[0][2] + outward[1][2] + outward[2][2],
            ];
            if dot(cross(sub(b, a), sub(c, a)), sum) < 0.0 {
                std::mem::swap(&mut b, &mut c);
            }
            total += dot(a, cross(b, c)) / 6.0;
        }
    }
    (total.is_finite() && total > 0.0).then_some(total)
}

/// Take from each column of `found` (an index into the entities and the volume
/// of the mesh its body was drawn from) the quantities its record's box gave
/// where the box is not its solid (RE-416): its `CrossSectionArea`,
/// `OuterSurfaceArea`, `GrossVolume` and `NetVolume`, written for a type whose
/// length parameter `b` is both sides of its box (RE-291), which a round column
/// of that type is as well. Its `Length` stays. The box is its solid where its
/// held `NetVolume`, or its `GrossVolume` where it holds no other, is within
/// [`COLUMN_BOX_MESH_TOLERANCE`] of its mesh's volume. On Autodesk's
/// rac_advanced sample 6 round columns of 450 mm and as many in each of its
/// three later saves hold the square's areas and volumes, 4/pi of the circle's.
fn drop_column_box_quantities(model: &mut IfcModel, found: &[(usize, f64)]) {
    if found.is_empty() {
        return;
    }
    let mut held: BTreeMap<usize, usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name == "Qto_ColumnBaseQuantities" {
                held.entry(*element).or_insert(position);
            }
        }
    }
    for &(index, mesh_volume) in found {
        let Some(&position) = held.get(&index) else {
            continue;
        };
        let Some(IfcEntity::ElementPropertySet { set, .. }) = model.entities.get_mut(position)
        else {
            continue;
        };
        let volume_of = |wanted: &str| {
            set.properties
                .iter()
                .find_map(|property| match &property.value {
                    PropertyValue::VolumeCubicFeet(volume) if property.name == wanted => {
                        Some(*volume)
                    }
                    _ => None,
                })
        };
        let Some(box_volume) = volume_of("NetVolume").or_else(|| volume_of("GrossVolume")) else {
            continue;
        };
        if (box_volume - mesh_volume).abs() > COLUMN_BOX_MESH_TOLERANCE * mesh_volume {
            set.properties.retain(|property| {
                !matches!(
                    property.name.as_str(),
                    "CrossSectionArea" | "OuterSurfaceArea" | "GrossVolume" | "NetVolume"
                )
            });
        }
    }
}

/// How much shorter than its box's height a column's mesh must be for the
/// box's height not to be its `Length`, feet (about 0.3 mm).
const COLUMN_LENGTH_TOLERANCE_FEET: f64 = 0.001;

/// Give each column of `found` (an index into the entities and the height of
/// the mesh its body was drawn from) its mesh's height as its `Length` where
/// the `Length` it holds is its record box's height and the mesh is shorter
/// (#1801). revit-ifc takes a column's `Length` from the extrusion its exporter
/// finds, which is the column's solid. Over the exports Measure kept (RE-444,
/// Measure 43115049478), no written `Length` is shorter than its column's mesh
/// by 2 mm, and one is longer only on 786 columns of the Revit 2025 to 2027
/// saves of Autodesk's rme samples (and 5 BIM4LCA elements RE-444 itself
/// fixed). Those saves record boxes up to 7.3 m taller than the meshes, which
/// are the same as in each project's 2024 save, whose box is the mesh's height.
/// It applies to any column drawn from its mesh, on the releases whose meshes
/// are drawn (Revit 2023 to 2027), with flat faces or curved: a round column's
/// mesh is left out of the quantities read from a mesh of flat faces (RE-424),
/// and a flat-faced one's `Length` from that reading is never written over a
/// held value, so either kept the box's height. A `Length` from anything but
/// the box (a clean pair's, RE-291 and #1203) is left as it is.
fn shorten_column_box_lengths(model: &mut IfcModel, found: &[(usize, f64)]) {
    if found.is_empty() {
        return;
    }
    let mut held: BTreeMap<usize, usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name == "Qto_ColumnBaseQuantities" {
                held.entry(*element).or_insert(position);
            }
        }
    }
    for &(index, mesh_height) in found {
        let Some(IfcEntity::BuildingElement {
            extrusion: Some(body),
            ..
        }) = model.entities.get(index)
        else {
            continue;
        };
        let box_height = body.height_feet;
        let Some(&position) = held.get(&index) else {
            continue;
        };
        let Some(IfcEntity::ElementPropertySet { set, .. }) = model.entities.get_mut(position)
        else {
            continue;
        };
        for property in &mut set.properties {
            if let PropertyValue::PositiveLengthFeet(length) = &mut property.value {
                if property.name == "Length"
                    && (*length - box_height).abs() <= 1e-9 * box_height.max(1.0)
                    && mesh_height < *length - COLUMN_LENGTH_TOLERANCE_FEET
                {
                    *length = mesh_height;
                }
            }
        }
    }
}

/// Give each element of `volumes` (an index into the entities and the volume,
/// cubic feet, of the closed mesh of flat faces its body was drawn from) the
/// `NetVolume` that Revit's export writes for it, in the base quantity set of
/// its entity, where it holds none (RE-387): revit-ifc's `NetVolumeCalculator`
/// takes the volume of the solid it writes (CLEANROOM.md source 5, RE-243),
/// and the mesh is that solid, which a body of flat faces gives exactly. A
/// column gets no `GrossVolume` here: Revit's export omits it on the 18 columns of
/// the BIM4LCA office at building permit that it draws as a cut mesh, and the
/// volume alone does not tell them from the rest ([`add_column_quantities`]
/// gives it where the mesh is a vertical prism, RE-424). A curtain mullion, a curtain
/// panel and a column are the entities measured equal to Revit's on every element
/// (RE-387), and a building element proxy since (256 values on 26 models with a
/// Revit export, eight held-out pairs of 2024 to 2027 among them, none different:
/// Measure run 43086493417); a body of another entity gets none. A proxy's saved
/// mesh is a tessellation wherever its solid has a curved face, which
/// [`all_faces_flat`] refuses, so on the BIM4LCA office as built 8 of its 12
/// proxies take Revit's `NetVolume` and the ones drawn from a profile with rounded
/// folds get none. A curtain mullion
/// whose `NetVolume` the box gave and whose mesh has another volume is not an
/// extrusion of its box, and takes the mesh's (RE-403) and the mesh's length
/// (RE-418): the mullions of `members` whose `Length` it changed are returned with
/// the new one, for [`follow_mesh_span`].
fn add_mesh_volumes(
    model: &mut IfcModel,
    volumes: &[(usize, f64)],
    members: &[MemberMesh],
) -> Vec<(usize, f64)> {
    let mut moved = Vec::new();
    if volumes.is_empty() {
        return moved;
    }
    let extents: BTreeMap<usize, f64> = members
        .iter()
        .map(|member| (member.index, member.prism.extent))
        .collect();
    let mut held: BTreeMap<(usize, String), usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name.starts_with("Qto_") {
                held.entry((*element, set.name.clone())).or_insert(position);
            }
        }
    }
    for &(index, volume) in volumes {
        let Some(IfcEntity::BuildingElement { ifc_type, .. }) = model.entities.get(index) else {
            continue;
        };
        let (set_name, names): (&str, &[&str]) = match ifc_type.to_ascii_uppercase().as_str() {
            "IFCMEMBER" => ("Qto_MemberBaseQuantities", &["NetVolume"]),
            "IFCPLATE" => ("Qto_PlateBaseQuantities", &["NetVolume"]),
            "IFCCOLUMN" => ("Qto_ColumnBaseQuantities", &["NetVolume"]),
            "IFCBUILDINGELEMENTPROXY" => ("Qto_BuildingElementProxyQuantities", &["NetVolume"]),
            _ => continue,
        };
        let volume_property = |name: &str| Property {
            name: name.into(),
            value: PropertyValue::VolumeCubicFeet(volume),
        };
        let key = (index, set_name.to_string());
        match held.get(&key) {
            Some(&position) => {
                if let Some(IfcEntity::ElementPropertySet { set, .. }) =
                    model.entities.get_mut(position)
                {
                    for &name in names {
                        if !has_property(set, name) {
                            set.properties.push(volume_property(name));
                        }
                    }
                    if set_name == "Qto_MemberBaseQuantities" {
                        let extent = extents.get(&index).copied();
                        if let Some(length) = follow_mesh_over_box(set, volume, extent) {
                            moved.push((index, length));
                        }
                    }
                }
            }
            None => {
                held.insert(key, model.entities.len());
                model.entities.push(IfcEntity::ElementPropertySet {
                    element: index,
                    set: PropertySet {
                        name: set_name.into(),
                        properties: names.iter().map(|&name| volume_property(name)).collect(),
                    },
                });
            }
        }
    }
    moved
}

/// How far a curtain mullion's box volume may differ from the volume of the
/// mesh Revit saved for it, as a fraction of the mesh's, before the box is not
/// its solid (RE-403). A mullion whose `NetVolume` is Revit's from its box has
/// the mesh's volume to within 1e-4; one with a 45 degree end differs by 2.6 to
/// 3.7%.
const BOX_MESH_VOLUME_TOLERANCE: f64 = 1e-3;

/// How far, feet, the extent of a mullion's mesh must differ from its written
/// `Length` to replace it (RE-418): the mesh's corners are single precision,
/// which moves an extent by 1e-5 ft, and the box overruns the solid by 0.03 ft
/// or more where it does.
const MESH_LENGTH_MOVES_FEET: f64 = 1e-4;

/// A curtain mullion whose `NetVolume` was written from its box (RE-243) and
/// whose saved mesh has another volume is not an extrusion of that box, as a
/// mullion with a 45 degree end is not: Revit's `NetVolume` is the mesh's
/// (RE-387), and the box's `NetSurfaceArea`, its sides and the end faces its
/// neighbours leave, is not Revit's, so it is left out (RE-403). Its `Length` is
/// the extent of the mesh along its own axis (RE-418): Revit's `Length` is the
/// extent of its own body, which the saved mesh is, and a box that overruns the
/// solid gives a longer one. `extent` is that of the mesh along the mullion's own
/// axis, where it is a prism along it ([`prism_along`]); it replaces the `Length`
/// where it is within `MESH_LENGTH_REACH` of it, and otherwise the written
/// `Length` stays. Returns the new `Length`, where there is one.
fn follow_mesh_over_box(
    set: &mut PropertySet,
    mesh_volume: f64,
    extent: Option<f64>,
) -> Option<f64> {
    if !(mesh_volume.is_finite() && mesh_volume > 0.0) {
        return None;
    }
    let box_volume = set
        .properties
        .iter()
        .find_map(|property| match &property.value {
            PropertyValue::VolumeCubicFeet(volume) if property.name == "NetVolume" => Some(*volume),
            _ => None,
        })?;
    if (box_volume - mesh_volume).abs() <= BOX_MESH_VOLUME_TOLERANCE * mesh_volume {
        return None;
    }
    for property in &mut set.properties {
        if property.name == "NetVolume" {
            property.value = PropertyValue::VolumeCubicFeet(mesh_volume);
        }
    }
    set.properties
        .retain(|property| property.name != "NetSurfaceArea");
    let length = set
        .properties
        .iter_mut()
        .find(|property| property.name == "Length")?;
    let PropertyValue::PositiveLengthFeet(written) = &mut length.value else {
        return None;
    };
    let extent = extent?;
    let off = (extent - *written).abs();
    if off > MESH_LENGTH_REACH * *written || off <= MESH_LENGTH_MOVES_FEET {
        return None;
    }
    *written = extent;
    Some(extent)
}

/// A curtain mullion drawn from its saved mesh, closed and of flat faces, read as
/// a prism along its own axis (RE-418, RE-404).
struct MemberMesh {
    /// The mullion's index into the entities.
    index: usize,
    /// How many of its two end faces its Revit solid keeps, and which of those
    /// ends have a partner, where its curtain wall's boxes say (RE-268, RE-439).
    kept: Option<crate::partition_schema_mvp::KeptEnds>,
    /// The mesh as a prism along the mullion's axis.
    prism: Prism,
    /// Where its two end faces are, in the model's frame.
    placed: Placed,
}

/// Give each curtain mullion of `members` that holds no `NetSurfaceArea` the one
/// Revit's export writes, from its mesh (RE-404): the area of its faces along
/// its own axis and of the end faces its solid keeps
/// ([`mullion_surface_area`]). The mesh is Revit's solid, so its lateral and end
/// areas are Revit's; `kept` is RE-268's rule on the boxes of the mullion's
/// curtain wall, which is read for a mullion on any host, where the box's own
/// `NetSurfaceArea` is written only for one on a plain host. A mullion whose
/// box gave a `NetSurfaceArea` that its mesh did not contradict (RE-403) keeps
/// it. Where a mullion has a partner at an end that `kept` counts, the count
/// misses a continuation on another curtain wall, and the mullion gets none:
/// `kept` must leave every end with a partner (`partner_ends`) among the ends it
/// does not count, but for the ends at which the boxes saw the partner and kept
/// the end, as an oblique mullion or one across inside keeps it (RE-438,
/// RE-439). The mesh's two ends are matched to the boxes' by which side of the
/// mullion's axis each lies on ([`partners_the_boxes_missed`]), so that a partner
/// at the end the boxes saw none at is missed whatever lies at the other.
fn add_mullion_surface_areas(model: &mut IfcModel, members: &[MemberMesh]) {
    let mut held: BTreeMap<usize, usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name == "Qto_MemberBaseQuantities" {
                held.entry(*element).or_insert(position);
            }
        }
    }
    let placed: Vec<Placed> = members.iter().map(|member| member.placed).collect();
    let partners = partner_ends(&placed);
    for (member, partners) in members.iter().zip(partners) {
        let (Some(ends), Some(&position)) = (member.kept, held.get(&member.index)) else {
            continue;
        };
        let kept = ends.kept;
        // The partners the boxes saw at the ends they keep are no continuation they
        // missed; a partner at any other end is.
        let missed = partners_the_boxes_missed(&member.placed, partners, ends.partnered);
        if missed > usize::from(2 - kept.min(2)) {
            continue;
        }
        let Some(IfcEntity::ElementPropertySet { set, .. }) = model.entities.get_mut(position)
        else {
            continue;
        };
        if has_property(set, "NetSurfaceArea") {
            continue;
        }
        let Some(area) = mullion_surface_area(&member.prism, kept) else {
            continue;
        };
        set.properties.push(Property {
            name: "NetSurfaceArea".into(),
            value: PropertyValue::AreaSquareFeet(area),
        });
    }
}

/// What the saved mesh of a beam drawn along its line gives of its base
/// quantities (RE-423), where all its faces are planes and it is one closed
/// solid that is a prism. The quantities are lengths, areas and a volume, which
/// where the mesh is placed does not change.
fn beam_mesh_quantities(primitives: &[Primitive]) -> Option<BeamQuantities> {
    if !all_faces_flat(primitives) {
        return None;
    }
    let (vertices, triangles) = local_mesh(primitives, [0.0; 3], None);
    beam_quantities(&vertices, &triangles)
}

/// What the saved mesh of a column drawn as its type's rectangle gives of its
/// base quantities (RE-425), where all its faces are planes and it is one closed
/// solid that is a prism along the vertical (RE-424). Where the mesh is placed
/// does not change the lengths, areas and volume.
fn column_mesh_quantities(primitives: &[Primitive]) -> Option<ColumnQuantities> {
    if !all_faces_flat(primitives) {
        return None;
    }
    let (vertices, triangles) = local_mesh(primitives, [0.0; 3], None);
    column_quantities(&vertices, &triangles)
}

/// Give each beam of `found` (an index into the entities and what its mesh gives
/// of its base quantities) the quantities Revit's export writes for it, in the
/// base quantity set it holds or a new one, where that holds none of them
/// (RE-423): `CrossSectionArea`, `OuterSurfaceArea`, `GrossSurfaceArea`,
/// `NetSurfaceArea`, `GrossVolume` and `NetVolume`. They are taken in the order
/// of the entities, so that the sets a beam that has none gets are appended in
/// one order whichever order the elements were meshed in.
fn add_beam_quantities(model: &mut IfcModel, found: &mut [(usize, BeamQuantities)]) {
    if found.is_empty() {
        return;
    }
    found.sort_by_key(|(index, _)| *index);
    let mut held: BTreeMap<usize, usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name == "Qto_BeamBaseQuantities" {
                held.entry(*element).or_insert(position);
            }
        }
    }
    for (index, quantities) in found.iter() {
        let values = [
            (
                "CrossSectionArea",
                PropertyValue::AreaSquareFeet(quantities.cross_section_area),
            ),
            (
                "OuterSurfaceArea",
                PropertyValue::AreaSquareFeet(quantities.outer_surface_area),
            ),
            (
                "GrossSurfaceArea",
                PropertyValue::AreaSquareFeet(quantities.surface_area),
            ),
            (
                "NetSurfaceArea",
                PropertyValue::AreaSquareFeet(quantities.surface_area),
            ),
            (
                "GrossVolume",
                PropertyValue::VolumeCubicFeet(quantities.volume),
            ),
            (
                "NetVolume",
                PropertyValue::VolumeCubicFeet(quantities.volume),
            ),
        ];
        match held.get(index) {
            Some(&position) => {
                if let Some(IfcEntity::ElementPropertySet { set, .. }) =
                    model.entities.get_mut(position)
                {
                    for (name, value) in values {
                        if !has_property(set, name) {
                            set.properties.push(Property {
                                name: name.into(),
                                value,
                            });
                        }
                    }
                }
            }
            None => {
                held.insert(*index, model.entities.len());
                model.entities.push(IfcEntity::ElementPropertySet {
                    element: *index,
                    set: PropertySet {
                        name: "Qto_BeamBaseQuantities".into(),
                        properties: values
                            .into_iter()
                            .map(|(name, value)| Property {
                                name: name.into(),
                                value,
                            })
                            .collect(),
                    },
                });
            }
        }
    }
}

/// Give each column of `found` (an index into the entities and what its mesh
/// gives of its base quantities) the quantities Revit's export writes for a
/// column it draws as an extrusion (RE-424): `CrossSectionArea`,
/// `OuterSurfaceArea` and `GrossVolume`, and `Length`, in the base quantity set it
/// holds. A column whose set holds none of the three gets all four, and one
/// that holds all three gets the `Length` it lacks; one that holds some of the
/// three is left as it is, because the cut-column rule writes a
/// `CrossSectionArea` and no more for a column Revit draws as a cut mesh, which has
/// no `OuterSurfaceArea` or `GrossVolume` (RE-291, RE-353). A column drawn from
/// its mesh holds the set: [`add_mesh_volumes`] gave every column whose mesh is
/// a closed solid of flat faces its `NetVolume`. A column that keeps its body,
/// the rectangle its type gives (RE-425), may hold none, and then gets the set
/// with all of them, its `NetVolume` the volume of the prism as Revit's is of an
/// extrusion. A value a column holds is never replaced.
fn add_column_quantities(model: &mut IfcModel, found: &mut [(usize, ColumnQuantities)]) {
    if found.is_empty() {
        return;
    }
    found.sort_by_key(|(index, _)| *index);
    let mut held: BTreeMap<usize, usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name == "Qto_ColumnBaseQuantities" {
                held.entry(*element).or_insert(position);
            }
        }
    }
    for (index, quantities) in found.iter() {
        let section = [
            (
                "CrossSectionArea",
                PropertyValue::AreaSquareFeet(quantities.cross_section_area),
            ),
            (
                "OuterSurfaceArea",
                PropertyValue::AreaSquareFeet(quantities.outer_surface_area),
            ),
            (
                "GrossVolume",
                PropertyValue::VolumeCubicFeet(quantities.volume),
            ),
        ];
        let rest = [
            (
                "Length",
                PropertyValue::PositiveLengthFeet(quantities.length),
            ),
            (
                "NetVolume",
                PropertyValue::VolumeCubicFeet(quantities.volume),
            ),
        ];
        let Some(&position) = held.get(index) else {
            held.insert(*index, model.entities.len());
            model.entities.push(IfcEntity::ElementPropertySet {
                element: *index,
                set: PropertySet {
                    name: "Qto_ColumnBaseQuantities".into(),
                    properties: section
                        .into_iter()
                        .chain(rest)
                        .map(|(name, value)| Property {
                            name: name.into(),
                            value,
                        })
                        .collect(),
                },
            });
            continue;
        };
        let Some(IfcEntity::ElementPropertySet { set, .. }) = model.entities.get_mut(position)
        else {
            continue;
        };
        let held_of_three = section
            .iter()
            .filter(|(name, _)| has_property(set, name))
            .count();
        let wanted = match held_of_three {
            0 => section.into_iter().chain(rest).collect::<Vec<_>>(),
            3 => rest.into_iter().collect::<Vec<_>>(),
            _ => continue,
        };
        for (name, value) in wanted {
            if !has_property(set, name) {
                set.properties.push(Property {
                    name: name.into(),
                    value,
                });
            }
        }
    }
}

/// Give the `Span` of each mullion of `moved` (an index into the entities and its
/// new `Length`, feet) the same length, as it has at the record (RE-418).
fn follow_mesh_span(model: &mut IfcModel, moved: &[(usize, f64)]) {
    if moved.is_empty() {
        return;
    }
    let lengths: BTreeMap<usize, f64> = moved.iter().copied().collect();
    for entity in &mut model.entities {
        let IfcEntity::ElementPropertySet { element, set } = entity else {
            continue;
        };
        let Some(&length) = lengths.get(&*element) else {
            continue;
        };
        if set.name != "Pset_MemberCommon" {
            continue;
        }
        for property in &mut set.properties {
            if property.name == "Span" {
                property.value = PropertyValue::PositiveLengthFeet(length);
            }
        }
    }
}

/// How far a wall's held `NetVolume` may differ from the volume of its mesh,
/// relative to the mesh's, and still be the solid's (RE-405): the mesh's corners
/// are single precision, which moves the volume of a small wall at 190 ft by
/// about 1e-4 of it (RE-388).
const WALL_BOX_MESH_TOLERANCE: f64 = 1e-3;

/// How far the vertical span of a wall's mesh may differ from the height of its
/// body, feet, and still confirm it (RE-405): the span is within 1e-4 ft of
/// Revit's `Height` on every wall of the BIM4LCA office (RE-388), and the
/// smallest difference between a body's height and Revit's measured on the
/// BIM4LCA housing is 0.11 ft.
const WALL_HEIGHT_AGREE_FEET: f64 = 5e-4;

/// How far, radians, an element's turn may lie off its wall's own axes for its
/// rectangle's corners to give that element's extent in the wall's frame: a
/// rectangle turned with the wall, or across it (#1046).
const OPENING_TURN_TOLERANCE: f64 = 1e-6;

/// How far, feet, a corner of a wall opening's outline may lie off the
/// rectangle its ranges make and the outline still be that rectangle (#1046).
const OUTLINE_CORNER_TOLERANCE_FEET: f64 = 1e-6;

/// A wall's own axes and the openings rvt-rs cuts in it (#1046).
struct WallOpenings {
    frame: WallFrame,
    boxes: Vec<OpeningBox>,
}

/// #1046: each wall's frame, by its index in `model.entities`, and the boxes of
/// the openings written in it: the rectangle of every element the wall hosts,
/// with the axis across the wall cut to the wall's thickness, placed on that
/// element's own placement and extruded up its height, as the writer emits it
/// (#227, RE-84), and the rectangle of every opening rvt-rs cuts through the wall
/// with nothing filling it (`WallCutOpening`). A wall whose element is not read,
/// and an opening whose turn is not one of its wall's, is left out, so the wall
/// gets no areas of the mesh for them.
fn wall_frame_and_openings(model: &IfcModel) -> BTreeMap<usize, WallOpenings> {
    let mut out: BTreeMap<usize, WallOpenings> = BTreeMap::new();
    for (index, entity) in model.entities.iter().enumerate() {
        let IfcEntity::BuildingElement {
            ifc_type,
            rotation_radians,
            ..
        } = entity
        else {
            continue;
        };
        if matches!(ifc_type.as_str(), "IFCWALL" | "IFCWALLSTANDARDCASE") {
            out.insert(
                index,
                WallOpenings {
                    frame: WallFrame {
                        turn: rotation_radians.unwrap_or(0.0),
                    },
                    boxes: Vec::new(),
                },
            );
        }
    }
    for (index, entity) in model.entities.iter().enumerate() {
        let IfcEntity::BuildingElement {
            host_element_index: Some(host),
            location_feet: Some(location),
            rotation_radians,
            extrusion: Some(body),
            solid_shape: None,
            ..
        } = entity
        else {
            continue;
        };
        // Only a body of a plain rectangle is the opening the writer emits
        // from it; a profile or a solid of another shape explains nothing.
        if body.profile_override.is_some() {
            continue;
        }
        let Some(hosted) = out.get_mut(host) else {
            continue;
        };
        let turn = rotation_radians.unwrap_or(0.0) - hosted.frame.turn;
        if (2.0 * turn).sin().abs() > OPENING_TURN_TOLERANCE {
            continue;
        }
        let cut = model.opening_cuts.get(&index);
        let [x_dim, y_dim] = cut.map_or([body.width_feet, body.depth_feet], |cut| {
            [cut.x_dim_feet, cut.y_dim_feet]
        });
        let [cx, cy] = cut.map_or([0.0, 0.0], |cut| cut.centre_feet);
        // `z_range_feet` is where the opening starts and how high it is (RE-93),
        // as the writer extrudes it: its top is `start + height`, so the start
        // is added once, below.
        let [start, height] = cut
            .and_then(|cut| cut.z_range_feet)
            .unwrap_or([0.0, body.height_feet]);
        let (sin, cos) = rotation_radians.unwrap_or(0.0).sin_cos();
        let corners =
            [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[side_x, side_y]| {
                let (px, py) = (cx + side_x * x_dim / 2.0, cy + side_y * y_dim / 2.0);
                [
                    location[0] + px * cos - py * sin,
                    location[1] + px * sin + py * cos,
                ]
            });
        let opening = OpeningBox {
            corners,
            heights: [location[2] + start, location[2] + start + height],
        };
        if opening
            .corners
            .iter()
            .flatten()
            .chain(&opening.heights)
            .all(|value| value.is_finite())
        {
            hosted.boxes.push(opening);
        }
    }
    // The openings rvt-rs cuts in a wall with nothing filling them (#1165,
    // RE-321): a rectangle in the wall's vertical plane, along an axis turned
    // with the wall's, extruded through it. A recess does not pass through, so
    // its back face is no jamb, and an outline that is not a rectangle makes
    // faces no box explains: both are left out.
    for entity in &model.entities {
        let IfcEntity::WallCutOpening {
            host,
            outline_feet,
            axis_turn_radians,
            plane_offset_feet,
            thickness_feet,
            recess: false,
            ..
        } = entity
        else {
            continue;
        };
        let Some(IfcEntity::BuildingElement {
            location_feet: Some(location),
            rotation_radians,
            ..
        }) = model.entities.get(*host)
        else {
            continue;
        };
        let Some(hosted) = out.get_mut(host) else {
            continue;
        };
        if (2.0 * axis_turn_radians).sin().abs() > OPENING_TURN_TOLERANCE {
            continue;
        }
        let Some((along, up)) = outline_rectangle(outline_feet) else {
            continue;
        };
        let left = [
            plane_offset_feet - thickness_feet / 2.0,
            plane_offset_feet + thickness_feet / 2.0,
        ];
        let (sin, cos) = (rotation_radians.unwrap_or(0.0) + axis_turn_radians).sin_cos();
        let corners = [
            [along[0], left[0]],
            [along[1], left[0]],
            [along[1], left[1]],
            [along[0], left[1]],
        ]
        .map(|[a, l]| {
            [
                location[0] + a * cos - l * sin,
                location[1] + a * sin + l * cos,
            ]
        });
        let opening = OpeningBox {
            corners,
            heights: [location[2] + up[0], location[2] + up[1]],
        };
        if opening
            .corners
            .iter()
            .flatten()
            .chain(&opening.heights)
            .all(|value| value.is_finite())
        {
            hosted.boxes.push(opening);
        }
    }
    out
}

/// The ranges, feet, of the outline `outline` along its first axis and its
/// second, where it is a rectangle on them: four corners, each at an end of
/// both ranges and no two at the same. `None` for any other outline.
fn outline_rectangle(outline: &[(f64, f64)]) -> Option<([f64; 2], [f64; 2])> {
    let [_, _, _, _] = outline else {
        return None;
    };
    let fold = |pick: fn(&(f64, f64)) -> f64| {
        outline
            .iter()
            .map(pick)
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], v| {
                [low.min(v), high.max(v)]
            })
    };
    let (x, y) = (fold(|p| p.0), fold(|p| p.1));
    let at_end = |v: f64, range: [f64; 2]| {
        (v - range[0]).abs() <= OUTLINE_CORNER_TOLERANCE_FEET
            || (v - range[1]).abs() <= OUTLINE_CORNER_TOLERANCE_FEET
    };
    let corners: BTreeSet<(bool, bool)> = outline
        .iter()
        .map(|&(px, py)| {
            (
                (px - x[0]).abs() <= OUTLINE_CORNER_TOLERANCE_FEET,
                (py - y[0]).abs() <= OUTLINE_CORNER_TOLERANCE_FEET,
            )
        })
        .collect();
    (x[1] - x[0] > OUTLINE_CORNER_TOLERANCE_FEET
        && y[1] - y[0] > OUTLINE_CORNER_TOLERANCE_FEET
        && corners.len() == 4
        && outline
            .iter()
            .all(|&(px, py)| at_end(px, x) && at_end(py, y)))
    .then_some((x, y))
}

/// Give each wall of `found` (an index into the entities and what the mesh
/// Revit saved for it gives) the quantities Revit's export writes from its
/// solid, in the base quantity set it holds, where that holds none of them
/// (RE-388): `NetVolume`, and, of a wall with no more than four vertical faces
/// or of one whose mesh is a vertical prism less the openings cut in it and
/// whose base is not attached (#1046), `NetSideArea` and, where its two sides
/// agree on it, `GrossSideArea` and, the wall type's `Width` times it,
/// `GrossVolume`
/// (revit-ifc's `PropertyUtil.CreateWallBaseQuantities`, CLEANROOM.md source 5,
/// RE-270). A wall with no base quantity set, as a wall Revit's export writes
/// none for may be, gets none.
///
/// The quantities of a wall's box (RE-270, RE-293) hold only where the box is
/// the solid (RE-405). A wall whose held `NetVolume` is not the mesh's, by more
/// than [`WALL_BOX_MESH_TOLERANCE`] of it, is a box that is not Revit's solid (a
/// wall joined at an angle, whose footprint is a pentagon, or a box longer than
/// the wall): the quantities taken from the box are dropped, and the mesh gives
/// those it can. The footprint stays where the mesh's vertical span is not the
/// box's height, which says the wall is cut in height and not in plan. A
/// `Height` is the box's, and is written for a wall that gets its areas, where
/// the mesh's vertical span confirms it and is dropped where the span does not
/// (a wall whose lower part a door as wide as the wall cuts away).
fn add_wall_quantities(model: &mut IfcModel, found: &[(usize, WallMeshQuantities)]) {
    if found.is_empty() {
        return;
    }
    let mut held: BTreeMap<usize, usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name == "Qto_WallBaseQuantities" {
                held.entry(*element).or_insert(position);
            }
        }
    }
    for (index, quantities) in found {
        let Some(&position) = held.get(index) else {
            continue;
        };
        // The height of the wall's body, where it is the extrusion of its box,
        // or where its top is cut along a sloped roof (#1478): that solid keeps
        // the box's extrusion, whose height is the record's, and Revit's export
        // writes that height as the wall's `Height` (25 of 25 on the R2025
        // models, which matched it before the cut).
        let body_height = match model.entities.get(*index) {
            Some(IfcEntity::BuildingElement {
                extrusion: Some(body),
                solid_shape: None,
                ..
            }) => Some(body.height_feet),
            Some(IfcEntity::BuildingElement {
                extrusion: Some(body),
                solid_shape: Some(_),
                property_set: Some(own),
                ..
            }) if has_text_property(
                own,
                "BodyHeightSource",
                WALL_TOP_SLOPED_BODY_HEIGHT_SOURCE,
            ) =>
            {
                Some(body.height_feet)
            }
            _ => None,
        };
        let Some(IfcEntity::ElementPropertySet { set, .. }) = model.entities.get_mut(position)
        else {
            continue;
        };
        let height_agrees = body_height
            .map(|height| (quantities.height_feet - height).abs() <= WALL_HEIGHT_AGREE_FEET);
        let held_volume = set
            .properties
            .iter()
            .find_map(|property| match &property.value {
                PropertyValue::VolumeCubicFeet(volume) if property.name == "NetVolume" => {
                    Some(*volume)
                }
                _ => None,
            });
        if held_volume.is_some_and(|held| {
            (held - quantities.net_volume).abs() > WALL_BOX_MESH_TOLERANCE * quantities.net_volume
        }) {
            // The footprint is the plan's: a box whose height the mesh does not
            // have (a wall cut away from below or above) may still have Revit's.
            let keep_footprint = height_agrees == Some(false);
            set.properties
                .retain(|property| match property.name.as_str() {
                    "NetVolume" | "NetSideArea" | "GrossSideArea" | "GrossVolume" => false,
                    "GrossFootprintArea" => keep_footprint,
                    _ => true,
                });
        }
        if let Some(height) = body_height {
            if height_agrees == Some(false) {
                set.properties.retain(|property| property.name != "Height");
            } else if quantities.sides.is_some() && !has_property(set, "Height") {
                set.properties.push(Property {
                    name: "Height".into(),
                    value: PropertyValue::PositiveLengthFeet(height),
                });
            }
        }
        let width = set
            .properties
            .iter()
            .find_map(|property| match &property.value {
                PropertyValue::PositiveLengthFeet(width) if property.name == "Width" => {
                    Some(*width)
                }
                _ => None,
            });
        let mut add = |name: &str, value: PropertyValue| {
            if !has_property(set, name) {
                set.properties.push(Property {
                    name: name.into(),
                    value,
                });
            }
        };
        add(
            "NetVolume",
            PropertyValue::VolumeCubicFeet(quantities.net_volume),
        );
        let Some(sides) = quantities.sides else {
            continue;
        };
        add("NetSideArea", PropertyValue::AreaSquareFeet(sides.net));
        if let Some(gross) = sides.gross {
            add("GrossSideArea", PropertyValue::AreaSquareFeet(gross));
            if let Some(width) = width {
                add("GrossVolume", PropertyValue::VolumeCubicFeet(width * gross));
            }
        }
    }
}

/// Give each curtain panel of `widths` (an index into the entities and the
/// longer horizontal side, feet, of the box its body was drawn from a mesh as)
/// the `Width` of its `Qto_PlateBaseQuantities`, where that holds none
/// (RE-396). Revit's export writes it on the panels it draws as a box and on no
/// other, and `add_mesh_volumes` has made the set by now for each of these.
fn add_plate_widths(model: &mut IfcModel, widths: &[(usize, f64)]) {
    if widths.is_empty() {
        return;
    }
    let mut held: BTreeMap<usize, usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name == "Qto_PlateBaseQuantities" {
                held.entry(*element).or_insert(position);
            }
        }
    }
    for &(index, width) in widths {
        let Some(&position) = held.get(&index) else {
            continue;
        };
        if let Some(IfcEntity::ElementPropertySet { set, .. }) = model.entities.get_mut(position) {
            if !has_property(set, "Width") {
                set.properties.push(Property {
                    name: "Width".into(),
                    value: PropertyValue::LengthFeet(width),
                });
            }
        }
    }
}

/// The coverings of `model` (by ElementId) that hold no
/// `Qto_CoveringBaseQuantities.GrossArea`: an `IfcCovering` whose `RevitClass`
/// is `class` (#1209). Of `Ceiling`, they are the ceilings
/// `add_ceiling_quantities` leaves out: those a step cuts, and the uncut ones
/// whose sketch it does not read. Of `FamilyInstance`, they are the family
/// instances Revit writes as `IfcCovering` `ROOFING` (ventilation units, snow
/// guards, downpipes and their casings on the BIM4LCA office and housing).
/// rvt-rs writes a ceiling sketched in pieces as one covering per piece, all
/// with its ElementId (#331), where Revit's export writes one covering: such a
/// ceiling is listed only where none of its coverings holds `GrossArea`, its
/// own covering first and its pieces after it, in the order they were written.
fn coverings_without_area(
    model: &IfcModel,
    wholes: &BTreeSet<usize>,
    scope: SavedMeshScope,
    class: &str,
) -> BTreeMap<u64, Vec<usize>> {
    let with_area: BTreeSet<usize> = model
        .entities
        .iter()
        .filter_map(|entity| match entity {
            IfcEntity::ElementPropertySet { element, set }
                if set.name == "Qto_CoveringBaseQuantities" && has_property(set, "GrossArea") =>
            {
                Some(*element)
            }
            _ => None,
        })
        .collect();
    let mut out: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    let mut ids_with_area: BTreeSet<u64> = BTreeSet::new();
    for (index, entity) in model.entities.iter().enumerate() {
        let IfcEntity::BuildingElement {
            ifc_type,
            type_guid: Some(tag),
            property_set: Some(set),
            ..
        } = entity
        else {
            continue;
        };
        if ifc_type != "IFCCOVERING"
            || !scope.includes(ifc_type)
            || wholes.contains(&index)
            || !has_text_property(set, "RevitClass", class)
        {
            continue;
        }
        let Ok(id) = tag.parse::<u64>() else {
            continue;
        };
        if with_area.contains(&index) {
            ids_with_area.insert(id);
        } else {
            out.entry(id).or_default().push(index);
        }
    }
    out.retain(|id, _| !ids_with_area.contains(id));
    out
}

/// The area of a ceiling's saved face where it is one piece (#1209): the
/// largest upward and the largest downward horizontal face of `primitives`,
/// each the triangles at one height (0.001 ft) whose outward normal is
/// vertical, must each be one connected piece (triangles sharing a vertex
/// 1e-6 ft apart), and the two must be the same area to 0.1%. Revit's export
/// gives such a ceiling that area as its `GrossArea` on all 370 one-piece
/// ceilings of the eight BIM4LCA office and housing files, cut or uncut. On a
/// ceiling in pieces it gives one piece's, and not always the largest
/// ([`first_piece_face_area`]); a sloped ceiling, which has no horizontal
/// face, gets none.
fn one_piece_face_area(primitives: &[Primitive]) -> Option<f64> {
    const SAME_AREA: f64 = 1e-3;
    type Level = Vec<[[f64; 3]; 3]>;
    let mut levels: BTreeMap<(i64, bool), (f64, Level)> = BTreeMap::new();
    for primitive in primitives {
        for triangle in horizontal_triangles(primitive).into_iter().flatten() {
            let level = levels
                .entry((triangle.height, triangle.up))
                .or_insert_with(|| (0.0, Vec::new()));
            level.0 += triangle.area;
            level.1.push(triangle.corners);
        }
    }
    let largest = |up: bool| {
        levels
            .iter()
            .filter(|((_, direction), _)| *direction == up)
            .max_by(|x, y| x.1.0.total_cmp(&y.1.0))
            .map(|(_, level)| level)
    };
    let (upper, lower) = (largest(true)?, largest(false)?);
    if pieces(&upper.1) != 1 || pieces(&lower.1) != 1 {
        return None;
    }
    ((upper.0 - lower.0).abs() <= SAME_AREA * upper.0.max(lower.0)).then_some(lower.0)
}

/// A horizontal triangle of a saved mesh: its height (0.001 ft), whether its
/// outward normal points up, its corners and its area.
struct Horizontal {
    height: i64,
    up: bool,
    corners: [[f64; 3]; 3],
    area: f64,
}

/// Each triangle of `primitive`, in order, where its outward normal is
/// vertical to 0.999 (none where it is not, has no area or names a vertex the
/// primitive lacks). The direction of a triangle is its winding turned outward
/// by its saved normals, where the primitive has one per vertex.
fn horizontal_triangles(primitive: &Primitive) -> Vec<Option<Horizontal>> {
    const HORIZONTAL: f64 = 0.999;
    let oriented = primitive.normals.len() == primitive.vertices.len();
    primitive
        .triangles
        .iter()
        .map(|triangle| {
            let corners = triangle.map(|i| primitive.vertices.get(i as usize).copied());
            let [Some(a), Some(b), Some(c)] = corners else {
                return None;
            };
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let mut normal = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let length =
                (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
            if !length.is_finite() || length < 1e-12 {
                return None;
            }
            if oriented {
                let outward = triangle.iter().fold([0.0; 3], |sum, i| {
                    let n = primitive.normals[*i as usize];
                    [sum[0] + n[0], sum[1] + n[1], sum[2] + n[2]]
                });
                if normal[0] * outward[0] + normal[1] * outward[1] + normal[2] * outward[2] < 0.0 {
                    normal = [-normal[0], -normal[1], -normal[2]];
                }
            }
            (normal[2].abs() / length >= HORIZONTAL).then(|| Horizontal {
                height: (a[2] * 1000.0).round() as i64,
                up: normal[2] > 0.0,
                corners: [a, b, c],
                area: length / 2.0,
            })
        })
        .collect()
}

/// The area of a ceiling's piece that Revit's export names, where its saved
/// face is in pieces (#1209, RE-486). revit-ifc 24.2's `BodyExporter.ExportBody`
/// sets the body's `ScaledArea` from each extrusion as it creates it, so a
/// ceiling in pieces gets the area of the piece it creates last as its
/// `GrossArea`. The saved mesh stores the slab one face per primitive, the
/// pieces as connected parts of each face (triangles sharing a vertex 1e-6 ft
/// apart). The part of the first primitive that holds its first triangle is
/// Revit's piece on all 78 ceilings in pieces of the four BIM4LCA office
/// files (73 uncut, 5 cut), where the largest piece is Revit's on 45. The
/// first primitive must be one horizontal face, every triangle at
/// one height facing one way, in more than one part. A horizontal face facing
/// the other way must hold a part of the same area to 0.1%. Anything else
/// gets none.
fn first_piece_face_area(primitives: &[Primitive]) -> Option<f64> {
    const SAME_AREA: f64 = 1e-3;
    let first = primitives.first()?;
    let face: Vec<Horizontal> = horizontal_triangles(first)
        .into_iter()
        .collect::<Option<Vec<Horizontal>>>()?;
    let (height, up) = face.first().map(|t| (t.height, t.up))?;
    if face.iter().any(|t| t.height != height || t.up != up) {
        return None;
    }
    let corners: Vec<[[f64; 3]; 3]> = face.iter().map(|t| t.corners).collect();
    let roots = part_roots(&corners);
    if roots.iter().collect::<BTreeSet<_>>().len() < 2 {
        return None;
    }
    let area: f64 = face
        .iter()
        .zip(&roots)
        .filter(|(_, root)| **root == roots[0])
        .map(|(t, _)| t.area)
        .sum();
    let mut opposite: BTreeMap<i64, Vec<Horizontal>> = BTreeMap::new();
    for primitive in &primitives[1..] {
        for triangle in horizontal_triangles(primitive).into_iter().flatten() {
            if triangle.up != up {
                opposite.entry(triangle.height).or_default().push(triangle);
            }
        }
    }
    let matched = opposite.values().any(|level| {
        let corners: Vec<[[f64; 3]; 3]> = level.iter().map(|t| t.corners).collect();
        let mut parts: BTreeMap<usize, f64> = BTreeMap::new();
        for (triangle, root) in level.iter().zip(part_roots(&corners)) {
            *parts.entry(root).or_insert(0.0) += triangle.area;
        }
        parts
            .values()
            .any(|part| (part - area).abs() <= SAME_AREA * part.max(area))
    });
    matched.then_some(area)
}

/// Whether `primitives` make one connected part (#1209). A family instance
/// that Revit writes as a covering is given the area of the extrusion its body
/// was exported as (revit-ifc 24.2's `GrossAreaCalculator`). Where the body is
/// one part with one-piece faces, that area is its face's, on all 72 such
/// coverings of the BIM4LCA office and housing with Revit's export. A body of
/// several solids, such as a vent's plate and duct, is given one solid's
/// instead (0.338 ft² against a face of 1.012 ft²), so it gets none.
fn one_part(primitives: &[Primitive]) -> bool {
    let triangles: Vec<[[f64; 3]; 3]> = primitives
        .iter()
        .flat_map(|primitive| {
            primitive.triangles.iter().filter_map(|triangle| {
                match triangle.map(|i| primitive.vertices.get(i as usize).copied()) {
                    [Some(a), Some(b), Some(c)] => Some([a, b, c]),
                    _ => None,
                }
            })
        })
        .collect();
    !triangles.is_empty() && pieces(&triangles) == 1
}

/// How many connected parts `triangles` make, two triangles joined where they
/// share a vertex 1e-6 ft apart.
fn pieces(triangles: &[[[f64; 3]; 3]]) -> usize {
    part_roots(triangles)
        .into_iter()
        .collect::<BTreeSet<usize>>()
        .len()
}

/// The connected part of each of `triangles`, as one triangle index per part,
/// two triangles joined where they share a vertex 1e-6 ft apart.
fn part_roots(triangles: &[[[f64; 3]; 3]]) -> Vec<usize> {
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let key = |p: [f64; 3]| p.map(|v| (v * 1e6).round() as i64);
    let mut parent: Vec<usize> = (0..triangles.len()).collect();
    let mut seen: BTreeMap<[i64; 3], usize> = BTreeMap::new();
    for (index, corners) in triangles.iter().enumerate() {
        for corner in corners {
            match seen.get(&key(*corner)) {
                Some(&other) => {
                    let (a, b) = (root(&mut parent, index), root(&mut parent, other));
                    if a != b {
                        parent[a] = b;
                    }
                }
                None => {
                    seen.insert(key(*corner), index);
                }
            }
        }
    }
    (0..triangles.len())
        .map(|index| root(&mut parent, index))
        .collect()
}

/// Give each covering of `found` (an index into the entities and the area of
/// its saved face, or of the piece of it Revit names) the `GrossArea` of its
/// `Qto_CoveringBaseQuantities` (#1209),
/// in the set it holds or a new one. A value a covering holds is never
/// replaced.
fn add_covering_areas(model: &mut IfcModel, found: &[(usize, f64)]) {
    if found.is_empty() {
        return;
    }
    let mut held: BTreeMap<usize, usize> = BTreeMap::new();
    for (position, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            if set.name == "Qto_CoveringBaseQuantities" {
                held.entry(*element).or_insert(position);
            }
        }
    }
    for &(index, area) in found {
        let gross = Property {
            name: "GrossArea".into(),
            value: PropertyValue::AreaSquareFeet(area),
        };
        match held.get(&index) {
            Some(&position) => {
                if let Some(IfcEntity::ElementPropertySet { set, .. }) =
                    model.entities.get_mut(position)
                {
                    if !has_property(set, "GrossArea") {
                        set.properties.push(gross);
                    }
                }
            }
            None => {
                held.insert(index, model.entities.len());
                model.entities.push(IfcEntity::ElementPropertySet {
                    element: index,
                    set: PropertySet {
                        name: "Qto_CoveringBaseQuantities".into(),
                        properties: vec![gross],
                    },
                });
            }
        }
    }
}

/// Whether `set` has a property called `name`.
fn has_property(set: &PropertySet, name: &str) -> bool {
    set.properties.iter().any(|property| property.name == name)
}

/// Whether `set` has the text property `name` with the value `text`.
fn has_text_property(set: &PropertySet, name: &str, text: &str) -> bool {
    set.properties.iter().any(|property| {
        property.name == name && matches!(&property.value, PropertyValue::Text(t) if t == text)
    })
}

/// Whether a wall's body is a plain extrusion or one with RE-320's stepped top,
/// which a saved mesh includes. A base cut at a floor (#1384) is neither.
fn plain_or_stepped(solid_shape: &Option<SolidShape>, property_set: &Option<PropertySet>) -> bool {
    match (solid_shape, property_set) {
        (None, Some(set)) => !has_property(set, WALL_BASE_SOURCE_PROPERTY),
        (Some(_), Some(set)) => {
            has_text_property(set, "BodyHeightSource", WALL_TOP_STEPPED_BODY_HEIGHT_SOURCE)
                && !has_property(set, WALL_BASE_SOURCE_PROPERTY)
        }
        _ => false,
    }
}

/// The walls that embed a curtain wall (`WallEmbedWallGStep`), ElementId to
/// entity index: drawn as plain or stepped extrusions, alone in their Tag
/// (no other entity of any kind has it), not in `taken`, and with nothing
/// hosted in them but the opening their own curtain wall cuts (an
/// `IfcEntity::WallCutOpening` whose Tag is the curtain wall's: Revit's export
/// holds that void and the raised strip both). Nothing where the model has no
/// curtain wall, so a file without one reads no wall record here, and nothing
/// on a release outside [`EMBED_HOST_REVIT_VERSIONS`]. An `Err`
/// names why the walls' native records were not read.
fn embed_hosts(
    rf: &mut crate::RevitFile,
    model: &IfcModel,
    taken: &BTreeMap<u64, Vec<usize>>,
) -> Result<BTreeMap<u64, usize>, String> {
    if !rf
        .basic_file_info()
        .is_ok_and(|info| EMBED_HOST_REVIT_VERSIONS.contains(&info.version))
    {
        return Ok(BTreeMap::new());
    }
    let element_id = |entity: &IfcEntity, wanted: &str| match entity {
        IfcEntity::BuildingElement {
            ifc_type,
            type_guid: Some(tag),
            ..
        } if ifc_type == wanted => tag.parse::<u64>().ok(),
        _ => None,
    };
    let curtain: BTreeSet<u64> = model
        .entities
        .iter()
        .filter_map(|entity| element_id(entity, "IFCCURTAINWALL"))
        .collect();
    if curtain.is_empty() {
        return Ok(BTreeMap::new());
    }
    // Alone in the Tag is decided over every entity that has it, before any
    // piece is dropped for what it is hosting or how its base was cut.
    let mut by_tag: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, entity) in model.entities.iter().enumerate() {
        if let IfcEntity::BuildingElement {
            type_guid: Some(tag),
            ..
        } = entity
        {
            if let Ok(id) = tag.parse::<u64>() {
                by_tag.entry(id).or_default().push(index);
            }
        }
    }
    let mut walls: BTreeMap<u64, usize> = BTreeMap::new();
    for (id, indices) in &by_tag {
        let [index] = indices.as_slice() else {
            continue;
        };
        let IfcEntity::BuildingElement {
            ifc_type,
            location_feet: Some(_),
            extrusion: Some(_),
            solid_shape,
            property_set,
            ..
        } = &model.entities[*index]
        else {
            continue;
        };
        if ifc_type == "IFCWALL"
            && !taken.contains_key(id)
            && plain_or_stepped(solid_shape, property_set)
        {
            walls.insert(*id, *index);
        }
    }
    let ids: BTreeSet<u64> = walls.keys().copied().collect();
    let steps =
        crate::native_wall_cuts::wall_cut_steps(rf, &ids).map_err(|error| format!("{error:#}"))?;
    // What is hosted in a wall: a mesh already holds the holes Revit cuts in
    // it, so an opening that voids it again would cut twice.
    let mut foreign: BTreeSet<usize> = BTreeSet::new();
    let mut cut_by: BTreeMap<usize, BTreeSet<u64>> = BTreeMap::new();
    for entity in &model.entities {
        match entity {
            IfcEntity::BuildingElement {
                host_element_index: Some(host),
                ..
            }
            | IfcEntity::VoidOpening { host, .. }
            | IfcEntity::WallProfileOpening { host, .. }
            | IfcEntity::HostedCutOpening { host, .. } => {
                foreign.insert(*host);
            }
            IfcEntity::WallCutOpening { host, tag, .. } => match tag.parse::<u64>() {
                Ok(cutter) => {
                    cut_by.entry(*host).or_default().insert(cutter);
                }
                Err(_) => {
                    foreign.insert(*host);
                }
            },
            _ => {}
        }
    }
    Ok(walls
        .into_iter()
        .filter_map(|(id, index)| {
            let cutters: BTreeSet<u64> = steps
                .get(&id)
                .into_iter()
                .flatten()
                .filter(|step| step.kind == WallCutKind::Embed && curtain.contains(&step.cutter))
                .map(|step| step.cutter)
                .collect();
            let own_only = cut_by
                .get(&index)
                .is_none_or(|openings| openings.is_subset(&cutters));
            (!cutters.is_empty() && own_only && !foreign.contains(&index)).then_some((id, index))
        })
        .collect())
}

/// Draw the wall at `index`, one that embeds a curtain wall, from its saved
/// `meshes` where they start [`EMBED_RAISE_MIN_FEET`] above its base and end
/// as far below its top: Revit has cut its end stubs away and raised its base
/// (#1385, RE-340). A wall whose mesh starts at its base keeps its body, as
/// does one whose mesh did not decode whole.
fn raise_embed_host(
    model: &mut IfcModel,
    index: usize,
    meshes: &GraphicsMeshes,
    report: &mut SavedMeshReport,
) {
    if meshes.primitives.is_empty() {
        return;
    }
    if is_partial(meshes) {
        report.embed_partial += 1;
        return;
    }
    let IfcEntity::BuildingElement {
        location_feet: Some(origin),
        rotation_radians,
        extrusion: Some(body),
        solid_shape,
        property_set,
        ..
    } = &mut model.entities[index]
    else {
        return;
    };
    let lowest = meshes
        .primitives
        .iter()
        .flat_map(|primitive| primitive.vertices.iter())
        .map(|vertex| vertex[2])
        .fold(f64::INFINITY, f64::min);
    let (base, top) = (origin[2], origin[2] + body.height_feet);
    if !(lowest - base >= EMBED_RAISE_MIN_FEET && top - lowest >= EMBED_RAISE_MIN_FEET) {
        return;
    }
    let (vertices, triangles) = local_mesh(&meshes.primitives, *origin, *rotation_radians);
    if triangles.is_empty() {
        return;
    }
    report.embed_raised += 1;
    *solid_shape = Some(SolidShape::TriangulatedFaceSet {
        vertices_feet: vertices,
        triangles,
    });
    if let Some(set) = property_set {
        let mut named = false;
        for property in &mut set.properties {
            if property.name == "BodySource" {
                property.value = PropertyValue::Text(SAVED_MESH_BODY_SOURCE.into());
                named = true;
            }
        }
        if !named {
            set.properties.push(Property {
                name: "BodySource".into(),
                value: PropertyValue::Text(SAVED_MESH_BODY_SOURCE.into()),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_box_whole_mesh() {
        let max = [10.0, 4.0, 3.0];
        assert!(covers_box([0.0; 3], max, [0.0; 3], max, 0.8));
    }

    #[test]
    fn covers_box_at_85_percent_on_every_axis() {
        assert!(covers_box(
            [0.0; 3],
            [8.5, 3.4, 2.55],
            [0.0; 3],
            [10.0, 4.0, 3.0],
            0.8
        ));
    }

    #[test]
    fn covers_box_refuses_a_flat_panel_of_a_piece_of_furniture() {
        assert!(!covers_box(
            [0.0; 3],
            [8.5, 3.4, 0.3],
            [0.0; 3],
            [10.0, 4.0, 3.0],
            0.8
        ));
    }

    #[test]
    fn covers_box_ignores_an_axis_where_the_box_is_flat() {
        assert!(covers_box(
            [0.0; 3],
            [10.0, 4.0, 0.2],
            [0.0; 3],
            [10.0, 4.0, 0.0],
            0.8
        ));
    }

    #[test]
    fn a_wall_is_drawn_from_its_whole_mesh_for_the_viewer_only() {
        let whole = GraphicsMeshes {
            primitives: vec![primitive(1)],
            uncut_faces: 33,
            ..Default::default()
        };
        let viewer = SavedMeshFidelity::viewer();
        let upstream = SavedMeshFidelity::default();
        assert!(draws_from_whole_mesh(viewer.walls_from_saved_mesh, &whole));
        assert!(draws_from_whole_mesh(viewer.slabs_from_saved_mesh, &whole));
        assert!(!draws_from_whole_mesh(
            upstream.walls_from_saved_mesh,
            &whole
        ));
        assert!(!draws_from_whole_mesh(
            upstream.slabs_from_saved_mesh,
            &whole
        ));
        let partial = GraphicsMeshes {
            primitives: vec![primitive(1)],
            diagnostics: vec!["object 3: unsupported surface HermiteSurf".into()],
            ..Default::default()
        };
        assert!(!draws_from_whole_mesh(
            viewer.walls_from_saved_mesh,
            &partial
        ));
        let empty = GraphicsMeshes::default();
        assert!(!draws_from_whole_mesh(viewer.walls_from_saved_mesh, &empty));
    }

    fn primitive(render_style_id: i64) -> Primitive {
        Primitive {
            source_owner_id: None,
            object_index: 0,
            face_tag: 0,
            render_style_id,
            material_id: None,
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: Vec::new(),
            triangles: vec![[0, 1, 2]],
            hidden: false,
            filtered: false,
        }
    }

    fn material(name: &str, transparency: f64) -> super::super::MaterialInfo {
        super::super::MaterialInfo {
            name: name.to_string(),
            color_packed: Some(0x00AA_BBCC),
            transparency: Some(transparency),
        }
    }

    #[test]
    fn all_parts_colours_opaque_runs() {
        let materials = [material("Glass", 0.8), material("Steel", 0.0)];
        let styles = BTreeMap::from([(10, 0), (11, 1)]);
        let primitives = [primitive(10), primitive(11)];
        let runs = part_material_runs(&primitives, &styles, &materials, true).unwrap();
        let named: Vec<_> = runs
            .iter()
            .map(|r| (r.triangles, r.material_index))
            .collect();
        assert_eq!(named, [(1, Some(0)), (1, Some(1))]);
    }

    #[test]
    fn all_parts_single_style_body() {
        let materials = [material("Steel", 0.0)];
        let styles = BTreeMap::from([(11, 0)]);
        let primitives = [primitive(11), primitive(11)];
        let runs = part_material_runs(&primitives, &styles, &materials, true).unwrap();
        let named: Vec<_> = runs.iter().map(|r| r.material_index).collect();
        assert!(named.iter().all(|m| *m == Some(0)), "{named:?}");
        assert_eq!(runs.iter().map(|r| r.triangles).sum::<usize>(), 2);
    }

    #[test]
    fn render_material_tiny_transparency_is_opaque() {
        let tiny = 2.35e-38_f64;
        let materials = [material("Render Material", tiny), material("Glass", 0.8)];
        let styles = BTreeMap::from([(10, 0), (11, 1)]);
        let primitives = [primitive(10), primitive(11)];
        let runs = part_material_runs(&primitives, &styles, &materials, true).unwrap();
        assert_eq!(runs[0].material_index, Some(0));
        let alpha = (1.0 - materials[0].transparency.unwrap().clamp(0.0, 1.0)) as f32;
        assert_eq!(alpha, 1.0);
        assert_eq!(runs[1].material_index, Some(1));
    }

    /// A closed cube of side 2 ft, one primitive per face, wound outwards.
    fn cube_primitives() -> Vec<Primitive> {
        let faces: [([f64; 3], [[f64; 3]; 4]); 6] = [
            (
                [0.0, 0.0, -1.0],
                [[0., 0., 0.], [0., 2., 0.], [2., 2., 0.], [2., 0., 0.]],
            ),
            (
                [0.0, 0.0, 1.0],
                [[0., 0., 2.], [2., 0., 2.], [2., 2., 2.], [0., 2., 2.]],
            ),
            (
                [0.0, -1.0, 0.0],
                [[0., 0., 0.], [2., 0., 0.], [2., 0., 2.], [0., 0., 2.]],
            ),
            (
                [0.0, 1.0, 0.0],
                [[0., 2., 0.], [0., 2., 2.], [2., 2., 2.], [2., 2., 0.]],
            ),
            (
                [-1.0, 0.0, 0.0],
                [[0., 0., 0.], [0., 0., 2.], [0., 2., 2.], [0., 2., 0.]],
            ),
            (
                [1.0, 0.0, 0.0],
                [[2., 0., 0.], [2., 2., 0.], [2., 2., 2.], [2., 0., 2.]],
            ),
        ];
        faces
            .into_iter()
            .map(|(normal, corners)| Primitive {
                vertices: corners.to_vec(),
                normals: vec![normal; 4],
                triangles: vec![[0, 1, 2], [0, 2, 3]],
                ..primitive(0)
            })
            .collect()
    }

    #[test]
    fn whole_column_mesh_gives_its_quantities() {
        let primitives = cube_primitives();
        let (vertices, triangles) = local_mesh(&primitives, [0.0; 3], None);
        let found = body_quantities(
            "IFCCOLUMN",
            &primitives,
            &vertices,
            &triangles,
            [0.0; 3],
            false,
        );
        assert!((found.volume.unwrap() - 8.0).abs() < 1e-9, "{found:?}");
        assert!(
            (found.column_volume.unwrap() - 8.0).abs() < 1e-9,
            "{found:?}"
        );
        assert!(
            (found.column_height.unwrap() - 2.0).abs() < 1e-9,
            "{found:?}"
        );
    }

    #[test]
    fn accepted_partial_mesh_gives_no_quantity() {
        let primitives = cube_primitives();
        let (vertices, triangles) = local_mesh(&primitives, [0.0; 3], None);
        for ifc_type in [
            "IFCCOLUMN",
            "IFCPLATE",
            "IFCBEAM",
            "IFCMEMBER",
            "IFCFURNITURE",
        ] {
            let found =
                body_quantities(ifc_type, &primitives, &vertices, &triangles, [0.0; 3], true);
            assert_eq!(found, BodyQuantities::default(), "{ifc_type}");
        }
    }

    #[test]
    fn accepted_partial_mesh_is_marked_partial_and_not_refused() {
        let text = |value: &str| PropertyValue::Text(value.into());
        let mut set = PropertySet {
            name: "Pset".into(),
            properties: vec![
                Property {
                    name: "BodySource".into(),
                    value: text(RECORD_BBOX_BODY_SOURCE),
                },
                Property {
                    name: SAVED_MESH_REFUSAL_PROPERTY.into(),
                    value: text("refused before"),
                },
            ],
        };
        let mut report = SavedMeshReport::default();
        let reason = format!("{SAVED_MESH_PARTIAL_PREFIX}unsupported surface");
        mark_saved_body(&mut report, &mut set, 12, Some(reason.clone()), false);
        let value = |name: &str| {
            set.properties
                .iter()
                .find(|property| property.name == name)
                .map(|property| match &property.value {
                    PropertyValue::Text(text) => text.clone(),
                    _ => String::new(),
                })
        };
        assert_eq!(
            value("BodySource"),
            Some(SAVED_MESH_PARTIAL_BODY_SOURCE.to_string())
        );
        assert_eq!(value(SAVED_MESH_PARTIAL_PROPERTY), Some(reason));
        assert_eq!(value(SAVED_MESH_REFUSAL_PROPERTY), None);
        assert_eq!(
            (report.replaced, report.partial_accepted, report.partial),
            (1, 1, 0)
        );
        assert_eq!(report.triangles, 12);
    }

    #[test]
    fn coarse_candidate_not_reached_says_the_pass_error() {
        assert_eq!(coarse_unreached_reason(None), SAVED_MESH_NO_MESH);
        assert_eq!(
            coarse_unreached_reason(Some("graph too large")),
            "coarse_pass_failed: graph too large"
        );
    }

    #[test]
    fn upstream_rule_unchanged_without_option() {
        let materials = [material("Steel", 0.0), material("Paint", 0.0)];
        let styles = BTreeMap::from([(10, 0), (11, 1)]);
        let primitives = [primitive(10), primitive(11)];
        assert!(part_material_runs(&primitives, &styles, &materials, false).is_none());
    }
}
