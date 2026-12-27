// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;
use crate::dlna::test_support::run;

/// Never assigned to a machine (TEST-NET-1).
const FOREIGN: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

async fn local_socket() -> UdpSocket {
    UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap()
}

/// UDA 1.1 1.3.2.
#[test]
fn a_question_has_the_form_of_the_standard() {
    for target in targets() {
        let message = question(&target);
        let head = message
            .strip_suffix("\r\n\r\n")
            .expect("a blank line ends it");
        let mut lines = head.split("\r\n");
        assert_eq!(lines.next(), Some("M-SEARCH * HTTP/1.1"));
        let fields: HashMap<_, _> = lines.map(|line| line.split_once(": ").unwrap()).collect();
        assert_eq!(fields.len(), 5);
        assert_eq!(fields["HOST"], "239.255.255.250:1900");
        assert_eq!(fields["MAN"], "\"ssdp:discover\"");
        assert_eq!(fields["ST"], target);
        assert!((1..=5).contains(&fields["MX"].parse::<u64>().unwrap()));
        let agent = fields["USER-AGENT"];
        assert!(agent.contains(" UPnP/1.1 "), "{agent}");
        assert!(agent.ends_with(concat!(" bilikara/", env!("CARGO_PKG_VERSION"))));
        // UDA 1.1 1.2.2: some devices take no longer packet.
        assert!(message.len() <= 512);
    }
}

#[test]
fn a_search_asks_for_the_four_targets_again_and_again() {
    assert_eq!(
        targets(),
        [
            "urn:schemas-upnp-org:device:MediaRenderer:1",
            "urn:schemas-upnp-org:service:AVTransport:1",
            "upnp:rootdevice",
            "ssdp:all",
        ]
    );
    assert!((30..=60).contains(&SEARCH_WINDOW.as_secs()));
    // A test, a search after a change of the network, a reconnection, a person.
    for (window, rounds) in [
        (0, 1),
        (2, 1),
        (10, 3),
        (15, 3),
        (SEARCH_WINDOW.as_secs(), 6),
    ] {
        let window = Duration::from_secs(window);
        let questions = questions(window);
        assert_eq!(questions.len(), rounds * 4, "{window:?}");
        for round in questions.chunks(4) {
            let asked: Vec<_> = round.iter().map(|(_, message)| message.clone()).collect();
            assert_eq!(asked, targets().map(|target| question(&target)));
        }
        assert_eq!(questions[0].0, Duration::ZERO);
        for pair in questions.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= QUESTION_GAP);
        }
        let (last, _) = questions[(rounds - 1) * 4];
        assert!(rounds == 1 || last + Duration::from_secs(MX) < window);
    }
}

#[test]
fn delayed_questions_do_not_come_in_a_burst() {
    let start = Instant::now();
    assert_eq!(question_time(start, None), start);
    assert_eq!(
        question_time(start + QUESTION_GAP * 2, Some(start)),
        start + QUESTION_GAP * 2
    );
    // The computer slept, and three of them are overdue.
    let woken = start + Duration::from_secs(20);
    assert_eq!(question_time(start, Some(woken)), woken + QUESTION_GAP);
}

#[test]
fn a_question_leaves_on_the_interface_it_is_for() {
    run(async {
        let socket = asking_socket(Ipv4Addr::LOCALHOST).unwrap();
        let socket = SockRef::from(&socket);
        let local = socket.local_addr().unwrap().as_socket_ipv4().unwrap();
        assert_eq!(*local.ip(), Ipv4Addr::LOCALHOST);
        assert_eq!(socket.multicast_if_v4().unwrap(), Ipv4Addr::LOCALHOST);
        assert_eq!(socket.multicast_ttl_v4().unwrap(), 2);
        assert!(socket.multicast_loop_v4().unwrap(), "for a receiver here");
    });
}

fn stages_of(stages: &[StageResult], stage: Stage) -> Vec<(bool, Disposition)> {
    stages
        .iter()
        .filter(|s| s.stage == stage)
        .map(|s| (s.result.is_ok(), s.disposition))
        .collect()
}

#[test]
fn an_interface_that_fails_does_not_stop_the_others() {
    run(async {
        let mut stages = Vec::new();
        let ears = Ears::open(&[FOREIGN, Ipv4Addr::LOCALHOST], 0, &mut |stage| {
            stages.push(stage)
        });
        assert_eq!(
            stages_of(&stages, Stage::SearchBind),
            [(false, Disposition::Applied), (true, Disposition::Applied)]
        );
        assert_eq!(
            stages_of(&stages, Stage::NotifyListen),
            [(true, Disposition::Applied)]
        );
        assert_eq!(
            stages_of(&stages, Stage::MulticastJoin)[0],
            (false, Disposition::Ignored)
        );
        let asking: Vec<_> = ears.list.iter().filter_map(|ear| ear.interface).collect();
        assert_eq!(asking, [Ipv4Addr::LOCALHOST]);

        // Without any group nobody would ever hear the announcements.
        let mut stages = Vec::new();
        let ears = Ears::open(&[FOREIGN], 0, &mut |stage| stages.push(stage));
        assert!(ears.list.is_empty());
        let join = stages.last().unwrap();
        assert_eq!(join.stage, Stage::MulticastJoin);
        assert_eq!(
            join.result.as_ref().unwrap_err().code,
            ErrorCode::MulticastJoin
        );
    });
}

