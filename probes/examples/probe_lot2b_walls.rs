//! Lot 2b (Scenoptic, research, not committed): the walls the viewer draws as
//! a unit cube against the mesh Revit saved for them, and one element traced.
//!
//! Usage:
//!   cargo run --release -p rvt-probes --example probe_lot2b_walls -- MODEL.rvt [TRACE_ID...]
//!
//! Prints one `wall` JSON line per wall the export draws, then a `summary`
//! line, then one `trace` line per TRACE_ID (export entity, drawn box, saved
//! mesh box). Feet, model frame for the drawn geometry, document frame for the
//! saved mesh.

use anyhow::{Context, Result};
use rvt::RevitFile;
use rvt::ifc::element_meshes::{ElementBody, GeometrySource, for_each_element_mesh};
use rvt::ifc::entities::{IfcEntity, PropertyValue};
use rvt::ifc::{ExportOptions, run_export_with_limits_and_control};
use rvt::research::native_document::Options;
use rvt::research::native_saved_scene::extract_for_viewer;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

type V = [f64; 3];

#[derive(Default, Clone)]
struct Bx {
    lo: V,
    hi: V,
    seen: bool,
}
impl Bx {
    fn grow(&mut self, p: V) {
        if !self.seen {
            self.lo = p;
            self.hi = p;
            self.seen = true;
        }
        for (a, value) in p.into_iter().enumerate() {
            self.lo[a] = self.lo[a].min(value);
            self.hi[a] = self.hi[a].max(value);
        }
    }
    fn js(&self) -> serde_json::Value {
        let r = |x: f64| (x * 100.0).round() / 100.0;
        json!([self.lo.map(r), self.hi.map(r)])
    }
}

fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn norm(a: V) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn xf(m: &[f32; 16], p: [f32; 3]) -> V {
    [0, 1, 2].map(|a| (m[a] * p[0] + m[4 + a] * p[1] + m[8 + a] * p[2] + m[12 + a]) as f64)
}

#[derive(Default)]
struct Drawn {
    cube: bool,
    provenance: String,
    area: f64,
    bx: Bx,
    colors: Vec<[f32; 4]>,
    triangles: usize,
}

