//! Reads `.env` text the way the common dotenv libraries do: the last of two equal names wins. And writes it so that it
//! reads back the same.

use anyhow::{Result, bail};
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

/// `.env` text of these values, one line each. Every value reads back exactly as it is.
pub fn text(values: &BTreeMap<String, String>) -> Result<String> {
    values.iter().map(|(name, value)| Ok(format!("{name}={}\n", written(name, value)?))).collect()
}

/// A value as it is written after the `=`: plain when that is safe, else in the first quotes that keep it whole.
fn written(name: &str, value: &str) -> Result<String> {
    let plain = !value.chars().any(|c| c.is_whitespace() || "#'\"`$\\".contains(c));
    let double = format!("\"{}\"", value.replace('\n', "\\n").replace('\r', "\\r").replace('"', "\\\""));
    let forms = [plain.then(|| value.to_string()), Some(format!("'{value}'")), Some(double), Some(format!("`{value}`"))];
    match forms.into_iter().flatten().find(|form| parse(&format!("{name}={form}\n")).get(name).map(String::as_str) == Some(value)) {
        Some(form) => Ok(form),
        None => bail!("the value of {name} can't be written in a .env file so that it reads back the same"),
    }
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

    #[test]
    fn what_is_written_reads_back_the_same() {
        let values: BTreeMap<String, String> = [
            ("PLAIN", "abc-123_x.y/z:8080"),
            ("EMPTY", ""),
            ("SPACES", "  a b  "),
            ("HASH", "x # not a comment"),
            ("EQUALS", "a=b==c"),
            ("LINES", "-----BEGIN KEY-----\nabc\n-----END KEY-----\n"),
            ("SINGLE", "it's"),
            ("DOUBLE", "say \"hi\""),
            ("BOTH", "it's \"both\"\nand a line"),
            ("BACKSLASH", "C:\\Users\\me"),
            ("ESCAPES", "a\\nb 'q' \"r\""),
            ("RETURN", "one\r\ntwo"),
            ("DOLLAR", "${HOME}"),
            ("JSON", "{\"a\": [1, \"#\"]}"),
            ("UNICODE", "grüße ✓"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into();
        let text = text(&values).unwrap();
        assert_eq!(parse(&text), values, "{text}");
        assert!(text.contains("PLAIN=abc-123_x.y/z:8080\n") && text.contains("SPACES='  a b  '\n"));
        // A value that no quotes keep whole is refused instead of changed.
        assert!(super::text(&[("X".to_string(), "'`\\n\"".to_string())].into()).is_err());
    }
}