/// Loopback carries a real multicast on Linux.
#[cfg(target_os = "linux")]
#[test]
fn a_multicast_goes_both_ways_beside_other_programs_on_the_port() {
    run(async {
        let other = listening_socket(0).unwrap();
        other
            .join_multicast_v4(*GROUP.ip(), Ipv4Addr::LOCALHOST)
            .unwrap();
        let port = other.local_addr().unwrap().port();
        let mut ears = Ears::open(&[Ipv4Addr::LOCALHOST], port, &mut |stage| {
            assert!(stage.result.is_ok(), "{stage:?}")
        });
        // Sent by a socket of its own, as a receiver on this machine does.
        let device = asking_socket(Ipv4Addr::LOCALHOST).unwrap();
        device
            .send_to(b"announcement", (*GROUP.ip(), port))
            .await
            .unwrap();
        let mut buffer = [0; 64];
        let datagram = tokio::time::timeout(Duration::from_secs(2), ears.receive(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&buffer[..datagram.length], b"announcement");
        assert_eq!(datagram.sender, device.local_addr().unwrap());
        assert_eq!(datagram.reply_on, None);
        let group = SocketAddr::from((*GROUP.ip(), port));
        ears.ask("question", group, &mut |stage| {
            assert!(stage.result.is_ok(), "{stage:?}")
        });
        for expected in [&b"announcement"[..], b"question"] {
            let mut copy = [0; 64];
            let received = other.recv_from(&mut copy);
            let (length, sender) = tokio::time::timeout(Duration::from_secs(2), received)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&copy[..length], expected);
            assert_eq!(sender.ip(), Ipv4Addr::LOCALHOST);
        }
    });
}

#[test]
fn a_failed_question_is_reported_each_time_and_a_sent_one_once() {
    run(async {
        let device = local_socket().await;
        let there = device.local_addr().unwrap();
        // Longer than any datagram of IPv4, which every system refuses.
        let too_long = "?".repeat(70_000);
        let mut ears = Ears::open(&[Ipv4Addr::LOCALHOST], 0, &mut |_| {});
        let mut stages = Vec::new();
        let fits = "question";
        for message in [&too_long, fits, fits, &too_long, &too_long, fits] {
            ears.ask(message, there, &mut |stage| stages.push(stage));
        }
        assert!(stages.iter().all(|s| s.stage == Stage::SearchSend));
        let results: Vec<_> = stages
            .iter()
            .map(|s| s.result.as_ref().map_err(|error| error.code).copied())
            .collect();
        let failed = Err(ErrorCode::SearchSend);
        assert_eq!(results, [failed, Ok(()), failed, failed]);
        let mut buffer = [0; 64];
        for _ in 0..3 {
            let (length, _) = device.recv_from(&mut buffer).await.unwrap();
            assert_eq!(&buffer[..length], b"question");
        }
    });
}

#[test]
fn a_flood_on_one_socket_does_not_hide_the_other() {
    run(async {
        let flooded = local_socket().await;
        let quiet = local_socket().await;
        let to = [&flooded, &quiet].map(|socket| socket.local_addr().unwrap());
        let sender = local_socket().await;
        for _ in 0..50 {
            sender.send_to(b"flood", to[0]).await.unwrap();
        }
        sender.send_to(b"receiver", to[1]).await.unwrap();
        // The turn of a socket is judged, not the way of a datagram to it.
        flooded.readable().await.unwrap();
        quiet.readable().await.unwrap();
        let mut ears = Ears::new(vec![
            Ear::new(flooded, None),
            Ear::new(quiet, Some(Ipv4Addr::LOCALHOST)),
        ]);
        let mut buffer = [0; 64];
        let mut heard = Vec::new();
        for _ in 0..4 {
            let datagram = ears.receive(&mut buffer).await.unwrap();
            heard.push(datagram.reply_on);
        }
        assert!(heard.contains(&Some(Ipv4Addr::LOCALHOST)), "{heard:?}");
    });
}

/// Only a connected socket learns that nobody listens, and only on Unix does
/// this error come at once.
#[cfg(unix)]
#[test]
fn a_socket_that_fails_rests_and_then_goes_on() {
    run(async {
        let device = local_socket().await;
        let there = device.local_addr().unwrap();
        let socket = local_socket().await;
        let here = socket.local_addr().unwrap();
        device.send_to(b"here", here).await.unwrap();
        let mut ears = Ears::new(vec![Ear::new(socket, None)]);
        let mut buffer = [0; 64];
        assert!(ears.receive(&mut buffer).await.is_some());
        // Port 9: a free one of the system could go to another test meanwhile.
        let socket = &ears.list[0].socket;
        socket.connect((Ipv4Addr::LOCALHOST, 9)).await.unwrap();
        socket.send(b"anybody?").await.unwrap();
        let failed_at = Instant::now();
        assert!(ears.receive(&mut buffer).await.is_none());
        let wake = ears.wake_at().expect("it rests");
        assert!(wake >= failed_at + REST);
        ears.list[0].socket.connect(there).await.unwrap();
        device.send_to(b"back", here).await.unwrap();
        let early = tokio::time::timeout(REST / 5, ears.receive(&mut buffer)).await;
        assert!(early.is_err(), "it still rests");
        tokio::time::sleep_until(wake.into()).await;
        ears.end_rests(Instant::now());
        assert_eq!(ears.wake_at(), None);
        let datagram = ears.receive(&mut buffer).await.unwrap();
        assert_eq!(&buffer[..datagram.length], b"back");
    });
}
