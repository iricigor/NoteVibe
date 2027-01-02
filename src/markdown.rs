//! Markdown detection (plain text switches to Markdown only after the user types markers)
//! and in-place styling: the text never changes, only how it is rendered.

use std::ops::Range;
use std::sync::{Arc, LazyLock};

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{Color32, FontFamily, FontId, Galley, Rect, Stroke, Vec2};

use crate::textio;
use crate::theme;

/// Lines with Markdown markers needed before a plain-text tab switches to Markdown.
const HITS_TO_SWITCH: u8 = 2;

/// Counts distinct edited lines that carry Markdown markers.
#[derive(Clone, Debug, Default)]
pub struct Detector {
    hits: u8,
    last_line: Option<usize>,
}

impl Detector {
    /// Feed the line being edited. Returns `true` once the tab should switch to Markdown.
    pub fn observe(&mut self, line_index: usize, line: &str) -> bool {
        if self.last_line != Some(line_index) && line_has_marker(line) {
            self.hits = self.hits.saturating_add(1);
            self.last_line = Some(line_index);
        }
        self.hits >= HITS_TO_SWITCH
    }
}

pub fn line_has_marker(line: &str) -> bool {
    let t = line.trim_start();
    heading_level(t).is_some()
        || list_marker_len(t).is_some()
        || t.starts_with("> ")
        || t.starts_with("```")
        || has_bold_pair(t)
        || t.contains("[x]")
        || t.contains("[X]")
        || t.contains("[ ]")
}

/// The index and text of the line containing byte offset `byte`.
pub fn line_at(text: &str, byte: usize) -> (usize, &str) {
    let byte = byte.min(text.len());
    let start = text[..byte].rfind('\n').map_or(0, |i| i + 1);
    let end = text[byte..].find('\n').map_or(text.len(), |i| byte + i);
    let index = text.as_bytes()[..start].iter().filter(|&&b| b == b'\n').count();
    (index, &text[start..end])
}

