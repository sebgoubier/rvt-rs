//! Lot 2 Scenoptic, tâche 5 : pour une cause de maillage partiel (`SavedMeshRefusal`
//! commençant par `partial: `), quels éléments, et que tient la face qui échoue ?
//!
//! - `element` : quelques éléments dont le refus contient la sous-chaîne donnée, avec leur
//!   catégorie, leur nom (famille:type) et TOUTES les causes du refus (l'outil de diagnostic
//!   n'en montre que la première, dans l'ordre alphabétique) ;
//! - `diag` : les diagnostics bruts du décodeur pour ces éléments (niveau de détail Fin), non
//!   tronqués, chiffres compris ;
//! - `face` : pour chaque graphe atteint depuis ces éléments (l'élément, puis les symboles que
//!   nomment ses champs, trois tours au plus), chaque face d'un `Geometry` que
//!   `native_saved_mesh::face` refuse : classe de surface, boucles, arêtes par boucle,
//!   régions, et l'erreur ; pour une face `HermiteSurf`, le résultat du lecteur
//!   `native_parametric_mesh::face` (celui que `RVT_2085_HERMITE_RECOVERY` branche) ; pour
//!   une boucle qui ne se ferme pas, les cassures de `polygon_breaks` ;
//! - `instance` : chaque `GInstance` dont `m_bHasScale` n'est pas faux, avec les longueurs
//!   des colonnes de la matrice de son `InstanceInfo` ;
//! - `graph` : chaque enregistrement atteint dont le graphe n'est pas décodé, et pourquoi.
//!
//! Usage :
//!   cargo run --profile ci -p rvt-probes --example probe_partial_causes -- MODEL.rvt SOUS-CHAINE [N]

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use rvt::RevitFile;
use rvt::ifc::entities::{IfcEntity, PropertyValue};
use rvt::ifc::{ExportOptions, run_export};
use rvt::research::native_document::{Options, extract_graphs};
use rvt::research::native_parameters::ObjectGraph;
use rvt::research::native_saved_mesh::pointer;
use rvt::research::native_saved_scene::extract_at_detail;

fn first_id(v: &serde_json::Value) -> Option<u64> {
    match v {
        serde_json::Value::Number(n) => n.as_u64().filter(|x| *x > 0),
        serde_json::Value::Object(m) => {
            for k in ["id", "value", "m_id", "element_id"] {
                if let Some(x) = m.get(k).and_then(first_id) {
                    return Some(x);
                }
            }
            m.values().find_map(first_id)
        }
        _ => None,
    }
}

/// Les ids que nomment les champs `*symbol*` des objets du graphe.
fn symbols_of(graph: &ObjectGraph) -> Vec<u64> {
    let mut out = Vec::new();
    for object in &graph.objects {
        let serde_json::Value::Object(map) = object.fields.to_json() else {
            continue;
        };
        for (name, value) in &map {
            if name.to_ascii_lowercase().contains("symbol") {
                out.extend(first_id(value));
            }
        }
    }
    out
}

/// Les boucles de la face `fi` et le nombre d'arêtes de chacune.
fn loops_of(g: &ObjectGraph, fi: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut next = pointer(g, fi, &g.objects[fi].fields["m_pFirstLoop"])
        .ok()
        .flatten();
    while let Some(li) = next {
        if !seen.insert(li) || out.len() > 64 {
            break;
        }
        let mut edges = 0;
        let mut cur = pointer(g, li, &g.objects[li].fields["m_next"])
            .ok()
            .flatten();
        let mut walked = BTreeSet::new();
        while let Some(e) = cur.filter(|e| *e != li && walked.insert(*e)) {
            edges += 1;
            let side = g.objects[e].fields["m_pFace"]
                .as_array()
                .and_then(|faces| {
                    faces
                        .iter()
                        .position(|p| pointer(g, e, p).ok().flatten() == Some(fi))
                })
                .unwrap_or(0);
            cur = pointer(g, e, &g.objects[e].fields["m_next"][side])
                .ok()
                .flatten();
        }
        out.push(edges);
        next = pointer(g, li, &g.objects[li].fields["m_nextLoop"])
            .ok()
            .flatten();
    }
    out
}

