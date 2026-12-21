use super::*;

// --------------------------------------------------------------------- QQ --

const QQ_COOLDOWN_MIN_MS: i64 = 60_000;
const QQ_COOLDOWN_MAX_MS: i64 = 1_800_000;

struct QqState {
    limited_until_ms: i64,
    cooldown_ms: i64,
}

/// QQ Music: word-level QRC, plain-LRC official translation, QRC romanisation.
///
/// Search is IP rate limited. A `2001` answer cools the source down instead of
/// retrying: hammering it both prolongs the block and starves the other sources.
pub struct QqSource {
    state: Mutex<QqState>,
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
}

fn system_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl QqSource {
    pub fn new() -> Self {
        Self::with_clock(Box::new(system_now_ms))
    }

    /// Deterministic clock for tests.
    pub fn with_clock(clock: Box<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self {
            state: Mutex::new(QqState {
                limited_until_ms: 0,
                cooldown_ms: QQ_COOLDOWN_MIN_MS,
            }),
            clock,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, QqState> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

impl Default for QqSource {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricsSource for QqSource {
    fn id(&self) -> &'static str {
        "qq"
    }

    fn name(&self) -> &'static str {
        "QQ 音乐"
    }

    fn supports(&self) -> Supports {
        Supports {
            word: true,
            trans: true,
            roma: true,
        }
    }

    fn search_budget_ms(&self) -> u64 {
        5000
    }

    fn search(
        &self,
        transport: &dyn Transport,
        track: &Track,
        _opts: &SearchOptions,
    ) -> Result<Vec<Candidate>, ProviderError> {
        let now = (self.clock)();
        if now < self.lock().limited_until_ms {
            return Ok(Vec::new());
        }
        let soso_url = format!(
            "https://c.y.qq.com/soso/fcgi-bin/client_search_cp?w={}&format=json&n=20&p=1",
            net::encode_component(&keyword(track))
        );
        let reply = match net::get_json(
            transport,
            &soso_url,
            &[("Referer", "https://y.qq.com/")],
            5_000,
        ) {
            Ok(reply) => reply,
            Err(_) => {
                let body = json!({
                    "req_1": {
                        "method": "DoSearchForQQMusicDesktop",
                        "module": "music.search.SearchCgiService",
                        "param": {
                            "num_per_page": 20,
                            "page_num": 1,
                            "query": keyword(track),
                            "search_type": 0,
                        },
                    }
                });
                net::post_json(
                    transport,
                    "https://u.y.qq.com/cgi-bin/musicu.fcg",
                    &body.to_string(),
                    &[
                        ("Content-Type", "application/json"),
                        ("Referer", "https://c.y.qq.com/"),
                    ],
                    10_000,
                )?
            }
        };
        let list = reply
            .pointer("/data/song/list")
            .and_then(Value::as_array)
            .cloned()
            .or_else(|| {
                reply
                    .pointer("/req_1/data/body/song/list")
                    .and_then(Value::as_array)
                    .cloned()
            })
            .unwrap_or_default();
        if list.is_empty() {
            let code = reply
                .pointer("/req_1/code")
                .or_else(|| reply.get("code"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let message = if code == 0 {
                // A clean empty answer: the server really has no match.
                self.lock().cooldown_ms = QQ_COOLDOWN_MIN_MS;
                None
            } else {
                let mut state = self.lock();
                state.cooldown_ms = (state.cooldown_ms * 2).min(QQ_COOLDOWN_MAX_MS);
                state.limited_until_ms = now + state.cooldown_ms;
                Some(state.cooldown_ms)
            };
            if let Some(cooldown) = message {
                log::warn!(
                    "QQ 搜索被限流（code {code}），冷却 {} 秒，期间由其他来源接管",
                    cooldown / 1000
                );
            }
            return Ok(Vec::new());
        }
        self.lock().cooldown_ms = QQ_COOLDOWN_MIN_MS;
        Ok(list
            .iter()
            .filter(|row| {
                !text(row, "mid").is_empty() || !text(row, "songmid").is_empty()
            })
            .map(|row| {
                let mid = {
                    let mid = text(row, "mid");
                    if mid.is_empty() {
                        text(row, "songmid")
                    } else {
                        mid
                    }
                };
                let sid = {
                    let id = row.get("id").map(value_id).unwrap_or_default();
                    if id.is_empty() {
                        row.get("songid").map(value_id).unwrap_or_default()
                    } else {
                        id
                    }
                };
                let artists: Vec<String> = row
                    .get("singer")
                    .and_then(Value::as_array)
                    .map(|singers| {
                        singers
                            .iter()
                            .map(|s| {
                                let name = text(s, "name");
                                if name.is_empty() {
                                    text(s, "title")
                                } else {
                                    name
                                }
                            })
                            .filter(|name| !name.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let album = row
                    .get("album")
                    .map(|album| text(album, "name"))
                    .unwrap_or_default();
                let album = if album.is_empty() {
                    text(row, "albumname")
                } else {
                    album
                };
                let id = if sid.is_empty() {
                    mid.clone()
                } else {
                    sid.clone()
                };
                Candidate {
                    source: "qq".to_string(),
                    id,
                    title: {
                        let name = text(row, "name");
                        if name.is_empty() {
                            let title = text(row, "title");
                            if title.is_empty() {
                                text(row, "songname")
                            } else {
                                title
                            }
                        } else {
                            name
                        }
                    },
                    artists: Some(artists),
                    album: Some(album),
                    duration_ms: Some(number(row, "interval") * 1000.0),
                    extra: Some(json!({ "mid": mid, "id": sid })),
                    ..Default::default()
                }
            })
            .collect())
    }

    fn lyrics(
        &self,
        transport: &dyn Transport,
        candidate: &Candidate,
    ) -> Result<ProviderResult, ProviderError> {
        let mid = extra_text(candidate, "mid");
        let music_id = {
            let id = extra_text(candidate, "id");
            if id.is_empty() {
                candidate.id.clone()
            } else {
                id
            }
        };
        let mut original = String::new();
        let mut translation = String::new();
        let mut roma = String::new();
        if !music_id.is_empty() && music_id.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(xml) = self.xml_lyric(transport, &music_id) {
                original = xml.0;
                translation = xml.1;
                roma = xml.2;
            }
        }
        if original.is_empty() && !mid.is_empty() {
            if let Ok(reply) = net::post_json(
                transport,
                "https://u.y.qq.com/cgi-bin/musicu.fcg?format=json",
                &json!({
                    "comm": { "ct": 19, "cv": 1873, "uin": "" },
                    "req": {
                        "method": "GetPlayLyricInfo",
                        "module": "music.musichallSong.PlayLyricInfo",
                        "param": {
                            "songMID": mid,
                            "songID": music_id.parse::<i64>().unwrap_or(0),
                            "qrc": 1,
                            "trans": 1,
                            "roma": 1,
                            "crypt": 1,
                            "ct": 19,
                            "cv": 1873,
                        },
                    },
                })
                .to_string(),
                &[
                    ("Content-Type", "application/json"),
                    ("Referer", "https://y.qq.com/"),
                ],
                12_000,
            ) {
                original = reply
                    .pointer("/req/data/lyric")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                translation = reply
                    .pointer("/req/data/trans")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                roma = reply
                    .pointer("/req/data/roma")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
            }
        }
        if original.is_empty() {
            return Err(ProviderError::Message(
                "QQ 音乐未提供此曲目的歌词".to_string(),
            ));
        }
        if !roma.is_empty() && !has_timing(&roma) {
            if let Some(bytes) = hex_bytes(&roma) {
                roma = inflate_any(&triple_des_decrypt(&bytes)).unwrap_or_default();
            }
        }
        let raw = if let Some(bytes) = hex_bytes(&original) {
            inflate_any(&triple_des_decrypt(&bytes))
        } else if LRC_TIMING_RE.is_match(&original) {
            Some(original.clone())
        } else {
            None
        };
        let raw = match raw {
            Some(raw) => raw,
            None => {
                let hex = hex_bytes(&original).is_some();
                return Err(ProviderError::Message(if hex {
                    "QQ 音乐歌词解密失败".to_string()
                } else {
                    "QQ 音乐该版本歌词缺少时间轴（纯文本），无法同步".to_string()
                }));
            }
        };
        let format = if QRC_OR_CONTENT_RE.is_match(&raw) {
            "qrc"
        } else {
            "lrc"
        };
        let has_roma = has_timing(&roma)
            || roma.contains("LyricContent=")
            || QRC_TIMING_RE.is_match(&roma);
        Ok(ProviderResult {
            format: format.to_string(),
            translation_lrc: has_timing(&translation).then_some(translation),
            roma_lrc: has_roma.then_some(roma),
            reference: if mid.is_empty() {
                String::new()
            } else {
                format!("https://y.qq.com/n/ryqq/songDetail/{mid}")
            },
            raw,
            translation_list: None,
            romanization_list: None,
        })
    }
}

impl QqSource {
    /// `lyric_download.fcg` hands over content, translation and romanisation in
    /// a single request — one round trip instead of three.
    fn xml_lyric(
        &self,
        transport: &dyn Transport,
        music_id: &str,
    ) -> Result<(String, String, String), ProviderError> {
        let body = format!(
            "version=15&miniversion=82&lrctype=4&musicid={}",
            net::encode_component(music_id)
        );
        let xml = net::post_form(
            transport,
            "https://c.y.qq.com/qqmusic/fcgi-bin/lyric_download.fcg",
            &body,
            &[
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("Referer", "https://c.y.qq.com/"),
            ],
            12_000,
        )?;
        let cleaned = xml.replace("<!--", "").replace("-->", "");
        let cdata = |re: &regex::Regex| -> String {
            re.captures(&cleaned)
                .map(|caps| caps[1].trim().to_string())
                .unwrap_or_default()
        };
        Ok((
            cdata(&QQ_CDATA_CONTENT_RE),
            cdata(&QQ_CDATA_TS_RE),
            cdata(&QQ_CDATA_ROMA_RE),
        ))
    }
}

fn value_id(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}
