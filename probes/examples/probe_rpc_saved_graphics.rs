//! Lot 2 Scenoptic : où sont les graphismes enregistrés d'un contenu rendu (RPC : arbres,
//! arbustes, personnages) dont l'export dit `no_saved_mesh` ?
//!
//! Pour quelques instances des catégories Planting et Entourage :
//! - A : la scène enregistrée (canal 103), branches cachées et filtrées comprises, aux niveaux de
//!   détail 1, 2 et 3 : statut, primitives (cachées, filtrées), diagnostics, branches écartées ;
//! - B : les graphes bruts de l'élément et des symboles qu'il nomme, SANS restriction de champs ni
//!   de canal : canal, classe, histogramme des classes d'objets, champs des objets inconnus du
//!   décodeur de maillage.
//!
//! Usage : cargo run --profile ci -p rvt-probes --example probe_rpc_saved_graphics -- MODEL.rvt [N]

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use rvt::RevitFile;
use rvt::research::native_document::{Options, extract_graphs};
use rvt::research::native_saved_scene::{extract_at_detail, extract_including_filtered};
use rvt::research::partition_element_records as per;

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

/// Les ids nommes par les champs `*symbol*`, `*grep*`, `*family*` des objets du graphe, et la
/// liste des champs de la premiere instance de chaque classe.
fn symbols_of(
    graph: &rvt::research::native_parameters::ObjectGraph,
    fields_of: &mut BTreeMap<String, String>,
) -> Vec<u64> {
    let mut out = Vec::new();
    for object in &graph.objects {
        let json = object.fields.to_json();
        let serde_json::Value::Object(map) = json else {
            continue;
        };
        fields_of
            .entry(object.class_name.to_string())
            .or_insert_with(|| map.keys().cloned().collect::<Vec<_>>().join(","));
        for (name, value) in &map {
            let lname = name.to_ascii_lowercase();
            if lname.contains("symbol") || lname.contains("grep") || lname.contains("family") {
                if let Some(id) = first_id(value) {
                    out.push(id);
                }
            }
        }
    }
    out
}

fn main() -> Result<()> {
    let path = std::env::args().nth(1).expect("usage: MODEL.rvt [N]");
    let n: usize = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(4);
    let mut rf = RevitFile::open(&path)?;
    let release = rf.basic_file_info()?.version;
    let declared = rvt::elem_table::declared_ids(&rvt::elem_table::parse_records(&mut rf)?);
    let records = per::scan_category_records_multi(
        &mut rf,
        release,
        &[per::OST_PLANTING, per::OST_ENTOURAGE],
        &declared,
    )?;
    let mut picked: Vec<(u64, i64)> = Vec::new();
    let mut per_cat: BTreeMap<i64, usize> = BTreeMap::new();
    for r in records.iter().filter(|r| r.is_exported_instance()) {
        let c = per_cat.entry(r.builtin_category).or_default();
        if *c < n {
            *c += 1;
            picked.push((u64::from(r.element_id), r.builtin_category));
        }
    }
    println!("file revit={release} picked={}", picked.len());
    let ids: BTreeSet<u64> = picked.iter().map(|p| p.0).collect();
    let options = Options {
        selected_ids: ids.clone(),
        max_graph_values: 2_000_000,
        max_graph_objects: 2_000_000,
        ..Options::default()
    };

    println!("== A : scene enregistree");
    for (label, scene) in [
        (
            "filtered+hidden d3",
            extract_including_filtered(&mut rf, &options),
        ),
        ("d1", extract_at_detail(&mut rf, &options, 1)),
        ("d2", extract_at_detail(&mut rf, &options, 2)),
    ] {
        match scene {
            Err(e) => println!("[{label}] erreur {e}"),
            Ok(scene) => {
                for el in &scene.elements {
                    let m = &el.meshes;
                    let hidden = m.primitives.iter().filter(|p| p.hidden).count();
                    let filtered = m.primitives.iter().filter(|p| p.filtered).count();
                    let tris: usize = m.primitives.iter().map(|p| p.triangles.len()).sum();
                    println!(
                        "[{label}] id={} status={} prims={} hidden={hidden} filtered={filtered} tris={tris} excl_vis={} excl_nonsurf={} rejected_filters={} unbounded={} diag={:?}",
                        el.identity.element_id,
                        el.status,
                        m.primitives.len(),
                        m.excluded_visibility_branches,
                        m.excluded_non_surface_branches,
                        m.rejected_filters,
                        m.unbounded_faces,
                        m.diagnostics.iter().take(6).collect::<Vec<_>>()
                    );
                }
                let seen: BTreeSet<u64> = scene
                    .elements
                    .iter()
                    .map(|e| e.identity.element_id)
                    .collect();
                let missing: Vec<_> = ids.difference(&seen).collect();
                if !missing.is_empty() {
                    println!("[{label}] sans enregistrement canal 103 : {missing:?}");
                }
            }
        }
    }

    println!("== B : graphes bruts (tous canaux, tous champs)");
    let mut wanted = ids.clone();
    let mut done: BTreeSet<u64> = BTreeSet::new();
    let mut fields_of: BTreeMap<String, String> = BTreeMap::new();
    for depth in 0..4 {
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
            let mut hist: BTreeMap<&str, usize> = BTreeMap::new();
            if let Some(g) = &record.graph {
                for o in &g.objects {
                    *hist.entry(o.class_name.as_str()).or_default() += 1;
                }
                for s in symbols_of(g, &mut fields_of) {
                    if !done.contains(&s) {
                        next.insert(s);
                    }
                }
            }
            if let Some(g) = &record.graph {
                if hist.contains_key("GImposter") {
                    let mut conds: BTreeMap<String, usize> = BTreeMap::new();
                    for o in &g.objects {
                        if o.class_name.starts_with("GCondition") {
                            let mut j = o.fields.to_json();
                            if let Some(m) = j.as_object_mut() {
                                m.retain(|k, _| k != "m_GInfo");
                            }
                            *conds.entry(format!("{} {}", o.class_name, j)).or_default() += 1;
                        }
                    }
                    for (c, n) in &conds {
                        println!("  cond x{n} {}", c.chars().take(300).collect::<String>());
                    }
                }
            }
            println!(
                "d{depth} id={} canal={} classe={} status={} diag={:?} objets={:?}",
                record.identity.element_id,
                record.channel,
                record.class_name.as_deref().unwrap_or("?"),
                record.status,
                record.diagnostic,
                hist
            );
            Ok(())
        })?;
        wanted = next;
    }
    for (c, f) in &fields_of {
        println!("champs {c}: {f}");
    }
    Ok(())
}
