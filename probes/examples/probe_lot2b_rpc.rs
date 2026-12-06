//! Lot 2b (Scenoptic, research): what each rendered-content element draws at
//! each detail level, with and without the shapes of its `GImposter` filters.
//!
//! Usage: probe_lot2b_rpc MODEL.rvt ID...

use anyhow::{Context, Result};
use rvt::RevitFile;
use rvt::research::native_document::Options;
use rvt::research::native_saved_scene::extract_for_viewer_with_imposters;
use std::collections::BTreeSet;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().context("usage: MODEL.rvt ID...")?;
    let ids: BTreeSet<u64> = args[1..].iter().filter_map(|a| a.parse().ok()).collect();
    let mut rf = RevitFile::open(path)?;
    let options = Options {
        selected_ids: ids,
        max_graph_values: 4_000_000,
        max_graph_objects: 1_000_000,
        ..Options::default()
    };
    for detail in [1, 2, 3] {
        for keep in [false, true] {
            let els = extract_for_viewer_with_imposters(&mut rf, &options, detail, keep)?;
            for el in &els {
                let tris: usize = el.meshes.primitives.iter().map(|p| p.triangles.len()).sum();
                let mut lo = [f64::MAX; 3];
                let mut hi = [f64::MIN; 3];
                let mut styles = BTreeSet::new();
                for p in &el.meshes.primitives {
                    styles.insert(p.render_style_id);
                    for v in &p.vertices {
                        for i in 0..3 {
                            lo[i] = lo[i].min(v[i]);
                            hi[i] = hi[i].max(v[i]);
                        }
                    }
                }
                println!(
                    "id {} detail {detail} keep {keep} prims {} tris {tris} styles {styles:?} box {:?}..{:?} diag {:?}",
                    el.identity.element_id,
                    el.meshes.primitives.len(),
                    lo,
                    hi,
                    el.meshes.diagnostics.iter().take(3).collect::<Vec<_>>()
                );
            }
        }
    }
    Ok(())
}
