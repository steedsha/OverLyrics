//! Online translation engines, ported from `src/engine/translate/index.ts`.
//!
//! Three free engines and one user-supplied AI, in the reference's order:
//!
//! 1. **MyMemory** — best quality and the only free engine that preserves line
//!    breaks across several lines in one request. Its anonymous quota is counted
//!    in characters, so results are deduplicated by squashed text before sending.
//! 2. **Youdao aidemo** — fast but rate limited per IP; used as the fallback and
//!    paced at one request per [`YD_GAP_MS`].
//! 3. **LibreTranslate** — only exists when the user configured an instance.
//! 4. **AI** — OpenAI-compatible `/chat/completions`, batches of at most 20 lines.
//!
//! Everything network-shaped goes through a [`Transport`], so the recorded byte
//! streams drive the same request bodies the live app sends.

mod ai;
mod clean;
mod providers;

pub use ai::{ai_translate, build_ai_prompt, parse_ai_array};
pub use clean::{clean_lyric_translation, detect_source, is_echo, squash};
pub use providers::{libre, libre_body, libre_endpoint, libre_target, libre_url_ok, mymemory, youdao};

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde_json::Value;

use oly_contracts::config::AiRequest;

use clean::is_latin_text;
use crate::net::Transport;
use crate::translate::{has_foreign_lyrics, needs_translation};

/// MyMemory's hard limit is 500 UTF-8 bytes; the reference leaves a margin.
pub const MM_CHUNK: usize = 480;
/// Youdao rate-limit pacing between two requests.
pub const YD_GAP_MS: u64 = 1250;
/// Default budget for the free engine.
pub const FREE_BUDGET_MS: u64 = 75_000;
/// Default budget for the AI engine.
pub const AI_BUDGET_MS: u64 = 90_000;
/// One AI request carries at most this many lines.
pub const AI_BATCH_LINES: usize = 20;
/// ... and at most this many characters.
pub const AI_BATCH_CHARS: usize = 1800;
/// Transcript context carried into one AI request.
pub const AI_CONTEXT_CHARS: usize = 6000;
/// Already-agreed translations carried into one AI request.
pub const AI_GLOSSARY_CHARS: usize = 1800;

/// Which engine the settings ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// Free machine translation only.
    Free,
    /// The user's own AI, with incomplete credentials reported as an error.
    Ai,
    /// AI first, free translation for the rows it left empty.
    AiFirst,
}

impl Engine {
    pub fn parse(value: &str) -> Self {
        match value {
            "ai" => Self::Ai,
            "ai-first" => Self::AiFirst,
            _ => Self::Free,
        }
    }
}

/// Everything one translation run needs.
pub struct TranslateOptions {
    pub engine: Engine,
    pub target: String,
    pub budget_ms: u64,
    /// A validated `http(s)` LibreTranslate instance, or `None`.
    pub libre_url: Option<String>,
    pub ai: Option<AiRequest>,
    /// `aiFallback === false` forbids the free fallback for the AI engines.
    pub ai_fallback: bool,
    /// Song metadata handed to the AI prompt.
    pub song: Value,
}

impl Default for TranslateOptions {
    fn default() -> Self {
        Self {
            engine: Engine::Free,
            target: "zh-CHS".to_string(),
            budget_ms: FREE_BUDGET_MS,
            libre_url: None,
            ai: None,
            ai_fallback: true,
            song: Value::Null,
        }
    }
}

/// The translation result plus the per-provider failures the panel logs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TranslationOutcome {
    pub lines: Vec<String>,
    pub errors: Vec<String>,
}

impl TranslationOutcome {
    pub fn filled(&self) -> usize {
        self.lines.iter().filter(|line| !line.is_empty()).count()
    }
}

struct Entry {
    text: String,
    indices: Vec<usize>,
    source: Option<&'static str>,
}

fn groups_for(entries: &[Entry], out: &[String]) -> Vec<Vec<usize>> {
    // Bucket by detected source, then chunk so one MyMemory request stays under
    // MM_CHUNK bytes of joined text.
    let mut buckets: HashMap<Option<&'static str>, Vec<Vec<usize>>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if !out[entry.indices[0]].is_empty() {
            continue;
        }
        let groups = buckets.entry(entry.source).or_insert_with(|| vec![Vec::new()]);
        let group = groups.last_mut().expect("at least one group");
        let joined = group
            .iter()
            .map(|i| entries[*i].text.as_str())
            .chain(std::iter::once(entry.text.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        if !group.is_empty() && joined.len() > MM_CHUNK {
            groups.push(vec![index]);
        } else {
            group.push(index);
        }
    }
    buckets.into_values().flatten().collect()
}

