//! Lyrics formats.
//!
//! Apple serves timed lyrics as TTML (`<p begin="12.345" end="13.0">`). LRC is the
//! interchange format most desktop players understand, so both directions are
//! implemented here and round-tripped in tests.
//!
//! Text is kept exactly as served: line breaks inside a stanza become `\n` inside the
//! text instead of separate lines, which is what makes TTML → LRC lossless enough.

use regex::Regex;

/// One timed syllable (or whole word) inside a line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Syllable {
    /// Start in seconds.
    pub begin: f64,
    /// End in seconds.
    pub end: f64,
    pub text: String,
    /// Whether a space separates it from the next syllable.
    pub space_after: bool,
}

/// One timed line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LyricLine {
    /// Start in seconds.
    pub begin: f64,
    /// End in seconds.
    pub end: Option<f64>,
    pub text: String,
    /// Whether the words carry per-word timing.
    pub word_timed: bool,
    /// Per-word timing of the lead vocal; empty for line-synced lyrics.
    pub syllables: Vec<Syllable>,
    /// Background vocals sung over the line.
    pub background: Vec<Syllable>,
    /// Sung by the second voice of a duet.
    pub opposite: bool,
}

/// Parses `mm:ss.xx` timestamps into seconds.
pub fn parse_lrc_time(stamp: &str) -> Option<f64> {
    let (min, sec) = stamp.split_once(':')?;
    let minutes: f64 = min.trim().parse().ok()?;
    let seconds: f64 = sec.replace(',', ".").trim().parse().ok()?;
    Some(minutes * 60.0 + seconds)
}

/// Formats seconds as `mm:ss.cc`.
pub fn format_lrc_time(seconds: f64) -> String {
    let s = seconds.max(0.0);
    let min = (s / 60.0).floor();
    let sec = s - min * 60.0;
    format!("{:02}:{:05.2}", min as u64, sec)
}

/// Parses an LRC document.
///
/// Lines carry `[mm:ss.xx]`; several stamps may prefix one line, in which case only
/// the first is used for ordering and the rest are ignored.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let stamp = Regex::new(r"^\[(\d{1,3}:\d{2}(?:[.,]\d{1,3})?)\]").expect("static regex");
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(caps) = stamp.captures(line) {
            let begin = parse_lrc_time(&caps[1]).unwrap_or(0.0);
            let rest = &line[caps[0].len()..];
            if !rest.trim().is_empty() {
                out.push(LyricLine {
                    begin,
                    end: None,
                    text: rest.to_string(),
                    ..Default::default()
                });
            }
        }
    }
    out
}