fn props(entity: &IfcEntity) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let IfcEntity::BuildingElement { property_set, .. } = entity {
        for p in property_set.iter().flat_map(|s| &s.properties) {
            let v = match &p.value {
                PropertyValue::Text(t) | PropertyValue::Label(t) => t.clone(),
                other => format!("{other:?}"),
            };
            out.insert(p.name.clone(), v.chars().take(160).collect());
        }
    }
    out
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().context("usage: MODEL.rvt [TRACE_ID...]")?;
    let mut traces: BTreeSet<u64> = args[1..].iter().filter_map(|a| a.parse().ok()).collect();
    let guids: BTreeSet<String> = args[1..]
        .iter()
        .filter(|a| a.parse::<u64>().is_err())
        .cloned()
        .collect();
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
    for (index, guid) in &model.global_ids.elements {
        if guids.contains(guid) {
            if let Some(IfcEntity::BuildingElement {
                type_guid: Some(tag),
                ..
            }) = model.entities.get(*index)
            {
                eprintln!("guid {guid} -> entity {index} tag {tag}");
                if let Ok(id) = tag.parse() {
                    traces.insert(id);
                }
            } else {
                eprintln!("guid {guid} -> entity {index} (not a building element)");
            }
        }
    }

    // Hosts of openings rvt-rs reads, by entity index.
    let mut openings: BTreeMap<usize, usize> = BTreeMap::new();
    for e in &model.entities {
        match e {
            IfcEntity::WallProfileOpening { host, .. } | IfcEntity::WallCutOpening { host, .. } => {
                *openings.entry(*host).or_default() += 1
            }
            _ => {}
        }
    }

    let mut drawn: BTreeMap<usize, Drawn> = BTreeMap::new();
    for_each_element_mesh(model, |m| {
        let d = drawn.entry(m.entity_index).or_default();
        d.provenance = format!("{:?}", m.provenance);
        if !d.colors.contains(&m.color) {
            d.colors.push(m.color);
        }
        let tri: Vec<[V; 3]> = match m.body {
            ElementBody::UnitCube => {
                d.cube = true;
                let c = |x: f32, y: f32, z: f32| xf(&m.matrix, [x, y, z]);
                let p: Vec<V> = (0..8)
                    .map(|i| {
                        c(
                            if i & 1 == 0 { -0.5 } else { 0.5 },
                            if i & 2 == 0 { -0.5 } else { 0.5 },
                            if i & 4 == 0 { -0.5 } else { 0.5 },
                        )
                    })
                    .collect();
                for q in &p {
                    d.bx.grow(*q);
                }
                let faces = [
                    [0, 1, 3, 2],
                    [4, 5, 7, 6],
                    [0, 1, 5, 4],
                    [2, 3, 7, 6],
                    [0, 2, 6, 4],
                    [1, 3, 7, 5],
                ];
                faces
                    .iter()
                    .flat_map(|f| [[p[f[0]], p[f[1]], p[f[2]]], [p[f[0]], p[f[2]], p[f[3]]]])
                    .collect()
            }
            ElementBody::Mesh { positions, indices } => indices
                .chunks(3)
                .map(|t| {
                    t.iter()
                        .map(|&i| {
                            let i = i as usize * 3;
                            xf(
                                &m.matrix,
                                [positions[i], positions[i + 1], positions[i + 2]],
                            )
                        })
                        .collect::<Vec<_>>()
                        .try_into()
                        .unwrap()
                })
                .collect(),
        };
        if traces.contains(&m.element_id.map_or(0, u64::from)) {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(format!("drawn_{}.obj", m.element_id.unwrap_or(0)))
                .unwrap();
            for t in &tri {
                for p in t {
                    writeln!(f, "v {} {} {}", p[0], p[1], p[2]).unwrap();
                }
                writeln!(f, "f -3 -2 -1").unwrap();
            }
        }
        for t in tri {
            for p in t {
                d.bx.grow(p);
            }
            d.area += 0.5 * norm(cross(sub(t[1], t[0]), sub(t[2], t[0])));
            d.triangles += 1;
        }
    });

    // Walls (and traces) by ElementId.
    let mut walls: BTreeMap<u64, usize> = BTreeMap::new();
    let mut traced: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (i, e) in model.entities.iter().enumerate() {
        let IfcEntity::BuildingElement {
            ifc_type,
            type_guid: Some(tag),
            ..
        } = e
        else {
            continue;
        };
        let Ok(id) = tag.parse::<u64>() else { continue };
        if traces.contains(&id) {
            traced.entry(id).or_default().push(i);
        }
        if matches!(ifc_type.as_str(), "IFCWALL" | "IFCWALLSTANDARDCASE") {
            walls.insert(id, i);
        }
    }
    let ids: BTreeSet<u64> = walls
        .keys()
        .copied()
        .chain(traces.iter().copied())
        .collect();
    let elements = extract_for_viewer(
        &mut rf,
        &Options {
            selected_ids: ids,
            max_graph_values: 1_000_000,
            max_graph_objects: 1_000_000,
            ..Options::default()
        },
        3,
        false,
    )?;

    struct Saved {
        status: String,
        prims: usize,
        tris: usize,
        area: f64,
        inclined: f64,
        bx: Bx,
        diag: Vec<String>,
        unbounded: usize,
        uncut: usize,
    }
    let mut saved: BTreeMap<u64, Saved> = BTreeMap::new();
    for el in &elements {
        if traces.contains(&el.id) {
            let mut obj = String::new();
            let mut base = 1usize;
            for p in &el.meshes.primitives {
                for v in &p.vertices {
                    obj += &format!(
                        "v {} {} {}
",
                        v[0], v[1], v[2]
                    );
                }
                for t in &p.triangles {
                    obj += &format!(
                        "f {} {} {}
",
                        t[0] as usize + base,
                        t[1] as usize + base,
                        t[2] as usize + base
                    );
                }
                base += p.vertices.len();
            }
            std::fs::write(format!("trace_{}.obj", el.id), obj)?;
        }
        let mut s = Saved {
            status: el.status.clone(),
            prims: el.meshes.primitives.len(),
            tris: 0,
            area: 0.0,
            inclined: 0.0,
            bx: Bx::default(),
            unbounded: el.meshes.unbounded_faces,
            uncut: el.meshes.uncut_faces,
            diag: el
                .meshes
                .diagnostics
                .iter()
                .take(3)
                .map(|d| d.chars().take(160).collect())
                .collect(),
        };
        for p in &el.meshes.primitives {
            for t in &p.triangles {
                let c = t.map(|i| p.vertices.get(i as usize).copied());
                let [Some(a), Some(b), Some(c)] = c else {
                    continue;
                };
                let n = cross(sub(b, a), sub(c, a));
                let l = norm(n);
                if l < 1e-12 {
                    continue;
                }
                s.tris += 1;
                s.area += 0.5 * l;
                let nz = (n[2] / l).abs();
                if nz > 0.02 && nz < 0.98 {
                    s.inclined += 0.5 * l;
                }
                for q in [a, b, c] {
                    s.bx.grow(q);
                }
            }
        }
        saved.insert(el.id, s);
    }

    let mut sum: BTreeMap<&str, (usize, f64)> = BTreeMap::new();
    let mut add = |k: &'static str, a: f64| {
        let e = sum.entry(k).or_insert((0, 0.0));
        e.0 += 1;
        e.1 += a * 0.3048 * 0.3048;
    };
    for (&id, &i) in &walls {
        let d = drawn.get(&i);
        let s = saved.get(&id);
        let p = props(&model.entities[i]);
        let cube = d.is_some_and(|d| d.cube);
        let darea = d.map_or(0.0, |d| d.area);
        add("murs", darea);
        if cube {
            add("murs_cube", darea);
            match s {
                Some(s) if s.tris > 0 && s.status == "decoded_saved_graphics" => {
                    add("murs_cube_maillage_ok", darea);
                    if s.inclined > 0.05 * s.area {
                        add("murs_cube_maillage_incline", darea);
                    }
                    if s.tris > 12 {
                        add("murs_cube_maillage_plus_12_tri", darea);
                    }
                }
                Some(s) if s.tris > 0 => add("murs_cube_maillage_partiel", darea),
                Some(_) => add("murs_cube_maillage_vide", darea),
                None => add("murs_cube_sans_graphique", darea),
            }
            if openings.contains_key(&i) {
                add("murs_cube_avec_ouvertures_lues", darea);
            }
        }
        println!(
            "{}",
            json!({
                "wall": id,
                "provenance": d.map(|d| d.provenance.clone()),
                "cube": cube,
                "drawnM2": (darea * 0.0929).round(),
                "drawnBox": d.map(|d| d.bx.js()),
                "openingsRead": openings.get(&i),
                "bodySource": p.get("BodySource"),
                "savedMeshRefusal": p.get("SavedMeshRefusal"),
                "saved": s.map(|s| json!({
                    "status": s.status, "prims": s.prims, "tris": s.tris,
                    "m2": (s.area * 0.0929).round(), "inclinedShare": (s.inclined / s.area.max(1e-9) * 100.0).round() / 100.0,
                    "box": s.bx.js(), "diag": s.diag, "unbounded": s.unbounded, "uncut": s.uncut,
                })),
            })
        );
    }
    let summary: BTreeMap<_, _> = sum
        .iter()
        .map(|(k, (n, a))| (*k, json!({"n": n, "m2": a.round()})))
        .collect();
    println!("{}", json!({ "summary": summary }));

    for (id, idx) in &traced {
        for &i in idx {
            let e = &model.entities[i];
            let IfcEntity::BuildingElement {
                ifc_type,
                name,
                location_feet,
                rotation_radians,
                ..
            } = e
            else {
                continue;
            };
            let d = drawn.get(&i);
            println!(
                "{}",
                json!({
                    "trace": id, "entity": i, "ifcType": ifc_type, "name": name,
                    "locationFeet": location_feet, "rotation": rotation_radians,
                    "drawn": d.map(|d| json!({"provenance": d.provenance, "cube": d.cube, "box": d.bx.js(), "tris": d.triangles, "colors": d.colors})),
                    "material": model.entities.get(i).and_then(|e| match e { IfcEntity::BuildingElement { material_index: Some(m), .. } => model.materials.get(*m).map(|m| format!("{:?}", m).chars().take(300).collect::<String>()), _ => None }),
                    "props": props(e),
                })
            );
        }
        if let Some(s) = saved.get(id) {
            println!(
                "{}",
                json!({"trace": id, "saved": {"status": s.status, "prims": s.prims, "tris": s.tris, "box": s.bx.js(), "inclinedShare": s.inclined / s.area.max(1e-9), "diag": s.diag}})
            );
        }
    }
    let _ = GeometrySource::Extrusion;
    Ok(())
}
