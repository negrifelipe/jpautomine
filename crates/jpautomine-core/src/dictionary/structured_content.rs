use serde_json::Value;

use crate::tokenizer::filter::escape_html;

const ALLOWED_TAGS: &[&str] = &[
    "span", "div", "ol", "ul", "li", "table", "thead", "tbody", "tfoot", "tr", "th", "td",
    "ruby", "rt", "rp", "br", "a", "details", "summary", "p", "b", "i", "u", "s", "sub", "sup",
    "em", "strong", "hr",
];

const VOID_TAGS: &[&str] = &["br", "hr"];

/// Converts a raw Yomitan glossary JSON string into clean, Anki-compatible HTML.
pub fn glossary_json_to_html(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return escape_html(trimmed).replace('\n', "<br>");
    };

    let mut out = String::new();
    match &val {
        Value::Array(items) if items.len() > 1 => {
            out.push_str("<ol class=\"glossary-list\">");
            for item in items {
                out.push_str("<li class=\"glossary-item\">");
                render_value(item, &mut out);
                out.push_str("</li>");
            }
            out.push_str("</ol>");
        }
        Value::Array(items) if items.len() == 1 => {
            render_value(&items[0], &mut out);
        }
        _ => render_value(&val, &mut out),
    }
    out
}

fn render_value(val: &Value, out: &mut String) {
    match val {
        Value::Null | Value::Bool(_) => {}
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => {
            out.push_str(&escape_html(s).replace('\n', "<br>"));
        }
        Value::Array(arr) => {
            for item in arr {
                render_value(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(ty) = map.get("type").and_then(Value::as_str) {
                match ty {
                    "structured-content" => {
                        if let Some(content) = map.get("content") {
                            render_value(content, out);
                        }
                        return;
                    }
                    "text" => {
                        if let Some(text) = map.get("text").and_then(Value::as_str) {
                            out.push_str(&escape_html(text).replace('\n', "<br>"));
                        }
                        return;
                    }
                    "image" => {
                        if let Some(alt) = map.get("alt").and_then(Value::as_str)
                            && !alt.is_empty()
                        {
                            out.push_str(&escape_html(alt));
                        }
                        return;
                    }
                    _ => {}
                }
            }

            let Some(tag_raw) = map.get("tag").and_then(Value::as_str) else {
                if let Some(content) = map.get("content") {
                    render_value(content, out);
                }
                return;
            };

            let tag = tag_raw.to_ascii_lowercase();
            if !ALLOWED_TAGS.contains(&tag.as_str()) {
                if let Some(content) = map.get("content") {
                    render_value(content, out);
                }
                return;
            }

            out.push('<');
            out.push_str(&tag);

            if let Some(style) = map.get("style").and_then(Value::as_object) {
                let css = render_style(style);
                if !css.is_empty() {
                    out.push_str(" style=\"");
                    out.push_str(&escape_html(&css));
                    out.push('"');
                }
            }

            if let Some(data) = map.get("data").and_then(Value::as_object) {
                for (k, v) in data {
                    if let Some(s) = v.as_str() {
                        out.push_str(" data-");
                        out.push_str(&sanitize_attr_name(k));
                        out.push_str("=\"");
                        out.push_str(&escape_html(s));
                        out.push('"');
                    }
                }
            }

            for (json_key, html_attr) in [
                ("lang", "lang"),
                ("title", "title"),
                ("colSpan", "colspan"),
                ("rowSpan", "rowspan"),
            ] {
                if let Some(v) = map.get(json_key) {
                    let s = match v {
                        Value::String(s) => Some(s.clone()),
                        Value::Number(n) => Some(n.to_string()),
                        _ => None,
                    };
                    if let Some(s) = s {
                        out.push(' ');
                        out.push_str(html_attr);
                        out.push_str("=\"");
                        out.push_str(&escape_html(&s));
                        out.push('"');
                    }
                }
            }

            if tag == "a"
                && let Some(href) = map.get("href").and_then(Value::as_str)
                && (href.starts_with("http://")
                    || href.starts_with("https://")
                    || href.starts_with('#'))
            {
                out.push_str(" href=\"");
                out.push_str(&escape_html(href));
                out.push('"');
            }

            out.push('>');

            if VOID_TAGS.contains(&tag.as_str()) {
                return;
            }

            if let Some(content) = map.get("content") {
                render_value(content, out);
            }

            out.push_str("</");
            out.push_str(&tag);
            out.push('>');
        }
    }
}

fn render_style(style: &serde_json::Map<String, Value>) -> String {
    let mut parts = Vec::new();
    for (k, v) in style {
        let val_str = match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => continue,
        };
        parts.push(format!("{}: {}", camel_to_kebab(k), val_str));
    }
    parts.join("; ")
}

fn camel_to_kebab(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
        }
    }
    out
}

fn sanitize_attr_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_plain_string_array_as_ordered_list() {
        let html = glossary_json_to_html(r#"["to eat", "to consume"]"#);
        assert_eq!(
            html,
            "<ol class=\"glossary-list\"><li class=\"glossary-item\">to eat</li><li class=\"glossary-item\">to consume</li></ol>"
        );
    }

    #[test]
    fn renders_nested_structured_content_with_styles_ruby_and_escaping() {
        let raw = r#"{
            "type": "structured-content",
            "content": {
                "tag": "div",
                "data": {"content": "glossary"},
                "style": {"fontSize": "90%"},
                "content": [
                    {"tag": "ruby", "content": ["食", {"tag": "rt", "content": "た"}]},
                    {"tag": "br"},
                    {"tag": "script", "content": "alert(1)"}
                ]
            }
        }"#;
        let html = glossary_json_to_html(raw);
        assert_eq!(
            html,
            "<div style=\"font-size: 90%\" data-content=\"glossary\"><ruby>食<rt>た</rt></ruby><br>alert(1)</div>"
        );
    }
}
