use super::{ResetCredits, UsageWindow};
use serde_json::Value;

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|value| value.is_finite())
}
fn timestamp(value: &Value) -> Option<i64> {
    time::OffsetDateTime::parse(
        value.as_str()?,
        &time::format_description::well_known::Rfc3339,
    )
    .ok()
    .map(|date| (date.unix_timestamp_nanos() / 1_000_000) as i64)
}
fn duration_label(seconds: Option<f64>, fallback: &str) -> String {
    match seconds {
        Some(value) if value >= 86400.0 && value % 86400.0 == 0.0 => {
            format!("{}d", value / 86400.0)
        }
        Some(value) if value >= 3600.0 && value % 3600.0 == 0.0 => format!("{}h", value / 3600.0),
        Some(value) => format!("{}m", (value / 60.0).ceil()),
        None => fallback.to_owned(),
    }
}
pub(super) fn codex_windows(data: &Value, now: i64) -> Vec<UsageWindow> {
    let mut windows = vec![];
    let mut add = |rate: &Value, group: &str, prefix: &str| {
        for (key, fallback) in [
            ("primary_window", "Principal"),
            ("secondary_window", "Secundária"),
        ] {
            let value = &rate[key];
            if !value.is_object() {
                continue;
            }
            let duration = number(&value["limit_window_seconds"]).filter(|value| *value > 0.0);
            let resets_at = number(&value["reset_at"])
                .filter(|value| *value > 0.0)
                .map(|value| {
                    if value > 1e12 {
                        value as i64
                    } else {
                        (value * 1000.0) as i64
                    }
                })
                .or_else(|| {
                    number(&value["reset_after_seconds"])
                        .filter(|value| *value >= 0.0)
                        .map(|value| now.saturating_add((value * 1000.0) as i64))
                });
            windows.push(UsageWindow {
                id: format!("{prefix}/{key}"),
                group: group.into(),
                third_party: false,
                label: duration_label(duration, fallback),
                duration_seconds: duration,
                remaining_percent: number(&value["used_percent"])
                    .map(|used| (100.0 - used).clamp(0.0, 100.0)),
                resets_at,
                next_recovery_at: None,
            });
        }
    };
    add(&data["rate_limit"], "Codex", "codex");
    if let Some(extras) = data["additional_rate_limits"].as_array() {
        for (index, extra) in extras.iter().enumerate() {
            let group = extra["limit_name"]
                .as_str()
                .or(extra["metered_feature"].as_str())
                .unwrap_or("Adicional");
            add(&extra["rate_limit"], group, &format!("extra/{index}"));
        }
    }
    sort(&mut windows);
    windows
}
pub(super) fn credit_count(data: &Value) -> Option<ResetCredits> {
    let count = number(&data["rate_limit_reset_credits"]["available_count"])
        .filter(|value| *value >= 0.0 && value.fract() == 0.0)?;
    Some(ResetCredits {
        available_count: count as u64,
        expirations: vec![],
        details_available: count == 0.0,
    })
}
pub(super) fn credit_details(data: &Value, now: i64) -> Option<ResetCredits> {
    let credits = data["credits"].as_array()?;
    let expirations: Vec<_> = credits
        .iter()
        .filter(|credit| {
            credit["id"].as_str().is_some_and(|id| !id.is_empty())
                && credit["status"].as_str().unwrap_or("available") == "available"
        })
        .map(|credit| timestamp(&credit["expires_at"]))
        .filter(|expiry| expiry.is_none_or(|expiry| expiry > now))
        .collect();
    let count = number(&data["available_count"])
        .filter(|value| *value >= 0.0 && value.fract() == 0.0)
        .map(|value| value as u64)
        .unwrap_or(expirations.len() as u64);
    Some(ResetCredits {
        available_count: count,
        expirations,
        details_available: true,
    })
}
fn sort(windows: &mut [UsageWindow]) {
    windows.sort_by(|a, b| {
        a.third_party
            .cmp(&b.third_party)
            .then_with(|| a.group.cmp(&b.group))
            .then_with(|| {
                a.duration_seconds
                    .unwrap_or(f64::MAX)
                    .total_cmp(&b.duration_seconds.unwrap_or(f64::MAX))
            })
    });
}
