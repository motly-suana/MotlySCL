use std::borrow::Cow;

use egui::{Color32, Context, FontId, RichText, Ui};
use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

fn needs_arabic_layout(text: &str) -> bool {
    !text.is_ascii() && text.chars().any(|c| bidi_class(c) == BidiClass::AL)
}

/// egui lays out code points left to right without contextual Arabic shaping.
/// Convert display labels at the rendering boundary, keeping the original text
/// in models, search fields, and system media metadata.
pub(super) fn display_text(text: &str) -> Cow<'_, str> {
    if !needs_arabic_layout(text) {
        return Cow::Borrowed(text);
    }

    let mut output = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            output.push('\n');
        }
        output.push_str(&visual_line(line, None));
    }
    Cow::Owned(output)
}

fn visual_line(text: &str, base_level: Option<Level>) -> String {
    let bidi = BidiInfo::new(text, base_level);
    let mut visual = String::with_capacity(text.len());
    for paragraph in &bidi.paragraphs {
        let (levels, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            let logical = &text[run];
            if rtl {
                let shaped = arabic::reshape_with(
                    logical,
                    arabic::Direction::Logical,
                    arabic::Options {
                        support_zwj: true,
                        ..Default::default()
                    },
                );
                // Keep combining marks after their base character and mirror
                // punctuation in odd-level runs (Unicode bidi rules L3 and L4).
                for cluster in shaped.graphemes(true).rev() {
                    visual.extend(
                        cluster
                            .chars()
                            .filter(|&c| visible(c))
                            .map(|c| unicode_bidi_mirroring::get_mirrored(c).unwrap_or(c)),
                    );
                }
            } else {
                visual.extend(logical.chars().filter(|&c| visible(c)));
            }
        }
    }
    visual
}

fn visible(c: char) -> bool {
    // These controls already affected bidi ordering. They have no visible glyph.
    !matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn width(ctx: &Context, text: String, font: &FontId) -> f32 {
    ctx.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(text, font.clone(), Color32::WHITE)
            .size()
            .x
    })
}

pub(super) fn elided_text(ctx: &Context, text: &str, font: &FontId, max_width: f32) -> String {
    if !needs_arabic_layout(text) || text.contains('\n') {
        return display_text(text).into_owned();
    }
    let visual = visual_line(text, None);
    if width(ctx, visual.clone(), font) <= max_width {
        return visual;
    }

    // Trim the logical end so an Arabic title keeps its opening words on the
    // right, with the ellipsis at the correct end for its base direction.
    let base = BidiInfo::new(text, None)
        .paragraphs
        .first()
        .map(|p| p.level);
    let ends: Vec<_> = text
        .grapheme_indices(true)
        .map(|(start, _)| start)
        .collect();
    let count = ends.partition_point(|&end| {
        width(
            ctx,
            visual_line(&format!("{}…", text[..end].trim_end()), base),
            font,
        ) <= max_width
    });
    let end = ends.get(count.saturating_sub(1)).copied().unwrap_or(0);
    visual_line(&format!("{}…", text[..end].trim_end()), base)
}

pub(super) fn display_rich_text(ui: &Ui, text: &str, font: FontId, color: Color32) -> RichText {
    let text = if needs_arabic_layout(text) && ui.wrap_mode() == egui::TextWrapMode::Wrap {
        Cow::Owned(wrapped_text(ui.ctx(), text, &font, ui.available_width()))
    } else {
        display_text(text)
    };
    RichText::new(text).font(font).color(color)
}

fn wrapped_text(ctx: &Context, text: &str, font: &FontId, max_width: f32) -> String {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let base = BidiInfo::new(paragraph, None)
            .paragraphs
            .first()
            .map(|p| p.level);
        let mut start = 0;
        let mut last_fit = 0;
        for (end, _) in unicode_linebreak::linebreaks(paragraph) {
            let visual = visual_line(paragraph[start..end].trim_end(), base);
            if last_fit > start && width(ctx, visual, font) > max_width {
                lines.push(visual_line(paragraph[start..last_fit].trim_end(), base));
                start = last_fit;
            }
            last_fit = end;
        }
        lines.push(visual_line(paragraph[start..].trim_end(), base));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_letters_use_contextual_forms_in_visual_order() {
        assert_eq!(display_text("سلام"), "\u{fee1}\u{fefc}\u{feb3}");
        assert_eq!(display_text("باب"), "\u{fe8f}\u{fe8e}\u{fe91}");
        assert_eq!(display_text("بَت"), "\u{fe96}\u{fe91}\u{064e}");
        assert_eq!(display_text("ب\u{200c}ت"), "\u{fe95}\u{fe8f}\u{200c}");
    }

    #[test]
    fn mixed_text_preserves_latin_words_digits_and_brackets() {
        assert_eq!(
            display_text("Live (سلام 2026)"),
            "Live (2026 \u{fee1}\u{fefc}\u{feb3})"
        );
        assert_eq!(
            display_text("سلام (Live 2026)"),
            "(Live 2026) \u{fee1}\u{fefc}\u{feb3}"
        );
    }

    #[test]
    fn line_breaks_and_non_arabic_text_are_preserved() {
        assert_eq!(
            display_text("سلام\n\nباب\n"),
            "\u{fee1}\u{fefc}\u{feb3}\n\n\u{fe8f}\u{fe8e}\u{fe91}\n"
        );
        for text in ["", "English 123", "Tiếng Việt", "日本語", "🎵"] {
            assert!(matches!(display_text(text), Cow::Borrowed(result) if result == text));
        }
    }

    #[test]
    fn narrow_labels_keep_the_logical_start_and_wrap_in_reading_order() {
        let ctx = Context::default();
        crate::ui::theme::apply_theme(&ctx);
        let _ = ctx.run(Default::default(), |ctx| {
            let font = FontId::proportional(16.0);
            let single_word = width(ctx, display_text("سلام…").into_owned(), &font);
            let two_words = width(ctx, display_text("سلام باب").into_owned(), &font);
            assert!(two_words > single_word);
            let max_width = (single_word + two_words) / 2.0;
            let elided = elided_text(ctx, "سلام باب", &font, max_width);
            assert_eq!(elided, display_text("سلام…"));
            assert_eq!(
                wrapped_text(ctx, "سلام باب", &font, max_width),
                display_text("سلام\nباب")
            );
        });
    }
}