fn heading_level(t: &str) -> Option<usize> {
    let hashes = t.bytes().take_while(|&b| b == b'#').count();
    ((1..=6).contains(&hashes) && t.as_bytes().get(hashes) == Some(&b' ')).then_some(hashes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub start: usize,
    pub level: usize,
    /// Character range after the heading, up to the next same- or higher-level heading.
    pub body: Range<usize>,
}

pub fn headings(text: &str) -> Vec<Heading> {
    let mut headings: Vec<Heading> = Vec::new();
    let mut parents: Vec<usize> = Vec::new();
    let mut offset = 0;
    let mut in_fence = false;
    for line in text.split_inclusive('\n') {
        let line_end = offset + line.chars().count();
        let t = line.trim_start();
        if t.starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence && let Some(level) = heading_level(t) {
            while let Some(&index) = parents.last() {
                if headings[index].level < level {
                    break;
                }
                headings[index].body.end = offset;
                parents.pop();
            }
            parents.push(headings.len());
            headings.push(Heading {
                start: offset,
                level,
                body: line_end..line_end,
            });
        }
        offset = line_end;
    }
    for index in parents {
        headings[index].body.end = offset;
    }
    headings
}

#[derive(Default)]
pub struct Folds {
    collapsed: Vec<usize>,
}

impl Folds {
    pub fn is_collapsed(&self, heading: &Heading) -> bool {
        self.collapsed.contains(&heading.start)
    }

    pub fn toggle(&mut self, heading: &Heading) {
        if self.is_collapsed(heading) {
            self.collapsed.retain(|&start| start != heading.start);
        } else if !heading.body.is_empty() {
            self.collapsed.push(heading.start);
        }
    }

    pub fn clear(&mut self) {
        self.collapsed.clear();
    }

    pub fn hidden_ranges(&self, headings: &[Heading]) -> Vec<Range<usize>> {
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for heading in headings {
            if self.is_collapsed(heading)
                && !heading.body.is_empty()
                && !ranges.last().is_some_and(|range| range.contains(&heading.start))
            {
                ranges.push(heading.body.clone());
            }
        }
        ranges
    }

    pub fn reveal(&mut self, headings: &[Heading], cursor: usize) -> bool {
        let before = self.collapsed.len();
        self.collapsed.retain(|&start| {
            !headings.iter().any(|heading| {
                heading.start == start && heading.body.contains(&cursor)
            })
        });
        before != self.collapsed.len()
    }
}

/// Retain every character for native cursor/selection/undo indexing, but give hidden rows
/// no height or paint. Never mutate the font cache's shared galley.
pub fn fold_galley(mut galley: Arc<Galley>, hidden: &[Range<usize>]) -> Arc<Galley> {
    if hidden.is_empty() {
        return galley;
    }
    let galley_mut = Arc::make_mut(&mut galley);
    let mut offset = 0;
    let mut removed_height = 0.0;
    let mut hidden_index = 0;
    let mut rect = Rect::NOTHING;
    galley_mut.mesh_bounds = Rect::NOTHING;
    galley_mut.num_vertices = 0;
    galley_mut.num_indices = 0;
    for row in &mut galley_mut.rows {
        while hidden_index < hidden.len() && hidden[hidden_index].end < offset {
            hidden_index += 1;
        }
        let hide = hidden.get(hidden_index).is_some_and(|range| {
            range.contains(&offset)
                || (offset == range.end && row.char_count_including_newline().0 == 0)
        });
        offset += row.char_count_including_newline().0;
        row.pos.y -= removed_height;
        if hide {
            removed_height += row.size.y;
            let row = Arc::make_mut(&mut row.row);
            row.size = Vec2::ZERO;
            row.visuals = Default::default();
            // Selection recoloring still visits these glyphs; their old mesh no longer exists.
            for glyph in &mut row.glyphs {
                glyph.first_vertex = 0;
            }
        } else {
            rect |= row.rect();
            if hidden.binary_search_by_key(&offset, |range| range.start).is_ok() {
                // Add spacing after the final wrapped heading row, outside its selection.
                let margin = row.size.y * 0.2;
                removed_height -= margin;
                rect.max.y = rect.max.y.max(row.rect().max.y + margin);
            }
            galley_mut.mesh_bounds |= row.visuals.mesh_bounds.translate(row.pos.to_vec2());
            galley_mut.num_vertices += row.visuals.mesh.vertices.len();
            galley_mut.num_indices += row.visuals.mesh.indices.len();
        }
    }
    galley_mut.rect = rect;
    galley
}

/// Length of a list marker (`- `, `* `, `+ `, `12. `, `3) `) at the start of `t`.
fn list_marker_len(t: &str) -> Option<usize> {
    let b = t.as_bytes();
    match *b.first()? {
        b'-' | b'*' | b'+' if b.get(1) == Some(&b' ') => Some(2),
        b'0'..=b'9' => {
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            let numbered = digits <= 3
                && matches!(b.get(digits), Some(b'.' | b')'))
                && b.get(digits + 1) == Some(&b' ');
            numbered.then_some(digits + 2)
        }
        _ => None,
    }
}

fn has_bold_pair(t: &str) -> bool {
    t.find("**")
        .is_some_and(|start| t[start + 2..].find("**").is_some_and(|len| len > 0))
}

fn is_rule(t: &str) -> bool {
    let t = t.trim_end();
    t.len() >= 3 && b"-*_".iter().any(|&marker| t.bytes().all(|b| b == marker))
}

// ---------------------------------------------------------------------------------------------
// Styling

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Span {
    Body,
    Dim,
    Heading(u8),
    HeadingDim(u8),
    Bold,
    Italic,
    Code,
    CodeDim,
    CodeBlock,
    Quote,
    Link,
}

pub const BODY_SIZE: f32 = 15.0;
pub const BODY_LINE: f32 = 24.0;

pub fn scale_text(job: &mut LayoutJob, scale: f32) {
    for section in &mut job.sections {
        section.format.font_id.size *= scale;
        if let Some(height) = &mut section.format.line_height {
            *height *= scale;
        }
    }
}

static BOLD: LazyLock<FontFamily> = LazyLock::new(theme::document_bold);
static ITALIC: LazyLock<FontFamily> = LazyLock::new(theme::document_italic);

/// Code is slightly smaller than body text, except in Mono where every column must line up.
pub fn code_size(design: theme::DesignStyle) -> f32 {
    if design == theme::DesignStyle::Mono { BODY_SIZE } else { BODY_SIZE - 1.0 }
}

fn heading_metrics(level: u8) -> (f32, f32) {
    match level {
        1 => (28.0, 42.0),
        2 => (23.0, 34.0),
        3 => (19.0, 30.0),
        _ => (16.5, 26.0),
    }
}

fn text_format(span: Span, highlighted: bool, colors: theme::Palette, code_size: f32) -> TextFormat {
    let body = FontId::new(BODY_SIZE, theme::document());
    let mono = FontId::monospace(code_size);
    let (font_id, color, line_height) = match span {
        Span::Body | Span::Link => (body, colors.ink, BODY_LINE),
        Span::Dim => (body, colors.faint, BODY_LINE),
        Span::Quote => (body, colors.quote, BODY_LINE),
        Span::Heading(level) => {
            let (size, line) = heading_metrics(level);
            (FontId::new(size, BOLD.clone()), colors.ink, line)
        }
        Span::HeadingDim(level) => {
            let (size, line) = heading_metrics(level);
            (FontId::new(size, theme::document()), colors.faint, line)
        }
        Span::Bold => (FontId::new(BODY_SIZE, BOLD.clone()), colors.ink, BODY_LINE),
        Span::Italic => (FontId::new(BODY_SIZE, ITALIC.clone()), colors.ink, BODY_LINE),
        Span::Code | Span::CodeBlock => (mono, colors.ink, BODY_LINE),
        Span::CodeDim => (mono, colors.faint, BODY_LINE),
    };
    let background = if highlighted {
        colors.selection
    } else if span == Span::Code {
        colors.code_bg
    } else {
        Color32::TRANSPARENT
    };
    let underline = if span == Span::Link {
        Stroke::new(1.0, colors.faint)
    } else {
        Stroke::NONE
    };
    TextFormat {
        font_id,
        color,
        line_height: Some(line_height),
        background,
        underline,
        ..TextFormat::default()
    }
}

/// Build the layout for the editor. `highlight` is a character range painted with the
/// selection color (used while Copilot works on a selection the editor no longer shows).
pub fn layout_job(
    text: &str,
    markdown: bool,
    wrap_width: f32,
    highlight: Option<&Range<usize>>,
    colors: theme::Palette,
    code_size: f32,
) -> LayoutJob {
    let mut job = LayoutJob {
        wrap: TextWrapping::wrap_at_width(wrap_width),
        keep_trailing_whitespace: true,
        ..LayoutJob::default()
    };
    let highlight = highlight.map(|chars| textio::byte_range(text, chars));
    if markdown {
        emit(&mut job, text, &spans(text), highlight.as_ref(), colors, code_size);
    } else {
        emit(&mut job, text, &[(0..text.len(), Span::Body)], highlight.as_ref(), colors, code_size);
    }
    if job.sections.is_empty() {
        job.append("", 0.0, text_format(Span::Body, false, colors, code_size));
    }
    job
}

fn emit(job: &mut LayoutJob, text: &str, spans: &[(Range<usize>, Span)], highlight: Option<&Range<usize>>, colors: theme::Palette, code_size: f32) {
    for (range, span) in spans {
        let mut start = range.start;
        let end = range.end.min(text.len());
        if start >= end {
            continue;
        }
        if let Some(h) = highlight
            && h.start < end
            && h.end > start
        {
            let from = h.start.max(start);
            let to = h.end.min(end);
            if start < from {
                job.append(&text[start..from], 0.0, text_format(*span, false, colors, code_size));
            }
            job.append(&text[from..to], 0.0, text_format(*span, true, colors, code_size));
            start = to;
        }
        if start < end {
            job.append(&text[start..end], 0.0, text_format(*span, false, colors, code_size));
        }
    }
}

/// Split `text` into styled byte ranges that cover it completely and in order.
fn spans(text: &str) -> Vec<(Range<usize>, Span)> {
    let mut out = Vec::new();
    let mut in_fence = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let content = line.strip_suffix('\n').unwrap_or(line);
        let newline_span = line_spans(content, offset, &mut in_fence, &mut out);
        if content.len() < line.len() {
            out.push((offset + content.len()..offset + line.len(), newline_span));
        }
        offset += line.len();
    }
    out
}

