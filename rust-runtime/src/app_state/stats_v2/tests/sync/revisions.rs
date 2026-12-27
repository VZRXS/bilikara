// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

fn tokens(s: &AppState) -> (String, String, u64) {
    let state = s.native_snapshot(true).unwrap();
    let c = &state["capabilities"]["stats_v2"];
    (
        c["session_revision"].as_str().unwrap().into(),
        c["account_revision"].as_str().unwrap().into(),
        state["state_revision"].as_u64().unwrap(),
    )
}

#[test]
fn scoped_tokens_follow_threshold_end_and_draft_but_not_progress_or_sealing() {
    let mut s = admitted(seed());
    s.stats_v2_change("42", 5, |a| {
        a.rev = Some("1".into());
        a.last_pull_ms = Some(1000);
        Ok(())
    })
    .unwrap();
    let before = tokens(&s);
    let g = s.data.as_ref().unwrap().playback_generation;
    let report = |s: &mut AppState, t: f64| {
        run(
            s,
            AppStateRequest::ApplyPlayerStatusObservation {
                schema_version: 1,
                expected_playback_generation: g,
                item_id: "song".into(),
                is_paused: false,
                current_time: t,
                duration: 120.,
                now: 10. + t,
            },
        )
    };
    for at in [1., 40., 59.] {
        report(&mut s, at);
        let next = tokens(&s);
        assert_eq!((&before.0, &before.1), (&next.0, &next.1));
    }
    report(&mut s, 60.);
    let half = tokens(&s);
    assert_ne!(before.0, half.0);
    assert_eq!(before.1, half.1);
    assert!(half.2 > before.2);
    report(&mut s, 61.);
    assert_eq!(half.0, tokens(&s).0);
    end(&mut s, 120.);
    let closed = tokens(&s);
    assert_ne!(closed.0, half.0);
    assert_ne!(closed.1, half.1);
    assert!(closed.2 > half.2);
    s.stats_v2_change("42", 5, |a| a.seal()).unwrap();
    let sealed = tokens(&s);
    assert_eq!((closed.0, closed.1), (sealed.0, sealed.1));
}

#[test]
fn scoped_tokens_track_cloud_images_including_rename_epoch_and_restart() {
    let mut s = admitted(seed());
    let pull = |s: &mut AppState, epoch: &str, name: &str, t| {
        let profiles = [(
            "10000000-0000-4000-8000-000000000001".into(),
            Profile {
                display_name: name.into(),
                profile_rev: "2".into(),
                last_used_ms: 1,
                ..Default::default()
            },
        )]
        .into();
        s.stats_v2_change("42", 5, |a| {
            cloud::Image::fixture(epoch, profiles).publish(a, t)
        })
        .unwrap();
        tokens(s)
    };
    let first = pull(&mut s, "1", "Alice", 2000);
    let same = pull(&mut s, "1", "Alice", 3000);
    assert_eq!((&first.0, &first.1), (&same.0, &same.1));
    let rename = pull(&mut s, "1", "Bob", 4000);
    s.stats_v2_change("42", 5, |a| {
        a.epoch_fence();
        Ok(())
    })
    .unwrap();
    let epoch = pull(&mut s, "2", "Bob", 5000);
    for (old, new) in [(&same, &rename), (&rename, &epoch)] {
        assert_eq!(old.0, new.0);
        assert_ne!(old.1, new.1);
        assert!(new.2 > old.2);
    }
    s.native().state_epoch = "new-host".into();
    let restarted = tokens(&s);
    assert_ne!(restarted.0, epoch.0);
    assert_ne!(restarted.1, epoch.1);
}
