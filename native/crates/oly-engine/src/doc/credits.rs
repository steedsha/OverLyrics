//! Metadata/credit block stripping and instrumental detection helpers.

use std::sync::LazyLock;

use regex::Regex;

use crate::types::{ParsedLine, ParsedLyrics};

static META_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(作词|作詞|作曲|編曲|编曲|填詞|填词|改編|改编|監製|监制|製作人|制作人|母帶|母带|錄製|录制|弦樂|弦乐|(?:OP|SP)\s*[:：]|Written\s+by|Lyrics\s+by|Composed\s+by|Produced\s+by|Arranged\s+by|Mixed\s+by|Mastered\s+by|Recorded\s+by)",
    )
    .expect("meta line")
});

static META_SHORT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(词|詞|曲|唱|编|編|奏|鼓|琴|吉他|貝斯|贝斯|鍵盤|键盘|混音|录音|錄音|制作|製作|出品|发行|發行|策划|策劃|统筹|統籌|和声|和聲|合声|合聲|和音|合音|伴唱|配唱|监制|監製|母带|母帶)(助理|编写|編寫|工程|处理|處理|师|師|指导|指導|团队|團隊|室|棚)?[:：]",
    )
    .expect("meta short")
});

static META_COPYRIGHT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(©|ⓒ|\bcopyright\b|all\s+rights\s+reserved|used\s+by\s+permission)")
        .expect("copyright")
});

static META_LIST_BY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9][A-Za-z0-9 ,&/·、（）()''’.;；-]{0,80}\b(?:by|for|at)\s*[：:]")
        .expect("list by")
});

static META_COURTESY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bappears\s+courtesy\s+of\b").expect("courtesy"));

static META_ROLE_EN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(synthesizers?|synths?|mellotrons?|programming|engineer(?:s|ed|ing)?|mix(?:ed|ing)|master(?:ed|ing)|record(?:ed|ing)|arrang(?:ed|ement)s?|produc(?:ers?|ed|tion)|strings|drums|percussion|guitars?|keyboards?|pianos?|violins?|cellos?|trumpets?|saxophones?|flutes?|horns?|mellotron|harmonium|vocal|vocals|backing|choir|conductor|orchestr(?:a|al)|courtesy|publishing|management|executive)\b",
    )
    .expect("role en")
});

static META_ROLE_LABEL_WORDS: &str = "assistant assistants additional associate executive co lead backing background acoustic electric electronic upright grand pedal steel slide solo rhythm vocal vocals voice memo memos tubular bell bells bass drum drums percussion guitar guitars keyboard keyboards piano pianos synthesizer synthesizers synth synths mellotron mellotrons violin violins cello cellos trumpet trumpets saxophone saxophones flute flutes horn horns harmonium strings choir conductor orchestra orchestral arrangement arrangements arranged arranging programming engineer engineers engineered engineering mix mixed mixing master mastered mastering record recorded recording producer producers produced production and by for at";

static CREDITS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(作词|作詞|作曲|填詞|填词|编曲|編曲|改編|改编|Lyrics\s+by|Composed\s+by|Written\s+by|Music\s+by)")
        .expect("credits")
});

static ROLE_LABEL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([^:：]+)[:：]\s*\S").expect("role label"));

static ENGLISH_CREDIT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([A-Za-z][A-Za-z0-9\s/&,+().-]{0,100})[:：]\s*\S").expect("english credit")
});

static INSTRUMENTAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)纯音乐|纯音樂|没有填词|沒有填詞|无歌词|無歌詞|请欣赏|請欣賞|instrumental|no\s+lyrics")
        .expect("instrumental")
});

fn is_english_credit_label(text: &str) -> bool {
    static ROLE_EXTRA_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:voice\s+memos?|bass|tubular\s+bells)\b").expect("role extra")
    });
    let Some(m) = ENGLISH_CREDIT_RE.captures(text) else {
        return false;
    };
    let label = m[1].trim();
    if !META_ROLE_EN_RE.is_match(label) && !ROLE_EXTRA_RE.is_match(label) {
        return false;
    }
    label
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .all(|w| META_ROLE_LABEL_WORDS.split(' ').any(|k| k == w))
}

fn collect_credits(pool: &mut Vec<String>, seg: &str) {
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\s*(?:&|、|,|，|/|／|\+|＋|;|；)\s*|\s+and\s+").expect("credit split")
    });
    static INLINE_ROLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:作词|作詞|作曲|填词|填詞|编曲|編曲|改編|改编|词|詞|曲|Lyrics\s+by|Composed\s+by|Written\s+by|Music\s+by)\s*[:：]\s*")
            .expect("inline credit role")
    });
    static TRIM_HEAD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\s·・—–-]+|[\s·・]+$").expect("trim head"));
    static TRIM_TAIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[。．.;；！!？?]+$").expect("trim tail"));

    for raw in SPLIT.split(seg) {
        let n = INLINE_ROLE.replace(raw.trim(), "");
        let n = TRIM_HEAD.replace_all(&n, "");
        let n = TRIM_TAIL.replace_all(&n, "");
        let n = n.trim();
        let len = n.chars().count();
        if (2..=40).contains(&len) && !pool.iter().any(|p| p.to_lowercase() == n.to_lowercase()) {
            pool.push(n.to_string());
        }
    }
}

pub(super) fn is_credit_text(text: &str) -> bool {
    static CREDIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)作词|作詞|作曲|编曲|編曲|制作|製作|混音|母带|母帶|监制|監製|和声|和聲|弦乐|弦樂|producer|written by|composed by|lyrics by|music by|arranged by|produced by|mixed by|mastered by",
        )
        .expect("credit text")
    });
    CREDIT.is_match(text)
}

