use azalea_registry::builtin::EntityKind;
use std::collections::HashMap;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=extra_data/entity_info.json");
    println!("cargo:rerun-if-changed=extra_data/entity_variants.json");

    // warn about entities not mapped to a model/texture
    // defaults helpfully to a red shulker
    let data = std::fs::read_to_string("extra_data/entity_info.json")?;
    let entries: HashMap<String, serde_json::Value> = serde_json::from_str(&data)?;
    if !entries.contains_key("_default") {
        return Err("extra_data/entity_info.json is missing _default".into());
    }

    for kind in (0..=EntityKind::MAX_ID).filter_map(|id| EntityKind::try_from(id).ok()) {
        if !entries.contains_key(kind.to_str()) {
            println!(
                "cargo:warning=extra_data/entity_info.json has no entry for {} (falls back to \"_default\")",
                kind.to_str()
            );
        }
    }
    Ok(())
}
