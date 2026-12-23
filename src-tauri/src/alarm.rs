use chrono::{Datelike, Days, Months, NaiveDateTime};

pub fn latest(at: NaiveDateTime, repeat: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    if at > now {
        return None;
    }
    match repeat {
        "none" => Some(at),
        "daily" | "weekly" => {
            let period = if repeat == "weekly" { 7 } else { 1 };
            let days = (now - at).num_days() as u64;
            at.checked_add_days(Days::new(days / period * period))
        }
        "monthly" | "yearly" => {
            let period = if repeat == "yearly" { 12 } else { 1 };
            let months = (now.year() - at.year()) as u32 * 12 + now.month() - at.month();
            let elapsed = months / period * period;
            // Always count from the original date so February does not shift later alarms.
            let candidate = at.checked_add_months(Months::new(elapsed))?;
            if candidate <= now {
                Some(candidate)
            } else {
                at.checked_add_months(Months::new(elapsed - period))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::latest;
    use chrono::{NaiveDate, NaiveDateTime};

    fn dt(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, min, 0)
            .unwrap()
    }

    #[test]
    fn none_fires_once() {
        let at = dt(2026, 3, 1, 9, 0);
        assert_eq!(latest(at, "none", dt(2026, 3, 1, 10, 0)), Some(at));
        assert_eq!(latest(at, "none", dt(2026, 12, 31, 23, 59)), Some(at));
    }

    #[test]
    fn future_alarm_is_none() {
        let at = dt(2026, 6, 15, 12, 0);
        for mode in ["none", "daily", "weekly", "monthly", "yearly"] {
            assert_eq!(latest(at, mode, dt(2026, 6, 15, 11, 59)), None, "{mode}");
        }
        // 경계: at == now는 도래한 것으로 본다.
        assert_eq!(latest(at, "none", at), Some(at));
    }

    #[test]
    fn unknown_repeat_is_none() {
        let at = dt(2026, 3, 1, 9, 0);
        for mode in ["hourly", "biweekly", "", "DAILY", "once"] {
            assert_eq!(latest(at, mode, dt(2026, 3, 2, 9, 0)), None, "{mode:?}");
        }
    }

    #[test]
    fn daily_time_passed_is_today() {
        let at = dt(2026, 1, 1, 8, 30);
        assert_eq!(
            latest(at, "daily", dt(2026, 3, 10, 8, 30)),
            Some(dt(2026, 3, 10, 8, 30))
        );
    }

    #[test]
    fn daily_time_not_passed_is_yesterday() {
        let at = dt(2026, 1, 1, 8, 30);
        assert_eq!(
            latest(at, "daily", dt(2026, 3, 10, 8, 29)),
            Some(dt(2026, 3, 9, 8, 30))
        );
        // 월·연 경계를 넘는 어제도 정상(at은 충분히 과거).
        let at_old = dt(2025, 1, 1, 8, 30);
        assert_eq!(
            latest(at_old, "daily", dt(2026, 1, 1, 7, 0)),
            Some(dt(2025, 12, 31, 8, 30))
        );
    }

    #[test]
    fn weekly_picks_most_recent_matching_weekday() {
        // at: 2026-03-02(월) 09:00. now: 2026-03-08(일) 10:00 → 직전 월요일 03-02.
        let at = dt(2026, 3, 2, 9, 0);
        assert_eq!(
            latest(at, "weekly", dt(2026, 3, 8, 10, 0)),
            Some(dt(2026, 3, 2, 9, 0))
        );
        // 같은 요일이면서 아직 시각이 안 지났으면 7일 전.
        assert_eq!(
            latest(at, "weekly", dt(2026, 3, 9, 8, 59)),
            Some(dt(2026, 3, 2, 9, 0))
        );
        // 같은 요일이면서 시각이 지났으면 그날.
        assert_eq!(
            latest(at, "weekly", dt(2026, 3, 9, 9, 0)),
            Some(dt(2026, 3, 9, 9, 0))
        );
        // 요일 차가 6일인 경우(일요일 at → 토요일 now).
        let at_sun = dt(2026, 3, 1, 23, 30);
        assert_eq!(
            latest(at_sun, "weekly", dt(2026, 3, 7, 0, 0)),
            Some(dt(2026, 3, 1, 23, 30))
        );
    }

    #[test]
    fn monthly_clamps_to_month_end() {
        // 31일 알람, 30일인 달 → 그 달 마지막 날.
        let at = dt(2026, 1, 31, 10, 0);
        assert_eq!(
            latest(at, "monthly", dt(2026, 4, 30, 23, 0)),
            Some(dt(2026, 4, 30, 10, 0))
        );
        // 28일인 해의 2월 → 28일.
        assert_eq!(
            latest(at, "monthly", dt(2026, 2, 28, 10, 0)),
            Some(dt(2026, 2, 28, 10, 0))
        );
        // 29일인 해의 2월 → 29일.
        let at_old = dt(2023, 1, 31, 10, 0);
        assert_eq!(
            latest(at_old, "monthly", dt(2024, 2, 29, 10, 0)),
            Some(dt(2024, 2, 29, 10, 0))
        );
        // 윤일 29일 알람을 윤년이 아닌 해의 2월에 → 2월 28일(이번 달),
        // 아직 안 지났으면 지난 달은 원래 일자 29일.
        let at_leap = dt(2024, 2, 29, 10, 0);
        assert_eq!(
            latest(at_leap, "monthly", dt(2026, 2, 27, 10, 0)),
            Some(dt(2026, 1, 29, 10, 0))
        );
        assert_eq!(
            latest(at_leap, "monthly", dt(2026, 2, 28, 10, 0)),
            Some(dt(2026, 2, 28, 10, 0))
        );
    }

    #[test]
    fn monthly_restores_original_day_next_month() {
        // 2월 보정(28일) 후 3월에서는 다시 원래 일자 31일.
        let at = dt(2026, 1, 31, 10, 0);
        assert_eq!(
            latest(at, "monthly", dt(2026, 3, 31, 10, 0)),
            Some(dt(2026, 3, 31, 10, 0))
        );
        // 30일 알람은 31일인 달에서 30일에 발생(원래 일자 유지).
        let at30 = dt(2026, 1, 30, 10, 0);
        assert_eq!(
            latest(at30, "monthly", dt(2026, 5, 31, 10, 0)),
            Some(dt(2026, 5, 30, 10, 0))
        );
    }

    #[test]
    fn monthly_falls_back_when_current_month_not_due() {
        // 이번 달 발생이 아직 안 지났으면 지난 달의 (보정된) 발생을 반환.
        let at = dt(2026, 1, 31, 10, 0);
        assert_eq!(
            latest(at, "monthly", dt(2026, 2, 1, 9, 0)),
            Some(dt(2026, 1, 31, 10, 0))
        );
        // 1월 → 전년 12월 경계.
        let at31 = dt(2025, 12, 31, 10, 0);
        assert_eq!(
            latest(at31, "monthly", dt(2026, 1, 1, 9, 0)),
            Some(dt(2025, 12, 31, 10, 0))
        );
    }

    #[test]
    fn monthly_long_span_returns_recent_without_looping() {
        // 수년 전 시작 알람도 최근 발생만 반환(루프 계산이 아닌 직접 계산).
        // 2026-03-31은 아직 안 지났고 직전 발생은 2월 말(보정 28일).
        let at = dt(2020, 1, 31, 10, 0);
        assert_eq!(
            latest(at, "monthly", dt(2026, 3, 10, 10, 0)),
            Some(dt(2026, 2, 28, 10, 0))
        );
        // 3월 31일이 지났으면 그날이 최근 발생.
        assert_eq!(
            latest(at, "monthly", dt(2026, 3, 31, 10, 0)),
            Some(dt(2026, 3, 31, 10, 0))
        );
    }

    #[test]
    fn yearly_handles_feb29_and_month_boundary() {
        // 윤일 알람: 윤이지 않은 해 → 2월 28일.
        let at = dt(2024, 2, 29, 10, 0);
        assert_eq!(
            latest(at, "yearly", dt(2026, 2, 28, 10, 0)),
            Some(dt(2026, 2, 28, 10, 0))
        );
        assert_eq!(
            latest(at, "yearly", dt(2026, 2, 27, 10, 0)),
            Some(dt(2025, 2, 28, 10, 0))
        );
        // 윤년이면 그해 2월 29일.
        assert_eq!(
            latest(at, "yearly", dt(2028, 3, 1, 0, 0)),
            Some(dt(2028, 2, 29, 10, 0))
        );
        // 아직 도래 안 한 해면 전년도 발생.
        assert_eq!(
            latest(dt(2020, 6, 15, 10, 0), "yearly", dt(2026, 3, 1, 10, 0)),
            Some(dt(2025, 6, 15, 10, 0))
        );
        // 12월 31일 알람, 12월 시각 전이면 전년 발생.
        let at_dec = dt(2020, 12, 31, 23, 0);
        assert_eq!(
            latest(at_dec, "yearly", dt(2026, 12, 31, 22, 59)),
            Some(dt(2025, 12, 31, 23, 0))
        );
    }

    #[test]
    fn leap_year_rule_century() {
        // 1900은 윤년이 아니다(100의 배수, 400의 배수 아님) → 2월 28일 발생.
        assert_eq!(
            latest(dt(1896, 2, 29, 10, 0), "monthly", dt(1900, 3, 1, 0, 0)),
            Some(dt(1900, 2, 28, 10, 0))
        );
        // 2000은 윤년이다(400의 배수) → 2월 29일 발생.
        assert_eq!(
            latest(dt(1996, 2, 29, 10, 0), "monthly", dt(2000, 2, 29, 10, 0)),
            Some(dt(2000, 2, 29, 10, 0))
        );
    }

    #[test]
    fn boundary_exact_occurrence_time() {
        // 발생 시각과 now가 같으면 도래한 것으로 본다.
        let at = dt(2026, 1, 31, 10, 0);
        assert_eq!(
            latest(at, "monthly", dt(2026, 2, 28, 10, 0)),
            Some(dt(2026, 2, 28, 10, 0))
        );
        let at_daily = dt(2026, 1, 1, 8, 0);
        assert_eq!(latest(at_daily, "daily", at_daily), Some(at_daily));
    }
}