/// Remove the leading metadata block and the duet prefixes (`女：`).
///
/// The block is the run of rows from index 0 that carry *any* signal; the first
/// zero-signal row is the first lyric and stops the scan. Weak signals (the
/// English role vocabulary) only fold when at least two of them cluster inside
/// that block — a single line mentioning a guitar must not delete "Guitar Man".
/// The density signal folds a group of rows sharing a timestamp within 50 ms,
/// which is how QQ ships its credits.
pub fn strip_meta_lines(doc: &mut ParsedLyrics, cand_title: &str, cand_artist: &str) {
    if doc.lines.is_empty() {
        return;
    }
    let title = cand_title.to_lowercase();
    let artist = cand_artist.to_lowercase();
    let mut credits: Vec<String> = Vec::new();
    if let Some(existing) = doc.credits.as_deref() {
        for name in existing {
            collect_credits(&mut credits, name);
        }
    }

    struct Signal {
        blank: bool,
        strong: bool,
        weak: bool,
        is_credits: bool,
        text: String,
    }

    let signals: Vec<Signal> = doc
        .lines
        .iter()
        .map(|l| {
            let t = l.text.trim().to_string();
            if t.is_empty() {
                return Signal {
                    blank: true,
                    strong: false,
                    weak: false,
                    is_credits: false,
                    text: t,
                };
            }
            let is_credits = CREDITS_RE.is_match(&t);
            let lower = t.to_lowercase();
            let self_intro = !title.is_empty()
                && t.chars().count() < 90
                && (t.contains(" - ") || t.contains(" – ") || t.contains(" — "))
                && (lower.starts_with(&title)
                    || (!artist.is_empty() && (lower.contains(&title) || lower.contains(&artist))));
            let strong = is_credits
                || self_intro
                || META_LINE_RE.is_match(&t)
                || META_SHORT_RE.is_match(&t)
                || META_COPYRIGHT_RE.is_match(&t)
                || META_LIST_BY_RE.is_match(&t)
                || META_COURTESY_RE.is_match(&t)
                || is_english_credit_label(&t);
            let weak = !strong
                && ROLE_LABEL_RE
                    .captures(&t)
                    .is_some_and(|m| META_ROLE_EN_RE.is_match(&m[1]));
            Signal {
                text: t,
                blank: false,
                is_credits,
                strong,
                weak,
            }
        })
        .collect();

    let mut prefix_end = 0usize;
    while prefix_end < signals.len() {
        let s = &signals[prefix_end];
        if s.blank || s.strong || s.weak {
            prefix_end += 1;
        } else {
            break;
        }
    }

    let mut fold = vec![false; signals.len()];
    let mut weak_count = 0usize;
    for i in 0..prefix_end {
        let s = &signals[i];
        if s.blank {
            continue;
        }
        if s.is_credits {
            static AFTER_COLON: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"[:：]\s*(.+)$").expect("after colon"));
            if let Some(m) = AFTER_COLON.captures(&s.text) {
                collect_credits(&mut credits, &m[1]);
            }
        }
        if s.strong {
            fold[i] = true;
        } else if s.weak {
            weak_count += 1;
        }
    }
    if weak_count >= 2 {
        for i in 0..prefix_end {
            if signals[i].weak {
                fold[i] = true;
            }
        }
    }
    for i in 0..prefix_end {
        if signals[i].blank {
            continue;
        }
        let mut group = vec![i];
        let start_i = doc.lines[i].start.unwrap_or(0);
        let mut j = i + 1;
        while j < prefix_end && !signals[j].blank {
            let start_j = doc.lines[j].start.unwrap_or(0);
            if (start_j - start_i).abs() > 50 {
                break;
            }
            group.push(j);
            j += 1;
        }
        if group.len() >= 2 {
            for k in group {
                fold[k] = true;
            }
        }
    }

    // Also trim contiguous trailing producer / writer / copyright blocks at the end of the chart.
    let mut suffix_start = signals.len();
    while suffix_start > prefix_end {
        let s = &signals[suffix_start - 1];
        if s.blank || s.strong || s.weak {
            suffix_start -= 1;
        } else {
            break;
        }
    }
    if suffix_start < signals.len() {
        let mut s_weak = 0usize;
        for i in suffix_start..signals.len() {
            let s = &signals[i];
            if s.blank {
                continue;
            }
            if s.is_credits {
                static AFTER_COLON_END: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"[:：]\s*(.+)$").expect("after colon end"));
                if let Some(m) = AFTER_COLON_END.captures(&s.text) {
                    collect_credits(&mut credits, &m[1]);
                }
            }
            if s.strong {
                fold[i] = true;
            } else if s.weak {
                s_weak += 1;
            }
        }
        if s_weak >= 2 {
            for i in suffix_start..signals.len() {
                if signals[i].weak {
                    fold[i] = true;
                }
            }
        }
    }

    static DUET_PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[男女合與与]：\s*").expect("duet prefix"));
    let mut kept: Vec<ParsedLine> = Vec::with_capacity(doc.lines.len());
    for (i, mut line) in doc.lines.drain(..).enumerate() {
        if !fold[i] {
            line.text = DUET_PREFIX.replace(&line.text, "").to_string();
            kept.push(line);
        }
    }
    doc.lines = kept;
    if !credits.is_empty() {
        doc.credits = Some(credits);
    }
}

/// `instrumentalOnly` — the whole chart is one placeholder sentence.
pub fn instrumental_only(lines: &[ParsedLine]) -> bool {
    let texts: Vec<&str> = lines
        .iter()
        .map(|l| l.text.trim())
        .filter(|t| !t.is_empty())
        .collect();
    if texts.is_empty() {
        return false;
    }
    texts
        .iter()
        .all(|t| t.chars().count() <= 60 && INSTRUMENTAL_RE.is_match(t))
}
