// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Whole searches against receivers on this machine.
use super::super::search::Ear;
#[cfg(target_os = "linux")]
use super::super::search::listening_socket;
use super::super::tests::{listen, options, reserved_notify};
use super::*;
use crate::dlna::test_support::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::net::UdpSocket;

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const SECOND: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);
/// In another /24, so that nothing but a reply shows the way to it.
const REMOTE: Ipv4Addr = Ipv4Addr::new(127, 1, 0, 1);
/// More than any test needs. Those that find something end earlier.
const LONG: Duration = Duration::from_secs(20);

async fn socket(address: Ipv4Addr) -> UdpSocket {
    UdpSocket::bind((address, 0)).await.unwrap()
}

fn alive(location: &str, usn: &str, server: &str) -> String {
    format!(
        "NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nNTS: ssdp:alive\r\nLOCATION: {location}\r\nUSN: {usn}\r\n{server}\r\n"
    )
}

fn byebye(usn: &str) -> String {
    format!(
        "NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nNTS: ssdp:byebye\r\nUSN: {usn}\r\n\r\n"
    )
}

fn reply(location: &str, target: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nEXT:\r\nLOCATION: {location}\r\nST: {target}\r\nUSN: uuid:fixture::{target}\r\n\r\n"
    )
}

fn field<'a>(message: &'a str, name: &str) -> &'a str {
    message
        .lines()
        .filter_map(|line| line.split_once(": "))
        .find(|(field, _)| *field == name)
        .map(|(_, value)| value)
        .unwrap()
}

async fn receive(socket: &UdpSocket) -> (String, SocketAddr) {
    let mut buffer = [0; 2048];
    let (length, sender) = socket.recv_from(&mut buffer).await.unwrap();
    (
        String::from_utf8(buffer[..length].to_vec()).unwrap(),
        sender,
    )
}

fn stages_of(stages: &[StageResult], stage: Stage) -> Vec<Result<(), ErrorCode>> {
    stages
        .iter()
        .filter(|s| s.stage == stage)
        .map(|s| s.result.clone().map_err(|error| error.code))
        .collect()
}

/// A device that accepts connections and never answers.
struct Stalled(std::net::TcpListener);

impl Stalled {
    fn at(address: Ipv4Addr) -> Self {
        Self(std::net::TcpListener::bind((address, 0)).unwrap())
    }

    fn location(&self, path: &str) -> String {
        format!("http://{}/{path}", self.0.local_addr().unwrap())
    }
}

#[test]
fn every_interface_asks_for_every_target() {
    if !loopback_aliases("every_interface_asks_for_every_target", &[SECOND]) {
        return;
    }
    run(async {
        let device = socket(LOCAL).await;
        let cancel = CancellationToken::new();
        let search = discover_on(
            vec![LOCAL, SECOND],
            AddressScope::LoopbackOnly,
            options(device.local_addr().unwrap(), Duration::from_millis(1500)),
            &cancel,
            |_| {},
        );
        let heard = async {
            let mut heard = Vec::new();
            while heard.len() < 8 {
                let (message, sender) = receive(&device).await;
                assert!(message.starts_with("M-SEARCH * HTTP/1.1\r\n"));
                heard.push((sender.ip(), field(&message, "ST").to_owned()));
            }
            heard
        };
        let (operation, mut heard) = tokio::join!(search, heard);
        assert!(operation.result.unwrap().is_empty());
        heard.sort();
        let mut expected = Vec::new();
        for interface in [LOCAL, SECOND] {
            for target in [
                "ssdp:all",
                "upnp:rootdevice",
                "urn:schemas-upnp-org:device:MediaRenderer:1",
                "urn:schemas-upnp-org:service:AVTransport:1",
            ] {
                expected.push((IpAddr::V4(interface), target.to_owned()));
            }
        }
        assert_eq!(heard, expected);
        assert_eq!(
            stages_of(&operation.stages, Stage::SearchBind),
            [Ok(()), Ok(())]
        );
    });
}

