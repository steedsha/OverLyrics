//! Lyric translation output cleaning, echo detection, and source-language inference.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

/// Cleans smart-translation output into natural lyric phrasing:
/// decodes HTML entities, replaces commas/semicolons with single spaces
/// (preserving numeric thousands separators like `1,000`), strips trailing
/// sentence periods (preserving `...`/`……`), removes spurious wrapping quotes,
/// and collapses whitespace. Keeps `、`、`？`、`！` intact.
pub fn clean_lyric_translation(raw: &str, original: &str) -> String {
    let decoded = raw
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&#x27;", "'")
        .replace("&#X27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    let mut s = decoded
        .replace(['\r', '\n', '\t', '\u{3000}'], " ")
        .trim()
        .to_string();

    // Strip spurious outer quote wrappers added by MT/LLMs when the source line was unquoted.
    let orig_trimmed = original.trim();
    let orig_quoted = matches!(
        (orig_trimmed.chars().next(), orig_trimmed.chars().last()),
        (Some('"'), Some('"'))
            | (Some('“'), Some('”'))
            | (Some('「'), Some('」'))
            | (Some('\''), Some('\''))
    );
    if !orig_quoted {
        for (open, close) in [('"', '"'), ('“', '”'), ('「', '」'), ('\'', '\'')] {
            if let Some(inner) = s.strip_prefix(open).and_then(|t| t.strip_suffix(close)) {
                if !inner.is_empty() && !inner.contains(close) {
                    s = inner.trim().to_string();
                    break;
                }
            }
        }
    }

    // Replace commas and semicolons with spaces (keep ASCII digit thousands commas like `1,000`).
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (idx, &ch) in chars.iter().enumerate() {
        let replace_with_space = match ch {
            '，' | '；' | ';' => true,
            ',' => {
                let prev_digit = idx > 0 && chars[idx - 1].is_ascii_digit();
                let next_digit = idx + 1 < chars.len() && chars[idx + 1].is_ascii_digit();
                !(prev_digit && next_digit)
            }
            _ => false,
        };
        if replace_with_space {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }

    // Strip trailing sentence-ending periods (`。` and lone `.`, preserving `...`/`……`).
    let mut trimmed = out.trim();
    loop {
        if let Some(rest) = trimmed.strip_suffix('。') {
            trimmed = rest.trim_end();
            continue;
        }
        if trimmed.ends_with('.') && !trimmed.ends_with("..") {
            trimmed = trimmed[..trimmed.len() - 1].trim_end();
            continue;
        }
        break;
    }

    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `squash` — case-folded, punctuation-free form used to dedupe and to detect
/// an engine echoing its input back.
pub fn squash(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// A translation identical to one of the inputs is not a translation: the free
/// endpoints occasionally echo the query back when they throttle.
pub fn is_echo(output: &str, sources: &HashSet<String>) -> bool {
    let squashed = squash(output);
    if squashed.is_empty() {
        return true;
    }
    if sources.contains(&squashed) {
        return true;
    }
    let head: String = squashed.chars().take(24).collect();
    for source in sources {
        if source.chars().count() >= 8 {
            let source_head: String = source.chars().take(24).collect();
            if source.starts_with(&head) || head.starts_with(&source_head) {
                return true;
            }
        }
    }
    false
}

pub(super) fn is_latin_text(text: &str) -> bool {
    text.chars().all(|c| {
        c.is_ascii()
            || ('\u{00C0}'..='\u{024F}').contains(&c)
            || matches!(
                c,
                '\u{00a0}' | '\u{2013}' | '\u{2014}' | '\u{2018}'..='\u{201f}' | '\u{2026}'
            )
    })
}

/// MyMemory does not accept `from=auto`: infer ja/ko/en or ask Youdao.
pub fn detect_source(text: &str) -> Option<&'static str> {
    static KANA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\u{3040}-\u{30ff}]").expect("kana"));
    static HANGUL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\u{ac00}-\u{d7af}]").expect("hangul"));
    if KANA.is_match(text) {
        return Some("ja");
    }
    if HANGUL.is_match(text) {
        return Some("ko");
    }
    static LATIN_WORDS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[a-z]+").expect("latin words"));
    let lower = text.to_lowercase();
    let has_es_mark = lower.chars().any(|c| matches!(c, '¿' | '¡' | 'ñ'));
    let has_es_accent = lower.chars().any(|c| matches!(c, 'á' | 'é' | 'í' | 'ó' | 'ú' | 'ü'));
    const ES_COMMON: [&str; 38] = [
        "que", "de", "la", "el", "en", "con", "por", "para", "mi", "tu", "te", "me", "se", "no",
        "si", "un", "una", "los", "las", "del", "al", "amor", "corazon", "noche", "siempre",
        "nunca", "soy", "estoy", "quiero", "cuando", "como", "sin", "pero", "mas", "todo", "nada",
        "vida", "solo",
    ];
    let mut word_count = 0usize;
    let mut common = 0usize;
    let mut es_common = 0usize;
    const COMMON: [&str; 24] = [
        "i", "you", "your", "the", "this", "that", "is", "are", "was", "were", "my", "me", "we",
        "our", "they", "their", "with", "love", "heart", "night", "never", "forever", "lyric",
        "line",
    ];
    let folded: String = lower
        .chars()
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            'ñ' => 'n',
            other => other,
        })
        .collect();
    for m in LATIN_WORDS.find_iter(&folded) {
        word_count += 1;
        let w = m.as_str();
        if COMMON.contains(&w) {
            common += 1;
        }
        if ES_COMMON.contains(&w) {
            es_common += 1;
        }
    }
    if has_es_mark || (has_es_accent && es_common >= 1) || (word_count >= 2 && es_common >= 2 && es_common > common) {
        return Some("es");
    }
    static STRONG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:the|this|that|you|your|they|their|with|never|forever|lyrics?)\b")
            .expect("strong english")
    });
    if is_latin_text(text)
        && word_count > 0
        && (STRONG.is_match(text) || common >= word_count.div_ceil(2))
    {
        return Some("en");
    }
    None
}
