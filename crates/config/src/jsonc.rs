//! JSON with comments and trailing commas (VS Code `base/common/json.ts` accepts both in
//! settings.json, keybindings.json, launch.json and theme files).

use serde_json::Value;

/// Removes `//` and `/* */` comments and trailing commas, keeping string contents intact.
pub fn strip(src: &str) -> String {
    let b: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '"' {
            out.push(c);
            i += 1;
            while i < b.len() {
                out.push(b[i]);
                if b[i] == '\\' && i + 1 < b.len() {
                    out.push(b[i + 1]);
                    i += 2;
                    continue;
                }
                if b[i] == '"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < b.len() && b[i + 1] == '/' {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < b.len() && b[i + 1] == '*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == ',' {
            // Trailing comma: next significant char closes an object or array.
            let mut j = i + 1;
            loop {
                while j < b.len() && b[j].is_whitespace() {
                    j += 1;
                }
                if j + 1 < b.len() && b[j] == '/' && b[j + 1] == '/' {
                    while j < b.len() && b[j] != '\n' {
                        j += 1;
                    }
                    continue;
                }
                if j + 1 < b.len() && b[j] == '/' && b[j + 1] == '*' {
                    j += 2;
                    while j + 1 < b.len() && !(b[j] == '*' && b[j + 1] == '/') {
                        j += 1;
                    }
                    j += 2;
                    continue;
                }
                break;
            }
            if j < b.len() && (b[j] == '}' || b[j] == ']') {
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

pub fn parse(src: &str) -> Result<Value, String> {
    let s = strip(src.trim_start_matches('\u{feff}'));
    if s.trim().is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    serde_json::from_str(&s).map_err(|e| e.to_string())
}

/// A member of the object at the top of the text: where its key and its value are.
struct Member {
    key: String,
    start: usize,
    end: usize,
    value: usize,
    comma: Option<usize>,
}

/// The first place at or after `i` that is neither blank nor in a comment.
fn skip(b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
        } else if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            i += 2;
            while i < b.len() && !b[i..].starts_with(b"*/") {
                i += 1;
            }
            i = (i + 2).min(b.len());
        } else {
            break;
        }
    }
    i
}

/// Where the string that starts at `i` ends.
fn string_end(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() && b[i] != b'"' {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    (i + 1).min(b.len())
}

fn value_end(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                i = string_end(b, i);
                if depth == 0 {
                    return i;
                }
                continue;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                if depth <= 1 {
                    return if depth == 1 { i + 1 } else { i };
                }
                depth -= 1;
            }
            b'/' if depth > 0 => {
                i = skip(b, i).max(i + 1);
                continue;
            }
            b',' | b'/' | b' ' | b'\t' | b'\r' | b'\n' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    i
}

/// The members of the object and where it closes.
fn members(src: &str) -> Option<(Vec<Member>, usize, usize)> {
    let b = src.as_bytes();
    let open = skip(b, if src.starts_with('\u{feff}') { 3 } else { 0 });
    if b.get(open) != Some(&b'{') {
        return None;
    }
    let mut out = Vec::new();
    let mut i = skip(b, open + 1);
    while b.get(i) == Some(&b'"') {
        let key_end = string_end(b, i);
        let key = serde_json::from_str(src.get(i..key_end)?).ok()?;
        let colon = skip(b, key_end);
        if b.get(colon) != Some(&b':') {
            return None;
        }
        let value = skip(b, colon + 1);
        let end = value_end(b, value);
        let next = skip(b, end);
        let comma = (b.get(next) == Some(&b',')).then_some(next);
        out.push(Member { key, start: i, end, value, comma });
        i = skip(b, comma.map_or(next, |c| c + 1));
    }
    (b.get(i) == Some(&b'}')).then_some((out, open, i))
}

/// The end of the line, when all that is left of it after `i` is blank or a comment.
fn rest_of_line(b: &[u8], mut i: usize) -> Option<usize> {
    loop {
        match b.get(i) {
            Some(b' ' | b'\t') => i += 1,
            Some(b'\r' | b'\n') => return Some(i),
            Some(b'/') if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                return Some(if b[i - 1] == b'\r' { i - 1 } else { i });
            }
            Some(b'/') if b.get(i + 1) == Some(&b'*') => {
                let end = skip_block(b, i);
                if b[i..end].contains(&b'\n') {
                    return None;
                }
                i = end;
            }
            _ => return None,
        }
    }
}

fn skip_block(b: &[u8], i: usize) -> usize {
    let mut j = i + 2;
    while j < b.len() && !b[j..].starts_with(b"*/") {
        j += 1;
    }
    (j + 2).min(b.len())
}

/// Sets a key of the object at the top (or takes it out, with `None`) and leaves the rest of the
/// text as it is, comments included. `None` when the text is not an object it can change.
pub fn set_key(src: &str, key: &str, value: Option<&Value>) -> Option<String> {
    let mut want = parse(src).ok()?.as_object()?.clone();
    match value {
        Some(v) => {
            want.insert(key.into(), v.clone());
        }
        None => {
            want.remove(key);
        }
    }
    let src = if src.trim().is_empty() { "{\n}\n" } else { src };
    let mut out = src.to_string();
    let (list, open, _) = members(src)?;
    let nl = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let indent = list.first().map(|m| &src[src[..m.start].rfind('\n').map_or(m.start, |n| n + 1)..m.start]);
    let indent = indent.filter(|i| !i.is_empty() && i.trim().is_empty()).unwrap_or("  ").to_string();
    let written = |v: &Value| serde_json::to_string_pretty(v).unwrap_or_default().replace("\n", &format!("{nl}{indent}"));
    match value {
        Some(v) => match (list.iter().rev().find(|m| m.key == key), list.last()) {
            (Some(m), _) => out.replace_range(m.value..m.end, &written(v)),
            (None, Some(last)) => {
                let line = format!("{nl}{indent}{}: {}", Value::from(key), written(v));
                let after = last.comma.map_or(last.end, |c| c + 1);
                let at = rest_of_line(src.as_bytes(), after).unwrap_or(after);
                out.insert_str(at, &line);
                if last.comma.is_none() {
                    out.insert(last.end, ',');
                }
            }
            (None, None) => {
                let line = format!("{nl}{indent}{}: {}", Value::from(key), written(v));
                let end = if src[open + 1..].trim_start_matches([' ', '\t']).starts_with(['\r', '\n', '/']) { "" } else { nl };
                out.insert_str(open + 1, &(line + end));
            }
        },
        // From the last one, so that the places of the others still hold.
        None => {
            for k in (0..list.len()).rev().filter(|k| list[*k].key == key) {
                let m = &list[k];
                let after = m.comma.map_or(m.end, |c| c + 1);
                let line = src[..m.start].rfind('\n').filter(|n| src[*n..m.start].trim().is_empty());
                match (line, rest_of_line(src.as_bytes(), after)) {
                    (Some(n), Some(end)) => out.replace_range(if src[..n].ends_with('\r') { n - 1 } else { n }..end, ""),
                    _ => out.replace_range(m.start..after, ""),
                }
                // The one before it is the last now.
                if let (None, Some(c)) = (m.comma, k.checked_sub(1).and_then(|p| list[p].comma)) {
                    out.replace_range(c..c + 1, "");
                }
            }
        }
    }
    (parse(&out).ok()? == Value::Object(want)).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comments_and_commas() {
        let v = parse("{ // c\n \"a\": \"//x\", /* b */ \"b\": [1,2,], }").unwrap();
        assert_eq!(v["a"], "//x");
        assert_eq!(v["b"][1], 2);
    }

    #[test]
    fn a_key_changes_and_the_comments_stay() {
        let src = "{\n    // letra\n    \"a\": 1, // um\n    \"b\": { \"c\": [1, 2] } /* fim */\n}\n";
        let set = |k: &str, v: Value| set_key(src, k, Some(&v)).unwrap();
        assert_eq!(set("a", 2.into()), src.replace("\"a\": 1", "\"a\": 2"));
        assert_eq!(set("b", true.into()), src.replace("{ \"c\": [1, 2] }", "true"));
        let more = set("d", "x".into());
        assert_eq!(more, "{\n    // letra\n    \"a\": 1, // um\n    \"b\": { \"c\": [1, 2] }, /* fim */\n    \"d\": \"x\"\n}\n");
        // Taking it out gives back the text from before.
        assert_eq!(set_key(&more, "d", None).unwrap(), src);
        assert_eq!(set_key(src, "a", None).unwrap(), "{\n    // letra\n    \"b\": { \"c\": [1, 2] } /* fim */\n}\n");
        assert_eq!(set_key(src, "nada", None).unwrap(), src);
        for (from, to) in [("", "{\n  \"a\": 1\n}\n"), ("{}", "{\n  \"a\": 1\n}"), ("{\r\n}", "{\r\n  \"a\": 1\r\n}"), ("{\"b\":2,}", "{\"b\":2,\n  \"a\": 1}")]
        {
            assert_eq!(set_key(from, "a", Some(&1.into())).unwrap(), to, "{from:?}");
        }
        assert_eq!(set_key("{\"a\":1,\"b\":2}", "b", None).unwrap(), "{\"a\":1}");
        // A key written twice goes away for good.
        assert_eq!(parse(&set_key("{\n\"a\":1,\n\"a\":2\n}", "a", None).unwrap()).unwrap(), serde_json::json!({}));
        assert!(set_key("[1]", "a", None).is_none() && set_key("{ quebrado", "a", None).is_none());
    }
}
