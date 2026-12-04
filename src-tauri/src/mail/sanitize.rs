//! Rust-side HTML email sanitization (`ammonia`) and remote/CID image rewriting.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ammonia::Builder;
use dom_query::Document;

/// Output of sanitizing an untrusted HTML email body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedHtml {
    pub html: String,
    pub has_remote_images: bool,
}

const SAFE_CSS_PROPERTIES: &[&str] = &[
    "background-color",
    "border",
    "border-bottom",
    "border-bottom-color",
    "border-bottom-style",
    "border-bottom-width",
    "border-collapse",
    "border-color",
    "border-left",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-radius",
    "border-right",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-style",
    "border-top",
    "border-top-color",
    "border-top-style",
    "border-top-width",
    "border-width",
    "color",
    "direction",
    "display",
    "font",
    "font-family",
    "font-size",
    "font-style",
    "font-variant",
    "font-weight",
    "height",
    "letter-spacing",
    "line-height",
    "list-style-type",
    "margin",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "opacity",
    "overflow-wrap",
    "padding",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "table-layout",
    "text-align",
    "text-decoration",
    "text-indent",
    "text-transform",
    "unicode-bidi",
    "vertical-align",
    "white-space",
    "width",
    "word-break",
    "word-spacing",
    "word-wrap",
];

/// Sanitizes untrusted email HTML once on ingest via `ammonia`, stripping active
/// elements/handlers/forms and dangerous CSS (`url(`, `expression(`), and
/// rewriting remote `<img src="http(s)://...">` attributes to `data-remote-src`
/// so tracking pixels never auto-load.
pub fn sanitize_email_html(raw_html: &str) -> SanitizedHtml {
    let mut builder = Builder::default();
    builder
        .add_tags(["font", "section", "main", "tfoot"])
        .rm_tags([
            "script", "iframe", "object", "embed", "form", "input", "meta", "base", "link",
            "style", "button", "select", "textarea",
        ])
        .add_clean_content_tags(["iframe", "object", "embed", "noscript"])
        .add_generic_attributes(["style", "dir"])
        .add_tag_attributes("font", ["color", "face", "size"])
        .add_tag_attributes(
            "table",
            [
                "width",
                "height",
                "border",
                "cellpadding",
                "cellspacing",
                "bgcolor",
                "align",
            ],
        )
        .add_tag_attributes(
            "td",
            [
                "width", "height", "align", "valign", "bgcolor", "colspan", "rowspan",
            ],
        )
        .add_tag_attributes(
            "th",
            [
                "width", "height", "align", "valign", "bgcolor", "colspan", "rowspan",
            ],
        )
        .add_tag_attributes("tr", ["align", "valign", "bgcolor"])
        .add_tag_attributes("div", ["align"])
        .add_tag_attributes("p", ["align"])
        .url_schemes(HashSet::from(["http", "https", "mailto", "cid", "data"]))
        .link_rel(Some("noopener noreferrer"))
        .strip_comments(true)
        .attribute_filter(filter_email_attribute);

    let cleaned = builder.clean(raw_html).to_string();
    rewrite_remote_images(&cleaned)
}

/// Rewrites `<img src="cid:...">` attributes to inline `data:` URIs when
/// matching CIDs are present in `cid_data_uris`.
pub fn rewrite_cid_images(html: &str, cid_data_uris: &HashMap<String, String>) -> String {
    if cid_data_uris.is_empty() || !html.to_ascii_lowercase().contains("cid:") {
        return html.to_string();
    }

    let normalized: HashMap<String, &str> = cid_data_uris
        .iter()
        .map(|(k, v)| (normalize_cid(k), v.as_str()))
        .collect();

    let doc = Document::fragment(html);
    let mut changed = false;
    for node in doc.select("img[src]").nodes() {
        let Some(src) = node.attr("src") else {
            continue;
        };
        let trimmed = normalize_url_for_scheme_check(&src);
        let Some(cid_part) = strip_prefix_ignore_ascii_case(&trimmed, "cid:") else {
            continue;
        };
        let key = normalize_cid(cid_part);
        if let Some(data_uri) = normalized.get(&key) {
            if is_allowed_raster_data_uri(data_uri) {
                node.set_attr("src", data_uri);
                changed = true;
            }
        }
    }

    if changed {
        fragment_inner_html(&doc)
    } else {
        html.to_string()
    }
}

