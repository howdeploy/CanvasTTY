use super::Sample;

/// Compare consecutive quota observations, anchoring reset jitter to the chain reset.
pub fn compare(a: &Sample, b: &Sample, chain_reset: Option<i64>) -> Result<f64, &'static str> {
    let tolerance: u64 = if a.provider == "claude" { 1_000 } else { 0 };
    let reason = if a.conflict || b.conflict {
        Some("conflicting-observations")
    } else if a.scope.as_deref().is_none_or(str::is_empty)
        || b.scope.as_deref().is_none_or(str::is_empty)
    {
        Some("account-unknown")
    } else if a.scope != b.scope || a.provider != b.provider {
        Some("account-changed")
    } else if a.window != b.window {
        Some("window-changed")
    } else if ![a.percent, b.percent]
        .iter()
        .all(|x| x.is_finite() && *x >= 0.0 && *x <= 100.0)
    {
        Some("invalid-percentage")
    } else if b.at <= a.at {
        Some("invalid-time")
    } else if let (Some(ar), Some(br)) = (a.reset, b.reset) {
        if ar.abs_diff(br) > tolerance
            || chain_reset.is_some_and(|r| br.abs_diff(r) > tolerance)
            || b.at >= ar.min(br)
        {
            Some("reset-boundary")
        } else if b.at.abs_diff(a.at) > 300_000 {
            Some("collection-gap")
        } else if b.percent < a.percent {
            Some("counter-decreased")
        } else {
            None
        }
    } else {
        Some("reset-unknown")
    };

    match reason {
        Some(reason) => Err(reason),
        None => Ok(b.percent - a.percent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: i64, reset: i64, percent: f64) -> Sample {
        Sample {
            provider: "codex".into(),
            scope: Some("acct".into()),
            window: "1h".into(),
            at,
            reset: Some(reset),
            percent,
            conflict: false,
        }
    }

    #[test]
    fn valid_interval_returns_delta() {
        let a = sample(1_000, 500_000, 12.0);
        let b = sample(61_000, 500_000, 17.5);
        assert_eq!(compare(&a, &b, Some(500_000)), Ok(5.5));
    }

    #[test]
    fn unknown_account() {
        let a = Sample {
            scope: None,
            ..sample(1_000, 500_000, 12.0)
        };
        let b = sample(61_000, 500_000, 17.0);
        assert_eq!(compare(&a, &b, None), Err("account-unknown"));
    }

    #[test]
    fn crossed_resets() {
        let a = sample(1_000, 500_000, 12.0);
        let b = sample(61_000, 500_001, 17.0);
        assert_eq!(compare(&a, &b, None), Err("reset-boundary"));
    }

    #[test]
    fn claude_jitter_is_anchored_and_cannot_drift() {
        let a = Sample {
            provider: "claude".into(),
            ..sample(1_000, 500_000, 12.0)
        };
        let b = Sample {
            provider: "claude".into(),
            reset: Some(500_500),
            ..sample(61_000, 500_000, 17.0)
        };
        assert_eq!(compare(&a, &b, Some(500_000)), Ok(5.0));
        let drifted = Sample {
            at: 121_000,
            reset: Some(501_001),
            ..b.clone()
        };
        assert_eq!(compare(&b, &drifted, Some(500_000)), Err("reset-boundary"));
    }

    #[test]
    fn conflict_takes_priority() {
        let a = Sample {
            conflict: true,
            scope: None,
            ..sample(1_000, 500_000, 12.0)
        };
        let b = sample(61_000, 500_000, 17.0);
        assert_eq!(compare(&a, &b, None), Err("conflicting-observations"));
    }

    #[test]
    fn decreased_counter() {
        let a = sample(1_000, 500_000, 12.0);
        let b = sample(61_000, 500_000, 11.0);
        assert_eq!(compare(&a, &b, None), Err("counter-decreased"));
    }

    #[test]
    fn excessive_gap_and_extreme_timestamps_are_safe() {
        let a = sample(1_000, 1_000_000, 12.0);
        let b = sample(301_001, 1_000_000, 17.0);
        assert_eq!(compare(&a, &b, None), Err("collection-gap"));

        let low = sample(i64::MIN, i64::MAX, 1.0);
        let mut high = sample(i64::MAX, i64::MAX, 2.0);
        assert_eq!(compare(&low, &high, None), Err("reset-boundary"));
        high.at -= 1;
        assert_eq!(compare(&low, &high, None), Err("collection-gap"));
    }
}
