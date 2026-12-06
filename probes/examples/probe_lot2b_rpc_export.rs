//! Lot 2b (Scenoptic, research): every element of the viewer's export whose
//! name reads as planting or entourage, with what the viewer draws for it.
//!
//! Usage: probe_lot2b_rpc_export MODEL.rvt [--fine-off]

use anyhow::{Context, Result};
use rvt::RevitFile;
use rvt::ifc::element_meshes::{ElementBody, MeshColours, for_each_element_mesh_with};
use rvt::ifc::entities::IfcEntity;
use rvt::ifc::{ExportOptions, run_export_with_limits_and_control};
use std::collections::BTreeMap;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().context("usage: MODEL.rvt [--fine-off]")?;
    let mut fidelity = rvt::ifc::saved_meshes::SavedMeshFidelity::viewer();
    if args.iter().any(|a| a == "--fine-off") {
        fidelity.rendered_content_fine = false;
    }
    let mut rf = RevitFile::open(path)?;
    let options = ExportOptions::default().with_saved_mesh_fidelity(fidelity);
    let run = run_export_with_limits_and_control(
        &mut rf,
        &options,
        rvt::walker::WalkerLimits::default(),
        &rvt::control::WalkerControl::default(),
    )?;
    let model = &run.model;
    let mut summary: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for_each_element_mesh_with(
        model,
        &MeshColours {
            unstyled_neutral: true,
        },
        |m| {
            let IfcEntity::BuildingElement {
                name, property_set, ..
            } = &model.entities[m.entity_index]
            else {
                return;
            };
            let low = name.to_lowercase();
            if !["tree", "shrub", "rpc", "plant", "locust", "male", "female"]
                .iter()
                .any(|k| low.contains(k))
            {
                return;
            }
            let tris = match m.body {
                ElementBody::UnitCube => 12,
                ElementBody::Mesh { indices, .. } => indices.len() / 3,
            };
            // Two-sidedness: triangles whose three positions another triangle holds
            // in the opposite order.
            if let ElementBody::Mesh { positions, indices } = m.body {
                let key = |i: u32| {
                    let p = &positions[3 * i as usize..3 * i as usize + 3];
                    [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()]
                };
                let mut seen = std::collections::HashSet::new();
                for t in indices.chunks_exact(3) {
                    seen.insert([key(t[0]), key(t[1]), key(t[2])]);
                }
                let mut reversed = 0usize;
                for t in indices.chunks_exact(3) {
                    let (a, b, c) = (key(t[0]), key(t[1]), key(t[2]));
                    if seen.contains(&[a, c, b]) || seen.contains(&[c, b, a]) || seen.contains(&[b, a, c]) {
                        reversed += 1;
                    }
                }
                if low.contains("locust") || low.contains("shrub") {
                    println!("  two-sided {reversed} of {tris}");
                }
            }
            let detail = property_set
                .as_ref()
                .and_then(|s| s.properties.iter().find(|p| p.name == "SavedMeshDetail"))
                .map(|p| format!("{:?}", p.value));
            let family = name.split(':').next().unwrap_or("").trim().to_string();
            let e = summary.entry(family).or_default();
            e.0 += 1;
            e.1 += tris;
            if matches!(m.body, ElementBody::UnitCube) {
                e.2 += 1;
            }
            println!(
                "{:?} {name:?} tris {tris} colour {:?} provenance {:?} detail {detail:?}",
                m.element_id, m.color, m.provenance
            );
        },
    );
    for (family, (n, tris, cubes)) in summary {
        println!("FAMILY {family:?} elements {n} tris {tris} cubes {cubes}");
    }
    Ok(())
}
