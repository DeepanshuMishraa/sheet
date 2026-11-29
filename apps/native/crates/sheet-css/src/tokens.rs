//! Splitting CSS values: top-level commas and whitespace, with parentheses and quotes respected.

/// Splits `s` on `sep` outside parentheses and quotes.
pub fn split_top(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, c) if c == sep && depth == 0 => {
                out.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

/// Splits on whitespace outside parentheses and quotes.
pub fn split_ws(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        let boundary = quote.is_none() && depth == 0 && c.is_whitespace();
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            _ => {}
        }
        if boundary {
            if let Some(s0) = start.take() {
                out.push(&s[s0..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s0) = start {
        out.push(&s[s0..]);
    }
    out
}

/// `name(args)` → `(name, args)`, lowercased name.
pub fn function(s: &str) -> Option<(String, &str)> {
    let s = s.trim();
    let open = s.find('(')?;
    if !s.ends_with(')') {
        return None;
    }
    let name = s[..open].trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    Some((name.to_ascii_lowercase(), &s[open + 1..s.len() - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_respecting_functions() {
        assert_eq!(split_top("a, rgb(1, 2, 3), b", ','), vec!["a", "rgb(1, 2, 3)", "b"]);
        assert_eq!(split_ws("0 4px rgba(0, 0, 0, .5)  inset"), vec!["0", "4px", "rgba(0, 0, 0, .5)", "inset"]);
        assert_eq!(split_ws(r#""JetBrains Mono" 12px"#), vec![r#""JetBrains Mono""#, "12px"]);
    }
}
