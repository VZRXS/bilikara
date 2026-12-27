// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! Project only the v1 Host performance fields. Never pass through DOM text,
//! native device paths, long-task container URLs or arbitrary attribution.
use serde_json::{Value, json};

const EVENTS: usize = 128;

fn rows(value: &Value, limit: usize, project: impl Fn(&Value) -> Value) -> Value {
    let Some(rows) = value.as_array() else {
        return Value::Null;
    };
    json!(
        rows.iter()
            .skip(rows.len().saturating_sub(limit))
            .map(project)
            .collect::<Vec<_>>()
    )
}

fn numbers(value: &Value, keys: &[&str]) -> Value {
    let mut out = json!({});
    for &key in keys {
        out[key] = value[key].as_number().cloned().into();
    }
    out
}

fn pair(value: &Value) -> Option<[i64; 2]> {
    serde_json::from_value(value.clone()).ok()
}

fn one_of<'a>(value: &'a Value, allowed: &[&str]) -> Option<&'a str> {
    value.as_str().filter(|s| allowed.contains(s))
}

fn distribution(value: &Value) -> Value {
    let mut out = numbers(
        value,
        &[
            "count",
            "percentile_samples",
            "p50_ms",
            "p95_ms",
            "p99_ms",
            "max_ms",
        ],
    );
    for key in ["bucket_upper_ms", "bins"] {
        out[key] = rows(&value[key], 32, |v| json!(v.as_u64()));
    }
    out
}

fn media_output(value: &Value) -> Value {
    json!({
        "target":one_of(&value["target"], &["local", "cast", "native"]),
        "pipeline_level":one_of(&value["pipeline_level"], &["L0", "L1", "L2"])
    })
}

fn layout(value: &Value) -> Value {
    let mut out = numbers(value, &["width", "height"]);
    out["columns"] = json!(one_of(&value["columns"], &["phone", "compact", "two"]));
    out["controls"] = json!(one_of(
        &value["controls"],
        &["inline", "popup", "inline-natural", "inline-scrollable"]
    ));
    out
}

fn display(value: &Value) -> Value {
    let adapter = value["adapter"].as_str().filter(|s| {
        s.len() <= 128
            && s.chars()
                .all(|c| c.is_alphanumeric() || " ()[].,_-+®™".contains(c))
    });
    let mut out = json!({"origin":pair(&value["origin"]), "size":pair(&value["size"]), "scale":value["scale"].as_f64(),
        "primary":value["primary"].as_bool(), "hdr":value["hdr"].as_bool(),
        "refresh_hz":value["refresh_hz"].as_f64(), "adapter":adapter});
    let mut unavailable = serde_json::Map::new();
    for (key, allowed) in [
        (
            "refresh_hz",
            &[
                "macos_display_mode_rate_unavailable",
                "macos_display_match_unavailable",
            ][..],
        ),
        ("hdr", &["macos_hdr_state_unavailable"][..]),
        ("adapter", &["macos_display_adapter_unavailable"][..]),
    ] {
        if out[key].is_null()
            && let Some(reason) = one_of(&value["unavailable"][key], allowed)
        {
            unavailable.insert(key.to_string(), json!(reason));
        }
    }
    if !unavailable.is_empty() {
        out["unavailable"] = Value::Object(unavailable);
    }
    out
}

fn script(value: &Value) -> Value {
    let name = value["script"].as_str().filter(|s| {
        s.len() <= 64
            && s.ends_with(".js")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    });
    let function = name.and_then(|_| value["fn"].as_str()).filter(|s| {
        s.len() <= 80
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_$".contains(&b))
    });
    json!({"script":name, "fn":function, "duration_ms":value["duration_ms"].as_f64(),
        "forced_layout_ms":value["forced_layout_ms"].as_f64()})
}

