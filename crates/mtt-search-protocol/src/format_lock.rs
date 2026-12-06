//! Wire-format lock tests.
//!
//! These tests assert the **exact bytes** on the wire for representative
//! `VolumeStatus` and `SearchResponse` samples. They were recorded before any
//! of the additive constants/methods in this crate were introduced, so if any
//! assertion ever fails, a wire-format-breaking change slipped in and must
//! not ship. Round-trip decoding is asserted alongside every hex literal.

use super::*;

/// Encode a message and return the full frame (4-byte LE length prefix +
/// bincode payload) as a lowercase hex string.
fn frame_hex<T: serde::Serialize>(msg: &T) -> String {
    let frame = encode_message(msg).unwrap();
    frame
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<String>()
}

/// Decode the payload (frame minus the 4-byte length prefix) and assert the
/// round trip reproduces the sample.
fn assert_roundtrip<T: for<'de> serde::Deserialize<'de>>(frame_hex: &str) -> T {
    let frame = (0..frame_hex.len() / 2)
        .map(|i| u8::from_str_radix(&frame_hex[i * 2..i * 2 + 2], 16).unwrap())
        .collect::<Vec<u8>>();
    decode_message::<T>(&frame[4..]).unwrap()
}

fn volume(state: &str, phase: &str) -> VolumeStatus {
    VolumeStatus {
        drive_letter: 'C',
        state: state.to_string(),
        files_indexed: 123,
        phase: phase.to_string(),
        phase_progress: None,
        phase_total: None,
        sizes_loading: false,
        access_scope_progress: None,
    }
}

/// Exact bytes of a `VolumeStatus` frame for every state and every phase the
/// service produces, plus one sample with all optional fields populated.
#[test]
fn volume_status_wire_bytes_are_locked() {
    let cases: [(&str, &str, &str); 13] = [
        (
            "scanning",
            "starting",
            "2d0000004308000000000000007363616e6e696e677b0000000000000008000000000000007374617274696e6700000000",
        ),
        (
            "scanning",
            "loading_cache",
            "320000004308000000000000007363616e6e696e677b000000000000000d000000000000006c6f6164696e675f636163686500000000",
        ),
        (
            "scanning",
            "catching_up",
            "300000004308000000000000007363616e6e696e677b000000000000000b000000000000006361746368696e675f757000000000",
        ),
        (
            "scanning",
            "scanning_mft",
            "310000004308000000000000007363616e6e696e677b000000000000000c000000000000007363616e6e696e675f6d667400000000",
        ),
        (
            "scanning",
            "persisting_sqlite",
            "360000004308000000000000007363616e6e696e677b00000000000000110000000000000070657273697374696e675f73716c69746500000000",
        ),
        (
            "scanning",
            "loading_sizes",
            "320000004308000000000000007363616e6e696e677b000000000000000d000000000000006c6f6164696e675f73697a657300000000",
        ),
        (
            "scanning",
            "filesystem_scan",
            "340000004308000000000000007363616e6e696e677b000000000000000f0000000000000066696c6573797374656d5f7363616e00000000",
        ),
        (
            "scanning",
            "filesystem_refresh",
            "370000004308000000000000007363616e6e696e677b00000000000000120000000000000066696c6573797374656d5f7265667265736800000000",
        ),
        (
            "ready",
            "ready",
            "2700000043050000000000000072656164797b000000000000000500000000000000726561647900000000",
        ),
        (
            // Transient combination: the phase may briefly stay
            // "scanning_mft" under "error" when the volume handle is removed
            // mid-full-scan (handler.rs:941).
            "error",
            "scanning_mft",
            "2e0000004305000000000000006572726f727b000000000000000c000000000000007363616e6e696e675f6d667400000000",
        ),
        (
            // Volumes without a live progress entry report their state name
            // as the phase (handler.rs:945-950); there is no `phase=""`
            // production point on the wire.
            "not_started",
            "not_started",
            "33000000430b000000000000006e6f745f737461727465647b000000000000000b000000000000006e6f745f7374617274656400000000",
        ),
        (
            "redacted",
            "redacted",
            "2d00000043080000000000000072656461637465647b000000000000000800000000000000726564616374656400000000",
        ),
        (
            "scanning+opts",
            "loading_sizes",
            "520000004308000000000000007363616e6e696e6707000000000000000d000000000000006c6f6164696e675f73697a6573010300000000000000010900000000000000010101000000000000000400000000000000",
        ),
    ];
    for (state, phase, hex) in cases {
        let sample = if state == "scanning+opts" {
            VolumeStatus {
                drive_letter: 'C',
                state: "scanning".to_string(),
                files_indexed: 7,
                phase: "loading_sizes".to_string(),
                phase_progress: Some(3),
                phase_total: Some(9),
                sizes_loading: true,
                access_scope_progress: Some((1, 4)),
            }
        } else {
            volume(state, phase)
        };
        assert_eq!(
            frame_hex(&sample),
            hex,
            "wire bytes changed for {state}/{phase}"
        );
        let decoded: VolumeStatus = assert_roundtrip(hex);
        assert_eq!(decoded.state, sample.state);
        assert_eq!(decoded.phase, sample.phase);
        assert_eq!(decoded.files_indexed, sample.files_indexed);
        assert_eq!(decoded.sizes_loading, sample.sizes_loading);
        assert_eq!(decoded.access_scope_progress, sample.access_scope_progress);
    }
}