fn vec3(v: &rvt::research::graph_value::Fv) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    Some([
        a.first()?.as_f64()?,
        a.get(1)?.as_f64()?,
        a.get(2)?.as_f64()?,
    ])
}

fn uv(v: &rvt::research::graph_value::Fv) -> Option<[f64; 2]> {
    let a = v.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?])
}

/// Pour chaque arête de la face plane `fi` qui borde une surface courbe : la classe de
/// celle-ci, et en pieds l'écart le plus grand de ses échantillons évalués au plan, puis aux
/// points que le plan enregistre pour les mêmes échantillons.
fn shared_edges(g: &ObjectGraph, fi: usize) {
    let Some(pi) = pointer(g, fi, &g.objects[fi].fields["m_pSurf"])
        .ok()
        .flatten()
    else {
        return;
    };
    let p = &g.objects[pi].fields;
    let (Some(o), Some(x), Some(y)) =
        (vec3(&p["m_origin"]), vec3(&p["m_xVec"]), vec3(&p["m_yVec"]))
    else {
        return;
    };
    let n = [
        x[1] * y[2] - x[2] * y[1],
        x[2] * y[0] - x[0] * y[2],
        x[0] * y[1] - x[1] * y[0],
    ];
    let nl = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    let mut seen = BTreeSet::new();
    let mut next = pointer(g, fi, &g.objects[fi].fields["m_pFirstLoop"])
        .ok()
        .flatten();
    while let Some(li) = next.filter(|li| seen.insert(*li)) {
        let mut cur = pointer(g, li, &g.objects[li].fields["m_next"])
            .ok()
            .flatten();
        let mut walked = BTreeSet::new();
        while let Some(e) = cur.filter(|e| *e != li && walked.insert(*e)) {
            let edge = &g.objects[e].fields;
            let sides: Vec<Option<usize>> = edge["m_pFace"]
                .as_array()
                .map(|f| f.iter().map(|p| pointer(g, e, p).ok().flatten()).collect())
                .unwrap_or_default();
            let side = sides.iter().position(|s| *s == Some(fi)).unwrap_or(0);
            cur = pointer(g, e, &edge["m_next"][side]).ok().flatten();
            let Some(Some(other)) = sides.get(1 - side) else {
                continue;
            };
            let Some(si) = pointer(g, *other, &g.objects[*other].fields["m_pSurf"])
                .ok()
                .flatten()
            else {
                continue;
            };
            let class = g.objects[si].class_name.as_str();
            let eval: Box<dyn Fn([f64; 2]) -> Option<[f64; 3]>> = match class {
                "Plane" => continue,
                "CylSurf" => {
                    let s = &g.objects[si].fields;
                    let (Some(c), Some(cx), Some(cy), Some(cz), Some(r)) = (
                        vec3(&s["m_center"]),
                        vec3(&s["m_xVec"]),
                        vec3(&s["m_yVec"]),
                        vec3(&s["m_zVec"]),
                        s["m_radius"].as_f64(),
                    ) else {
                        continue;
                    };
                    Box::new(move |q: [f64; 2]| {
                        let (sn, cs) = q[0].sin_cos();
                        Some(std::array::from_fn(|k| {
                            c[k] + r * (cs * cx[k] + sn * cy[k]) + q[1] * cz[k]
                        }))
                    })
                }
                _ => match rvt::research::native_parametric_surface::ParametricSurface::read(g, si)
                {
                    Ok(surface) => Box::new(move |q: [f64; 2]| surface.evaluate(q[0], q[1]).ok()),
                    Err(error) => {
                        println!("  edge {e} other={class} unread={error:#}");
                        continue;
                    }
                },
            };
            let mut samples = Vec::new();
            if let Some(ends) = edge["m_firstAndLastEdgePnts"].as_array() {
                samples.extend(ends.iter());
            }
            if let Some(inner) = edge["m_interiorEdgePnts"].as_array() {
                samples.extend(inner.iter());
            }
            let (mut off_plane, mut apart) = (0.0_f64, 0.0_f64);
            for sample in &samples {
                let (Some(q), Some(own)) = (uv(&sample["uv"][1 - side]), uv(&sample["uv"][side]))
                else {
                    continue;
                };
                let Some(point) = eval(q) else { continue };
                let d: Vec<f64> = (0..3).map(|k| point[k] - o[k]).collect();
                off_plane = off_plane.max(((0..3).map(|k| d[k] * n[k]).sum::<f64>() / nl).abs());
                let mine: [f64; 3] = std::array::from_fn(|k| o[k] + own[0] * x[k] + own[1] * y[k]);
                apart = apart.max(
                    (0..3)
                        .map(|k| (point[k] - mine[k]).powi(2))
                        .sum::<f64>()
                        .sqrt(),
                );
            }
            println!(
                "  edge {e} other={class} samples={} off_plane={off_plane:.3e} apart={apart:.3e}",
                samples.len()
            );
        }
        next = pointer(g, li, &g.objects[li].fields["m_nextLoop"])
            .ok()
            .flatten();
    }
}