fn sample(v: &Value) -> Value {
    if !v.is_object() {
        return Value::Null;
    }
    let mut out = numbers(
        v,
        &["started_at_unix_ms", "duration_ms", "environment_count"],
    );
    out["frozen"] = json!(v["frozen"].as_bool());
    out["webview2_version"] = json!(
        v["webview2_version"]
            .as_str()
            .filter(|s| s.len() <= 64 && s.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
    );
    out["displays"] = rows(&v["displays"], 64, display);
    out["environment"] = rows(&v["environment"], EVENTS, |e| {
        json!({
            "at_ms":e["at_ms"].as_f64(), "current_monitor":pair(&e["current_monitor"]),
            "position":pair(&e["position"]), "size":pair(&e["size"]), "scale":e["scale"].as_f64(),
            "maximized":e["maximized"].as_bool(), "fullscreen":e["fullscreen"].as_bool(),
            "media_output":media_output(&e["media_output"]),
            "dpr":e["dpr"].as_f64(), "dual_screen":e["dual_screen"].as_bool(), "frozen":e["frozen"].as_bool()
        })
    });
    let f = &v["frames"];
    let mut frames = numbers(
        f,
        &[
            "dropped",
            "total",
            "skipped_callbacks",
            "stall_threshold_ms",
            "stall_count",
        ],
    );
    frames["rvfc"] = json!(f["rvfc"].as_bool());
    frames["intervals"] = distribution(&f["intervals"]);
    frames["stalls"] = rows(&f["stalls"], EVENTS, |e| {
        json!({
            "at_ms":e["at_ms"].as_f64(), "gap_ms":e["gap_ms"].as_f64(), "monitor":pair(&e["monitor"])
        })
    });
    out["frames"] = frames;
    let m = &v["main_thread"];
    out["main_thread"] = json!({
        "observer":one_of(&m["observer"], &["long-animation-frame","longtask"]),
        "forced_layout_scripts":m["forced_layout_scripts"].as_u64(), "forced_layout_ms":m["forced_layout_ms"].as_f64(),
        "durations":distribution(&m["durations"]), "poll_render":distribution(&m["poll_render"]),
        "poll_events":rows(&m["poll_events"], EVENTS, |e| numbers(e, &["at_ms","duration_ms"])),
        "events":rows(&m["events"], EVENTS, |e| json!({"at_ms":e["at_ms"].as_f64(),
            "duration_ms":e["duration_ms"].as_f64(), "scripts":rows(&e["scripts"], 4, script)}))
    });
    let l = &v["layout"];
    out["layout"] = json!({"initial":layout(&l["initial"]), "counts":numbers(&l["counts"],
        &["measure","frozen_skips","columns","control_fit","title","title_write_read_passes","tray_write_read_passes","stage_resize","queue_resize","frame_writes",
          "frame_changes","columns_changes","inline_scrollable_changes"]),
        "measure_per_s":l["measure_per_s"].as_f64(), "columns_per_s":l["columns_per_s"].as_f64(),
        "durations":distribution(&l["durations"]),
        "measurements":rows(&l["measurements"], EVENTS, |e| json!({
            "at_ms":e["at_ms"].as_f64(), "duration_ms":e["duration_ms"].as_f64(), "changed":e["changed"].as_bool()
        })),
        "transition_count":l["transition_count"].as_u64(), "transitions":rows(&l["transitions"], EVENTS, |e| {
            let mut result = layout(e);
            result["at_ms"] = json!(e["at_ms"].as_f64());
            result
        })
    });
    out
}

pub(super) fn sanitize(v: &Value) -> Option<Value> {
    (v["schema_version"].as_u64() == Some(1)).then(|| json!({
        "schema_version":1, "frozen":v["frozen"].as_bool(), "recording":v["recording"].as_bool(),
        "media_output":media_output(&v["media_output"]),
        "sample":sample(&v["sample"])
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn performance_measurement_export_preserves_bounded_timing_and_window_context() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use std::io::{Cursor, Read};

        let measurements = (0..EVENTS + 3)
            .map(|i| {
                json!({
                    "at_ms":i, "duration_ms":1.75, "changed":i % 2 == 0, "url":"PRIVATE"
                })
            })
            .collect::<Vec<_>>();
        let projected = sanitize(&json!({
            "schema_version":1, "media_output":{"target":"local","pipeline_level":"PRIVATE"},
            "sample":{"environment":[{"maximized":false,"fullscreen":true,
                 "media_output":{"target":"native","pipeline_level":"L1","url":"PRIVATE"}}],
                "layout":{"counts":{"measure":131,"frozen_skips":9},"durations":{"count":131,"p99_ms":1.75},
                    "measurements":measurements}}
        })).unwrap();
        let root = std::env::temp_dir().join("performance-export-fixture");
        let request = serde_json::from_value(json!({
            "app_home":root,"log_dir":root.join("logs"),"system":{},"tools_and_tasks":{},"cache_policy":{},
            "runtime_state":{"frontend":{"playback_performance":projected}},"connectivity_override":{}
        })).unwrap();
        let artifact = super::super::assemble(&request, None).unwrap();
        let mut zip =
            zip::ZipArchive::new(Cursor::new(STANDARD.decode(artifact.zip_base64).unwrap()))
                .unwrap();
        let mut state = String::new();
        zip.by_name("runtime-state.json")
            .unwrap()
            .read_to_string(&mut state)
            .unwrap();
        let state: Value = serde_json::from_str(&state).unwrap();
        let record = &state["frontend"]["playback_performance"];
        assert_eq!(
            record["media_output"],
            json!({"target":"local","pipeline_level":null})
        );
        let context = &record["sample"]["environment"][0];
        assert_eq!(context["maximized"], false);
        assert_eq!(context["fullscreen"], true);
        assert_eq!(
            context["media_output"],
            json!({"target":"native","pipeline_level":"L1"})
        );
        let layout = &record["sample"]["layout"];
        assert_eq!(layout["counts"]["frozen_skips"], 9);
        assert_eq!(layout["durations"]["p99_ms"], 1.75);
        let events = layout["measurements"].as_array().unwrap();
        assert_eq!(events.len(), EVENTS);
        assert_eq!(
            events[0],
            json!({"at_ms":3.0,"duration_ms":1.75,"changed":false})
        );
        assert_eq!(events.last().unwrap()["changed"], true);
        assert!(artifact.markdown.contains("\"measurements\""));
        assert!(!artifact.markdown.contains("PRIVATE"));
    }

    #[test]
    fn performance_projection_limits_events_and_omits_private_fields() {
        let event = json!({"at_ms":9, "duration_ms":55, "scripts":[{"script":"https://u:pass@host/app.js",
            "fn":"private", "sourceURL":"?token=private"}, {"script":"app.js","fn":"render"}]});
        let v = json!({"schema_version":1, "frozen":false, "recording":true, "cookie":"private",
        "sample":{"main_thread":{"events":vec![event; EVENTS + 1]}, "displays":[{
            "origin":[-2560,0], "refresh_hz":59.94, "adapter":"GPU (TM)", "device_path":"private"
        }]}});
        let safe = sanitize(&v).unwrap();
        assert!(!safe.to_string().contains("private"));
        assert_eq!(safe["sample"]["displays"][0]["origin"], json!([-2560, 0]));
        let events = safe["sample"]["main_thread"]["events"].as_array().unwrap();
        assert_eq!(events.len(), EVENTS);
        assert_eq!(events[0]["scripts"][1]["fn"], "render");
        assert!(sanitize(&json!({"schema_version":2})).is_none());
    }

    #[test]
    fn performance_projection_keeps_only_known_unavailable_display_reasons() {
        let safe = display(&json!({"refresh_hz":59.94,"unavailable":{
            "refresh_hz":"macos_display_mode_rate_unavailable",
            "hdr":"macos_hdr_state_unavailable","adapter":"macos_display_adapter_unavailable",
            "device_path":"private"
        }}));
        assert_eq!(safe["refresh_hz"], 59.94);
        assert_eq!(
            safe["unavailable"],
            json!({
                "hdr":"macos_hdr_state_unavailable","adapter":"macos_display_adapter_unavailable"
            })
        );
        let unknown = display(&json!({"unavailable":{"adapter":"private"}}));
        assert!(unknown.get("unavailable").is_none());
    }
}