fn attr(text: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Parses a TTML clock value: `12.3`, `12.3s`, `1:02.345` or `1:00:02.345`.
fn parse_ttml_time(value: &str) -> Option<f64> {
    value
        .trim()
        .trim_end_matches('s')
        .split(':')
        .try_fold(0.0, |total, part| {
            part.parse::<f64>().ok().map(|part| total * 60.0 + part)
        })
}

/// Replaces the predefined XML entities; `&amp;` goes last so it cannot create
/// new ones.
fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Parses Apple TTML lyrics.
///
/// `<p begin="1.5" end="2.0">line<br/>two</p>` becomes one entry whose text
/// contains a newline where the `<br/>` was. Timed `<span>`s become syllables,
/// those inside a `ttm:role="x-bg"` span become background vocals.
pub fn parse_ttml(text: &str) -> Vec<LyricLine> {
    let p = Regex::new(r"(?s)<p\b([^>]*)>(.*?)</p>").expect("static regex");
    let token = Regex::new(r"(?s)<[^>]*>|[^<]+").expect("static regex");

    let mut lead_voice: Option<String> = None;
    let mut out = Vec::new();
    for caps in p.captures_iter(text) {
        let attrs = &caps[1];
        let begin = attr(attrs, "begin")
            .and_then(|v| parse_ttml_time(&v))
            .unwrap_or(0.0);
        let end = attr(attrs, "end").and_then(|v| parse_ttml_time(&v));
        let agent = attr(attrs, "ttm:agent");
        if lead_voice.is_none() {
            lead_voice.clone_from(&agent);
        }
        // `v1000` is Apple's id for "everyone", which stays on the lead side.
        let opposite = agent.is_some_and(|a| a != "v1000" && lead_voice.as_ref() != Some(&a));

        let body = parse_body(&token, &caps[2]);
        let lead = clean_lines(&body.lead_text);
        let text = if lead.is_empty() {
            clean_lines(&body.background_text)
        } else {
            lead
        };
        if !text.is_empty() {
            out.push(LyricLine {
                begin,
                end,
                text,
                word_timed: !body.syllables.is_empty(),
                syllables: body.syllables,
                background: body.background,
                opposite,
            });
        }
    }
    out
}

#[derive(Default)]
struct Body {
    lead_text: String,
    background_text: String,
    syllables: Vec<Syllable>,
    background: Vec<Syllable>,
}

fn parse_body(token: &Regex, body: &str) -> Body {
    let mut out = Body::default();
    // One entry per open span: its timing and whether it is a background vocal.
    let mut spans: Vec<(Option<(f64, f64)>, bool)> = Vec::new();
    let mut last_was_background = false;
    for found in token.find_iter(body) {
        let piece = found.as_str();
        let in_background = spans.iter().any(|span| span.1);
        if piece.starts_with("</span") {
            spans.pop();
        } else if piece.starts_with("<span") && !piece.ends_with("/>") {
            let time = |key: &str| attr(piece, key).and_then(|v| parse_ttml_time(&v));
            let timing = time("begin").zip(time("end"));
            let background = attr(piece, "ttm:role").is_some_and(|role| role == "x-bg");
            spans.push((timing, background));
        } else if piece.starts_with("<br") {
            out.lead_text.push('\n');
        } else if !piece.starts_with('<') {
            let value = unescape(piece);
            if in_background {
                out.background_text.push_str(&value);
            } else {
                out.lead_text.push_str(&value);
            }
            let trimmed = value.trim();
            if trimmed.is_empty() {
                // Whitespace between spans ends the word before it.
                let list = if last_was_background {
                    &mut out.background
                } else {
                    &mut out.syllables
                };
                if let Some(previous) = list.last_mut() {
                    previous.space_after = true;
                }
            } else if let Some((begin, end)) = spans.last().and_then(|span| span.0) {
                let list = if in_background {
                    &mut out.background
                } else {
                    &mut out.syllables
                };
                if value.starts_with(char::is_whitespace) {
                    if let Some(previous) = list.last_mut() {
                        previous.space_after = true;
                    }
                }
                list.push(Syllable {
                    begin,
                    end,
                    text: trimmed.to_string(),
                    space_after: value.ends_with(char::is_whitespace),
                });
                last_was_background = in_background;
            }
        }
    }
    out
}

fn clean_lines(text: &str) -> String {
    text.split('\n')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Renders lines as LRC.
pub fn to_lrc(lines: &[LyricLine]) -> String {
    let mut out = String::new();
    for line in lines {
        out.push('[');
        out.push_str(&format_lrc_time(line.begin));
        out.push(']');
        for (i, part) in line.text.split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(part);
        }
        out.push('\n');
    }
    out
}

/// Index of the line to highlight at `position`.
pub fn active_line(lines: &[LyricLine], position: f64) -> Option<usize> {
    lines
        .iter()
        .rposition(|l| l.begin <= position + f64::EPSILON)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_clock_values_and_entities_are_decoded() {
        let lines = parse_ttml(
            r#"<p begin="9.5" end="12.0">a &amp; b</p><p begin="1:02.250" end="1:04">l&apos;ora</p>"#,
        );
        assert_eq!(lines[0].begin, 9.5);
        assert_eq!(lines[0].text, "a & b");
        assert_eq!(lines[1].begin, 62.25);
        assert_eq!(lines[1].end, Some(64.0));
        assert_eq!(lines[1].text, "l'ora");
    }

    #[test]
    fn lrc_timestamps_round_trip() {
        assert_eq!(parse_lrc_time("01:02.50"), Some(62.5));
        assert_eq!(format_lrc_time(62.5), "01:02.50");
        assert_eq!(parse_lrc_time("00:00,25"), Some(0.25));
    }

    #[test]
    fn lrc_parses_lines_and_text() {
        let lines = parse_lrc("[00:01.00]first line\n[00:05.50]second\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].begin, 1.0);
        assert_eq!(lines[1].text, "second");
    }

    #[test]
    fn ttml_parses_spans_and_breaks() {
        let ttml =
            r#"<tt><body><div><p begin="0.5" end="2.5">hello<br/>world</p></div></body></tt>"#;
        let lines = parse_ttml(ttml);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].begin, 0.5);
        assert_eq!(lines[0].text, "hello\nworld");
        assert!(!lines[0].word_timed);
        assert!(lines[0].syllables.is_empty());
    }

    #[test]
    fn ttml_keeps_syllables_background_vocals_and_duet_voices() {
        let lines = parse_ttml(concat!(
            r#"<p begin="1" end="3" ttm:agent="v1"><span begin="1" end="1.4">Hel</span>"#,
            r#"<span begin="1.4" end="2">lo</span> <span begin="2" end="2.5">you</span> "#,
            r#"<span ttm:role="x-bg"><span begin="2.5" end="3">(oh)</span></span></p>"#,
            r#"<p begin="4" end="5" ttm:agent="v2"><span begin="4" end="5">hi</span></p>"#,
        ));
        assert_eq!(lines[0].text, "Hello you");
        assert!(lines[0].word_timed);
        let words: Vec<_> = lines[0]
            .syllables
            .iter()
            .map(|s| (s.text.as_str(), s.space_after))
            .collect();
        assert_eq!(words, [("Hel", false), ("lo", true), ("you", true)]);
        assert_eq!(lines[0].background[0].text, "(oh)");
        assert!(!lines[0].opposite);
        assert!(lines[1].opposite);
    }

    #[test]
    fn lrc_output_is_parseable() {
        let lines = vec![LyricLine {
            begin: 3.25,
            end: None,
            text: "a".into(),
            ..Default::default()
        }];
        let text = to_lrc(&lines);
        assert_eq!(parse_lrc(&text), lines);
    }

    #[test]
    fn active_line_tracks_position() {
        let lines = parse_lrc("[00:01.00]a\n[00:03.00]b\n");
        assert_eq!(active_line(&lines, 0.5), None);
        assert_eq!(active_line(&lines, 2.0), Some(0));
        assert_eq!(active_line(&lines, 9.0), Some(1));
    }
}
