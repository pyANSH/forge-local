//! Reads `.env` text the way the common dotenv libraries do: the last of two equal names wins.

use std::collections::BTreeMap;

pub fn parse(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let end = rest.find('\n').unwrap_or(rest.len());
        let line = rest[..end].trim_start();
        let line_start = end - line.len().min(end);
        let after = &rest[(end + 1).min(rest.len())..];
        let body = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let Some((name, _)) = body.split_once('=').filter(|_| !line.starts_with('#')) else {
            rest = after;
            continue;
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            rest = after;
            continue;
        }
        let equals = line_start + rest[line_start..].find('=').unwrap_or(0) + 1;
        let value = rest[equals..].trim_start_matches([' ', '\t']);
        let quote = value.chars().next().filter(|c| ['"', '\'', '`'].contains(c));
        if let Some((q, close)) = quote.and_then(|q| closing(&value[1..], q).map(|i| (q, i))) {
            let inner = &value[1..1 + close];
            let plain = if q == '"' { inner.replace("\\n", "\n").replace("\\r", "\r").replace("\\\"", "\"") } else { inner.to_string() };
            out.insert(name.to_string(), plain);
            let tail = &value[close + 2..];
            rest = tail.find('\n').map_or("", |i| &tail[i + 1..]);
        } else {
            let raw = &rest[equals..end];
            out.insert(name.to_string(), raw.split('#').next().unwrap_or("").trim().to_string());
            rest = after;
        }
    }
    out
}

fn closing(text: &str, quote: char) -> Option<usize> {
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if c == quote && !escaped {
            return Some(i);
        }
        escaped = c == '\\' && !escaped && quote == '"';
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_dotenv_reads() {
        let v = parse("# note\nA=1\nexport B = two # comment\nC=\"x # y\\nz\"\nD='raw\\n'\nE=\nKEY=\"-----BEGIN\nabc\n-----END\"\r\nA=last\n  F=a=b\nURL=https://x/y?z=1\nbad line\nG=\"open\nH=8");
        assert_eq!(v["A"], "last");
        assert_eq!(v["B"], "two");
        assert_eq!(v["C"], "x # y\nz");
        assert_eq!(v["D"], "raw\\n");
        assert_eq!(v["E"], "");
        assert_eq!(v["KEY"], "-----BEGIN\nabc\n-----END");
        assert_eq!(v["F"], "a=b");
        assert_eq!(v["URL"], "https://x/y?z=1");
        assert_eq!(v["G"], "\"open");
        assert_eq!(v["H"], "8");
        assert_eq!(v.len(), 10);
    }
}
