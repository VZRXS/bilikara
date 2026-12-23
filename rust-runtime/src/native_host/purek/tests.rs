//! Retained next QR contracts. Network coverage lives in T2/T4/T5/T9 and the
//! Node receiver scripts (`node_receiver_tests`).
use super::*;

fn qr(base: &str, token: &str) -> String {
    let mut inner = Url::parse("https://conn.dolphinstar.cn/Remote").unwrap();
    inner
        .query_pairs_mut()
        .append_pair("url", base)
        .append_pair("token", token)
        .append_pair("name", "Fixture room");
    let mut outer = Url::parse("https://wx.chunk.cn/projection/login").unwrap();
    outer
        .query_pairs_mut()
        .append_pair(
            "projection_url",
            &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(inner.as_str()),
        )
        .append_pair("place_code", "fixture");
    outer.into()
}

#[test]
fn third_party_cast_codes_return_the_same_actionable_error_for_prepare_and_assistance() {
    for (url, code) in [
        ("https://tv.hpplay.cn/cast?token=synthetic", "purek_qr_lebo"),
        ("youzicast://pair?token=synthetic", "purek_qr_youzi"),
        (
            "https://qr.dangbei.com/cast?token=synthetic",
            "purek_qr_dangbei",
        ),
    ] {
        let error = Room::from_input(url).err().unwrap();
        assert_eq!(error.code, code);
        assert!(!error.message.contains("synthetic"));
    }
}

#[test]
fn home_code_uses_the_authorized_prepare_adapter_and_sanitized_projection() {
    let raw = "http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678&name=%B2%E2%CA%D4";
    let room = Room::from_input(raw).unwrap();
    assert_eq!(room.connection_type(), "purek");
    assert_eq!(room.room_kind(), Some("home"));
    assert_eq!(room.name, "测试");
    let private_link = room.authorization_url().unwrap().to_owned();
    assert_eq!(
        Room::from_input(&private_link).unwrap().room_kind(),
        Some("home")
    );
    let state = RoomState {
        room: Some(room),
        ..Default::default()
    };
    let snapshot = state.room_snapshot();
    assert_eq!(snapshot["room_kind"], "home");
    for secret in ["1234abcd", "192.168", "conn.dolphinstar"] {
        assert!(!snapshot.to_string().contains(secret));
    }
}
#[test]
fn qr_uses_t9_bounds_and_keeps_private_authorization_out_of_snapshots() {
    let raw = qr("http://192.168.1.8:1234/render", "a+b/c=&<");
    let room = Room::parse(&raw).unwrap();
    assert_eq!(room.authorization_url(), Some(raw.as_str()));
    assert_eq!(
        room.description.as_str(),
        "http://192.168.1.8:1234/render/description.xml"
    );
    for raw in [
        raw.replace("wx.chunk.cn", "evil.example"),
        format!("{raw}&place_code=duplicate"),
        qr("http://8.8.8.8", "x"),
        qr("http://user:pass@192.168.1.8", "x"),
    ] {
        assert!(Room::parse(&raw).is_err());
    }
    let state = RoomState {
        room: Some(room),
        ..Default::default()
    };
    let snapshot = state.room_snapshot().to_string();
    assert!(!snapshot.contains("a+b"));
    assert!(!snapshot.contains("projection_url"));
    assert!(!snapshot.contains("192.168"));
}

#[test]
fn ordinary_dlna_input_is_local_explicit_and_has_no_vendor_authorization() {
    let room = Room::from_input("http://192.168.1.8:8200/renderer/device.xml").unwrap();
    assert_eq!(room.connection_type(), "dlna");
    assert!(room.authorization.is_none());
    assert_eq!(room.description.path(), "/renderer/device.xml");
    for input in [
        "https://example.com/device.xml",
        "http://8.8.8.8/device.xml",
        "file:///tmp/device.xml",
        "http://user:pass@192.168.1.8/device.xml",
        "http://192.168.1.8/device.xml?token=secret",
        "http://192.168.1.8/device.xml#fragment",
        "http://[::1]/device.xml",
        "http://169.254.1.8/device.xml",
        "http://192.168.1.8/\ndevice.xml",
    ] {
        assert!(
            Room::from_input(input).is_err(),
            "invalid description input accepted"
        );
    }
    assert_eq!(
        Room::from_input(&qr("http://192.168.1.8", "opaque"))
            .unwrap()
            .connection_type(),
        "purek"
    );
    let state = RoomState {
        room: Some(room),
        ..Default::default()
    }
    .room_snapshot()
    .to_string();
    assert!(!state.contains("192.168") && !state.contains("device.xml"));
}

