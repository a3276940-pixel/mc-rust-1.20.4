//! Translation strings (`lang/en_us.json`) with Java-style `%s` / `%1$s` substitution.

use mc_protocol::json::Json;
use std::collections::HashMap;

#[derive(Default)]
pub struct Lang {
    strings: HashMap<String, String>,
}

impl Lang {
    pub fn parse(json: &str) -> Result<Lang, String> {
        let Json::Object(entries) = Json::parse(json).map_err(|e| e.to_string())? else {
            return Err("language file is not an object".into());
        };
        let strings = entries
            .into_iter()
            .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_owned())))
            .collect();
        Ok(Lang { strings })
    }

    pub fn len(&self) -> usize {
        self.strings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }

    pub fn has(&self, key: &str) -> bool {
        self.strings.contains_key(key)
    }

    /// Translate a key; unknown keys come back unchanged, like vanilla.
    pub fn get(&self, key: &str) -> String {
        self.strings
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_owned())
    }

    pub fn format(&self, key: &str, args: &[&str]) -> String {
        format_java(self.strings.get(key).map_or(key, String::as_str), args)
    }
}

/// `%s` takes the next argument, `%N$s` argument N (1-based), `%%` is a literal percent.
pub fn format_java(pattern: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut next = 0;
    let b = pattern.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if b.get(i + 1) == Some(&b'%') {
                out.push('%');
                i += 2;
                continue;
            }
            if b.get(i + 1) == Some(&b's') {
                out.push_str(args.get(next).copied().unwrap_or(""));
                next += 1;
                i += 2;
                continue;
            }
            // %N$s
            let digits = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            if digits > 0
                && b.get(i + 1 + digits) == Some(&b'$')
                && b.get(i + 2 + digits) == Some(&b's')
            {
                let n: usize = pattern[i + 1..i + 1 + digits].parse().unwrap_or(0);
                out.push_str(args.get(n.wrapping_sub(1)).copied().unwrap_or(""));
                i += 3 + digits;
                continue;
            }
        }
        let ch = pattern[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(
            format_java("%s joined the game", &["Steve"]),
            "Steve joined the game"
        );
        assert_eq!(
            format_java("%2$s then %1$s, 100%%", &["a", "b"]),
            "b then a, 100%"
        );
        assert_eq!(format_java("Привет, %s", &["мир"]), "Привет, мир");
        let l = Lang::parse(r#"{"menu.multiplayer":"Multiplayer","x":"%s/%s"}"#).unwrap();
        assert_eq!(l.get("menu.multiplayer"), "Multiplayer");
        assert_eq!(l.get("missing.key"), "missing.key");
        assert_eq!(l.format("x", &["1", "2"]), "1/2");
    }
}
