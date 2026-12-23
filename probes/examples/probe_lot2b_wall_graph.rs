//! Lot 2b (Scenoptic, research, not committed): dump the saved graphics graph
//! (channel 103) of the given elements: class counts, then each `Face` with
//! its surface class and the fields it holds, then every object of the classes
//! named after `--class`.
//!
//! Usage:
//!   cargo run --release -p rvt-probes --example probe_lot2b_wall_graph -- MODEL.rvt ID [ID...] [--class NAME ...]

use anyhow::{Context, Result};
use rvt::RevitFile;
use rvt::research::native_document::{Options, extract_graphs};
use std::collections::{BTreeMap, BTreeSet};

fn short(v: &serde_json::Value, n: usize) -> String {
    let s = v.to_string();
    if s.len() > n {
        format!(
            "{}…",
            &s[..s
                .char_indices()
                .take_while(|(i, _)| *i < n)
                .last()
                .map_or(0, |(i, _)| i)]
        )
    } else {
        s
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().context("usage")?;
    let mut ids = BTreeSet::new();
    let mut classes = BTreeSet::new();
    let mut in_class = false;
    for a in &args[1..] {
        if a == "--class" {
            in_class = true;
        } else if in_class {
            classes.insert(a.clone());
        } else if let Ok(id) = a.parse::<u64>() {
            ids.insert(id);
        }
    }
    let mut rf = RevitFile::open(path)?;
    let opts = Options {
        selected_ids: ids,
        channels: std::env::var("CANAL")
            .ok()
            .and_then(|c| c.parse().ok())
            .map_or_else(
                || BTreeSet::from([103]),
                |c: u64| {
                    if c == 0 {
                        BTreeSet::new()
                    } else {
                        BTreeSet::from([c])
                    }
                },
            ),
        max_graph_values: 4_000_000,
        max_graph_objects: 1_000_000,
        ..Options::default()
    };
    extract_graphs(&mut rf, &opts, |r| {
        let Some(g) = r.graph.as_ref() else {
            println!(
                "record {} class {:?} status {} no graph {:?}",
                r.identity.element_id, r.class_name, r.status, r.diagnostic
            );
            return Ok(());
        };
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for o in &g.objects {
            *counts.entry(o.class_name.as_str()).or_default() += 1;
        }
        println!(
            "record {} class {:?} objects {} edges {}",
            r.identity.element_id,
            r.class_name,
            g.objects.len(),
            g.edges.len()
        );
        println!("  classes {counts:?}");
        // pointer targets by (source, offset)
        let mut targets: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for e in &g.edges {
            targets
                .entry(e.source_object_index)
                .or_default()
                .push((e.pointer_offset, e.target_object_index));
        }
        for (i, o) in g.objects.iter().enumerate() {
            if o.class_name == "Face" || classes.contains(&o.class_name) {
                let t: Vec<String> = targets
                    .get(&i)
                    .map(|v| {
                        v.iter()
                            .map(|(off, ti)| format!("@{off}->{}#{ti}", g.objects[*ti].class_name))
                            .collect()
                    })
                    .unwrap_or_default();
                println!(
                    "  obj #{i} tok {} {} fields {} ptrs [{}]",
                    o.token,
                    o.class_name,
                    short(&serde_json::to_value(&o.fields).unwrap_or_default(), 100000),
                    t.join(" ")
                );
            }
        }
        Ok(())
    })?;
    Ok(())
}