#[test]
fn qr_image_decode_works_without_browser_barcode_detector() {
    let raw = qr("http://192.168.1.8", "fixture");
    let code = crate::qr_image::encode_qr(&raw).unwrap();
    let width = (code.width() + 8) * 3;
    let mut pixels = vec![255; width * width];
    for y in 0..code.width() {
        for x in 0..code.width() {
            if code[(x, y)] == qrcode::Color::Dark {
                for yy in (y + 4) * 3..(y + 5) * 3 {
                    for xx in (x + 4) * 3..(x + 5) * 3 {
                        pixels[yy * width + xx] = 0;
                    }
                }
            }
        }
    }
    assert_eq!(
        decode(
            None,
            &json!({"width":width,"height":width,"pixels":STANDARD.encode(&pixels)})
        )
        .unwrap(),
        raw
    );
    assert!(decode(None, &json!({"width":577,"height":576,"pixels":""})).is_err());
    assert!(
        decode(
            None,
            &json!({"width":width,"height":width,"pixels":STANDARD.encode(vec![255;width*width])})
        )
        .is_err()
    );
}

#[test]
fn dense_room_qr_survives_a_photographed_screen() {
    // Synthetic camera frame: dense modules, skewed screen, antialiasing and
    // uneven screen brightness. No venue credentials or user photo is stored.
    let raw = format!(
        "{}&bill_id={}",
        qr("http://192.168.1.8", "fixture"),
        "7".repeat(90)
    );
    let code = crate::qr_image::encode_qr(&raw).unwrap();
    let width = 324;
    let height = 576;
    let mut pixels = vec![35; width * height];
    for y in 200..385 {
        for x in 45..225 {
            let mut level = 0.0;
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (px, py) = (x as f64 + dx, y as f64 + dy);
                let mut v = (py - 210.0) / 156.0;
                let mut u = 0.0;
                for _ in 0..4 {
                    let left = 62.0 - 10.0 * v;
                    u = (px - left) / (152.0 + 2.0 * v);
                    v = (py - 210.0 - 3.0 * u) / (150.0 + 9.0 * u);
                }
                let inside = (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v);
                let sx = (u * (code.width() + 8) as f64).floor() as isize - 4;
                let sy = (v * (code.width() + 8) as f64).floor() as isize - 4;
                let dark = inside
                    && sx >= 0
                    && sy >= 0
                    && sx < code.width() as isize
                    && sy < code.width() as isize
                    && code[(sx as usize, sy as usize)] == qrcode::Color::Dark;
                level += if !inside {
                    35.0
                } else if dark {
                    35.0 + 15.0 * u
                } else {
                    245.0 - 20.0 * v
                };
            }
            pixels[y * width + x] = (level / 4.0).round() as u8;
        }
    }
    assert_eq!(
        decode(
            None,
            &json!({"width":width,"height":height,"pixels":STANDARD.encode(pixels)})
        )
        .unwrap(),
        raw
    );
}

#[test]
fn photo_with_multiple_valid_rooms_is_ambiguous() {
    let width = 576;
    let height = 288;
    let mut pixels = vec![255; width * height];
    for (left, raw) in [
        (20, qr("http://192.168.1.8", "one")),
        (310, qr("http://192.168.1.9", "two")),
    ] {
        let code = crate::qr_image::encode_qr(&raw).unwrap();
        assert!((code.width() + 8) * 3 < height);
        for y in 0..code.width() {
            for x in 0..code.width() {
                if code[(x, y)] == qrcode::Color::Dark {
                    for yy in (y + 4) * 3..(y + 5) * 3 {
                        for xx in left + (x + 4) * 3..left + (x + 5) * 3 {
                            pixels[yy * width + xx] = 0;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        decode(
            None,
            &json!({"width":width,"height":height,"pixels":STANDARD.encode(pixels)})
        )
        .unwrap_err()
        .code,
        "purek_qr_image"
    );
}