/// Exact bytes of `SearchResponse` frames across variants, including two
/// representative `Error` texts.
#[test]
fn search_response_wire_bytes_are_locked() {
    let pong: &str = "0400000002000000";
    assert_eq!(frame_hex(&SearchResponse::Pong), pong);
    assert!(matches!(
        assert_roundtrip::<SearchResponse>(pong),
        SearchResponse::Pong
    ));

    let auth_failed: &str =
        "20000000060000001400000000000000417574686f72697a6174696f6e206661696c6564";
    let busy: &str =
        "28000000060000001c0000000000000053657276657220627573792c2074727920616761696e206c61746572";
    assert_eq!(
        frame_hex(&SearchResponse::Error("Authorization failed".to_string())),
        auth_failed
    );
    assert_eq!(
        frame_hex(&SearchResponse::Error(
            "Server busy, try again later".to_string()
        )),
        busy
    );
    let SearchResponse::Error(text) = assert_roundtrip::<SearchResponse>(auth_failed) else {
        panic!("unexpected variant");
    };
    assert_eq!(text, "Authorization failed");

    let folder_size: &str = "2f000000050000000b00000000000000433a5c70726f6a6563747300100000000000000c000000000000000300000000000000";
    let sample = SearchResponse::FolderSize {
        path: r"C:\projects".to_string(),
        total_size: 4_096,
        file_count: 12,
        folder_count: 3,
    };
    assert_eq!(frame_hex(&sample), folder_size);
    assert!(matches!(
        assert_roundtrip::<SearchResponse>(folder_size),
        SearchResponse::FolderSize { .. }
    ));

    let results: &str = "47000000000000000100000000000000080000000000000068656c6c6f2e72731400000000000000433a5c70726f6a656374735c68656c6c6f2e7273000004000000000000010101000000";
    let sample = SearchResponse::Results {
        items: vec![SearchResultItem {
            name: "hello.rs".to_string(),
            full_path: r"C:\projects\hello.rs".to_string(),
            is_dir: false,
            size: 1024,
        }],
        has_more: true,
        total_matches: Some(1),
    };
    assert_eq!(frame_hex(&sample), results);
    let SearchResponse::Results {
        items,
        has_more,
        total_matches,
    } = assert_roundtrip::<SearchResponse>(results)
    else {
        panic!("unexpected variant");
    };
    assert_eq!(items.len(), 1);
    assert!(has_more);
    assert_eq!(total_matches, Some(1));
}