/// Free engine: MyMemory for a detected language, Youdao for a line whose
/// language is unknown, LibreTranslate only when configured.
pub fn free_translate_lines(
    transport: &dyn Transport,
    texts: &[String],
    opts: &TranslateOptions,
) -> TranslationOutcome {
    let mut outcome = TranslationOutcome {
        lines: vec![String::new(); texts.len()],
        errors: Vec::new(),
    };
    let deadline = Instant::now() + Duration::from_millis(opts.budget_ms);
    let source_set: HashSet<String> = texts.iter().map(|t| squash(t)).filter(|s| !s.is_empty()).collect();

    let mut entries: Vec<Entry> = Vec::new();
    let mut by_text: HashMap<String, usize> = HashMap::new();
    for (index, text) in texts.iter().enumerate() {
        if !needs_translation(text) {
            continue;
        }
        let key = squash(text);
        if let Some(&existing) = by_text.get(&key) {
            entries[existing].indices.push(index);
            continue;
        }
        by_text.insert(key, entries.len());
        entries.push(Entry {
            text: text.clone(),
            indices: vec![index],
            source: detect_source(text),
        });
    }

    // Inherit song-level English or Spanish for Latin-only lines whose words
    // aren't in the short single-line stopword list (e.g. proper nouns / short phrases).
    let en_count = entries.iter().filter(|e| e.source == Some("en")).count();
    let es_count = entries.iter().filter(|e| e.source == Some("es")).count();
    let other_count = entries
        .iter()
        .filter(|e| matches!(e.source, Some(s) if s != "en" && s != "es"))
        .count();
    let inherited = if es_count > 0 && es_count >= en_count && es_count >= other_count {
        Some("es")
    } else if en_count > es_count && en_count >= other_count {
        Some("en")
    } else {
        None
    };
    if let Some(lang) = inherited {
        for entry in &mut entries {
            if entry.source.is_none()
                && (lang == "es" || is_latin_text(&entry.text))
                && entry.text.chars().any(|c| c.is_alphabetic())
            {
                entry.source = Some(lang);
            }
        }
    }

    let libre_url = opts
        .libre_url
        .as_deref()
        .map(str::trim)
        .filter(|url| libre_url_ok(url))
        .map(str::to_string);

    let mut mm_blocked: HashSet<Option<&'static str>> = HashSet::new();
    let mut yd_blocked: HashSet<Option<&'static str>> = HashSet::new();
    let mut lt_blocked: HashSet<Option<&'static str>> = HashSet::new();
    let mut last_youdao: Option<Instant> = None;

    let publish = |outcome: &mut TranslationOutcome, entry: &Entry, value: &str| -> bool {
        let first = clean_lyric_translation(value.split('\n').next().unwrap_or_default(), &entry.text);
        if first.is_empty() || is_echo(&first, &source_set) {
            return false;
        }
        for &index in &entry.indices {
            if outcome.lines[index].is_empty() {
                outcome.lines[index] = first.clone();
            }
        }
        true
    };

    let mut groups = groups_for(&entries, &outcome.lines);
    let mut pass = 0;
    while !groups.is_empty() && Instant::now() < deadline && pass < 6 {
        pass += 1;
        let mut next: Vec<Vec<usize>> = Vec::new();
        for group in groups {
            let pending: Vec<usize> = group
                .into_iter()
                .filter(|i| outcome.lines[entries[*i].indices[0]].is_empty())
                .collect();
            if pending.is_empty() {
                continue;
            }
            let source = entries[pending[0]].source;
            let use_mymemory = source.is_some() && !mm_blocked.contains(&source);
            let joined = pending
                .iter()
                .map(|i| entries[*i].text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let mut translated: Option<String> = None;
            let mut from_mymemory = false;
            if use_mymemory && joined.len() <= 500 {
                match mymemory(
                    transport,
                    &joined,
                    &opts.target,
                    source.unwrap_or("en"),
                    remaining_ms(deadline).min(20_000),
                ) {
                    Ok(value) => {
                        translated = Some(value);
                        from_mymemory = true;
                    }
                    Err(err) => {
                        outcome.errors.push(format!(
                            "MyMemory [{}]：{err}",
                            source.unwrap_or("unknown")
                        ));
                        mm_blocked.insert(source);
                    }
                }
            }
            let mut call_youdao = |q: &str, errors: &mut Vec<String>| -> Option<String> {
                if yd_blocked.contains(&source) {
                    return None;
                }
                // Youdao paces itself; a one-second gap between calls is enough
                // for the demo endpoint to stay alive.
                if let Some(last) = last_youdao {
                    let wait = YD_GAP_MS.saturating_sub(last.elapsed().as_millis() as u64);
                    if wait > 0 {
                        std::thread::sleep(Duration::from_millis(wait.min(remaining_ms(deadline))));
                    }
                }
                last_youdao = Some(Instant::now());
                match youdao(transport, q, &opts.target, remaining_ms(deadline).min(10_000)) {
                    Ok(value) => Some(value),
                    Err(err) => {
                        errors.push(format!("自动识别翻译：{err}"));
                        yd_blocked.insert(source);
                        None
                    }
                }
            };
            if translated.is_none() {
                translated = call_youdao(&joined, &mut outcome.errors);
            }
            let Some(value) = translated else {
                if pending.len() > 1 {
                    let mid = pending.len() / 2;
                    next.push(pending[..mid].to_vec());
                    next.push(pending[mid..].to_vec());
                } else {
                    next.push(pending);
                }
                continue;
            };
            if pending.len() == 1 {
                let merged = value
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                if !publish(&mut outcome, &entries[pending[0]], &merged) && from_mymemory {
                    if let Some(yd_val) = call_youdao(&joined, &mut outcome.errors) {
                        let yd_merged = yd_val
                            .lines()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" ");
                        publish(&mut outcome, &entries[pending[0]], &yd_merged);
                    }
                }
                continue;
            }
            let parts: Vec<&str> = value.split('\n').collect();
            if parts.len() == pending.len() {
                for (&slot, part) in pending.iter().zip(parts) {
                    if !publish(&mut outcome, &entries[slot], part) {
                        next.push(vec![slot]);
                    }
                }
            } else {
                let mid = pending.len() / 2;
                next.push(pending[..mid].to_vec());
                next.push(pending[mid..].to_vec());
            }
        }
        groups = next;
    }

    // Last resort: one row at a time through LibreTranslate.
    if let Some(url) = libre_url.as_deref() {
        for entry in &entries {
            if Instant::now() >= deadline {
                break;
            }
            if !outcome.lines[entry.indices[0]].is_empty() || lt_blocked.contains(&entry.source) {
                continue;
            }
            match libre(
                transport,
                &entry.text,
                &opts.target,
                url,
                remaining_ms(deadline).min(15_000),
            ) {
                Ok(value) => {
                    publish(&mut outcome, entry, &value);
                }
                Err(err) => {
                    outcome.errors.push(format!("LibreTranslate：{err}"));
                    lt_blocked.insert(entry.source);
                }
            }
        }
    }

    if entries
        .iter()
        .any(|entry| outcome.lines[entry.indices[0]].is_empty())
    {
        outcome.errors.push(if Instant::now() >= deadline {
            "翻译超时，已保留完成的译文，可重试缺行".to_string()
        } else {
            "免费翻译仍有缺行，请检查以上服务错误后重试".to_string()
        });
    }
    outcome
}

