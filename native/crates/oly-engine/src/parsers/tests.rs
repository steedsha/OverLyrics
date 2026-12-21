use super::*;

    #[test]
    fn parse_krc_preserves_word_duration_instead_of_stretching_to_next_line() {
        let raw = "[67649,17321]<0,191,0>Now <191,193,0>I'm <384,200,0>on <584,232,0>the <816,1618,0>outside\n\
                   [84970,3007]<0,182,0>Though <182,234,0>you <416,249,0>give <665,247,0>me <912,440,0>no <1352,1655,0>reason\n";
        let parsed = parse_krc(raw).expect("krc");
        assert_eq!(parsed.lines.len(), 2);
        let first = &parsed.lines[0];
        let last_word = first.words.last().expect("outside word");
        assert_eq!(last_word.text, "outside");
        assert_eq!(last_word.start, Some(68_465));
        assert_eq!(last_word.end, Some(70_083));
        assert_eq!(first.end, Some(70_083));
        let gap = parsed.lines[1].start.unwrap() - first.end.unwrap();
        assert_eq!(gap, 14_887);
    }

    #[test]
    fn parse_krc_falls_back_to_close_words_when_word_duration_is_zero() {
        let raw = "[1000,2000]<0,0,0>Hello <500,0,0>world\n[3000,1000]<0,500,0>Next\n";
        let parsed = parse_krc(raw).expect("krc");
        assert_eq!(parsed.lines[0].words[0].end, Some(1_500));
        assert_eq!(parsed.lines[0].words[1].end, Some(3_000));
    }

    #[test]
    fn parse_ttml_separates_x_roman_without_polluting_lyric_text() {
        let raw = r#"<tt><body><div><p begin="00:01.000" end="00:03.000"><span begin="00:01.000" end="00:02.000">夢</span><span begin="00:02.000" end="00:03.000">ならば</span><span ttm:role="x-roman">yu me na ra ba</span><span ttm:role="x-translation">如果是梦</span></p></div></body></tt>"#;
        let parsed = parse_ttml(raw).expect("ttml");
        assert_eq!(parsed.lines.len(), 1);
        assert_eq!(parsed.lines[0].text, "夢ならば");
        assert_eq!(parsed.lines[0].roma.as_deref(), Some("yu me na ra ba"));
        assert_eq!(parsed.lines[0].trans.as_deref(), Some("如果是梦"));
        assert_eq!(parsed.has_romanization, Some(true));
    }

    #[test]
    fn parse_lrc_merges_same_timestamp_bilingual_and_honors_blank_end_markers() {
        let raw = "\
[00:15.876] I feel so unsure
[00:15.876] 心是那么犹豫
[00:19.200] As I take your hand
[00:19.200] 当我牵起你的手
[00:24.500]
[00:40.000] Tonight the music seems so loud
[00:40.000] 今夜的音乐显得如此喧嚣
";
        let parsed = parse_lrc(raw).expect("bilingual lrc");
        assert!(parsed.has_translation);
        assert_eq!(parsed.lines.len(), 3);
        assert_eq!(parsed.lines[0].text, "I feel so unsure");
        assert_eq!(parsed.lines[0].trans.as_deref(), Some("心是那么犹豫"));
        assert_eq!(parsed.lines[0].end, Some(19_200));
        assert_eq!(parsed.lines[1].text, "As I take your hand");
        assert_eq!(parsed.lines[1].trans.as_deref(), Some("当我牵起你的手"));
        // Blank end-marker closes line 1 before the interlude.
        assert_eq!(parsed.lines[1].end, Some(24_500));
        assert_eq!(parsed.lines[2].start, Some(40_000));
    }

    #[test]
    fn parse_lrc_does_not_merge_zero_timestamp_credits_as_translation() {
        let raw = "\
[00:00.00] 作词 : 周杰伦
[00:00.00] 作曲 : 周杰伦
[00:05.00] 窗外的麻雀
[00:10.00] 在电线杆上多嘴
";
        let parsed = parse_lrc(raw).expect("lrc with credits");
        assert!(!parsed.has_translation);
        assert_eq!(parsed.lines.len(), 4);
        assert!(parsed.lines[0].trans.is_none());
        assert_eq!(parsed.lines[0].end, Some(5_000));
        assert_eq!(parsed.lines[1].end, Some(5_000));
    }

    #[test]
    fn parse_lrc_trilingual_separates_roma_and_trans() {
        let raw = "\
[00:01.00] 夢ならばどれほどよかったでしょう
[00:01.00] yume naraba dorehodo yokatta deshou
[00:01.00] 如果是梦的话该有多好
[00:06.00] 未だにあなたのことを夢にみる
[00:06.00] imada ni anata no koto o yume ni miru
[00:06.00] 至今仍会在梦中见到你
";
        let parsed = parse_lrc(raw).expect("trilingual lrc");
        assert!(parsed.has_translation);
        assert_eq!(parsed.has_romanization, Some(true));
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].roma.as_deref(), Some("yume naraba dorehodo yokatta deshou"));
        assert_eq!(parsed.lines[0].trans.as_deref(), Some("如果是梦的话该有多好"));
    }

    #[test]
    fn decode_lyric_bytes_handles_utf8_utf16_and_gbk() {
        let text = "[00:01.00]你好世界";
        // UTF-8 with BOM
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(text.as_bytes());
        assert_eq!(decode_lyric_bytes(&utf8_bom), text);

        // UTF-16 LE with BOM
        let mut utf16_le = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            utf16_le.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_lyric_bytes(&utf16_le), text);

        // GB18030 / GBK
        let (gbk, _, _) = encoding_rs::GB18030.encode(text);
        assert_eq!(decode_lyric_bytes(&gbk), text);
    }

    #[test]
    fn single_word_lines_preserve_word_timings_while_plain_lrc_stays_line_timed() {
        let ttml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body><div>
            <p begin="1.000s" end="3.500s"><span begin="1.200s" end="2.800s">Yeah</span><span ttm:role="x-bg"><span begin="2.900s" end="3.400s">Ooh</span></span></p>
        </div></body></tt>"#;
        let parsed = parse_ttml(ttml).expect("single-word ttml");
        assert!(parsed.has_word_level);
        assert_eq!(parsed.lines[0].words.len(), 1);
        assert_eq!(parsed.lines[0].words[0].start, Some(1200));
        assert_eq!(parsed.lines[0].words[0].end, Some(2800));
        assert_eq!(parsed.lines[0].bg_words.as_ref().map(Vec::len), Some(1));

        let qrc = "[1000,2000]Always(1100,1500)\n";
        let pq = parse_qrc(qrc).expect("single-word qrc");
        assert!(pq.has_word_level);
        assert_eq!(pq.lines[0].words.len(), 1);

        let krc = "[1000,2000]<100,1500,0>Always\n";
        let pk = parse_krc(krc).expect("single-word krc");
        assert!(pk.has_word_level);
        assert_eq!(pk.lines[0].words.len(), 1);

        let plain_lrc = "[00:01.00]Always\n[00:03.00]Here\n";
        let pl = parse_lrc(plain_lrc).expect("plain lrc");
        assert!(!pl.has_word_level);
        assert!(pl.lines[0].words.is_empty());
    }

    #[test]
    fn qrc_and_krc_merge_embedded_bilingual_lines() {
        let qrc = "[47000,3000]You(47000,500) say(47500,500) they(48000,500) love(48500,500) me,(49000,1000)\n\
                   [47000,3000]你说他们爱我，\n\
                   [50000,3000]But(50000,500) I'm(50500,500) not(51000,500) magic,(51500,1500)\n\
                   [50000,3000]可我并非魔力，\n";
        let pq = parse_qrc(qrc).expect("bilingual qrc");
        assert!(pq.has_translation);
        assert!(pq.has_word_level);
        assert_eq!(pq.lines.len(), 2);
        assert_eq!(pq.lines[0].text, "You say they love me,");
        assert_eq!(pq.lines[0].trans.as_deref(), Some("你说他们爱我，"));
        assert_eq!(pq.lines[0].words.len(), 5);
        assert_eq!(pq.lines[1].trans.as_deref(), Some("可我并非魔力，"));

        let krc = "[47000,3000]<0,500,0>You <500,500,0>say\n\
                   [47000,3000]你说\n";
        let pk = parse_krc(krc).expect("bilingual krc");
        assert!(pk.has_translation);
        assert!(pk.has_word_level);
        assert_eq!(pk.lines.len(), 1);
        assert_eq!(pk.lines[0].trans.as_deref(), Some("你说"));
    }

    #[test]
    fn qrc_and_krc_merge_gap_stuffed_interleaved_bilingual_lines() {
        // Real QQ/Kugou gap-stuffed format (including a 20ms translation gap right before next English line).
        let qrc = "\
[1584,3950]Let(1584,1490) (3074,30)me(3104,290) (3394,0)down(3394,2140)，(5534,0)\n\
[5534,780]让(5534,156)我(5690,156)失(5846,156)望(6002,156)，(6158,156)\n\
[21144,4780]And(21144,310) (21454,0)gone(25464,460)，(25924,0)\n\
[25924,20]而(25924,5)如(25929,5)果(25934,5)你(25939,5)\n\
[25944,2000]I(25944,500) (26444,0)see(26444,1500)\n\
[27944,400]我(27944,100)看(28044,100)清(28144,100)了(28244,100)\n";
        let pq = parse_qrc(qrc).expect("gap-stuffed qrc");
        assert!(pq.has_translation);
        assert!(pq.has_word_level);
        assert_eq!(pq.lines.len(), 3);
        assert_eq!(pq.lines[0].text, "Let me down，");
        assert_eq!(pq.lines[0].trans.as_deref(), Some("让我失望，"));
        assert_eq!(pq.lines[1].text, "And gone，");
        assert_eq!(pq.lines[1].trans.as_deref(), Some("而如果你"));
        assert_eq!(pq.lines[2].text, "I see");
        assert_eq!(pq.lines[2].trans.as_deref(), Some("我看清了"));
    }
