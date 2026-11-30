//! An MCP `tools/call` result as a haest [`ToolOutput`].

use base64::{
    Engine as _,
    alphabet::STANDARD,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};
use haest_core::{media::media_from_bytes, messages::MediaPart, tool::ToolOutput};
use rmcp::model::{CallToolResult, ContentBlock, ResourceContents};
use serde_json::Value;

/// Base64 the way a lenient decoder reads it: padding optional, whitespace ignored.
fn decode_base64(data: &str) -> Option<Vec<u8>> {
    let engine = GeneralPurpose::new(
        &STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let compact: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    engine.decode(compact).ok()
}

/// An MCP image or audio part (`kind`) becomes media (collected into
/// `media`); the model reads one line in its place.
fn attach(kind: &str, data: &str, mime: &str, index: usize, media: &mut Vec<MediaPart>) -> String {
    if data.is_empty() || mime.is_empty() {
        return format!("[{kind} omitted: no data]");
    }
    let ext = mime.split('/').nth(1).unwrap_or("bin");
    let name = format!("{kind}-{}.{ext}", index + 1);
    let Some(bytes) = decode_base64(data) else {
        return format!("[{kind} omitted: its data is not base64]");
    };
    match media_from_bytes(&bytes, mime, &name) {
        Ok(part) => {
            let line = format!("[{} {} attached]", part.kind.as_str(), part.name);
            media.push(part);
            line
        }
        Err(reason) => format!("[{reason}]"),
    }
}

fn part_text(part: &ContentBlock, index: usize, media: &mut Vec<MediaPart>) -> String {
    match part {
        ContentBlock::Text(t) => t.text.clone(),
        ContentBlock::Image(p) => attach("image", &p.data, &p.mime_type, index, media),
        ContentBlock::Audio(p) => attach("audio", &p.data, &p.mime_type, index, media),
        ContentBlock::Resource(r) => match &r.resource {
            ResourceContents::TextResourceContents { text, .. } => text.clone(),
            ResourceContents::BlobResourceContents { uri, .. } => format!("[resource {uri}]"),
            _ => "[resource omitted]".into(),
        },
        ContentBlock::ResourceLink(link) => format!("[resource_link {} omitted]", link.uri),
        _ => "[a part haest does not know, omitted]".into(),
    }
}

/// Whether the result's text is `value` as JSON: one of its text parts, or
/// all of them joined, parses to it. The MCP spec asks this of a server
/// that sends `structuredContent`.
fn shows(parts: &[String], joined: &str, value: &Value) -> bool {
    let is_value = |text: &str| serde_json::from_str::<Value>(text).is_ok_and(|v| v == *value);
    is_value(joined) || parts.iter().any(|p| is_value(p))
}

/// An MCP `tools/call` result as the output of a call the model made, or
/// a program (`program`,
/// [`ToolContext::is_program`](haest_core::tool::ToolContext::is_program)).
///
/// Every part of `content` becomes one line or more, joined by newlines: a
/// text part its text, a resource its text (or `[resource <uri>]` when it has
/// none). An image or audio part haest can send becomes media on the output
/// ([`ToolOutput::media`]) and a line saying it is attached; one with no data,
/// data that is not base64 or a type haest cannot send is a line saying it was
/// omitted, and so is a part of any other kind. With no text at all, the
/// output is the `structuredContent` as JSON, else `(no content)`. Only
/// `isError: true` makes it an error output.
///
/// The `structuredContent` is also the output's
/// [`structured`](ToolOutput::structured), an error result's included: a
/// caller that reads results as data gets the server's value. It holds
/// nothing the text does not show, as every output's must, so a
/// `tool.after` hook that reads the text has read it. A server whose text
/// is that value's JSON (what the spec asks) keeps to it by itself. For one
/// whose text is something else, a program's call has the value's JSON
/// added after the text, and the model's own call, which reads the text,
/// carries no `structured`.
pub(crate) fn mcp_result_to_output(res: CallToolResult, program: bool) -> ToolOutput {
    let mut media = Vec::new();
    let parts: Vec<String> = (res.content.iter().enumerate())
        .map(|(i, p)| part_text(p, i, &mut media))
        .collect();
    let text = parts.join("\n");
    let structured = res.structured_content.filter(|s| !s.is_null());
    let (content, structured) = match structured {
        None if text.is_empty() => ("(no content)".to_string(), None),
        None => (text, None),
        Some(value) if text.is_empty() => (value.to_string(), Some(value)),
        Some(value) if shows(&parts, &text, &value) => (text, Some(value)),
        Some(value) if program => (format!("{text}\n{value}"), Some(value)),
        Some(_) => (text, None),
    };
    ToolOutput {
        content,
        is_error: res.is_error == Some(true),
        structured,
        media,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// `res` as rmcp reads it off the wire, for the model's own call.
    fn output(res: Value) -> ToolOutput {
        mcp_result_to_output(serde_json::from_value(res).unwrap(), false)
    }

    #[test]
    fn joins_text_parts_flags_errors_and_an_image_with_no_data_is_a_line_not_media() {
        let out = output(json!({
            "content": [
                {"type": "text", "text": "a"},
                {"type": "image", "data": "", "mimeType": "image/png"},
            ],
            "isError": true,
        }));
        let parts: Vec<_> = out.content.split('\n').collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], "a");
        assert!(out.media.is_empty());
        assert!(out.is_error);
    }

    #[test]
    fn media_haest_cannot_send_is_a_line_not_media() {
        let out = output(json!({
            "content": [{"type": "image", "data": "AQID", "mimeType": "image/tiff"}],
        }));
        assert!(out.media.is_empty());
        assert_eq!(out.content.lines().count(), 1);
    }

    #[test]
    fn resources_show_their_text_and_links_are_one_line_each() {
        let out = output(json!({
            "content": [
                {"type": "resource", "resource": {"uri": "file:///a", "text": "body"}},
                {"type": "resource", "resource": {"uri": "file:///b", "blob": "AQID"}},
                {"type": "resource_link", "uri": "file:///c", "name": "c"},
            ],
        }));
        let lines: Vec<_> = out.content.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "body");
        assert!(lines[1].contains("file:///b"));
        assert!(out.media.is_empty());
    }

    #[test]
    fn no_text_falls_back_to_structured_content_then_to_a_placeholder() {
        let structured = output(json!({"structuredContent": {"n": 1}}));
        assert_eq!(
            serde_json::from_str::<Value>(&structured.content).unwrap(),
            json!({"n": 1})
        );
        assert_eq!(structured.structured, Some(json!({"n": 1})));
        let empty = output(json!({"content": []}));
        assert!(!empty.content.is_empty());
        assert!(!empty.is_error);
        assert_eq!(empty.structured, None);
    }

    /// An error result keeps the server's value too: a program reads it.
    /// The text is the value's JSON, however the server laid it out.
    #[test]
    fn structured_content_rides_with_the_text_an_error_included() {
        let text = "{\n  \"detail\": \"out of range\",\n  \"code\": \"RANGE\"\n}";
        let value = json!({"code": "RANGE", "detail": "out of range"});
        let out = output(json!({
            "content": [{"type": "text", "text": text}],
            "structuredContent": value,
            "isError": true,
        }));
        assert_eq!(out.content, text);
        assert!(out.is_error);
        assert_eq!(out.structured, Some(value));
    }
}