pub(super) fn remaining_ms(deadline: Instant) -> u64 {
    deadline
        .checked_duration_since(Instant::now())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(1)
        .max(1)
}

/// The single entry point the app calls. Chooses the engine from the settings
/// and, for `ai-first`, falls back to free translation for the rows the AI left
/// empty — with the reference's 10 s cap so the panel never appears frozen.
pub fn translate_lines(
    transport: &dyn Transport,
    texts: &[String],
    opts: &TranslateOptions,
) -> TranslationOutcome {
    if opts.engine == Engine::Free {
        return free_translate_lines(transport, texts, opts);
    }
    let mut outcome = ai_translate(transport, texts, opts);
    let filled = outcome.filled();
    if filled == 0 {
        if !opts.ai_fallback {
            return outcome;
        }
        let mut free = free_translate_lines(transport, texts, opts);
        outcome.errors.append(&mut free.errors);
        free.errors = outcome.errors;
        return free;
    }
    if opts.ai_fallback {
        let missing: Vec<String> = texts
            .iter()
            .enumerate()
            .map(|(index, text)| {
                if outcome.lines[index].is_empty() {
                    text.clone()
                } else {
                    String::new()
                }
            })
            .collect();
        if missing.iter().any(|text| !text.is_empty() && needs_translation(text)) {
            let mut top_up = opts.budget_ms.min(10_000);
            if top_up == 0 {
                top_up = 10_000;
            }
            let short = TranslateOptions {
                engine: Engine::Free,
                target: opts.target.clone(),
                budget_ms: top_up,
                libre_url: opts.libre_url.clone(),
                ai: None,
                ai_fallback: true,
                song: opts.song.clone(),
            };
            let extra = free_translate_lines(transport, &missing, &short);
            for (index, line) in extra.lines.iter().enumerate() {
                if outcome.lines[index].is_empty() && !line.is_empty() {
                    outcome.lines[index] = line.clone();
                }
            }
            outcome.errors.extend(extra.errors);
        }
    }
    outcome
}

