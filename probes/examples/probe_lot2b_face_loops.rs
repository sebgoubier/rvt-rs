//! Lot 2b (Scenoptic, research): the trim loops of one saved face, edge by
//! edge, in the face's surface parameters, with the surface's fields.
//!
//! Usage: probe_lot2b_face_loops MODEL.rvt ELEMENT_ID GEOMETRY_OBJECT FACE_INDEX

use anyhow::{Context, Result};
use rvt::RevitFile;
use rvt::research::native_document::{Options, extract_graphs};
use std::collections::{BTreeMap, BTreeSet};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().context("usage")?;
    let id: u64 = args[1].parse()?;
    let geometry: usize = if args[2] == "-" {
        usize::MAX
    } else {
        args[2].parse()?
    };
    let face_index: usize = args[3].parse()?;
    let mut rf = RevitFile::open(path)?;
    let opts = Options {
        selected_ids: BTreeSet::from([id]),
        channels: BTreeSet::from([103]),
        max_graph_values: 4_000_000,
        max_graph_objects: 1_000_000,
        ..Options::default()
    };
    extract_graphs(&mut rf, &opts, |r| {
        let Some(g) = r.graph.as_ref() else {
            return Ok(());
        };
        let mut by: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for e in &g.edges {
            by.insert(
                (e.source_object_index, e.pointer_offset),
                e.target_object_index,
            );
        }
        let tokens: BTreeMap<u64, usize> = g
            .objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o.token as u64, i))
            .collect();
        let res = |obj: usize, v: &serde_json::Value| -> Option<usize> {
            let off = v.get("offset")?.as_u64()? as usize;
            if let Some(t) = by.get(&(obj, off)) {
                return Some(*t);
            }
            let token = v.get("pointer_token")?.as_u64()?;
            if token == 0 || token == u32::MAX as u64 {
                return None;
            }
            tokens.get(&token).copied()
        };
        let fields = |i: usize| serde_json::to_value(&g.objects[i].fields).unwrap();
        // GEOMETRY_OBJECT "-" : FACE_INDEX is the face's object index.
        let face = if geometry == usize::MAX {
            face_index
        } else {
            let geo = fields(geometry);
            let faces = geo["m_pFaces"].as_array().context("faces")?;
            res(geometry, &faces[face_index]).context("face")?
        };
        let ff = fields(face);
        let surf = res(face, &ff["m_pSurf"]).context("surface")?;
        println!(
            "face #{face} surface {} {}",
            g.objects[surf].class_name,
            fields(surf)
        );
        let mut loop_ptr = ff["m_pFirstLoop"].clone();
        let mut owner = face;
        let mut n = 0;
        while let Some(li) = res(owner, &loop_ptr) {
            let lf = fields(li);
            println!("loop #{li} envelope {}", lf["m_Envelope"]["m_corners"]);
            let mut cur = res(li, &lf["m_next"]);
            let mut guard = 0;
            while let Some(c) = cur {
                if c == li || guard > 500 {
                    break;
                }
                guard += 1;
                let ef = fields(c);
                let pair = ef["m_pFace"].as_array().cloned().unwrap_or_default();
                let side = pair
                    .iter()
                    .position(|p| res(c, p) == Some(face))
                    .unwrap_or(9);
                let ends = &ef["m_firstAndLastEdgePnts"];
                let pts = ef["m_interiorEdgePnts"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let interior = pts.len();
                let mut lo = [f64::MAX; 2];
                let mut hi = [f64::MIN; 2];
                for p in &pts {
                    for k in 0..2 {
                        let x = p["uv"][side][k].as_f64().unwrap_or(0.);
                        lo[k] = lo[k].min(x);
                        hi[k] = hi[k].max(x);
                    }
                }
                if interior > 0 {
                    println!(
                        "    interior u {:.3e}..{:.3e} v {:.3e}..{:.3e}",
                        lo[0], hi[0], lo[1], hi[1]
                    );
                }
                println!(
                    "  edge #{c} side {side} uv0 {} uv1 {} interior {interior} curve {:?}",
                    ends[0]["uv"][side],
                    ends[1]["uv"][side],
                    res(c, &ef["m_pCurve"]).map(|k| g.objects[k].class_name.clone())
                );
                cur = ef["m_next"].get(side).and_then(|p| res(c, p));
            }
            owner = li;
            loop_ptr = lf["m_nextLoop"].clone();
            n += 1;
            if n > 50 {
                break;
            }
        }
        Ok(())
    })?;
    Ok(())
}
