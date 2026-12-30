    use super::*;
    use super::public_amp::pick_amp_en_candidate;
    use crate::net::HttpResponse;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockTransport {
        calls: AtomicUsize,
        handler: Box<dyn Fn(&HttpRequest) -> Result<HttpResponse, HttpError> + Send + Sync>,
    }

    impl Transport for MockTransport {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, HttpError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            (self.handler)(request)
        }
    }

    #[test]
    fn unauthenticated_search_makes_zero_http_calls() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_auth(None);
        let transport = MockTransport {
            calls: AtomicUsize::new(0),
            handler: Box::new(|_| panic!("must not call transport when unauthenticated")),
        };
        let src = AppleMusicSource::new();
        let res = src
            .search(
                &transport,
                &Track {
                    title: "Blinding Lights".into(),
                    artist: Some("The Weeknd".into()),
                    ..Default::default()
                },
                &SearchOptions::default(),
            )
            .unwrap();
        assert!(res.is_empty());
        assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn authenticated_search_and_syllable_lyrics_parse_cleanly() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_developer_token();
        set_auth(Some(AppleMusicAuth {
            media_user_token: "A".repeat(64),
            storefront: "us".into(),
            expired: false,
        }));
        let fake_jwt = format!(
            "eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiIsImtpZCI6IldlYlBsYXlLaWQifQ.{}.{}",
            "B".repeat(40),
            "C".repeat(40)
        );
        let fake_jwt_clone = fake_jwt.clone();
        let transport = MockTransport {
            calls: AtomicUsize::new(0),
            handler: Box::new(move |req| {
                let body = if req.url.contains("/us/browse") {
                    r#"<html><script type="module" src="/assets/index~abc123.js"></script></html>"#
                        .to_string()
                } else if req.url.contains("/assets/index~abc123.js") {
                    format!(r#"const t="{fake_jwt_clone}";"#)
                } else if req.url.contains("/v1/catalog/us/search") {
                    json!({
                        "results": {
                            "songs": {
                                "data": [{
                                    "id": "1488408568",
                                    "attributes": {
                                        "name": "Blinding Lights",
                                        "artistName": "The Weeknd",
                                        "albumName": "After Hours",
                                        "durationInMillis": 200040
                                    }
                                }]
                            }
                        }
                    })
                    .to_string()
                } else if req.url.contains("/syllable-lyrics") {
                    json!({
                        "data": [{
                            "attributes": {
                                "ttml": r#"<tt><body><div><p begin="00:10.000" end="00:12.000"><span begin="00:10.000" end="00:11.000">Yeah</span></p></div></body></tt>"#
                            }
                        }]
                    })
                    .to_string()
                } else {
                    return Ok(HttpResponse {
                        status: 404,
                        content_type: String::new(),
                        body: Vec::new(),
                    });
                };
                Ok(HttpResponse {
                    status: 200,
                    content_type: String::new(),
                    body: body.into_bytes(),
                })
            }),
        };

        let src = AppleMusicSource::new();
        let cands = src
            .search(
                &transport,
                &Track {
                    title: "Blinding Lights".into(),
                    artist: Some("The Weeknd".into()),
                    ..Default::default()
                },
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].source, "applemusic");
        assert_eq!(cands[0].id, "1488408568");
        let lyr = src.lyrics(&transport, &cands[0]).unwrap();
        assert_eq!(lyr.format, "ttml");
        assert!(lyr.raw.contains("Yeah"));
        assert_eq!(
            normalize_media_user_token(" \"abc%2Bdef%2Fghi%3D\" "),
            "abc+def/ghi="
        );
        set_auth(None);
    }

    #[test]
    fn public_amp_strict_gate_prevents_same_artist_collision_and_allows_album_match() {
        // Ten Years / Eason Chan (205s) MUST NOT collide with 阿牛 / Eason Chan (205s).
        let ten_years = Track {
            title: "Ten Years".into(),
            artist: Some("Eason Chan".into()),
            duration_ms: Some(205_000.0),
            ..Default::default()
        };
        let collision_items = vec![json!({
            "id": "999001",
            "attributes": {
                "name": "阿牛",
                "artistName": "Eason Chan",
                "albumName": "U87",
                "durationInMillis": 205000,
                "isrc": "HK123"
            }
        })];
        assert_eq!(pick_amp_en_candidate(&collision_items, &ten_years, "Eason Chan"), None);

        // Same-artist fake title trap MUST be rejected even with exact duration match.
        let fake_track = Track {
            title: "Totally Fake Song XYZ".into(),
            artist: Some("Jay Chou".into()),
            duration_ms: Some(269_000.0),
            ..Default::default()
        };
        let fake_items = vec![json!({
            "id": "12345",
            "attributes": {
                "name": "Qi-Li-Xiang",
                "artistName": "Jay Chou",
                "albumName": "Common Jasmine Orange",
                "durationInMillis": 269000
            }
        })];
        assert_eq!(pick_amp_en_candidate(&fake_items, &fake_track, "Jay Chou"), None);

        // Real album-title match (`Common Jasmine Orange` -> `Qi-Li-Xiang`) passes with ±3.5s duration.
        let real_cjo = Track {
            title: "Common Jasmine Orange".into(),
            artist: Some("Jay Chou".into()),
            duration_ms: Some(269_000.0),
            ..Default::default()
        };
        assert_eq!(
            pick_amp_en_candidate(&fake_items, &real_cjo, "Jay Chou"),
            Some(("12345".into(), String::new()))
        );

        // J-Pop track MUST be rejected.
        let lemon = Track {
            title: "Lemon".into(),
            artist: Some("Kenshi Yonezu".into()),
            duration_ms: Some(255_000.0),
            ..Default::default()
        };
        let jp_items = vec![json!({
            "id": "777",
            "attributes": {
                "name": "Lemon",
                "artistName": "Kenshi Yonezu",
                "genreNames": ["J-Pop"],
                "durationInMillis": 255000
            }
        })];
        assert_eq!(pick_amp_en_candidate(&jp_items, &lemon, "Kenshi Yonezu"), None);
    }

    #[test]
    fn public_amp_two_step_resolves_zh_hans_and_cools_down_on_network_error() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_public_cooldown();
        invalidate_developer_token();
        set_auth(None);

        let fake_jwt = format!(
            "eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiIsImtpZCI6IldlYlBsYXlLaWQifQ.{}.{}",
            "D".repeat(40),
            "E".repeat(40)
        );
        let jwt_clone = fake_jwt.clone();
        let transport = MockTransport {
            calls: AtomicUsize::new(0),
            handler: Box::new(move |req| {
                assert!(
                    !req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Media-User-Token")),
                    "public AMP bridge must not require Media-User-Token"
                );
                let body = if req.url.contains("/us/browse") {
                    r#"<html><script src="/assets/index~pub1.js"></script></html>"#.to_string()
                } else if req.url.contains("/assets/index~pub1.js") {
                    format!(r#"const t="{jwt_clone}";"#)
                } else if req.url.contains("/v1/catalog/us/search") {
                    json!({
                        "results": {
                            "songs": {
                                "data": [{
                                    "id": "1721456393",
                                    "attributes": {
                                        "name": "Love Confession",
                                        "artistName": "Jay Chou",
                                        "albumName": "Jay Chou's Bedtime Stories",
                                        "durationInMillis": 215000,
                                        "isrc": "TWK971601308"
                                    }
                                }]
                            }
                        }
                    })
                    .to_string()
                } else if req.url.contains("/v1/catalog/us/songs/1721456393?l=zh-Hans") {
                    json!({
                        "data": [{
                            "attributes": {
                                "name": "告白氣球",
                                "artistName": "周杰倫"
                            }
                        }]
                    })
                    .to_string()
                } else {
                    return Ok(HttpResponse {
                        status: 404,
                        content_type: String::new(),
                        body: Vec::new(),
                    });
                };
                Ok(HttpResponse {
                    status: 200,
                    content_type: String::new(),
                    body: body.into_bytes(),
                })
            }),
        };

        let track = Track {
            title: "Love Confession".into(),
            artist: Some("Jay Chou".into()),
            duration_ms: Some(215_500.0),
            ..Default::default()
        };
        let bridge = resolve_chinese_via_public_amp(&transport, &track, "Jay Chou").unwrap();
        assert_eq!(bridge.zh_title.as_deref(), Some("告白气球"));
        assert_eq!(bridge.zh_artist.as_deref(), Some("周杰伦"));
        assert_eq!(bridge.am_id, "1721456393");

        // Simulate unreachable network -> triggers 3-min cooldown; second call makes 0 HTTP calls.
        let failing = MockTransport {
            calls: AtomicUsize::new(0),
            handler: Box::new(|_| Err(HttpError::Transport("timeout".into()))),
        };
        assert!(resolve_chinese_via_public_amp(&failing, &track, "Jay Chou").is_none());
        let first_calls = failing.calls.load(Ordering::SeqCst);
        assert!(first_calls >= 1);
        assert!(resolve_chinese_via_public_amp(&failing, &track, "Jay Chou").is_none());
        assert_eq!(failing.calls.load(Ordering::SeqCst), first_calls);

        clear_public_cooldown();
    }
