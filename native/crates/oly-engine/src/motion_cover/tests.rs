use super::*;
use super::resolver::{collect_amp_album_candidates, collect_amp_song_candidates};

    use crate::net::{HttpError, HttpRequest, HttpResponse};
    use std::cell::RefCell;

    struct FakeTransport {
        responses: HashMap<String, String>,
        calls: std::sync::Mutex<Vec<String>>,
    }

    impl Transport for FakeTransport {
        fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(req.url.clone());
            match self.responses.get(&req.url) {
                Some(body) => Ok(HttpResponse {
                    status: 200,
                    content_type: "text/plain".into(),
                    body: body.as_bytes().to_vec(),
                }),
                None => Err(HttpError::Status(404)),
            }
        }
    }

    struct MemStore {
        files: RefCell<HashMap<PathBuf, (Vec<u8>, u128)>>,
        next_tick: RefCell<u128>,
    }

    impl MemStore {
        fn new() -> Self {
            Self {
                files: RefCell::new(HashMap::new()),
                next_tick: RefCell::new(100),
            }
        }
    }

    impl MotionStore for MemStore {
        fn ensure_dir(&self, _dir: &Path) -> Result<(), String> {
            Ok(())
        }
        fn size(&self, file: &Path) -> Option<u64> {
            self.files.borrow().get(file).map(|(b, _)| b.len() as u64)
        }
        fn touch(&self, file: &Path) {
            let mut t = self.next_tick.borrow_mut();
            *t += 1;
            if let Some(entry) = self.files.borrow_mut().get_mut(file) {
                entry.1 = *t;
            }
        }
        fn list_mp4(&self, dir: &Path) -> Vec<MotionCacheFile> {
            self.files
                .borrow()
                .iter()
                .filter(|(p, _)| p.parent() == Some(dir))
                .map(|(p, (b, t))| MotionCacheFile {
                    name: p.file_name().unwrap().to_string_lossy().into_owned(),
                    path: p.clone(),
                    size: b.len() as u64,
                    modified_ms: *t,
                })
                .collect()
        }
        fn remove(&self, file: &Path) -> Result<(), String> {
            self.files.borrow_mut().remove(file);
            Ok(())
        }
        fn clear_dir(&self, dir: &Path) -> CacheStats {
            let list = self.list_mp4(dir);
            let bytes: u64 = list.iter().map(|f| f.size).sum();
            for item in &list {
                self.files.borrow_mut().remove(&item.path);
            }
            CacheStats {
                count: list.len(),
                bytes,
            }
        }
        fn download(&self, _url: &str, dest: &Path, _timeout_ms: u64) -> Result<u64, String> {
            let len = (MIN_ASSET_BYTES + 4096) as usize;
            let mut t = self.next_tick.borrow_mut();
            *t += 1;
            self.files
                .borrow_mut()
                .insert(dest.to_path_buf(), (vec![b'x'; len], *t));
            Ok(len as u64)
        }
    }

    #[test]
    fn picks_highest_h264_variant_up_to_1080p_and_extracts_mp4() {
        let master = "\
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=9000000,RESOLUTION=2160x2160,CODECS=\"hvc1.1.6.L150\"
2160.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=540x540,CODECS=\"avc1.64001f\"
540.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4500000,RESOLUTION=1080x1080,CODECS=\"avc1.640028\"
1080.m3u8
";
        let picked = pick_variant_from_playlist(
            master,
            "https://mvod.itunes.apple.com/assets/master.m3u8",
        )
        .unwrap();
        assert_eq!(picked, "https://mvod.itunes.apple.com/assets/1080.m3u8");

        let variant = "#EXTM3U\n#EXT-X-MAP:URI=\"video_1080.mp4\"\n#EXTINF:5.0,\n";
        let mp4 = variant_mp4_from_playlist(variant, &picked).unwrap();
        assert_eq!(
            mp4,
            "https://mvod.itunes.apple.com/assets/video_1080.mp4"
        );
    }

    #[test]
    fn resolves_downloads_short_circuits_same_album_and_invalidates_on_clear() {
        let mut responses = HashMap::new();
        let search_json = serde_json::json!({
            "results": [{
                "collectionId": 1440857781,
                "trackName": "Style",
                "artistName": "Taylor Swift",
                "collectionName": "1989 (Deluxe)"
            }]
        })
        .to_string();
        responses.insert(
            format!(
                "https://itunes.apple.com/search?term={}&entity=song&limit=10&country=us",
                net::encode_component("Style Taylor Swift")
            ),
            search_json,
        );
        responses.insert(
            "https://itunes.apple.com/search?term=Style%20Taylor%20Swift&entity=song&limit=10&country=jp"
                .into(),
            r#"{"results":[]}"#.into(),
        );
        responses.insert(
            "https://music.apple.com/cn/album/x/1440857781".into(),
            r#"{"motionDetailSquare":{"previewFrame":{},"video":"https:\/\/example.com\/assets\/master.m3u8"}}"#.into(),
        );
        responses.insert(
            "https://example.com/assets/master.m3u8".into(),
            "#EXT-X-STREAM-INF:BANDWIDTH=3000000,RESOLUTION=1080x1080,CODECS=\"avc1.640028\"\n1080.m3u8\n"
                .into(),
        );
        responses.insert(
            "https://example.com/assets/1080.m3u8".into(),
            "#EXT-X-MAP:URI=\"loop.mp4\"\n".into(),
        );

        let transport = FakeTransport {
            responses,
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let mut resolver = MotionCoverResolver::new(PathBuf::from("/cache"), MemStore::new());
        let first = resolver.resolve(
            &MotionTrackInput {
                title: "Style".into(),
                artist: "Taylor Swift — 1989 (Deluxe)".into(),
                album: String::new(),
            },
            true,
            500,
            &transport,
        );
        assert!(first.ok);
        assert_eq!(first.collection_id.as_deref(), Some("1440857781"));
        assert!(!first.cached);

        let calls_after_first = transport
            .calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        let second = resolver.resolve(
            &MotionTrackInput {
                title: "Blank Space".into(),
                artist: "Taylor Swift".into(),
                album: "1989 (Deluxe)".into(),
            },
            true,
            500,
            &transport,
        );
        assert!(second.ok);
        assert!(second.album_hit);
        assert_eq!(
            transport
                .calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .len(),
            calls_after_first
        );

        let cleared = resolver.clear_cache();
        assert_eq!(cleared.count, 1);
        assert_eq!(resolver.stats().count, 0);
    }

    #[test]
    fn albumless_track_falls_back_to_studio_album_but_named_single_does_not() {
        let mut responses = HashMap::new();
        let search_json = serde_json::json!({
            "results": [
                {
                    "collectionId": 1542842760,
                    "trackName": "Blinding Lights (Remix)",
                    "artistName": "The Weeknd & ROSALÍA",
                    "collectionName": "Blinding Lights (Remix) - Single"
                },
                {
                    "collectionId": 1499378108,
                    "trackName": "Blinding Lights",
                    "artistName": "The Weeknd",
                    "collectionName": "After Hours"
                }
            ]
        })
        .to_string();
        responses.insert(
            format!(
                "https://itunes.apple.com/search?term={}&entity=song&limit=10&country=us",
                net::encode_component("Blinding Lights The Weeknd")
            ),
            search_json,
        );
        responses.insert(
            format!(
                "https://itunes.apple.com/search?term={}&entity=song&limit=10&country=jp",
                net::encode_component("Blinding Lights The Weeknd")
            ),
            r#"{"results":[]}"#.into(),
        );
        responses.insert(
            "https://music.apple.com/cn/album/x/1499378108".into(),
            r#"{"motionDetailSquare":{"previewFrame":{},"video":"https:\/\/example.com\/ah\/master.m3u8"}}"#.into(),
        );
        responses.insert(
            "https://example.com/ah/master.m3u8".into(),
            "#EXT-X-STREAM-INF:BANDWIDTH=3000000,RESOLUTION=1080x1080,CODECS=\"avc1.640028\"\n1080.m3u8\n"
                .into(),
        );
        responses.insert(
            "https://example.com/ah/1080.m3u8".into(),
            "#EXT-X-MAP:URI=\"loop.mp4\"\n".into(),
        );

        let transport = FakeTransport {
            responses,
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let mut resolver = MotionCoverResolver::new(PathBuf::from("/cache"), MemStore::new());

        // Named `- Single` without its own motion cover must keep its static cover
        // instead of falling back to the studio LP (`After Hours`).
        let single = resolver.resolve(
            &MotionTrackInput {
                title: "Blinding Lights".into(),
                artist: "The Weeknd — Blinding Lights - Single".into(),
                album: String::new(),
            },
            true,
            500,
            &transport,
        );
        assert!(!single.ok);

        // When album metadata is absent, falling back to the studio album still works
        // and short-circuits the second storefront.
        transport.calls.lock().unwrap().clear();
        let albumless = resolver.resolve(
            &MotionTrackInput {
                title: "Blinding Lights".into(),
                artist: "The Weeknd".into(),
                album: String::new(),
            },
            true,
            500,
            &transport,
        );
        assert!(albumless.ok);
        assert_eq!(albumless.collection_id.as_deref(), Some("1499378108"));
        let calls = transport.calls.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!calls.iter().any(|u| u.contains("country=jp")));
    }

    #[test]
    fn static_single_never_hijacks_animated_studio_album_in_amp_candidates() {
        let amp_json = serde_json::json!({
            "results": {
                "albums": {
                    "data": [
                        {
                            "id": "1640000001",
                            "attributes": {
                                "name": "FIND YOU - Single",
                                "artistName": "G.E.M."
                            }
                        },
                        {
                            "id": "1640000002",
                            "attributes": {
                                "name": "FIND YOU",
                                "artistName": "G.E.M.",
                                "editorialVideo": {
                                    "motionDetailSquare": {
                                        "video": "https://example.com/same-name-lp/master.m3u8"
                                    }
                                }
                            }
                        }
                    ]
                },
                "songs": {
                    "data": [
                        {
                            "id": "s1",
                            "attributes": {
                                "name": "FIND YOU",
                                "artistName": "G.E.M.",
                                "albumName": "FIND YOU - Single",
                                "url": "https://music.apple.com/us/album/find-you-single/1640000001?i=1"
                            }
                        },
                        {
                            "id": "s2",
                            "attributes": {
                                "name": "FIND YOU",
                                "artistName": "G.E.M.",
                                "albumName": "REVELATION",
                                "url": "https://music.apple.com/us/album/revelation/1649999999?i=2"
                            }
                        }
                    ]
                }
            }
        });

        let album_cands = collect_amp_album_candidates(
            &amp_json,
            "us",
            "FIND YOU",
            "G.E.M.",
            "FIND YOU - Single",
            false,
        );
        assert_eq!(album_cands.len(), 1);
        assert_eq!(album_cands[0].4, "1640000001");
        assert!(album_cands[0].6, "static single must be marked known_no_motion");

        let song_cands = collect_amp_song_candidates(
            &amp_json,
            "us",
            "FIND YOU",
            "G.E.M.",
            "FIND YOU - Single",
            false,
        );
        assert_eq!(song_cands.len(), 1);
        assert_eq!(song_cands[0].4, "1640000001");

        // Bare self-titled single from QQ/NetEase (`album == title`, no `- Single`)
        // can still match Apple Music's `- Single` release.
        let bare_single_json = serde_json::json!({
            "results": {
                "albums": {
                    "data": [{
                        "id": "1640000010",
                        "attributes": {
                            "name": "GLORIA - Single",
                            "artistName": "G.E.M.",
                            "editorialVideo": {
                                "motionDetailSquare": {
                                    "video": "https://example.com/gloria/master.m3u8"
                                }
                            }
                        }
                    }]
                }
            }
        });
        let bare_cands = collect_amp_album_candidates(
            &bare_single_json,
            "us",
            "GLORIA",
            "G.E.M.",
            "GLORIA",
            false,
        );
        assert_eq!(bare_cands.len(), 1);
        assert_eq!(bare_cands[0].4, "1640000010");
        assert!(bare_cands[0].1);
    }

    #[test]
    fn live_album_never_falls_back_to_studio_album() {
        let mut responses = HashMap::new();
        let search_json = serde_json::json!({
            "results": [{
                "collectionId": 635770200,
                "trackName": "Hotel California",
                "artistName": "Eagles",
                "collectionName": "Hotel California"
            }]
        })
        .to_string();
        responses.insert(
            format!(
                "https://itunes.apple.com/search?term={}&entity=song&limit=10&country=us",
                net::encode_component("Hotel California Eagles")
            ),
            search_json,
        );
        responses.insert(
            format!(
                "https://itunes.apple.com/search?term={}&entity=song&limit=10&country=jp",
                net::encode_component("Hotel California Eagles")
            ),
            r#"{"results":[]}"#.into(),
        );
        let transport = FakeTransport {
            responses,
            calls: std::sync::Mutex::new(Vec::new()),
        };
        let mut resolver = MotionCoverResolver::new(PathBuf::from("/cache"), MemStore::new());
        let res = resolver.resolve(
            &MotionTrackInput {
                title: "Hotel California".into(),
                artist: "Eagles".into(),
                album: "Hell Freezes Over (Remaster 2018)".into(),
            },
            true,
            500,
            &transport,
        );
        assert!(!res.ok);
        assert_eq!(res.reason, Some("no-match"));
    }

    #[test]
    fn high_h264_lifts_1080p_cap_and_ultra_hevc_prefers_sdr_over_hdr() {
        let master = "\
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=18000000,RESOLUTION=2160x2160,CODECS=\"hvc1.2.4.L150\",VIDEO-RANGE=PQ
2160_hdr.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=12000000,RESOLUTION=2160x2160,CODECS=\"hvc1.1.6.L150\",VIDEO-RANGE=SDR
2160_sdr_hevc.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=10000000,RESOLUTION=2160x2160,CODECS=\"avc1.640033\"
2160_h264.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4500000,RESOLUTION=1080x1080,CODECS=\"avc1.640028\"
1080_h264.m3u8
";
        let h264 = pick_variant_from_playlist_with_quality(
            master,
            "https://mvod.itunes.apple.com/assets/master.m3u8",
            MotionQuality::HighH264,
        )
        .unwrap();
        assert_eq!(h264, "https://mvod.itunes.apple.com/assets/2160_h264.m3u8");

        let hevc = pick_variant_from_playlist_with_quality(
            master,
            "https://mvod.itunes.apple.com/assets/master.m3u8",
            MotionQuality::UltraHevc,
        )
        .unwrap();
        assert_eq!(
            hevc,
            "https://mvod.itunes.apple.com/assets/2160_sdr_hevc.m3u8"
        );
    }

    #[test]
    fn normalizes_curly_apostrophes_and_picks_amp_edition_with_motion() {
        assert!(title_matches(
            "I can\u{2019}t be high around you anymore",
            "I can't be high around you anymore"
        ));
        assert!(same_artist_album(
            "Anne-Marie",
            "UNHEALTHY [Deluxe]",
            "Anne-Marie",
            "UNHEALTHY"
        ));

        let amp_json = serde_json::json!({
            "results": {
                "albums": {
                    "data": [
                        {
                            "id": "6790801559",
                            "attributes": {
                                "name": "THERAPY AT THE CLUB",
                                "artistName": "FLO"
                            }
                        },
                        {
                            "id": "1895613904",
                            "attributes": {
                                "name": "THERAPY AT THE CLUB",
                                "artistName": "FLO",
                                "editorialVideo": {
                                    "motionDetailSquare": {
                                        "video": "https://example.com/flo/master.m3u8"
                                    }
                                }
                            }
                        }
                    ]
                }
            }
        });
        let mut cands = collect_amp_album_candidates(
            &amp_json,
            "us",
            "I can't be high around you anymore",
            "FLO",
            "THERAPY AT THE CLUB",
            false,
        );
        cands.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.2.cmp(&a.2))
        });
        assert_eq!(cands.len(), 2);
        assert!(cands[0].1);
        assert_eq!(cands[0].4, "1895613904");
        assert_eq!(
            cands[0].5.as_deref(),
            Some("https://example.com/flo/master.m3u8")
        );
        assert!(!cands[0].6);
        assert!(cands[1].6);

        // Live album must never match studio album via amp-api album candidates.
        let live_json = serde_json::json!({
            "results": {
                "albums": {
                    "data": [{
                        "id": "635770200",
                        "attributes": {
                            "name": "Hotel California",
                            "artistName": "Eagles",
                            "editorialVideo": {
                                "motionDetailSquare": {
                                    "video": "https://example.com/hc/master.m3u8"
                                }
                            }
                        }
                    }]
                }
            }
        });
        let live_cands = collect_amp_album_candidates(
            &live_json,
            "us",
            "Hotel California",
            "Eagles",
            "Hell Freezes Over (Remaster 2018)",
            false,
        );
        assert!(live_cands.is_empty());
    }

    #[test]
    fn score_of_prefers_exact_album_edition_symmetrically() {
        let deluxe_for_deluxe = score_of(
            "Options (feat. JID)",
            "Doja Cat",
            "Planet Her (Deluxe)",
            "Options (feat. JID)",
            "Doja Cat",
            "Planet Her (Deluxe)",
        );
        let std_for_deluxe = score_of(
            "Options (feat. JID)",
            "Doja Cat",
            "Planet Her",
            "Options (feat. JID)",
            "Doja Cat",
            "Planet Her (Deluxe)",
        );
        assert!(
            deluxe_for_deluxe > std_for_deluxe,
            "expected deluxe ({deluxe_for_deluxe}) > standard ({std_for_deluxe}) for Deluxe track"
        );

        let std_for_std = score_of(
            "Options (feat. JID)",
            "Doja Cat",
            "Planet Her",
            "Options (feat. JID)",
            "Doja Cat",
            "Planet Her",
        );
        let deluxe_for_std = score_of(
            "Options (feat. JID)",
            "Doja Cat",
            "Planet Her (Deluxe)",
            "Options (feat. JID)",
            "Doja Cat",
            "Planet Her",
        );
        assert!(
            std_for_std > deluxe_for_std,
            "expected standard ({std_for_std}) > deluxe ({deluxe_for_std}) for standard track"
        );
    }
