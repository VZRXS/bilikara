use super::*;

#[tokio::test]
async fn pacing_releases_only_during_pure_live_pause() {
    use crate::app_state::native_session::NativeSession;
    use crate::dlna::cast_http::CastEndpoint;
    let endpoint = CastEndpoint::bind_pipeline().await.unwrap();
    let mut session = NativeSession::default();
    session.pacing.endpoint = Some((7, endpoint.observer(), "192.168.1.2".parse().unwrap()));
    session.cast.operation = 7;
    session.cast.generation = 1;
    session.cast.mode = Mode::Live;
    session.cast.output_enabled = true;
    session.cast.owns_playback = true;
    session.cast.phase = Phase::Active;
    session.cast.paused = true;
    assert!(session.pacing_observation((7, 1), None).is_none());
    session.cast.paused = false;
    assert!(session.pacing_observation((7, 1), None).is_some());
    session.cast.paused = true;
    session.cast.composited = Some("h264");
    assert!(session.pacing_observation((7, 1), None).is_some());
    session.cast.composited = None;
    session.cast.mode = Mode::File;
    assert!(session.pacing_observation((7, 1), None).is_some());
    endpoint.shutdown().await;
}

fn setup(timeout: u64) -> (Host, Receiver) {
    let receiver = Receiver::new();
    receiver.state.lock().unwrap().pull_timeout = Some(Duration::from_secs(timeout));
    let host = Host::new();
    host.use_long_media();
    host.connect(receiver.renderer());
    host.wait(|s| s["cast"]["effective_mode"] == "live" && receiver.state.lock().unwrap().bytes > 0);
    receiver.state.lock().unwrap().actions.clear();
    (host, receiver)
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; real time pause windows"]
fn unchanged_stream_after_15_and_74_seconds() {
    let _serial = GLOBAL_APP_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(180);
    let first = host.snapshot()["cast"]["generation"].clone();
    for seconds in [15, 74] {
        assert_eq!(host.command("pause")["cast"]["is_paused"], true);
        assert!(receiver.state.lock().unwrap().actions.iter().any(|a| a == "Pause"));
        thread::sleep(Duration::from_millis(500));
        let bytes = receiver.state.lock().unwrap().bytes;
        thread::sleep(Duration::from_secs(seconds));
        assert_eq!(receiver.state.lock().unwrap().bytes, bytes);
        assert_eq!(host.command("play")["cast"]["is_paused"], false);
        host.wait(|_| receiver.state.lock().unwrap().bytes > bytes);
        assert_eq!(host.snapshot()["cast"]["generation"], first);
        assert!(!receiver.state.lock().unwrap().actions.iter().any(|a| a == "Stop" || a == "SetAVTransportURI"));
    }
}

fn fallback(reason: &str) {
    let _serial = GLOBAL_APP_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let (host, receiver) = setup(if reason == "reader_closed" { 4 } else { 180 });
    {
        let mut r = receiver.state.lock().unwrap();
        r.fault_on = (reason == "soap_701").then_some("Pause");
        r.ignore_pause = reason == "no_confirmation";
        r.ignore_resume = reason == "no_progress";
        r.position = 4;
    }
    host.wait(|s| s["cast"]["position"] == 4.0);
    let first = host.snapshot()["cast"]["generation"].as_u64().unwrap();
    let began = Instant::now();
    let paused = host.command("pause");
    assert_eq!(paused["cast"]["is_paused"], true);
    assert!(receiver.state.lock().unwrap().actions.iter().any(|a| a == "Pause"));
    if reason == "cap" {
        thread::sleep(Duration::from_secs(119));
        assert!(!receiver.state.lock().unwrap().actions.iter().any(|a| a == "Stop"));
    }
    if reason != "no_progress" {
        host.wait(|_| receiver.state.lock().unwrap().actions.iter().any(|a| a == "Stop"));
        assert!((host.snapshot()["cast"]["position"].as_f64().unwrap() - 4.0).abs() < 0.5);
    }
    if reason == "no_confirmation" {
        assert!(began.elapsed() >= Duration::from_secs(4));
    }
    let resumed = Instant::now();
    host.command("play");
    let snap = host.wait(|s| s["cast"]["generation"].as_u64().unwrap() > first && s["cast"]["busy"] == false);
    assert_eq!(snap["cast"]["is_paused"], false);
    assert!((snap["cast"]["position"].as_f64().unwrap() - 4.0).abs() <= 2.0);
    if reason == "no_progress" {
        assert!(resumed.elapsed() >= Duration::from_secs(6));
    }
    let r = receiver.state.lock().unwrap();
    assert!(r.actions.iter().any(|a| a == "Stop"));
    assert!(r.actions.iter().any(|a| a == "SetAVTransportURI"));
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_cap() {
    fallback("cap");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_no_confirmation() {
    fallback("no_confirmation");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_no_progress() {
    fallback("no_progress");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_reader_closed() {
    fallback("reader_closed");
}

#[test]
#[ignore = "requires trusted BILIKARA_TEST_CAST_COMPANION; live pause fallback"]
fn rebuild_on_soap_701() {
    fallback("soap_701");
}