fn line_spans(line: &str, base: usize, in_fence: &mut bool, out: &mut Vec<(Range<usize>, Span)>) -> Span {
    let indent = line.len() - line.trim_start().len();
    let t = &line[indent..];
    if t.starts_with("```") {
        *in_fence = !*in_fence;
        out.push((base..base + line.len(), Span::CodeDim));
        return Span::CodeBlock;
    }
    if *in_fence {
        out.push((base..base + line.len(), Span::CodeBlock));
        return Span::CodeBlock;
    }
    if let Some(level) = heading_level(t) {
        let level = u8::try_from(level).unwrap_or(6);
        let marker_end = indent + usize::from(level) + 1;
        out.push((base..base + marker_end, Span::HeadingDim(level)));
        out.push((base + marker_end..base + line.len(), Span::Heading(level)));
        return Span::Heading(level);
    }
    if is_rule(t) {
        out.push((base..base + line.len(), Span::Dim));
        return Span::Body;
    }
    if let Some(rest) = t.strip_prefix('>') {
        let marker = indent + 1 + usize::from(rest.starts_with(' '));
        out.push((base..base + marker, Span::Dim));
        inline_spans(&line[marker..], base + marker, Span::Quote, out);
        return Span::Body;
    }
    if let Some(len) = list_marker_len(t) {
        let mut marker = indent + len;
        let rest = &line[marker..];
        if ["[ ] ", "[x] ", "[X] "].iter().any(|task| rest.starts_with(task)) {
            marker += 4;
        }
        out.push((base..base + marker, Span::Dim));
        inline_spans(&line[marker..], base + marker, Span::Body, out);
        return Span::Body;
    }
    inline_spans(line, base, Span::Body, out);
    Span::Body
}

