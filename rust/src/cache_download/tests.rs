// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

#[test]
fn samples_exclude_peers_and_preserve_ties() {
    for host in ["a.akamaized.net", "upos-abc.bilivideo.com", MIRROR] {
        let url = Url::parse(&format!("https://{host}:443/test")).unwrap();
        assert_eq!(class(&url), if host == MIRROR { "mirror" } else { "given" });
    }
    for host in [
        "mcdn.akamaized.net",
        "upos-szbdyd.bilivideo.com",
        "a.akamaized.net:8443",
        "upos-a.bilivideo.com.example.org",
        "a.bilivideo.com",
        "127.0.0.1",
    ] {
        assert_eq!(
            class(&Url::parse(&format!("http://{host}")).unwrap()),
            "other"
        );
    }
    assert_eq!(preferred(&[]), None);
    assert_eq!(preferred(&[0, 0, 0]), None);
    assert_eq!(preferred(&[100, 149, 99]), None);
    assert_eq!(preferred(&[100, 150, 150]), Some(1));
    assert_eq!(preferred(&[0, 2, 3]), Some(2));
}

#[test]
fn exact_first_range_and_all_refusals() {
    assert_eq!(first_total("bytes 0-9/10", None, 10), Some(10));
    assert_eq!(first_total("BYTES 0-4/5", Some(5), 10), Some(5));
    assert_eq!(first_total("bytes 0-9/12", Some(10), 10), Some(12));
    for range in [
        "bytes 0-9/0",
        "bytes 0-9/8",
        "bytes 1-9/10",
        "bytes 0-8/11",
        "bytes 0-9/*",
    ] {
        assert_eq!(first_total(range, None, 10), None);
    }
    assert_eq!(first_total("bytes 0-9/10", Some(9), 10), None);
    assert_eq!(
        (100..600).filter(|&n| refused(n)).collect::<Vec<_>>(),
        [401, 402, 403, 412, 429, 567]
    );
}

const M: u64 = 1024 * 1024;

#[test]
fn a_claim_outlives_the_cut_and_the_last_read_is_clipped() {
    let mut p = [Box::new(Piece::new(0, 5 * M, 0))];
    let mut a = Adapt::default();
    a.cut(&mut p, 0, 0, true);
    // Leave this claim unwritten during the cut.
    assert_eq!(p[0].claim(200_000, 1900), (200_000, false));
    assert_eq!(a.cut(&mut p, 1999, 0, true), None);
    assert_eq!(a.cut(&mut p, 2000, 0, false), None);
    assert_eq!(a.cut(&mut p, 2000, 0, true), Some((0, 300_000, 5 * M)));
    assert_eq!(p[0].claim(2_000_000, 2001), (100_000, true));
    assert_eq!(p[0].claim(1, 2002), (0, true));
    assert_eq!(p[0].next, 300_000);
}

#[test]
fn silent_tails_have_no_size_floor_but_a_slow_live_tail_does() {
    for bytes in [1, 165 * 1024, M / 2 - 1] {
        let mut p = [Box::new(Piece::new(0, bytes + 2, 0))];
        let mut a = Adapt::default();
        a.cut(&mut p, 0, 0, true);
        p[0].claim(2, 2000);
        assert_eq!(a.cut(&mut p, 2000, 2, true), None);
        assert_eq!(a.cut(&mut p, 4499, 2, true), None);
        assert_eq!(a.cut(&mut p, 4500, 2, true), Some((0, 2, bytes + 2)));
        assert_eq!(a.cut(&mut p, 5500, 2, true), None);
    }
}

#[test]
fn first_byte_wait_and_three_handoffs_are_per_original_piece() {
    let mut p = [
        Box::new(Piece::new(0, M, 0)),
        Box::new(Piece::new(PIECE, PIECE + M, 0)),
    ];
    let mut a = Adapt::default();
    assert_eq!(a.cut(&mut p, 3400, 0, true), None);
    assert_eq!(a.cut(&mut p, 4999, 0, true), None);
    assert_eq!(a.cut(&mut p, 5000, 0, true), Some((0, 0, M)));
    assert_eq!(a.cut(&mut p, 5999, 0, true), None);
    assert_eq!(a.cut(&mut p, 6000, 0, true), Some((1, PIECE, PIECE + M)));
    for i in 1..=3 {
        let at = 6000 + i * 6000;
        *p[0] = Piece::new(i, M, at);
        p[0].claim(1, at);
        let result = a.cut(&mut p, at + 2500, i, true);
        assert_eq!(result, (i < 3).then_some((0, i + 1, M)));
    }
    assert_eq!(a.cut(&mut p, 80_000, 4, true), None);
}

