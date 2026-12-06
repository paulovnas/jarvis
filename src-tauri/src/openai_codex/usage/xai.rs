//! Quota for the Grok subscription tied to the stored OAuth grant.
use super::{response_json, unavailable, CodexCredential, ProviderError, UsageWindow};
use reqwest::blocking::Client;
use serde_json::Value;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const BILLING_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing";
const CREDITS_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";

pub(super) fn fetch_windows(
    client: &Client,
    credential: &CodexCredential,
    now: i64,
) -> Result<Vec<UsageWindow>, ProviderError> {
    if !credential.is_xai() || credential.access.trim().is_empty() {
        return Err(unavailable());
    }
    subscription_windows(now, |weekly| {
        let url = if weekly { CREDITS_URL } else { BILLING_URL };
        let response = client
            .get(url)
            .bearer_auth(&credential.access)
            .header("Accept", "application/json")
            .header("X-XAI-Token-Auth", "xai-grok-cli")
            .send()
            .map_err(|_| unavailable())?;
        match response.status().as_u16() {
            401 => Err(ProviderError::new(
                "xai_usage_auth",
                "A xAI não aceitou a autorização para consultar os limites do Grok.",
            )),
            403 => Err(ProviderError::new(
                "xai_usage_auth",
                "A xAI não autorizou a consulta de limites desta conta do Grok.",
            )),
            _ => response_json(response),
        }
    })
}

fn subscription_windows(
    now: i64,
    mut get: impl FnMut(bool) -> Result<Value, ProviderError>,
) -> Result<Vec<UsageWindow>, ProviderError> {
    let credits = match get(true) {
        Ok(credits) => credits,
        Err(error) if error.code == "xai_usage_auth" => return Err(error),
        Err(_) => Value::Null,
    };
    let config = &credits["config"];
    let unified = config["isUnifiedBillingUser"].as_bool() == Some(true);
    let mut monthly = monthly_window(config);
    let mut weekly = weekly_window(config, (!unified && monthly.is_none()).then_some(now));

    // Unified accounts can expose a second quota or omit the weekly percentage.
    if weekly.is_none() || unified {
        match get(false) {
            Ok(default) => {
                let default = &default["config"];
                monthly = monthly_window(default).or(monthly);
                weekly = weekly.or_else(|| weekly_window(default, None));
                if weekly.is_none() && monthly.is_none() {
                    let monthly_limit = number(&default["monthlyLimit"]["val"]);
                    if monthly_limit == Some(0.0) {
                        weekly = weekly_window(config, Some(now));
                    }
                    if monthly_limit.is_none_or(|limit| limit == 0.0) {
                        weekly = weekly.or_else(|| weekly_window(default, Some(now)));
                    }
                }
            }
            Err(error) if weekly.is_none() && monthly.is_none() => return Err(error),
            Err(_) => {}
        }
    }

    let windows: Vec<_> = weekly.into_iter().chain(monthly).collect();
    if windows.is_empty() {
        return Err(ProviderError::new(
            "xai_usage_missing",
            "A xAI não retornou uma cota de uso para esta conta do Grok.",
        ));
    }
    Ok(windows)
}

fn weekly_window(config: &Value, now_if_fresh: Option<i64>) -> Option<UsageWindow> {
    let period = &config["currentPeriod"];
    if !matches!(
        period["type"].as_str()?,
        "USAGE_PERIOD_TYPE_WEEKLY" | "WEEKLY"
    ) {
        return None;
    }
    let (start, reset) = period_bounds(&period["start"], &period["end"])?;
    // The credits payload omits zero usage at the start of a new window.
    let used = match &config["creditUsagePercent"] {
        Value::Null
            if now_if_fresh.is_some_and(|now| (start..reset).contains(&now))
                && no_product_usage(config) =>
        {
            0.0
        }
        value => number(value).filter(|used| *used <= 100.0)?,
    };
    Some(window("weekly", "Semanal", 604_800.0, 100.0 - used, reset))
}

fn no_product_usage(config: &Value) -> bool {
    match &config["productUsage"] {
        Value::Null => true,
        Value::Array(products) => products.iter().all(|product| {
            let used = &product["usagePercent"];
            used.is_null() || number(used) == Some(0.0)
        }),
        _ => false,
    }
}

fn monthly_window(config: &Value) -> Option<UsageWindow> {
    let limit = number(&config["monthlyLimit"]["val"]).filter(|limit| *limit > 0.0)?;
    let used = number(&config["used"]["val"])?;
    let (start, reset) = period_bounds(&config["billingPeriodStart"], &config["billingPeriodEnd"])?;
    let duration = (reset - start) as f64 / 1000.0;
    let remaining = (1.0 - used / limit).max(0.0) * 100.0;
    Some(window("monthly", "Mensal", duration, remaining, reset))
}

fn number(value: &Value) -> Option<f64> {
    let number = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())?;
    (number.is_finite() && number >= 0.0).then_some(number)
}

fn period_bounds(start: &Value, end: &Value) -> Option<(i64, i64)> {
    let millis = |value: &Value| {
        let time = OffsetDateTime::parse(value.as_str()?, &Rfc3339).ok()?;
        i64::try_from(time.unix_timestamp_nanos() / 1_000_000).ok()
    };
    let start = millis(start)?;
    let end = millis(end)?;
    (start < end).then_some((start, end))
}