type Parts = [(usize, usize, Span); 3];

fn find_from(b: &[u8], start: usize, pattern: &[u8]) -> Option<usize> {
    if start > b.len() || pattern.is_empty() {
        return None;
    }
    b[start..]
        .windows(pattern.len())
        .position(|window| window == pattern)
        .map(|pos| start + pos)
}

fn inline_match(b: &[u8], i: usize) -> Option<(usize, Parts)> {
    let c = b[i];
    match c {
        b'`' => {
            let end = find_from(b, i + 1, b"`")?;
            Some((end + 1, [(i, i + 1, Span::CodeDim), (i + 1, end, Span::Code), (end, end + 1, Span::CodeDim)]))
        }
        b'*' | b'_' if b.get(i + 1) == Some(&c) => {
            let end = find_from(b, i + 2, &b[i..i + 2]).filter(|&end| end > i + 2)?;
            Some((end + 2, [(i, i + 2, Span::Dim), (i + 2, end, Span::Bold), (end, end + 2, Span::Dim)]))
        }
        b'*' | b'_' => {
            if c == b'_' && i > 0 && b[i - 1].is_ascii_alphanumeric() {
                return None;
            }
            if b.get(i + 1).is_none_or(|next| next.is_ascii_whitespace()) {
                return None;
            }
            let end = find_from(b, i + 1, &b[i..=i]).filter(|&end| end > i + 1)?;
            Some((end + 1, [(i, i + 1, Span::Dim), (i + 1, end, Span::Italic), (end, end + 1, Span::Dim)]))
        }
        b'[' => {
            let close = find_from(b, i + 1, b"]")?;
            if b.get(close + 1) != Some(&b'(') {
                return None;
            }
            let end = find_from(b, close + 2, b")")?;
            Some((end + 1, [(i, i + 1, Span::Dim), (i + 1, close, Span::Link), (close, end + 1, Span::Dim)]))
        }
        _ => None,
    }
}

