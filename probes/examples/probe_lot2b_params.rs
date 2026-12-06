//! Lot 2b (Scenoptic, research): each saved parameter of the given elements,
//! with its storage type, spec, raw value and what an ElementId names.
//!
//! Usage: probe_lot2b_params MODEL.rvt ID...

use anyhow::{Context, Result};
use rvt::RevitFile;
use rvt::research::native_element_parameters::read;
use std::collections::BTreeSet;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().context("usage: MODEL.rvt ID...")?;
    let ids: BTreeSet<u64> = args[1..].iter().filter_map(|a| a.parse().ok()).collect();
    let mut rf = RevitFile::open(path)?;
    let read = read(&mut rf, &ids)?;
    for (id, parameters) in &read.elements {
        for p in parameters {
            println!(
                "{id}	{:?}	{}	{:?}	{:?}	{}	{:?}	{}	{:?}	{:?}	{:?}	{:?}",
                p.level,
                p.parameter_id,
                p.name,
                p.builtin_label,
                p.storage_type,
                p.spec_type_id.as_deref().unwrap_or("-"),
                serde_json::to_string(&p.value).unwrap_or_default(),
                p.target_name,
                p.source_class,
                p.si_value,
                p.si_unit
            );
        }
    }
    Ok(())
}