fn window(id: &str, label: &str, duration: f64, remaining: f64, resets_at: i64) -> UsageWindow {
    UsageWindow {
        id: id.into(),
        group: "Grok".into(),
        third_party: false,
        label: label.into(),
        duration_seconds: Some(duration),
        remaining_percent: Some(remaining),
        resets_at: Some(resets_at),
        next_recovery_at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_893_571_200_000;
    const WEEKLY_RESET: i64 = 1_894_060_800_000;

    fn credits(used: Value, unified: bool) -> Value {
        json!({"config": {
            "currentPeriod": {
                "start": "2030-01-01T00:00:00Z",
                "end": "2030-01-08T00:00:00Z",
                "type": "USAGE_PERIOD_TYPE_WEEKLY"
            },
            "creditUsagePercent": used,
            "isUnifiedBillingUser": unified
        }})
    }

    fn monthly() -> Value {
        json!({"config": {
            "monthlyLimit": {"val": 200},
            "used": {"val": "50"},
            "billingPeriodStart": "2030-01-01T00:00:00-03:00",
            "billingPeriodEnd": "2030-02-01T00:00:00-03:00"
        }})
    }

    #[test]
    fn returns_the_weekly_balance_and_renews_at_the_providers_reset() {
        let windows = subscription_windows(NOW, |weekly| {
            assert!(weekly, "regular weekly accounts need only one request");
            Ok(credits(json!(18.5), false))
        })
        .unwrap();
        let [weekly] = windows.as_slice() else {
            panic!("expected exactly one weekly quota");
        };
        assert_eq!(weekly.label, "Semanal");
        assert_eq!(weekly.remaining_percent, Some(81.5));
        assert_eq!(weekly.resets_at, Some(WEEKLY_RESET));
        assert_eq!(weekly.duration_seconds, Some(604_800.0));
    }

    #[test]
    fn probes_unified_usage_and_preserves_both_explicit_quotas() {
        for used in [Value::Null, json!(18.5)] {
            let explicit_weekly = !used.is_null();
            let mut calls = vec![];
            let windows = subscription_windows(NOW, |weekly| {
                calls.push(weekly);
                Ok(if weekly {
                    credits(used.clone(), true)
                } else {
                    monthly()
                })
            })
            .unwrap();
            assert_eq!(calls, [true, false]);
            assert_eq!(windows.len(), if explicit_weekly { 2 } else { 1 });
            let included = windows.last().unwrap();
            assert_eq!(included.label, "Mensal");
            assert_eq!(included.remaining_percent, Some(75.0));
            assert_eq!(included.duration_seconds, Some(31.0 * 86_400.0));
            assert_eq!(included.resets_at, Some(1_896_145_200_000));
        }
    }

    #[test]
    fn accepts_a_fresh_week_but_never_fills_an_unconfirmed_or_expired_period() {
        let payload = credits(Value::Null, false);
        assert_eq!(
            subscription_windows(NOW, |_| Ok(payload.clone())).unwrap()[0].remaining_percent,
            Some(100.0)
        );
        assert!(subscription_windows(WEEKLY_RESET, |_| Ok(payload.clone())).is_err());

        let unified = credits(Value::Null, true);
        assert!(subscription_windows(NOW, |weekly| {
            if weekly {
                Ok(unified.clone())
            } else {
                Err(unavailable())
            }
        })
        .is_err());
        let windows = subscription_windows(NOW, |weekly| {
            Ok(if weekly {
                unified.clone()
            } else {
                json!({"config": {"monthlyLimit": {"val": 0}}})
            })
        })
        .unwrap();
        assert_eq!(windows[0].remaining_percent, Some(100.0));

        let mut product_usage = payload;
        product_usage["config"]["productUsage"] = json!([{"product": "Api", "usagePercent": 2}]);
        assert!(subscription_windows(NOW, |_| Ok(product_usage.clone())).is_err());
    }

    #[test]
    fn rejects_malformed_usage_and_keeps_the_authorization_error() {
        for malformed in [json!(-1), json!(101), json!("NaN"), json!(true)] {
            assert!(subscription_windows(NOW, |_| Ok(credits(malformed.clone(), false))).is_err());
        }
        let mut reversed = credits(json!(18), false);
        reversed["config"]["currentPeriod"]["end"] = json!("2029-12-31T00:00:00Z");
        assert!(subscription_windows(NOW, |_| Ok(reversed.clone())).is_err());

        let mut exhausted = monthly();
        exhausted["config"]["used"]["val"] = json!(201);
        assert_eq!(
            subscription_windows(NOW, |_| Ok(exhausted.clone())).unwrap()[0].remaining_percent,
            Some(0.0)
        );
        let error = subscription_windows(NOW, |weekly| {
            assert!(weekly, "a rejected grant should not be retried");
            Err(ProviderError::new("xai_usage_auth", "authorization denied"))
        })
        .unwrap_err();
        assert_eq!(error.code, "xai_usage_auth");
    }
}