#[test]
fn a_new_request_waits_for_its_own_first_byte() {
    let mut p = [Box::new(Piece::new(0, M, 0))];
    let mut a = Adapt::default();
    p[0].claim(10, 1);
    p[0].sent(u64::MAX);
    assert_eq!(a.cut(&mut p, 20_000, 10, true), None);
    p[0].sent(20_001);
    assert_eq!(a.cut(&mut p, 25_000, 10, true), None);
    assert_eq!(a.cut(&mut p, 25_001, 10, true), Some((0, 10, M)));
}

#[test]
fn a_failed_trial_allows_another_when_only_two_slow_connections_remain() {
    let mut a = Adapt::default();
    let mut p = [0, 1, 2, 3].map(|i| Box::new(Piece::new(i * PIECE, (i + 1) * PIECE, 0)));
    a.cut(&mut p, 0, 0, true);
    for piece in &mut p {
        piece.claim(400_000, 2000);
    }
    assert_eq!(a.cut(&mut p, 2000, 1_600_000, true).unwrap().0, 0);
    for piece in &mut p {
        piece.claim(200_000, 3000);
    }
    a.cut(&mut p, 3000, 2_400_000, false);
    assert!(a.limited.is_some());
    p[1].claim(PIECE as usize, 3200);
    let written = 2_400_000 + PIECE - 600_000;
    a.cut(&mut p, 3200, written, false);
    p[2].claim(120_000, 5200);
    p[3].claim(120_000, 5200);
    assert_eq!(a.cut(&mut p, 5200, written + 240_000, false), None);
    p[2].claim(120_000, 7200);
    p[3].claim(120_000, 7200);
    assert_eq!(a.cut(&mut p, 7200, written + 480_000, true).unwrap().0, 2);
}

#[test]
fn longest_eta_first_and_exactly_three_seconds_is_left_alone() {
    let mut p = [5 * M, 3 * M, 5 * M].map(|n| Box::new(Piece::new(0, n, 0)));
    let mut a = Adapt::default();
    a.cut(&mut p, 0, 0, true);
    for (piece, bytes) in p.iter_mut().zip([2 * M, M / 2, M]) {
        piece.claim(bytes as usize, 2000);
    }
    assert_eq!(a.cut(&mut p[..1], 2000, 0, true), None);
    assert_eq!(a.cut(&mut p, 2000, 0, true), Some((1, 3 * M / 4, 3 * M)));
}

#[test]
fn a_tenth_more_keeps_splitting_otherwise_only_stragglers() {
    for (gain, limited) in [(99_999, true), (100_000, false)] {
        let mut a = Adapt::default();
        let mut p = [
            Box::new(Piece::new(0, 5 * M, 0)),
            Box::new(Piece::new(0, 5 * M, 0)),
        ];
        a.cut(&mut p, 0, 0, true);
        p[0].claim(500_000, 2000);
        p[1].claim(900_000, 2000);
        assert_eq!(a.cut(&mut p, 2000, 2_000_000, true).unwrap().0, 0);
        p[1].claim(450_000, 3000);
        let result = a.cut(&mut p, 3000, 3_000_000 + gain, true);
        assert_eq!(result.is_none(), limited);
        if limited {
            let mut slow = [Box::new(Piece::new(0, M, 3000))];
            a.cut(&mut slow, 3000, 3_000_000 + gain, true);
            slow[0].claim(100_000, 5000);
            assert!(a.cut(&mut slow, 5000, 6_000_000, true).is_some());
        }
    }
}

#[test]
fn random_claims_and_cuts_cover_each_byte_once() {
    let mut seed = 6789_u64;
    let mut rand = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize
    };
    let mut bytes = vec![0u8; 5 * M as usize];
    let mut pieces = vec![Box::new(Piece::new(0, bytes.len() as u64, 0))];
    let mut a = Adapt::default();
    let mut written = 0;
    let mut cuts = 0;
    let mut now = 0;
    for _ in 0..2000 {
        now += 100;
        if pieces.is_empty() {
            break;
        }
        let index = rand() % pieces.len();
        let start = pieces[index].next as usize;
        let (take, _) = pieces[index].claim(1 + rand() % 65_536, now);
        if rand() % 23 == 0 {
            now += 2600;
        }
        if let Some((_, begin, end)) = a.cut(&mut pieces, now, written, true) {
            pieces.push(Box::new(Piece::new(begin, end, now)));
            cuts += 1;
        }
        for byte in &mut bytes[start..start + take] {
            *byte += 1;
        }
        written += take as u64;
        pieces.retain(|p| p.next != p.end);
    }
    assert!(cuts > 1);
    assert_eq!(written, bytes.len() as u64);
    assert!(bytes.iter().all(|&n| n == 1));
}