/// Convenience for callers that only have the line texts.
pub fn foreign_lines(lines: &[String]) -> bool {
    has_foreign_lyrics(lines)
}

#[cfg(test)]
mod context_window_tests {
    use super::*;
    use crate::net;
    use serde_json::json;

    #[test]
    fn context_window_centers_around_late_batch_in_long_song() {
        let texts: Vec<String> = (0..120)
            .map(|i| format!("Long lyric line number {i:03} with enough text to fill the context budget"))
            .collect();
        let known = HashMap::new();
        let batch: Vec<usize> = (100..115).collect();
        let selected = ai::select_context_window(&texts, &known, &batch, 1200);
        let indices: Vec<usize> = selected
            .iter()
            .filter_map(|v| v.get("index").and_then(Value::as_u64).map(|n| n as usize))
            .collect();
        assert!(!indices.is_empty());
        assert!(indices.windows(2).all(|w| w[0] < w[1]), "context must remain chronological");
        assert!(indices.contains(&107), "late batch center must be included in context");
        assert!(!indices.contains(&0), "very early lines should be dropped when budget is tight");
    }

    struct MockTx {
        handler: Box<dyn Fn(&net::HttpRequest) -> Result<net::HttpResponse, net::HttpError> + Send + Sync>,
    }

    impl Transport for MockTx {
        fn send(&self, request: &net::HttpRequest) -> Result<net::HttpResponse, net::HttpError> {
            (self.handler)(request)
        }
    }

    #[test]
    fn free_translate_inherits_english_and_splits_mismatched_batches() {
        assert_eq!(detect_source("¿Cómo estás, mi amor?"), Some("es"));
        assert_eq!(detect_source("I hit the Sunday matinée"), Some("en"));
        assert_eq!(detect_source("Quiero bailar contigo en la noche"), Some("es"));
        assert_eq!(detect_source("The night is young"), Some("en"));
        let tx = MockTx {
            handler: Box::new(|req| {
                let is_mm = req.url.contains("mymemory");
                let q = req
                    .url
                    .split("q=")
                    .nth(1)
                    .and_then(|s| s.split('&').next())
                    .unwrap_or("");
                let decoded = q
                    .replace("%0A", "\n")
                    .replace("%20", " ")
                    .replace("%2C", ",")
                    .replace("%E2%80%99", "’");
                let body = if is_mm {
                    // Simulate MyMemory collapsing newlines on multi-line batch,
                    // while translating single lines cleanly.
                    let out = if decoded.contains('\n') {
                        "被合并成了一行".to_string()
                    } else if decoded.contains("Massachusetts") {
                        "在马萨诸塞州，离 Alewife 只有三十分钟".to_string()
                    } else {
                        "我躺在房间里，想不明白为什么我的人生会是这样".to_string()
                    };
                    json!({
                        "responseStatus": 200,
                        "responseData": { "translatedText": out }
                    })
                    .to_string()
                } else {
                    json!({ "errorCode": 0, "translation": ["备用译文"] }).to_string()
                };
                Ok(net::HttpResponse {
                    status: 200,
                    content_type: "application/json".into(),
                    body: body.into_bytes(),
                })
            }),
        };
        let texts = vec![
            "In Massachusetts, only thirty minutes from Alewife".to_string(),
            "I lay in my room wondering why I’ve got this life".to_string(),
        ];
        let out = free_translate_lines(&tx, &texts, &TranslateOptions::default());
        assert_eq!(out.lines[0], "在马萨诸塞州 离 Alewife 只有三十分钟");
        assert_eq!(out.lines[1], "我躺在房间里 想不明白为什么我的人生会是这样");
    }

    #[test]
    fn clean_lyric_translation_strips_commas_trailing_periods_and_html_entities() {
        assert_eq!(
            clean_lyric_translation("在马萨诸塞州，离 Alewife 只有三十分钟。", "In Massachusetts"),
            "在马萨诸塞州 离 Alewife 只有三十分钟"
        );
        assert_eq!(
            clean_lyric_translation("“你、我、他，都在等！”", "You, me, him"),
            "你、我、他 都在等！"
        );
        assert_eq!(
            clean_lyric_translation("I&#39;m &quot;fine&quot;, really...", "I'm fine, really..."),
            "I'm \"fine\" really..."
        );
        assert_eq!(
            clean_lyric_translation("跨越 1,000 英里；只为见你？", "Cross 1,000 miles; just to see you?"),
            "跨越 1,000 英里 只为见你？"
        );
        assert_eq!(
            clean_lyric_translation("我会全天候待在你身旁.", "I'm here around the clock."),
            "我会全天候待在你身旁"
        );
    }
}