fn filter_email_attribute<'u>(
    element: &str,
    attribute: &str,
    value: &'u str,
) -> Option<Cow<'u, str>> {
    if attribute.eq_ignore_ascii_case("style") {
        return sanitize_inline_style(value).map(Cow::Owned);
    }

    if attribute.eq_ignore_ascii_case("src")
        || attribute.eq_ignore_ascii_case("href")
        || attribute.eq_ignore_ascii_case("cite")
    {
        let normalized = normalize_url_for_scheme_check(value);
        let lower = normalized.to_ascii_lowercase();
        if lower.starts_with("data:") {
            let allowed_inline_image = element.eq_ignore_ascii_case("img")
                && attribute.eq_ignore_ascii_case("src")
                && is_allowed_raster_data_uri(&lower);
            if !allowed_inline_image {
                return None;
            }
            return Some(Cow::Owned(normalized));
        } else if lower.starts_with("cid:") {
            if !(element.eq_ignore_ascii_case("img") && attribute.eq_ignore_ascii_case("src")) {
                return None;
            }
            return Some(Cow::Owned(normalized));
        } else if normalized != value {
            return Some(Cow::Owned(normalized));
        }
    }

    Some(Cow::Borrowed(value))
}

/// Strips leading/trailing C0 controls & ASCII space (`<= 0x20`) and internal
/// ASCII tab/CR/LF bytes per WHATWG URL parsing, defeating entity-smuggled
/// schemes like `da&#x09;ta:` and `ht&#x09;tps:`.
fn normalize_url_for_scheme_check(raw: &str) -> String {
    raw.trim_matches(|c: char| (c as u32) <= 0x20)
        .chars()
        .filter(|c| !matches!(*c, '\t' | '\r' | '\n'))
        .collect()
}

fn is_allowed_raster_data_uri(raw: &str) -> bool {
    let normalized = normalize_url_for_scheme_check(raw).to_ascii_lowercase();
    const ALLOWED_PREFIXES: &[&str] = &[
        "data:image/png",
        "data:image/jpeg",
        "data:image/jpg",
        "data:image/gif",
        "data:image/webp",
        "data:image/bmp",
        "data:image/avif",
        "data:image/x-icon",
        "data:image/vnd.microsoft.icon",
    ];
    ALLOWED_PREFIXES.iter().any(|prefix| {
        normalized
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(';') || rest.starts_with(','))
    })
}

fn sanitize_inline_style(raw: &str) -> Option<String> {
    let without_comments = strip_css_comments(raw);
    let mut kept = Vec::new();

    for decl in without_comments.split(';') {
        let trimmed = decl.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((prop, val)) = trimmed.split_once(':') else {
            continue;
        };
        let prop_lower = prop.trim().to_ascii_lowercase();
        let val_trimmed = val.trim();
        if val_trimmed.is_empty() || !SAFE_CSS_PROPERTIES.contains(&prop_lower.as_str()) {
            continue;
        }
        if contains_dangerous_css_value(val_trimmed) {
            continue;
        }
        kept.push(format!("{prop_lower}: {val_trimmed}"));
    }

    if kept.is_empty() {
        None
    } else {
        Some(kept.join("; "))
    }
}

