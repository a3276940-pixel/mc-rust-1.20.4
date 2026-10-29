//! Generates `src/blocks_generated.rs` from the vanilla data generator's `blocks.json`.
//!
//!   java -DbundlerMainClass=net.minecraft.data.Main -jar server-1.20.4.jar --reports --output gen
//!   cargo run -p mc-world --example gen_registry -- gen/reports/blocks.json crates/world/src/blocks_generated.rs
//!
//! Every state id in the report is checked against the mixed-radix rule the registry relies on
//! (state = first + sum(value_index * stride), last property varying fastest).

use mc_protocol::json::Json;
use std::collections::HashMap;
use std::fmt::Write;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (input, output) = match args.as_slice() {
        [_, i, o] => (i, o),
        _ => {
            eprintln!("usage: gen_registry <blocks.json> <out.rs>");
            std::process::exit(2)
        }
    };
    let text = std::fs::read_to_string(input).expect("read blocks.json");
    let root = Json::parse(&text).expect("parse blocks.json");
    let Json::Object(blocks) = root else {
        panic!("root is not an object")
    };

    struct Block {
        name: String,
        first: u32,
        default: u32,
        props: Vec<usize>,
    }
    let mut prop_defs: Vec<(String, Vec<String>)> = Vec::new();
    let mut prop_index: HashMap<(String, Vec<String>), usize> = HashMap::new();
    let mut out_blocks = Vec::new();
    let mut total_states = 0u32;

    for (name, def) in &blocks {
        let mut props: Vec<(String, Vec<String>)> = match def.get("properties") {
            Some(Json::Object(p)) => p
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_array()
                            .unwrap()
                            .iter()
                            .map(|s| s.as_str().unwrap().to_owned())
                            .collect(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        let states = def.get("states").and_then(Json::as_array).expect("states");
        let ids: Vec<u32> = states
            .iter()
            .map(|s| s.get("id").unwrap().as_f64().unwrap() as u32)
            .collect();
        let first = *ids.iter().min().unwrap();
        // The report lists properties alphabetically, but states are numbered in definition
        // order. Recover that order from strides: the state equal to the first state except
        // property p at value index 1 sits at first + stride(p).
        let value_of = |s: &Json, p: &str| {
            s.get("properties")
                .and_then(|x| x.get(p))
                .and_then(Json::as_str)
                .unwrap()
                .to_owned()
        };
        let base = states
            .iter()
            .find(|s| s.get("id").unwrap().as_f64().unwrap() as u32 == first)
            .unwrap();
        let mut strides = HashMap::new();
        for (pname, values) in &props {
            assert_eq!(
                value_of(base, pname),
                values[0],
                "{name}: first state is not all-zero"
            );
            let stride = states
                .iter()
                .find(|s| {
                    props.iter().all(|(q, qv)| {
                        value_of(s, q)
                            == if q == pname {
                                qv[1].clone()
                            } else {
                                qv[0].clone()
                            }
                    })
                })
                .map(|s| s.get("id").unwrap().as_f64().unwrap() as u32 - first)
                .unwrap();
            strides.insert(pname.clone(), stride);
        }
        props.sort_by_key(|(p, _)| std::cmp::Reverse(strides[p]));
        let default = states
            .iter()
            .find(|s| matches!(s.get("default"), Some(Json::Bool(true))))
            .map(|s| s.get("id").unwrap().as_f64().unwrap() as u32)
            .unwrap_or(first);
        let expected_count: usize = props.iter().map(|(_, v)| v.len()).product();
        assert_eq!(states.len(), expected_count, "{name}: state count");
        // Verify the mixed-radix numbering for every state.
        for s in states {
            let id = s.get("id").unwrap().as_f64().unwrap() as u32;
            let mut offset = 0usize;
            for (pname, values) in &props {
                let v = s
                    .get("properties")
                    .and_then(|p| p.get(pname))
                    .and_then(Json::as_str)
                    .unwrap();
                offset = offset * values.len() + values.iter().position(|x| x == v).unwrap();
            }
            assert_eq!(id, first + offset as u32, "{name}: state numbering");
        }
        total_states += states.len() as u32;
        let prop_ids = props
            .into_iter()
            .map(|p| {
                *prop_index.entry(p.clone()).or_insert_with(|| {
                    prop_defs.push(p);
                    prop_defs.len() - 1
                })
            })
            .collect();
        out_blocks.push(Block {
            name: name.strip_prefix("minecraft:").unwrap_or(name).to_owned(),
            first,
            default,
            props: prop_ids,
        });
    }
    out_blocks.sort_by_key(|b| b.first);
    // States must be contiguous across blocks, starting at 0.
    let mut next = 0;
    for b in &out_blocks {
        assert_eq!(b.first, next, "gap before {}", b.name);
        next += b
            .props
            .iter()
            .map(|&p| prop_defs[p].1.len() as u32)
            .product::<u32>();
    }
    assert_eq!(next, total_states);

    let mut s = String::new();
    writeln!(
        s,
        "// @generated by `cargo run -p mc-world --example gen_registry` from the 1.20.4 data"
    )
    .unwrap();
    writeln!(s, "// generator report (blocks.json). Do not edit by hand.").unwrap();
    writeln!(
        s,
        "// {} blocks, {} block states, {} distinct properties.",
        out_blocks.len(),
        total_states,
        prop_defs.len()
    )
    .unwrap();
    writeln!(s).unwrap();
    writeln!(s, "use crate::registry::{{BlockDef, PropDef}};").unwrap();
    writeln!(s).unwrap();
    writeln!(s, "pub const STATE_COUNT: u32 = {total_states};").unwrap();
    writeln!(s).unwrap();
    writeln!(s, "pub static PROPS: [PropDef; {}] = [", prop_defs.len()).unwrap();
    for (name, values) in &prop_defs {
        let vals: Vec<String> = values.iter().map(|v| format!("{v:?}")).collect();
        writeln!(
            s,
            "    PropDef {{ name: {name:?}, values: &[{}] }},",
            vals.join(", ")
        )
        .unwrap();
    }
    writeln!(s, "];").unwrap();
    writeln!(s).unwrap();
    writeln!(s, "pub static BLOCKS: [BlockDef; {}] = [", out_blocks.len()).unwrap();
    for b in &out_blocks {
        let props: Vec<String> = b.props.iter().map(|p| p.to_string()).collect();
        writeln!(
            s,
            "    BlockDef {{ name: {:?}, first_state: {}, default_state: {}, props: &[{}] }},",
            b.name,
            b.first,
            b.default,
            props.join(", ")
        )
        .unwrap();
    }
    writeln!(s, "];").unwrap();
    std::fs::write(output, s).expect("write output");
    eprintln!(
        "wrote {output}: {} blocks, {total_states} states, {} properties",
        out_blocks.len(),
        prop_defs.len()
    );
}