fn faces(owner: u64, g: &ObjectGraph) {
    for (oi, object) in g.objects.iter().enumerate() {
        if object.class_name == "GInstance" && object.fields["m_bHasScale"].as_bool() != Some(false)
        {
            let info = pointer(g, oi, &object.fields["m_instanceInfo"])
                .ok()
                .flatten();
            let cols = info
                .and_then(|i| {
                    g.objects[i].fields["m_Trf"]["m_3x3"]
                        .as_array()
                        .map(<[_]>::to_vec)
                })
                .map(|rows| {
                    let m: Vec<Vec<f64>> = rows
                        .iter()
                        .map(|r| {
                            r.as_array()
                                .map(|r| r.iter().filter_map(|x| x.as_f64()).collect())
                                .unwrap_or_default()
                        })
                        .collect();
                    (0..3)
                        .map(|j| {
                            let l = (0..3)
                                .map(|i| m.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0.0))
                                .map(|x| x * x)
                                .sum::<f64>()
                                .sqrt();
                            format!("{l:.4}")
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                });
            println!(
                "instance owner={owner} object={oi} has_scale={:?} resolve_in_view={:?} targets={:?} cols={}",
                object.fields["m_bHasScale"].as_bool(),
                object.fields["m_resolveSymInView"].as_bool(),
                object.fields["m_forbiddenTarget"]["m_targets"].as_u64(),
                cols.unwrap_or_else(|| "?".into())
            );
        }
        if object.class_name != "Geometry" {
            continue;
        }
        let Some(list) = object.fields["m_pFaces"].as_array() else {
            continue;
        };
        let mut refused = 0;
        for ptr in list {
            let Some(fi) = pointer(g, oi, ptr).ok().flatten() else {
                continue;
            };
            let Err(error) = rvt::research::native_saved_mesh::face(g, fi) else {
                continue;
            };
            refused += 1;
            let face = &g.objects[fi];
            let surface = pointer(g, fi, &face.fields["m_pSurf"]).ok().flatten();
            let class = surface.map_or("?", |s| g.objects[s].class_name.as_str());
            let regions = face.fields["m_faceRegions"]
                .as_array()
                .map_or(0, <[_]>::len);
            let region_classes: Vec<String> = face.fields["m_faceRegions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| pointer(g, fi, r).ok().flatten())
                .map(|ri| {
                    let s = pointer(g, ri, &g.objects[ri].fields["m_pSurf"])
                        .ok()
                        .flatten();
                    format!(
                        "{}/{:?}",
                        s.map_or("?", |s| g.objects[s].class_name.as_str()),
                        loops_of(g, ri)
                    )
                })
                .collect();
            println!(
                "face owner={owner} geometry={oi} face={fi} surface={class} loops={:?} regions={regions} {region_classes:?} error={error:#}",
                loops_of(g, fi)
            );
            if class == "HermiteSurf" {
                match rvt::research::native_parametric_mesh::face(g, fi) {
                    Ok(mesh) => println!("  hermite_reader ok triangles={}", mesh.triangles.len()),
                    Err(e) => println!("  hermite_reader error={e:#}"),
                }
            }
            if format!("{error:#}").contains("does not close")
                || matches!(class, "HermiteSurf" | "SurfRev" | "RuledSurf" | "ConeSurf")
            {
                if let Ok((_, breaks)) =
                    rvt::research::native_parametric_mesh::polygon_breaks(g, fi)
                {
                    for b in breaks.iter().take(4) {
                        println!("  break {b:?}");
                    }
                }
            }
            let text = format!("{error:#}");
            if class == "Plane"
                && (text.contains("shared curved edge") || text.contains("disagree"))
            {
                shared_edges(g, fi);
            }
        }
        if refused > 0 {
            println!(
                "geometry owner={owner} object={oi} faces={} refused={refused}",
                list.len()
            );
        }
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: MODEL.rvt SOUS-CHAINE [N]");
    let needle = args.next().expect("usage: MODEL.rvt SOUS-CHAINE [N]");
    let n: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(3);

    let mut rf = RevitFile::open(&path)?;
    let model = run_export(&mut rf, &ExportOptions::default())?.model;
    let mut category = BTreeMap::new();
    for entity in &model.entities {
        if let IfcEntity::ElementPropertySet { element, set } = entity {
            for p in &set.properties {
                if let (PropertyValue::Label(v) | PropertyValue::Text(v), "Category") =
                    (&p.value, p.name.as_str())
                {
                    category.insert(*element, v.clone());
                }
            }
        }
    }
    let mut picked: Vec<u64> = Vec::new();
    let mut per_family: BTreeMap<String, usize> = BTreeMap::new();
    for (index, entity) in model.entities.iter().enumerate() {
        let IfcEntity::BuildingElement {
            name,
            type_guid: Some(tag),
            property_set: Some(set),
            ..
        } = entity
        else {
            continue;
        };
        let refusal = set.properties.iter().find_map(|p| match &p.value {
            PropertyValue::Text(t) | PropertyValue::Label(t) if p.name == "SavedMeshRefusal" => {
                Some(t.as_str())
            }
            _ => None,
        });
        let Some(refusal) = refusal.filter(|r| r.starts_with("partial: ") && r.contains(&needle))
        else {
            continue;
        };
        let family = name.split(':').next().unwrap_or(name).trim().to_string();
        let seen = per_family.entry(family).or_default();
        *seen += 1;
        let Ok(id) = tag.parse::<u64>() else { continue };
        if *seen <= n && picked.len() < 16 {
            picked.push(id);
            println!(
                "element id={id} category={} name={name} refusal={refusal}",
                category.get(&index).map_or("-", String::as_str)
            );
        }
    }
    println!("families {:?}", per_family.iter().collect::<Vec<_>>());
    let ids: BTreeSet<u64> = picked.iter().copied().collect();
    if ids.is_empty() {
        return Ok(());
    }
    let options = Options {
        selected_ids: ids.clone(),
        max_graph_values: 2_000_000,
        max_graph_objects: 2_000_000,
        ..Options::default()
    };
    let scene = extract_at_detail(&mut rf, &options, 3)?;
    for element in &scene.elements {
        for d in &element.meshes.diagnostics {
            println!("diag id={} {d}", element.identity.element_id);
        }
    }

    let mut wanted = ids;
    let mut done: BTreeSet<u64> = BTreeSet::new();
    for _ in 0..3 {
        if wanted.is_empty() {
            break;
        }
        let opts = Options {
            selected_ids: wanted.clone(),
            channels: BTreeSet::from([102, 103]),
            max_graph_values: 2_000_000,
            max_graph_objects: 2_000_000,
            ..Options::default()
        };
        done.extend(&wanted);
        let mut next = BTreeSet::new();
        extract_graphs(&mut rf, &opts, |record| {
            let owner = record.identity.element_id;
            match &record.graph {
                None => println!(
                    "graph owner={owner} channel={} class={} undecoded={}",
                    record.channel,
                    record.class_name.as_deref().unwrap_or("?"),
                    record.diagnostic.as_deref().unwrap_or("-")
                ),
                Some(g) => {
                    faces(owner, g);
                    next.extend(symbols_of(g).into_iter().filter(|s| !done.contains(s)));
                }
            }
            Ok(())
        })?;
        wanted = next;
    }
    Ok(())
}
