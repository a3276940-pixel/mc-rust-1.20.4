//! Chat/text components flattened to plain text. Formatting is dropped for now; translation
//! keys are shown with their arguments since we don't load a language file yet.

use crate::json::Json;
use crate::nbt::Nbt;

/// Flatten a JSON text component (login-state disconnect, status MOTD).
pub fn json_to_plain(v: &Json) -> String {
    let mut out = String::new();
    walk_json(v, &mut out, 0);
    out
}

/// Parse and flatten a JSON text component; falls back to the raw string if it isn't JSON.
pub fn json_str_to_plain(s: &str) -> String {
    match Json::parse(s) {
        Ok(v) => json_to_plain(&v),
        Err(_) => s.to_owned(),
    }
}

fn walk_json(v: &Json, out: &mut String, depth: usize) {
    if depth > 64 {
        return;
    }
    match v {
        Json::String(s) => out.push_str(s),
        Json::Array(a) => a.iter().for_each(|c| walk_json(c, out, depth + 1)),
        Json::Object(_) => {
            if let Some(t) = v.get("text").and_then(Json::as_str) {
                out.push_str(t);
            } else if let Some(k) = v.get("translate").and_then(Json::as_str) {
                out.push_str(k);
                if let Some(args) = v.get("with").and_then(Json::as_array) {
                    out.push('[');
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        walk_json(a, out, depth + 1);
                    }
                    out.push(']');
                }
            }
            if let Some(extra) = v.get("extra").and_then(Json::as_array) {
                extra.iter().for_each(|c| walk_json(c, out, depth + 1));
            }
        }
        Json::Number(n) => out.push_str(&n.to_string()),
        Json::Bool(b) => out.push_str(&b.to_string()),
        Json::Null => {}
    }
}

/// Flatten an NBT text component (configuration/play state since 1.20.3).
pub fn nbt_to_plain(v: &Nbt) -> String {
    let mut out = String::new();
    walk_nbt(v, &mut out, 0);
    out
}

fn walk_nbt(v: &Nbt, out: &mut String, depth: usize) {
    if depth > 64 {
        return;
    }
    match v {
        Nbt::String(s) => out.push_str(s),
        Nbt::List(_, items) => items.iter().for_each(|c| walk_nbt(c, out, depth + 1)),
        Nbt::Compound(_) => {
            if let Some(t) = v.get("text").and_then(Nbt::as_str) {
                out.push_str(t);
            } else if let Some(t) = v.get("").and_then(Nbt::as_str) {
                // Heterogeneous lists wrap plain strings as {"": "..."}.
                out.push_str(t);
            } else if let Some(k) = v.get("translate").and_then(Nbt::as_str) {
                out.push_str(k);
                if let Some(args) = v.get("with").and_then(Nbt::as_list) {
                    out.push('[');
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        walk_nbt(a, out, depth + 1);
                    }
                    out.push(']');
                }
            }
            if let Some(extra) = v.get("extra").and_then(Nbt::as_list) {
                extra.iter().for_each(|c| walk_nbt(c, out, depth + 1));
            }
        }
        other => {
            if let Some(n) = other.as_i64() {
                out.push_str(&n.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flattens_json() {
        let s = r#"{"translate":"multiplayer.player.joined","with":[{"text":"Steve"}],"extra":[" !"]}"#;
        assert_eq!(json_str_to_plain(s), "multiplayer.player.joined[Steve] !");
        assert_eq!(json_str_to_plain("\"plain\""), "plain");
        assert_eq!(json_str_to_plain("not json"), "not json");
    }

    #[test]
    fn flattens_nbt() {
        let v = Nbt::Compound(vec![
            ("text".into(), Nbt::String("Hello ".into())),
            ("extra".into(), Nbt::List(10, vec![Nbt::Compound(vec![("".into(), Nbt::String("world".into()))])])),
        ]);
        assert_eq!(nbt_to_plain(&v), "Hello world");
    }
}
