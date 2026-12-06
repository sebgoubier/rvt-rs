//! Lot 2b (Scenoptic, research): for each traced ElementId, the render style of
//! each saved primitive, the material name read for that style's id, and the
//! colour the model holds for that name; then the colours the viewer draws.
//!
//! Usage: probe_lot2b_styles MODEL.rvt ID...

use anyhow::{Context, Result};
use rvt::RevitFile;
use rvt::ifc::element_meshes::{MeshColours, for_each_element_mesh_with};
use rvt::ifc::entities::IfcEntity;
use rvt::ifc::{ExportOptions, run_export_with_limits_and_control};
use rvt::research::native_document::Options;
use rvt::research::native_saved_scene::extract_at_detail;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().context("usage: MODEL.rvt ID...")?;
    let ids: BTreeSet<u64> = args[1..].iter().filter_map(|a| a.parse().ok()).collect();
    let bytes = std::fs::read(path)?;
    let large = bytes.len() as u64 > (256 << 20);
    let open = rvt::cli::open_limits(None, None, large);
    let mut walker = rvt::walker::WalkerLimits::default();
    if large {
        walker.max_scan_bytes = rvt::cli::LARGE_MODEL_MAX_INFLATE_BYTES;
    }
    let mut rf = RevitFile::open_bytes_with_limits(bytes, open)?;
    let options = ExportOptions::default()
        .with_saved_mesh_fidelity(rvt::ifc::saved_meshes::SavedMeshFidelity::viewer());
    let run = run_export_with_limits_and_control(
        &mut rf,
        &options,
        walker,
        &rvt::control::WalkerControl::default(),
    )?;
    let model = &run.model;
    let release = model.global_ids.revit_version.unwrap_or(0);
    let records = rvt::elem_table::parse_records(&mut rf)?;
    let declared = rvt::elem_table::declared_ids(&records);
    let names =
        rvt::research::partition_materials::scan_material_names(&mut rf, release, &declared)?;
    let by_name: BTreeMap<&str, (Option<u32>, Option<f64>)> = model
        .materials
        .iter()
        .map(|m| {
            (
                m.name.as_str(),
                (m.color_packed, m.transparency.map(f64::from)),
            )
        })
        .collect();
    println!(
        "{}",
        json!({"release": release, "materialNames": names.len(), "modelMaterials": model.materials.len(),
               "modelMaterialsWithColour": model.materials.iter().filter(|m| m.color_packed.is_some()).count()})
    );
    let scene = extract_at_detail(
        &mut rf,
        &Options {
            selected_ids: ids.clone(),
            max_graph_values: 1_000_000,
            max_graph_objects: 1_000_000,
            ..Options::default()
        },
        3,
    )?;
    for el in &scene.elements {
        let mut styles: BTreeMap<i64, usize> = BTreeMap::new();
        for p in &el.meshes.primitives {
            *styles.entry(p.render_style_id).or_default() += p.triangles.len();
        }
        let styles: Vec<_> = styles
            .iter()
            .map(|(style, tris)| {
                let name = u32::try_from(*style).ok().and_then(|id| names.get(&id));
                let held = name.and_then(|n| by_name.get(n.as_str()));
                json!({"style": style, "tris": tris, "name": name, "inModel": held.is_some(),
                       "colour": held.and_then(|h| h.0).map(|c| format!("{c:06x}")), "transparency": held.and_then(|h| h.1)})
            })
            .collect();
        println!(
            "{}",
            json!({"id": el.id, "status": el.status, "styles": styles, "diag": el.meshes.diagnostics})
        );
    }
    for_each_element_mesh_with(
        model,
        &MeshColours {
            unstyled_neutral: true,
        },
        |m| {
            if ids.contains(&m.element_id.map_or(0, u64::from)) {
                let entity = &model.entities[m.entity_index];
                let (ifc_type, material) = match entity {
                    IfcEntity::BuildingElement {
                        ifc_type,
                        material_index,
                        ..
                    } => (ifc_type.clone(), *material_index),
                    _ => (String::new(), None),
                };
                println!(
                    "{}",
                    json!({"drawn": m.element_id, "ifcType": ifc_type, "material": material.and_then(|i| model.materials.get(i)).map(|m| &m.name),
                       "provenance": format!("{:?}", m.provenance), "color": m.color})
                );
            }
        },
    );
    Ok(())
}
