//! Chat/text components flattened to plain text. Formatting is dropped for now. Translation
//! keys are resolved through an optional translator (the client's language file); without one
//! they are shown as `key[arg, ...]`.

use crate::json::Json;
use crate::nbt::Nbt;

/// Resolves a translation key with already-flattened arguments.
pub type Translate<'a> = &'a dyn Fn(&str, &[String]) -> String;

/// Flatten a JSON text component (login-state disconnect, status MOTD).
pub fn json_to_plain(v: &Json) -> String {
    json_to_plain_with(v, None)
}

pub fn json_to_plain_with(v: &Json, tr: Option<Translate>) -> String {
    let mut out = String::new();
    walk_json(v, &mut out, 0, tr);
    out
}

/// Parse and flatten a JSON text component; falls back to the raw string if it isn't JSON.
pub fn json_str_to_plain(s: &str) -> String {
    json_str_to_plain_with(s, None)
}

pub fn json_str_to_plain_with(s: &str, tr: Option<Translate>) -> String {
    match Json::parse(s) {
        Ok(v) => json_to_plain_with(&v, tr),
        Err(_) => s.to_owned(),
    }
}

fn translated(key: &str, args: Vec<String>, tr: Option<Translate>, out: &mut String) {
    match tr {
        Some(f) => out.push_str(&f(key, &args)),
        None => {
            out.push_str(key);
            if !args.is_empty() {
                out.push('[');
                out.push_str(&args.join(", "));
                out.push(']');
            }
        }
    }
}

fn walk_json(v: &Json, out: &mut String, depth: usize, tr: Option<Translate>) {
    if depth > 64 {
        return;
    }
    match v {
        Json::String(s) => out.push_str(s),
        Json::Array(a) => a.iter().for_each(|c| walk_json(c, out, depth + 1, tr)),
        Json::Object(_) => {
            if let Some(t) = v.get("text").and_then(Json::as_str) {
                out.push_str(t);
            } else if let Some(k) = v.get("translate").and_then(Json::as_str) {
                let args = v
                    .get("with")
                    .and_then(Json::as_array)
                    .unwrap_or_default()
                    .iter()
                    .map(|a| {
                        let mut s = String::new();
                        walk_json(a, &mut s, depth + 1, tr);
                        s
                    })
                    .collect();
                translated(k, args, tr, out);
            }
            if let Some(extra) = v.get("extra").and_then(Json::as_array) {
                extra.iter().for_each(|c| walk_json(c, out, depth + 1, tr));
            }
        }
        Json::Number(n) => out.push_str(&n.to_string()),
        Json::Bool(b) => out.push_str(&b.to_string()),
        Json::Null => {}
    }
}

/// Flatten an NBT text component (configuration/play state since 1.20.3).
pub fn nbt_to_plain(v: &Nbt) -> String {
    nbt_to_plain_with(v, None)
}

pub fn nbt_to_plain_with(v: &Nbt, tr: Option<Translate>) -> String {
    let mut out = String::new();
    walk_nbt(v, &mut out, 0, tr);
    out
}

fn walk_nbt(v: &Nbt, out: &mut String, depth: usize, tr: Option<Translate>) {
    if depth > 64 {
        return;
    }
    match v {
        Nbt::String(s) => out.push_str(s),
        Nbt::List(_, items) => items.iter().for_each(|c| walk_nbt(c, out, depth + 1, tr)),
        Nbt::Compound(_) => {
            if let Some(t) = v.get("text").and_then(Nbt::as_str) {
                out.push_str(t);
            } else if let Some(t) = v.get("").and_then(Nbt::as_str) {
                // Heterogeneous lists wrap plain strings as {"": "..."}.
                out.push_str(t);
            } else if let Some(k) = v.get("translate").and_then(Nbt::as_str) {
                let args = v
                    .get("with")
                    .and_then(Nbt::as_list)
                    .unwrap_or_default()
                    .iter()
                    .map(|a| {
                        let mut s = String::new();
                        walk_nbt(a, &mut s, depth + 1, tr);
                        s
                    })
                    .collect();
                translated(k, args, tr, out);
            }
            if let Some(extra) = v.get("extra").and_then(Nbt::as_list) {
                extra.iter().for_each(|c| walk_nbt(c, out, depth + 1, tr));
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
        let s =
            r#"{"translate":"multiplayer.player.joined","with":[{"text":"Steve"}],"extra":[" !"]}"#;
        assert_eq!(json_str_to_plain(s), "multiplayer.player.joined[Steve] !");
        assert_eq!(json_str_to_plain("\"plain\""), "plain");
        assert_eq!(json_str_to_plain("not json"), "not json");
    }

    #[test]
    fn translates_with_language() {
        let tr = |k: &str, a: &[String]| match k {
            "multiplayer.player.joined" => format!("{} joined the game", a[0]),
            _ => k.to_owned(),
        };
        let s = r#"{"translate":"multiplayer.player.joined","with":[{"text":"Steve"}]}"#;
        assert_eq!(
            json_str_to_plain_with(s, Some(&tr)),
            "Steve joined the game"
        );
        let n = Nbt::Compound(vec![
            (
                "translate".into(),
                Nbt::String("multiplayer.player.joined".into()),
            ),
            (
                "with".into(),
                Nbt::List(8, vec![Nbt::String("Alex".into())]),
            ),
        ]);
        assert_eq!(nbt_to_plain_with(&n, Some(&tr)), "Alex joined the game");
    }

    #[test]
    fn flattens_nbt() {
        let v = Nbt::Compound(vec![
            ("text".into(), Nbt::String("Hello ".into())),
            (
                "extra".into(),
                Nbt::List(
                    10,
                    vec![Nbt::Compound(vec![(
                        "".into(),
                        Nbt::String("world".into()),
                    )])],
                ),
            ),
        ]);
        assert_eq!(nbt_to_plain(&v), "Hello world");
    }
}