#[test]
fn a_receiver_that_knows_only_one_target_is_found_at_once() {
    run(async {
        for target in [
            "urn:schemas-upnp-org:device:MediaRenderer:1",
            "urn:schemas-upnp-org:service:AVTransport:1",
            "upnp:rootdevice",
            "ssdp:all",
        ] {
            let fixture = Fixture::start(vec![Reply::raw(None, 200, description("TV", ""))]);
            let location = format!("http://{}/device.xml", fixture.address);
            let device = socket(LOCAL).await;
            let destination = device.local_addr().unwrap();
            let answering = async {
                loop {
                    let (message, sender) = receive(&device).await;
                    if field(&message, "ST") == target {
                        let reply = reply(&location, target);
                        device.send_to(reply.as_bytes(), sender).await.unwrap();
                    }
                }
            };
            let cancel = CancellationToken::new();
            let mut found = None;
            let since = Instant::now();
            let search = discover_on(
                vec![LOCAL],
                AddressScope::LoopbackOnly,
                options(destination, LONG),
                &cancel,
                |update| {
                    if let DiscoveryUpdate::Renderers(renderers) = update {
                        found = Some(renderers);
                        cancel.cancel();
                    }
                },
            );
            tokio::select! {
                _ = search => {}
                () = answering => {}
            }
            assert_eq!(found.expect(target)[0].description.name, "TV");
            assert!(
                since.elapsed() < LONG / 4,
                "{target}: {:?}",
                since.elapsed()
            );
            assert_eq!(fixture.join().len(), 1);
        }
    });
}

#[test]
fn an_announcement_alone_finds_a_receiver_and_its_byebye_removes_it() {
    let fixture = Fixture::start(vec![Reply::raw(None, 200, description("TV", ""))]);
    let location = format!("http://{}/device.xml", fixture.address);
    run(async {
        let (notify, _guard) = reserved_notify();
        let to = notify.local_addr().unwrap();
        let device = socket(LOCAL).await;
        let message = alive(&location, "uuid:other::upnp:rootdevice", "");
        device.send_to(message.as_bytes(), to).await.unwrap();
        let device = device.into_std().unwrap();
        let cancel = CancellationToken::new();
        let mut names = Vec::new();
        let result = listen(
            notify,
            LONG,
            &cancel,
            &mut |update| {
                let DiscoveryUpdate::Renderers(renderers) = update else {
                    return;
                };
                if renderers.is_empty() {
                    cancel.cancel();
                } else {
                    // By the UDN of the description, which only that one named.
                    let gone = byebye("uuid:fixture::upnp:rootdevice");
                    device.send_to(gone.as_bytes(), to).unwrap();
                }
                names.push(renderers.len());
            },
            &mut StageLog::default(),
        )
        .await;
        assert!(result.unwrap_err().is_cancelled());
        assert_eq!(names, [1, 0]);
    });
    fixture.join();
}

