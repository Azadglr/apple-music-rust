//! Lyrics formats.
//!
//! Apple serves timed lyrics as TTML (`<p begin="12.345" end="13.0">`). LRC is the
//! interchange format most desktop players understand, so both directions are
//! implemented here and round-tripped in tests.
//!
//! Text is kept exactly as served: line breaks inside a stanza become `\n` inside the
//! text instead of separate lines, which is what makes TTML → LRC lossless enough.

use regex::Regex;

/// One timed line.
#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    /// Start in seconds.
    pub begin: f64,
    /// End in seconds.
    pub end: Option<f64>,
    pub text: String,
    /// Whether the words carry per-word timing.
    pub word_timed: bool,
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
                    word_timed: false,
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

/// Parses Apple TTML lyrics.
///
/// `<p begin="1.5" end="2.0">line<br/>two</p>` becomes one entry whose text
/// contains a newline where the `<br/>` was.
pub fn parse_ttml(text: &str) -> Vec<LyricLine> {
    let p = Regex::new(r"(?s)<p\b([^>]*)>(.*?)</p>").expect("static regex");
    let br = Regex::new(r"(?i)<br\s*/?>").expect("static regex");
    let tag = Regex::new(r"(?s)<[^>]+>").expect("static regex");

    let mut out = Vec::new();
    for caps in p.captures_iter(text) {
        let attrs = &caps[1];
        let body = &caps[2];
        let begin = attr(attrs, "begin")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let end = attr(attrs, "end").and_then(|v| v.parse::<f64>().ok());
        let replaced = br.replace_all(body, "\n");
        let cleaned = tag.replace_all(&replaced, "");
        let text = cleaned
            .split('\n')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            out.push(LyricLine {
                begin,
                end,
                text,
                word_timed: true,
            });
        }
    }
    out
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
        assert!(lines[0].word_timed);
    }

    #[test]
    fn lrc_output_is_parseable() {
        let lines = vec![LyricLine {
            begin: 3.25,
            end: None,
            text: "a".into(),
            word_timed: false,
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