fn inline_spans(s: &str, base: usize, style: Span, out: &mut Vec<(Range<usize>, Span)>) {
    let b = s.as_bytes();
    let mut i = 0;
    let mut plain = 0;
    while i < b.len() {
        if let Some((next, parts)) = inline_match(b, i) {
            if plain < i {
                out.push((base + plain..base + i, style));
            }
            for (from, to, span) in parts {
                if from < to {
                    out.push((base + from..base + to, span));
                }
            }
            i = next;
            plain = next;
        } else {
            i += 1;
        }
    }
    if plain < b.len() {
        out.push((base + plain..base + b.len(), style));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_scaling_preserves_content_highlights_and_relative_markdown_sizes() {
        let colors = theme::Palette::new(false, theme::DesignStyle::Swiss);
        for (text, markdown) in [("", false), ("plain text", false),
            ("# Heading\n**bold** and `code`\n```\nblock\n```", true)]
        {
            let original = layout_job(text, markdown, 200.0, Some(&(2..7)), colors, BODY_SIZE - 1.0);
            let mut scaled = original.clone();
            scale_text(&mut scaled, 2.0);
            assert_eq!(scaled.text, original.text);
            assert_eq!(scaled.wrap, original.wrap);
            for (before, after) in original.sections.iter().zip(&scaled.sections) {
                assert_eq!(after.format.font_id.size, before.format.font_id.size * 2.0);
                assert_eq!(after.format.line_height, before.format.line_height.map(|height| height * 2.0));
                assert_eq!(after.format.background, before.format.background);
                assert_eq!(after.byte_range, before.byte_range);
            }
        }
    }

    #[test]
    fn heading_sections_include_descendants_and_stop_at_peers_or_parents() {
        let text = "Intro\n# Title\n## Section\nbody\n### Child\n#### Deep\n###### Last\ntext\n## Peer\npeer\n# Next\nend";
        let headings = headings(text);
        let section = &headings[1];
        assert_eq!(section.level, 2);
        assert_eq!(
            textio::char_slice(text, &section.body),
            "body\n### Child\n#### Deep\n###### Last\ntext\n",
        );
        assert_eq!(textio::char_slice(text, &headings[5].body), "peer\n");
        assert_eq!(textio::char_slice(text, &headings[6].body), "end");
        assert_eq!(super::headings("# Empty")[0].body, 7..7);
    }

    #[test]
    fn folding_uses_character_offsets_and_ignores_fenced_headings() {
        let text = "\u{1f30d}\n  ## Caf\u{e9}\n```\n# Not a heading\n```\n#### Child\n\u{e9}\n# End";
        let headings = headings(text);
        assert_eq!(headings.len(), 3);
        assert_eq!(headings[0].start, 2);
        assert_eq!(
            textio::char_slice(text, &headings[0].body),
            "```\n# Not a heading\n```\n#### Child\n\u{e9}\n",
        );
    }

    #[test]
    fn nested_folds_survive_parent_expansion_and_reveal_hidden_cursors() {
        let headings = headings("# Parent\n## Child\nbody\n# Peer\ntext\n");
        let mut folds = Folds::default();
        folds.toggle(&headings[1]);
        folds.toggle(&headings[0]);
        assert_eq!(folds.hidden_ranges(&headings), vec![headings[0].body.clone()]);
        folds.toggle(&headings[0]);
        assert_eq!(folds.hidden_ranges(&headings), vec![headings[1].body.clone()]);
        assert!(!folds.reveal(&headings, headings[2].start));
        assert!(folds.reveal(&headings, headings[1].body.start));
        assert!(folds.hidden_ranges(&headings).is_empty());
    }

    fn assert_covers(text: &str) {
        let spans = spans(text);
        let mut expected = 0;
        for (range, _) in &spans {
            assert_eq!(range.start, expected, "gap or overlap in {text:?}: {spans:?}");
            assert!(range.end > range.start);
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
            expected = range.end;
        }
        assert_eq!(expected, text.len());
    }

    #[test]
    fn detection_needs_two_marked_lines() {
        let mut detector = Detector::default();
        assert!(!detector.observe(0, "# Release 1.2"));
        assert!(!detector.observe(0, "# Release 1.2 notes"));
        assert!(detector.observe(2, "- Fixed startup"));

        let mut plain = Detector::default();
        assert!(!plain.observe(0, "Hello there"));
        assert!(!plain.observe(1, "2 * 3 = 6"));
    }

    #[test]
    fn markers_are_recognised() {
        for line in ["# Title", "  - item", "1. first", "> quote", "```rust", "a **bold** b", "[x] done"] {
            assert!(line_has_marker(line), "{line}");
        }
        for line in ["#hashtag", "-not a list", "plain text", "**", "2*3"] {
            assert!(!line_has_marker(line), "{line}");
        }
    }

    #[test]
    fn spans_cover_text_without_gaps() {
        assert_covers("");
        assert_covers("# Release 1.2\n\n- Fixed **fast** sync\n- [x] done\n> quote with `code`\n");
        assert_covers("```\nlet a = b * c;\n```\nsee [docs](https://x.y) and _it_ — ünïcödé ✓");
        assert_covers("* \n#\n1) \n---\n");
    }

    #[test]
    fn heading_and_bold_styles() {
        let text = "# Title\nsome **bold** word";
        let spans = spans(text);
        assert_eq!(spans[0], (0..2, Span::HeadingDim(1)));
        assert_eq!(spans[1], (2..7, Span::Heading(1)));
        assert!(spans.iter().any(|(r, s)| *s == Span::Bold && &text[r.clone()] == "bold"));
        assert!(spans.iter().any(|(r, s)| *s == Span::Dim && &text[r.clone()] == "**"));
    }

    #[test]
    fn highlight_splits_sections() {
        let colors = theme::Palette::new(false, theme::DesignStyle::Swiss);
        let job = layout_job("hello world", false, 100.0, Some(&(6..11)), colors, BODY_SIZE);
        assert_eq!(job.sections.len(), 2);
        assert_eq!(job.sections[1].format.background, colors.selection);
        let empty = layout_job("", true, 100.0, None, colors, BODY_SIZE);
        assert_eq!(empty.sections.len(), 1);
    }

    #[test]
    fn dark_layout_styles_every_span_without_changing_text() {
        let text = "# Title\n**bold** and `code`\n> quote\n[link](url)";
        let colors = theme::Palette::new(true, theme::DesignStyle::Swiss);
        let job = layout_job(text, true, 400.0, Some(&(2..7)), colors, BODY_SIZE);
        assert_eq!(job.text, text);
        assert!(job.sections.iter().any(|s| s.format.background == colors.selection));
        assert!(job.sections.iter().any(|s| s.format.background == colors.code_bg));
        assert!(job.sections.iter().all(|s| {
            [colors.ink, colors.faint, colors.quote].contains(&s.format.color)
        }));
    }

    #[test]
    fn line_lookup() {
        let text = "one\ntwo\nthree";
        assert_eq!(line_at(text, 0), (0, "one"));
        assert_eq!(line_at(text, 5), (1, "two"));
        assert_eq!(line_at(text, text.len()), (2, "three"));
    }
}