/// The same through a real multicast, which loopback carries on Linux.
#[cfg(target_os = "linux")]
#[test]
fn an_announcement_reaches_the_search_through_its_group() {
    let fixture = Fixture::start(vec![Reply::raw(None, 200, description("TV", ""))]);
    let location = format!("http://{}/device.xml", fixture.address);
    run(async {
        // Another program that listens too. Its port is ours for the test.
        let other = listening_socket(0).unwrap();
        let port = other.local_addr().unwrap().port();
        let device = socket(LOCAL).await;
        socket2::SockRef::from(&device)
            .set_multicast_if_v4(&LOCAL)
            .unwrap();
        let announcing = async {
            loop {
                let message = alive(&location, "uuid:fixture::upnp:rootdevice", "");
                let group = (*GROUP.ip(), port);
                device.send_to(message.as_bytes(), group).await.unwrap();
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let silent = socket(LOCAL).await;
        let cancel = CancellationToken::new();
        let mut found = Vec::new();
        let search = discover_on(
            vec![LOCAL],
            AddressScope::LoopbackOnly,
            Options {
                notify_port: port,
                ..options(silent.local_addr().unwrap(), LONG)
            },
            &cancel,
            |update| {
                if let DiscoveryUpdate::Renderers(renderers) = update {
                    found = renderers;
                    cancel.cancel();
                }
            },
        );
        tokio::select! {
            _ = search => {}
            () = announcing => {}
        }
        assert_eq!(found[0].context.source, DiscoverySource::Notify);
    });
    fixture.join();
}

#[test]
fn a_location_at_another_address_is_refused_and_logged_once() {
    if !loopback_aliases("a_location_at_another_address_is_refused", &[SECOND]) {
        return;
    }
    let fixture = CountingFixture::start(Reply::raw(None, 200, description("TV", "")));
    let location = format!("http://{}/device.xml", fixture.address);
    run(async {
        // Both addresses are our own, which makes no difference.
        let liar = socket(SECOND).await;
        let (notify, _guard) = reserved_notify();
        let to = notify.local_addr().unwrap();
        let mut stages = StageLog::default();
        for _ in 0..5 {
            let message = alive(&location, "uuid:fixture", "");
            liar.send_to(message.as_bytes(), to).await.unwrap();
        }
        let heard = listen(
            notify,
            Duration::from_millis(300),
            &CancellationToken::new(),
            &mut |_| {},
            &mut stages,
        )
        .await;
        assert!(heard.unwrap().is_empty());
        let mismatch = Err(ErrorCode::Policy(PolicyError::AdvertisementSourceMismatch));
        assert_eq!(stages_of(&stages, Stage::Advertisement), [mismatch]);
        assert!(stages[0].context.is_some());

        let destination = liar.local_addr().unwrap();
        let answering = async {
            let (_, sender) = receive(&liar).await;
            let message = reply(&location, "upnp:rootdevice");
            liar.send_to(message.as_bytes(), sender).await.unwrap();
        };
        let cancel = CancellationToken::new();
        let search = discover_on(
            vec![LOCAL],
            AddressScope::LoopbackOnly,
            options(destination, Duration::from_millis(300)),
            &cancel,
            |_| {},
        );
        let (operation, ()) = tokio::join!(search, answering);
        assert!(operation.result.unwrap().is_empty());
        let refused = stages_of(&operation.stages, Stage::Advertisement);
        assert_eq!(refused, [mismatch]);
    });
    assert_eq!(fixture.count(), 0, "nobody was asked");
}

#[test]
fn a_location_that_is_too_long_is_refused() {
    run(async {
        let (notify, _guard) = reserved_notify();
        let to = notify.local_addr().unwrap();
        let device = socket(LOCAL).await;
        let location = format!("http://127.0.0.1:9/{}", "x".repeat(MAX_LOCATION_BYTES));
        let message = alive(&location, "uuid:fixture", "");
        device.send_to(message.as_bytes(), to).await.unwrap();
        let mut stages = StageLog::default();
        listen(
            notify,
            Duration::from_millis(100),
            &CancellationToken::new(),
            &mut |_| {},
            &mut stages,
        )
        .await
        .unwrap();
        let refused = Err(ErrorCode::Policy(PolicyError::InvalidUrl));
        assert_eq!(stages_of(&stages, Stage::Advertisement), [refused]);
        assert!(stages_of(&stages, Stage::Route).is_empty());
    });
}

/// A VPN claims the route, and the announcement does not show another way.
#[test]
fn a_device_without_a_way_is_found_when_its_reply_shows_one() {
    if !loopback_aliases("a_device_without_a_way", &[REMOTE]) {
        return;
    }
    run(async {
        let stalled = Stalled::at(REMOTE);
        let location = stalled.location("device.xml");
        let device = socket(REMOTE).await;
        let to_device = device.local_addr().unwrap();
        let (notify, _guard) = reserved_notify();
        let to_search = notify.local_addr().unwrap();
        for _ in 0..3 {
            let message = alive(&location, "uuid:fixture", "");
            device.send_to(message.as_bytes(), to_search).await.unwrap();
        }
        let answering = async {
            let (_, sender) = receive(&device).await;
            let message = reply(&location, "upnp:rootdevice");
            device.send_to(message.as_bytes(), sender).await.unwrap();
        };
        let mut stages = StageLog::default();
        let options = Options {
            route_lookup: |_| Ok(Ipv4Addr::new(10, 8, 0, 2)),
            ..options(to_device, Duration::from_millis(500))
        };
        let mut publish = |_| {};
        let ears = Ears::new(vec![
            Ear::new(notify, None),
            Ear::new(socket(LOCAL).await, Some(LOCAL)),
        ]);
        let cancel = CancellationToken::new();
        let search = Scan::new(
            &[LOCAL],
            AddressScope::LoopbackOnly,
            options,
            &mut publish,
            &mut stages,
        )
        .run(ears, Instant::now(), &cancel);
        let (found, ()) = tokio::join!(search, answering);
        assert!(found.unwrap().is_empty());
        let no_way = Err(ErrorCode::Policy(PolicyError::RouteNotLocal));
        assert_eq!(stages_of(&stages, Stage::Route), [no_way, Ok(())]);
        let way = stages.iter().rfind(|s| s.stage == Stage::Route).unwrap();
        let facts = way.context.as_ref().unwrap().route.as_ref().unwrap();
        assert_eq!(facts.selection, Some(LocalSourceKind::ReplyInterface));
    });
}

/// A device that has just started announces itself before its HTTP server
/// answers, and then says nothing for a long time.
#[test]
fn a_device_that_was_not_ready_is_asked_again_without_another_message() {
    let fixture = Fixture::start(vec![
        Reply::raw(None, 503, "starting"),
        Reply::raw(None, 200, description("TV", "")),
    ]);
    let location = format!("http://{}/device.xml", fixture.address);
    run(async {
        let (notify, _guard) = reserved_notify();
        let to = notify.local_addr().unwrap();
        let device = socket(LOCAL).await.into_std().unwrap();
        let message = alive(&location, "uuid:fixture", "");
        device.send_to(message.as_bytes(), to).unwrap();
        let cancel = CancellationToken::new();
        let mut found = 0;
        let mut stages = StageLog::default();
        let _ = listen(
            notify,
            LONG,
            &cancel,
            &mut |update| match update {
                DiscoveryUpdate::Stage(stage) if stage.http_status == Some(503) => {
                    // The second of the usual three copies.
                    device.send_to(message.as_bytes(), to).unwrap();
                }
                DiscoveryUpdate::Renderers(renderers) => {
                    found = renderers.len();
                    cancel.cancel();
                }
                _ => {}
            },
            &mut stages,
        )
        .await;
        assert_eq!(found, 1);
        let attempts: Vec<_> = stages
            .iter()
            .filter(|s| s.stage == Stage::Description)
            .map(|s| s.attempt)
            .collect();
        assert_eq!(attempts, [1, 2]);
    });
    fixture.join();
}

#[test]
fn a_server_field_that_comes_later_changes_the_list() {
    let fixture = Fixture::start(vec![Reply::raw(None, 200, description("TV", ""))]);
    let location = format!("http://{}/device.xml", fixture.address);
    run(async {
        let (notify, _guard) = reserved_notify();
        let to = notify.local_addr().unwrap();
        let device = socket(LOCAL).await.into_std().unwrap();
        let message = alive(&location, "uuid:fixture", "");
        device.send_to(message.as_bytes(), to).unwrap();
        let cancel = CancellationToken::new();
        let mut classes = Vec::new();
        let _ = listen(
            notify,
            LONG,
            &cancel,
            &mut |update| {
                if let DiscoveryUpdate::Renderers(renderers) = update {
                    classes.push(renderers[0].description.vendor_class);
                    let message = alive(&location, "uuid:fixture", "SERVER: HPPLAY/3\r\n");
                    device.send_to(message.as_bytes(), to).unwrap();
                    if classes.len() == 2 {
                        cancel.cancel();
                    }
                }
            },
            &mut StageLog::default(),
        )
        .await;
        use dlna_policy::VendorClass;
        assert_eq!(classes, [VendorClass::Generic, VendorClass::Lebo]);
    });
    fixture.join();
}

#[test]
fn stalled_devices_at_many_addresses_do_not_hold_up_a_receiver() {
    let addresses: Vec<_> = (2..=9).map(|last| Ipv4Addr::new(127, 0, 0, last)).collect();
    if !loopback_aliases("stalled_devices_at_many_addresses", &addresses) {
        return;
    }
    let fixture = Fixture::start(vec![Reply::raw(None, 200, description("TV", ""))]);
    let location = format!("http://{}/device.xml", fixture.address);
    run(async {
        let (notify, _guard) = reserved_notify();
        let to = notify.local_addr().unwrap();
        let device = socket(LOCAL).await;
        let message = alive(&location, "uuid:fixture", "");
        let mut stalled = Vec::new();
        for address in addresses {
            let device = Stalled::at(address);
            stalled.push((socket(address).await, device));
        }
        let flood = async {
            for round in 0.. {
                for (sender, device) in &stalled {
                    let message = alive(&device.location(&round.to_string()), "", "");
                    sender.send_to(message.as_bytes(), to).await.unwrap();
                }
                // Heard once, while the flood goes on before and after it.
                if round == 20 {
                    device.send_to(message.as_bytes(), to).await.unwrap();
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let cancel = CancellationToken::new();
        let since = Instant::now();
        let mut found = 0;
        let mut stages = StageLog::default();
        let mut publish = |update| {
            if let DiscoveryUpdate::Renderers(renderers) = update {
                found = renderers.len();
                cancel.cancel();
            }
        };
        let search = listen(notify, LONG, &cancel, &mut publish, &mut stages);
        tokio::select! {
            _ = search => {}
            () = flood => {}
        }
        assert_eq!(found, 1);
        assert!(since.elapsed() < Duration::from_secs(3));
    });
    fixture.join();
}

/// Tasks and requests of a search end with it, however it ends.
#[test]
fn loads_in_progress_end_with_the_search_and_say_why() {
    use tokio::io::AsyncReadExt;
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum End {
        Cancel,
        Time,
        Drop,
    }
    let fixture = Fixture::start(vec![Reply::raw(None, 200, description("TV", "")); 3]);
    let location = format!("http://{}/device.xml", fixture.address);
    run(async {
        for end in [End::Cancel, End::Time, End::Drop] {
            let stalled = tokio::net::TcpListener::bind((LOCAL, 0)).await.unwrap();
            let slow = format!("http://{}/slow.xml", stalled.local_addr().unwrap());
            let tasks = tokio::runtime::Handle::current().metrics();
            let before = tasks.num_alive_tasks();
            // Without a second handle: its port must be free afterwards.
            let notify = socket(LOCAL).await;
            let to = notify.local_addr().unwrap();
            let device = socket(LOCAL).await;
            for location in [&location, &slow] {
                let message = alive(location, "", "");
                device.send_to(message.as_bytes(), to).await.unwrap();
            }
            let cancel = CancellationToken::new();
            let mut stages = StageLog::default();
            let mut last_gated = false;
            let mut publish = |update: DiscoveryUpdate| {
                last_gated = matches!(update, DiscoveryUpdate::AuthorizationRequired(_));
            };
            let window = if end == End::Time {
                Duration::from_millis(600)
            } else {
                LONG
            };
            let mut ended_at = Instant::now();
            let (mut request, result) = {
                let search = listen(notify, window, &cancel, &mut publish, &mut stages);
                tokio::pin!(search);
                let mut request = tokio::select! {
                    _ = &mut search => panic!("nothing ended it"),
                    request = stalled.accept() => request.unwrap().0,
                };
                // Long enough to read the good description as well.
                let mut head = [0; 16];
                tokio::select! {
                    _ = &mut search => panic!("nothing ended it"),
                    _ = async {
                        request.read_exact(&mut head).await.unwrap();
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    } => {}
                }
                assert_eq!(&head[..4], b"GET ");
                if end == End::Drop {
                    ended_at = Instant::now();
                    (request, None)
                } else {
                    if end == End::Cancel {
                        ended_at = Instant::now();
                        cancel.cancel();
                    }
                    let result = search.await;
                    if end == End::Time {
                        ended_at = Instant::now();
                    }
                    (request, Some(result))
                }
            };
            let mut rest = Vec::new();
            let _ = request.read_to_end(&mut rest).await;
            assert!(ended_at.elapsed() < Duration::from_millis(100), "{end:?}");
            StdUdpSocket::bind(to).unwrap();
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
            assert_eq!(tasks.num_alive_tasks(), before, "{end:?}");
            let loads = stages_of(&stages, Stage::Description);
            match result {
                Some(Ok(found)) => {
                    assert_eq!(end, End::Time);
                    assert_eq!(found.len(), 1);
                    assert_eq!(loads, [Ok(()), Err(ErrorCode::Timeout)]);
                }
                Some(Err(error)) => {
                    assert_eq!(end, End::Cancel);
                    assert!(error.is_cancelled());
                    assert_eq!(loads, [Ok(()), Err(ErrorCode::Cancelled)]);
                }
                None => assert_eq!(loads, [Ok(())]),
            }
            assert_eq!(last_gated, end != End::Drop);
        }
    });
    fixture.join();
}

#[test]
fn a_flood_does_not_delay_the_cancellation() {
    let stop = Arc::new(AtomicBool::new(false));
    let refused = {
        // Bound but not listening, so that each load ends at once.
        let socket =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        socket.bind(&SocketAddr::from((LOCAL, 0)).into()).unwrap();
        socket
    };
    let port = refused.local_addr().unwrap().as_socket().unwrap().port();
    run(async {
        let (notify, _guard) = reserved_notify();
        let to = notify.local_addr().unwrap();
        let flooding = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let sender = StdUdpSocket::bind((LOCAL, 0)).unwrap();
                let mut number = 0;
                while !stop.load(Ordering::SeqCst) {
                    let location = format!("http://127.0.0.1:{port}/{number}");
                    let _ = sender.send_to(alive(&location, "", "").as_bytes(), to);
                    let _ = sender.send_to(b"garbage", to);
                    number += 1;
                }
                number
            })
        };
        let cancel = CancellationToken::new();
        let mut stages = StageLog::default();
        let mut stage_count = 0;
        let mut dropped = 0;
        let mut publish = |update| match update {
            DiscoveryUpdate::Stage(_) => stage_count += 1,
            DiscoveryUpdate::StagesDropped(count) => dropped = count,
            _ => {}
        };
        let mut cancelled_at = None;
        let (result, ()) = tokio::join!(
            listen(notify, LONG, &cancel, &mut publish, &mut stages),
            async {
                tokio::time::sleep(Duration::from_millis(700)).await;
                cancelled_at = Some(Instant::now());
                cancel.cancel();
            }
        );
        let took = cancelled_at.unwrap().elapsed();
        stop.store(true, Ordering::SeqCst);
        assert!(flooding.join().unwrap() > 100);
        assert!(result.unwrap_err().is_cancelled());
        assert!(took < Duration::from_millis(100), "{took:?}");
        assert!(stages.entries.len() < MAX_STAGES);
        assert_eq!(stages.dropped, dropped);
        assert_eq!(stages.entries.len() + dropped, stage_count);
        assert!(dropped > 0);
    });
}

#[test]
fn the_last_stage_is_the_whole_search_even_in_a_full_log() {
    run(async {
        let device = socket(LOCAL).await;
        let destination = device.local_addr().unwrap();
        let answering = async {
            let (_, sender) = receive(&device).await;
            for number in 0..700 {
                let location = format!("http://192.0.2.7/{number}");
                let message = reply(&location, "ssdp:all");
                device.send_to(message.as_bytes(), sender).await.unwrap();
                if number % 20 == 0 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            }
        };
        let mut published = Vec::new();
        let cancel = CancellationToken::new();
        let search = discover_on(
            vec![LOCAL],
            AddressScope::LoopbackOnly,
            options(destination, Duration::from_secs(1)),
            &cancel,
            |update| published.push(update),
        );
        let (operation, ()) = tokio::join!(search, answering);
        assert!(operation.result.unwrap().is_empty());
        assert_eq!(operation.stages.len(), MAX_STAGES);
        assert!(operation.dropped_stages > 100);
        let last = operation.stages.last().unwrap();
        assert_eq!((last.stage, last.result.is_ok()), (Stage::Discovery, true));
        assert!(last.elapsed >= Duration::from_secs(1));
        let [.., gated, whole] = &published[..] else {
            panic!("too few updates")
        };
        assert!(matches!(gated, DiscoveryUpdate::AuthorizationRequired(list) if list.is_empty()));
        assert!(matches!(whole, DiscoveryUpdate::Stage(stage) if stage.stage == Stage::Discovery));
    });
}

#[test]
fn a_search_that_cannot_begin_says_why() {
    run(async {
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        // TEST-NET-1 belongs to nobody, so neither socket can use it.
        let foreign = Ipv4Addr::new(192, 0, 2, 1);
        for (interfaces, cancel, code) in [
            (vec![LOCAL], cancelled, ErrorCode::Cancelled),
            (vec![], CancellationToken::new(), ErrorCode::NoInterfaces),
            (
                vec![foreign],
                CancellationToken::new(),
                ErrorCode::DiscoveryUnavailable,
            ),
        ] {
            let since = Instant::now();
            let operation = discover_on(
                interfaces,
                AddressScope::LoopbackOnly,
                options(SocketAddr::from((LOCAL, 9)), LONG),
                &cancel,
                |_| {},
            )
            .await;
            assert_eq!(operation.result.unwrap_err().code, code);
            let last = operation.stages.last().unwrap();
            assert_eq!(last.stage, Stage::Discovery);
            assert_eq!(last.result.as_ref().unwrap_err().code, code);
            assert!(since.elapsed() < Duration::from_secs(1));
        }
    });
}

#[test]
fn a_refusal_is_forgotten_after_a_while_and_their_number_is_limited() {
    let mut refusals = Refusals::default();
    let now = Instant::now();
    let key = refusals.key(&("a", LOCAL, None));
    assert_ne!(key, refusals.key(&("a", LOCAL, Some(LOCAL))));
    assert!(!refusals.contains(key, now));
    refusals.insert(key, now);
    assert!(refusals.contains(key, now));
    assert!(!refusals.contains(key, now + REFUSAL_TTL));
    for number in 0..MAX_REFUSALS as u64 * 3 {
        refusals.insert(number, now);
        assert!(refusals.until.len() <= MAX_REFUSALS);
    }
}
