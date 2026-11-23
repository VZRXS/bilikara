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
    json!({"origin":pair(&value["origin"]), "size":pair(&value["size"]), "scale":value["scale"].as_f64(),
        "primary":value["primary"].as_bool(), "hdr":value["hdr"].as_bool(),
        "refresh_hz":value["refresh_hz"].as_f64(), "adapter":adapter})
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
        &["measure","columns","control_fit","title","title_write_read_passes","tray_write_read_passes","stage_resize","queue_resize","frame_writes",
          "frame_changes","columns_changes","inline_scrollable_changes"]),
        "measure_per_s":l["measure_per_s"].as_f64(), "columns_per_s":l["columns_per_s"].as_f64(),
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
        "sample":sample(&v["sample"])
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