#[test]
fn an_exact_quarter_is_not_slow_on_a_limited_line() {
    for (bytes, cut) in [(249_999, true), (250_000, false)] {
        let mut a = Adapt {
            limited: Some((2, 1_000_000.0)),
            ..Default::default()
        };
        let mut p = [
            Box::new(Piece::new(0, 5 * M, 0)),
            Box::new(Piece::new(0, 5 * M, 0)),
        ];
        a.cut(&mut p, 0, 0, true);
        p[0].claim(bytes, 2000);
        p[1].claim(2_000_000 - bytes, 2000);
        assert_eq!(a.cut(&mut p, 2000, 2_000_000, true).is_some(), cut);
    }
}

#[test]
fn only_the_last_two_seconds_count_and_a_busy_pool_still_checks_the_gain() {
    let mut a = Adapt::default();
    let mut p = [Box::new(Piece::new(0, 5 * M, 0))];
    a.cut(&mut p, 0, 0, true);
    p[0].claim(3_000_000, 1000);
    assert_eq!(a.cut(&mut p, 1000, 3_000_000, true), None);
    p[0].claim(50_000, 2000);
    assert_eq!(a.cut(&mut p, 2000, 3_050_000, true), None);
    p[0].claim(50_000, 3000);
    assert_eq!(
        a.cut(&mut p, 3000, 3_100_000, true),
        Some((0, 3_150_000, 5 * M))
    );
    assert_eq!(a.cut(&mut p, 4000, 3_154_999, false), None);
    assert!(a.limited.is_some());
}

#[test]
fn a_silent_last_half_mebibyte_is_returned_even_with_a_pending_final_write() {
    let mut a = Adapt::default();
    let mut p = [Box::new(Piece::new(0, M, 0))];
    assert_eq!(p[0].claim(M as usize / 2, 1), (M as usize / 2, false));
    assert_eq!(a.cut(&mut p, 2501, 0, false), None);
    assert_eq!(a.cut(&mut p, 2501, 0, true), Some((0, M / 2, M)));
    assert_eq!(p[0].claim(8192, 2502), (0, true));
    assert_eq!(p[0].end, p[0].next);
}

#[test]
fn one_worker_already_saturating_the_shared_line_needs_no_trial() {
    for (per_second, cut) in [
        (200_000, false),
        (160_000, false),
        (100_000, false),
        (95_000, false),
        (60_000, true),
    ] {
        let mut a = Adapt::default();
        let mut p = [
            Box::new(Piece::new(0, 5 * M, 0)),
            Box::new(Piece::new(0, 2_000_000, 0)),
        ];
        a.cut(&mut p, 0, 0, false);
        p[0].claim(2_000_000, 20_000);
        a.cut(&mut p, 20_000, 4_000_000, false);
        p[1].claim(2_000_000, 20_000);
        a.cut(&mut p, 20_000, 4_000_000, true);
        p[0].claim(per_second * 2, 22_000);
        let result = a.cut(&mut p, 22_000, 4_000_000 + per_second as u64 * 2, true);
        assert_eq!(result.is_some(), cut);
    }
}

#[test]
fn a_full_line_can_starve_one_connection_until_the_other_finishes() {
    for resumes in [false, true] {
        let mut a = Adapt::default();
        let mut p = [
            Box::new(Piece::new(0, 5 * M, 0)),
            Box::new(Piece::new(5 * M, 9 * M, 0)),
        ];
        let start = 3_898_279;
        p[0].claim(start, 38_000);
        p[1].claim(4 * M as usize - 100_000, 41_000);
        let written = start as u64 + 4 * M;
        assert_eq!(a.cut(&mut p, 41_000, written - 100_000, false), None);
        p[1].claim(100_000, 41_500);
        assert_eq!(a.cut(&mut p, 41_500, written, true), None);
        if resumes {
            p[0].claim(400_000, 43_500);
            assert_eq!(a.cut(&mut p, 43_500, written + 400_000, true), None);
        } else {
            assert_eq!(a.cut(&mut p, 43_999, written, true), None);
            assert_eq!(
                a.cut(&mut p, 44_000, written, true),
                Some((0, start as u64, 5 * M))
            );
        }
    }
}