fn strip_css_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("*/") {
            rest = &after[end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn contains_dangerous_css_value(value: &str) -> bool {
    if value.contains('\\') || value.contains('\0') {
        return true;
    }
    let compact: String = value
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    [
        "url(",
        "image-set",
        "expression(",
        "javascript:",
        "vbscript:",
        "http:",
        "https:",
        "//",
        "@import",
        "behavior:",
        "-moz-binding",
        "data:",
    ]
    .iter()
    .any(|needle| compact.contains(needle))
}

fn rewrite_remote_images(cleaned_html: &str) -> SanitizedHtml {
    if !cleaned_html.to_ascii_lowercase().contains("<img") {
        return SanitizedHtml {
            html: cleaned_html.to_string(),
            has_remote_images: false,
        };
    }

    let doc = Document::fragment(cleaned_html);
    let mut has_remote_images = false;

    for node in doc.select("img[src]").nodes() {
        let Some(src) = node.attr("src") else {
            continue;
        };
        let normalized = normalize_url_for_scheme_check(&src);
        let lower = normalized.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("//")
        {
            has_remote_images = true;
            node.set_attr("data-remote-src", &normalized);
            node.remove_attr("src");
        }
    }

    let html = if has_remote_images {
        fragment_inner_html(&doc)
    } else {
        cleaned_html.to_string()
    };

    SanitizedHtml {
        html,
        has_remote_images,
    }
}

fn fragment_inner_html(doc: &Document) -> String {
    doc.html_root().inner_html().to_string()
}

fn normalize_cid(cid: &str) -> String {
    cid.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_ascii_lowercase()
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_active_content_handlers_forms_and_dangerous_css() {
        let raw = r#"
            <div onclick="alert(1)" style="color: #222; background-image: url(https://evil.test/t.png); background: url(https://evil.test/b.png); width: expression(alert(1)); padding: 8px">
                <script>alert('xss')</script>
                <iframe src="https://evil.test"></iframe>
                <object data="evil.swf"></object>
                <embed src="evil.swf">
                <form action="https://phish.test"><input type="password" name="pw"></form>
                <meta http-equiv="refresh" content="0;url=https://evil.test">
                <base href="https://evil.test/">
                <link rel="stylesheet" href="https://evil.test/s.css">
                <a href="javascript:alert(1)">Bad Link</a>
                <a href="https://fastmail.com">Good Link</a>
                <p>Safe body</p>
            </div>
        "#;
        let out = sanitize_email_html(raw);
        let lower = out.html.to_lowercase();
        assert!(!out.has_remote_images);
        for forbidden in [
            "<script",
            "alert(",
            "<iframe",
            "<object",
            "<embed",
            "<form",
            "<input",
            "<meta",
            "<base",
            "<link",
            "onclick",
            "javascript:",
            "url(",
            "expression(",
            "evil.test",
        ] {
            assert!(
                !lower.contains(forbidden),
                "sanitized HTML must not contain `{forbidden}`: {}",
                out.html
            );
        }
        assert!(out.html.contains("Safe body"));
        assert!(out.html.contains("https://fastmail.com"));
        assert!(out.html.contains("color: #222"));
        assert!(out.html.contains("padding: 8px"));
    }

    #[test]
    fn rewrites_remote_images_to_data_remote_src_and_keeps_data_and_cid() {
        let raw = r#"
            <p>Hello</p>
            <img src="https://cdn.example.com/hero.png" alt="Hero">
            <img src="http://track.example.com/pixel.gif">
            <img src="data:image/png;base64,iVBORw0KGgo=" alt="Inline">
            <img src="cid:logo@example.com" alt="Logo">
        "#;
        let out = sanitize_email_html(raw);
        assert!(out.has_remote_images);
        assert!(out
            .html
            .contains(r#"data-remote-src="https://cdn.example.com/hero.png""#));
        assert!(out
            .html
            .contains(r#"data-remote-src="http://track.example.com/pixel.gif""#));
        assert!(!out
            .html
            .contains(r#" src="https://cdn.example.com/hero.png""#));
        assert!(!out
            .html
            .contains(r#" src="http://track.example.com/pixel.gif""#));
        let parsed = Document::fragment(out.html.as_str());
        for node in parsed.select("img[data-remote-src]").nodes() {
            assert!(
                node.attr("src").is_none(),
                "remote image must not retain a src attribute"
            );
        }
        assert!(out
            .html
            .contains(r#"src="data:image/png;base64,iVBORw0KGgo=""#));
        assert!(out.html.contains(r#"src="cid:logo@example.com""#));
        assert!(!out.html.contains("<html"));
    }

    #[test]
    fn blocks_non_image_data_urls_and_attacker_supplied_data_remote_src() {
        let raw = r#"
            <a href="data:text/html,<script>alert(1)</script>">Click</a>
            <img src="data:image/svg+xml,<svg onload=alert(1)>" data-remote-src="https://spoof.test/x.png">
        "#;
        let out = sanitize_email_html(raw);
        assert!(!out.has_remote_images);
        assert!(!out.html.contains("data:text/html"));
        assert!(!out.html.contains("data:image/svg"));
        assert!(!out.html.contains("spoof.test"));
    }

    #[test]
    fn rewrite_cid_images_replaces_matching_cid_srcs() {
        let html = r#"<p><img src="cid:img1@fastmail" alt="One"><img src="cid:missing@fastmail" alt="Two"></p>"#;
        let mut map = HashMap::new();
        map.insert(
            "<img1@fastmail>".to_string(),
            "data:image/png;base64,AAAA".to_string(),
        );
        let rewritten = rewrite_cid_images(html, &map);
        assert!(rewritten.contains(r#"src="data:image/png;base64,AAAA""#));
        assert!(rewritten.contains(r#"src="cid:missing@fastmail""#));
        assert!(!rewritten.contains("<html"));
    }

    #[test]
    fn blocks_tab_smuggled_schemes_cite_data_css_escapes_and_svg_cid() {
        let raw = r#"
            <a href="da&#x09;ta:text/html,<script>alert(1)</script>">Smuggled data</a>
            <img src="ht&#x09;tps://track.evil.test/p.gif">
            <blockquote cite="data:text/html,evil">Quote</blockquote>
            <a href="ftp://files.example.com/a">FTP</a>
            <div style="color: \75 rl(https://evil.test/x); background: red; background-color: #fff; list-style: url(x); list-style-type: disc; border-color: image-set('https://evil.test/i.png' 1x)">Styled</div>
        "#;
        let out = sanitize_email_html(raw);
        let lower = out.html.to_ascii_lowercase();
        assert!(out.has_remote_images);
        assert!(out
            .html
            .contains(r#"data-remote-src="https://track.evil.test/p.gif""#));
        assert!(!out.html.contains(r#" src="https://track.evil.test/p.gif""#));
        assert!(!lower.contains("data:text/html"));
        assert!(!lower.contains("ftp://"));
        assert!(!lower.contains("image-set"));
        assert!(!lower.contains("background: red"));
        assert!(lower.contains("background-color: #fff"));
        assert!(lower.contains("list-style-type: disc"));
        assert!(!lower.contains("list-style:"));

        let cid_html =
            r#"<img src="cid:svg@test"><img src="cid:html@test"><img src="cid:ok@test">"#;
        let mut map = HashMap::new();
        map.insert(
            "svg@test".into(),
            "data:image/svg+xml,<svg onload=alert(1)>".into(),
        );
        map.insert(
            "html@test".into(),
            "data:text/html,<script>x</script>".into(),
        );
        map.insert("ok@test".into(), "data:image/png;base64,AAAA".into());
        let rewritten = rewrite_cid_images(cid_html, &map);
        assert!(!rewritten.contains("data:image/svg"));
        assert!(!rewritten.contains("data:text/html"));
        assert!(rewritten.contains("data:image/png;base64,AAAA"));
    }
}
