//! Hand-derived golden tests for W-01 through W-12 and mandatory edge families.

use std::fmt::Debug;

use timebase::{
    add_months, AmbiguousTime, Instant, LocalDate, LocalDateTime, LocalTime, LocalTimeResolution,
    MonthClamp, NonexistentTime, TimeZoneDatabase,
};
use windows::{
    billing_cycle, calendar_month, calendar_period, calendar_week, classify_obligation,
    finalization_deadline, first_use, n_of_m_service_days, nested, rolling_calendar, rolling_fixed,
    service_day, set_date, CalendarContext, CalendarPeriod, CalendarUnit, FirstUseAction,
    FirstUseExpiry, FirstUseState, ObligationDisposition, OccupancyCertificate, StraddleRule,
    Weekday, Window, WindowError, WindowExtensions,
};

fn ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("unexpected error: {error:?}"),
    }
}

fn instant(text: &str) -> Instant {
    ok(Instant::parse_rfc3339(text))
}

fn value<'a>(fixture: &'a str, key: &str) -> &'a str {
    for line in fixture.lines() {
        if let Some((candidate, result)) = line.split_once('=') {
            if candidate == key {
                return result;
            }
        }
    }
    panic!("missing fixture key {key}")
}

fn expected_instant(fixture: &str, key: &str) -> Instant {
    instant(value(fixture, key))
}

fn parse_date(text: &str) -> LocalDate {
    let mut parts = text.split('-');
    let Some(year) = parts.next().and_then(|part| part.parse::<i32>().ok()) else {
        panic!("invalid fixture year");
    };
    let Some(month) = parts.next().and_then(|part| part.parse::<u8>().ok()) else {
        panic!("invalid fixture month");
    };
    let Some(day) = parts.next().and_then(|part| part.parse::<u8>().ok()) else {
        panic!("invalid fixture day");
    };
    assert!(parts.next().is_none());
    ok(LocalDate::new(year, month, day))
}

fn context(zone: &str) -> CalendarContext {
    ok(CalendarContext::new(
        ok(TimeZoneDatabase::load("2026a")),
        zone,
        LocalTimeResolution::new(AmbiguousTime::Earlier, NonexistentTime::ShiftForward),
    ))
}

fn assert_window(fixture: &str, window: Window) {
    assert_eq!(window.start(), expected_instant(fixture, "start"));
    assert_eq!(window.end(), expected_instant(fixture, "end"));
}

#[test]
fn golden_w01_service_day() {
    let fixture = include_str!("golden/W-01.txt");
    let window = ok(service_day(
        &context("Europe/Helsinki"),
        instant("2026-03-29T12:00:00Z"),
        LocalTime::MIDNIGHT,
    ));
    assert_window(fixture, window);
    assert_eq!(
        ok(window.duration_seconds()).to_string(),
        value(fixture, "duration_seconds")
    );
}

#[test]
fn golden_w02_calendar_week() {
    let fixture = include_str!("golden/W-02.txt");
    assert_window(
        fixture,
        ok(calendar_week(
            &context("Europe/Helsinki"),
            instant("2026-07-15T12:00:00Z"),
            Weekday::Monday,
        )),
    );
}

#[test]
fn golden_w03_calendar_month() {
    let fixture = include_str!("golden/W-03.txt");
    assert_window(
        fixture,
        ok(calendar_month(
            &context("Europe/Helsinki"),
            instant("2026-07-15T12:00:00Z"),
        )),
    );
}

#[test]
fn golden_w04_calendar_year() {
    let fixture = include_str!("golden/W-04.txt");
    assert_window(
        fixture,
        ok(calendar_period(
            &context("Europe/Helsinki"),
            instant("2026-07-15T12:00:00Z"),
            CalendarPeriod::Year,
        )),
    );
}

#[test]
fn golden_w05_rolling_fixed() {
    let fixture = include_str!("golden/W-05.txt");
    let evaluation = ok(rolling_fixed(
        instant("2026-07-17T12:00:00Z"),
        86_400,
        ok(OccupancyCertificate::new(2)),
        &[],
    ));
    assert_eq!(
        evaluation.window.lower_exclusive(),
        expected_instant(fixture, "lower_exclusive")
    );
    assert_eq!(
        evaluation.window.upper_inclusive(),
        expected_instant(fixture, "upper_inclusive")
    );
}

#[test]
fn golden_w06_first_use_expiry_modes() {
    let fixture = include_str!("golden/W-06.txt");
    let anchor = instant("2026-07-01T00:00:00Z");
    let at = instant("2026-07-03T12:00:00Z");
    let state = FirstUseState {
        original_anchor: Some(anchor),
        active_anchor: Some(anchor),
    };
    let cases = [
        (
            "restart_on_next_use",
            FirstUseExpiry::RestartOnNextUse,
            FirstUseAction::EligibleUse,
        ),
        (
            "tile_from_anchor",
            FirstUseExpiry::TileFromAnchor,
            FirstUseAction::Observe,
        ),
        (
            "dormant_activate",
            FirstUseExpiry::Dormant,
            FirstUseAction::Activate,
        ),
    ];
    for (key, expiry, action) in cases {
        let evaluation = ok(first_use(state, at, 86_400, expiry, action));
        let Some(window) = evaluation.window else {
            panic!("fixture expects an active first-use window");
        };
        let Some((start, end)) = value(fixture, key).split_once('/') else {
            panic!("invalid first-use fixture bounds");
        };
        assert_eq!(window.start(), instant(start));
        assert_eq!(window.end(), instant(end));
    }
    let dormant = ok(first_use(
        state,
        at,
        86_400,
        FirstUseExpiry::Dormant,
        FirstUseAction::Observe,
    ));
    assert_eq!(dormant.window, None);
    assert_eq!(value(fixture, "dormant_observe"), "none");
    let dormant_initial = ok(first_use(
        FirstUseState::default(),
        at,
        86_400,
        FirstUseExpiry::Dormant,
        FirstUseAction::EligibleUse,
    ));
    let Some(initial_window) = dormant_initial.window else {
        panic!("initial eligible use must open dormant mode");
    };
    let Some((start, end)) = value(fixture, "dormant_initial_eligible").split_once('/') else {
        panic!("invalid initial dormant fixture bounds");
    };
    assert_eq!(initial_window.start(), instant(start));
    assert_eq!(initial_window.end(), instant(end));
}

#[test]
fn golden_w07_set_date() {
    let fixture = include_str!("golden/W-07.txt");
    let epoch = LocalDateTime::new(ok(LocalDate::new(2026, 1, 31)), LocalTime::MIDNIGHT);
    assert_window(
        fixture,
        ok(set_date(
            &context("Etc/UTC"),
            instant("2026-02-20T00:00:00Z"),
            epoch,
            1,
            MonthClamp::ClampToLastDay,
        )),
    );
}

#[test]
fn golden_w08_billing_cycle() {
    let fixture = include_str!("golden/W-08.txt");
    assert_window(
        fixture,
        ok(billing_cycle(
            instant("2026-07-17T00:00:00Z"),
            &[
                instant("2026-07-01T00:00:00Z"),
                instant("2026-08-01T00:00:00Z"),
            ],
        )),
    );
}

#[test]
fn golden_w09_n_of_m() {
    let fixture = include_str!("golden/W-09.txt");
    let events = [
        "2026-07-11T01:00:00Z",
        "2026-07-12T01:00:00Z",
        "2026-07-13T01:00:00Z",
        "2026-07-14T01:00:00Z",
        "2026-07-15T01:00:00Z",
        "2026-07-16T01:00:00Z",
        "2026-07-17T01:00:00Z",
        "2026-07-17T02:00:00Z",
    ]
    .map(instant);
    let evaluation = ok(n_of_m_service_days(
        &context("Etc/UTC"),
        instant("2026-07-17T12:00:00Z"),
        LocalTime::MIDNIGHT,
        8,
        7,
        ok(OccupancyCertificate::new(8)),
        &events,
    ));
    assert_window(fixture, evaluation.window);
    assert_eq!(
        evaluation.eligible_count.to_string(),
        value(fixture, "eligible_count")
    );
    assert_eq!(
        evaluation.threshold_reached.to_string(),
        value(fixture, "threshold_reached")
    );
}

#[test]
fn golden_w10_nested() {
    let fixture = include_str!("golden/W-10.txt");
    let parse_window = |key: &str| {
        let Some((start, end)) = value(fixture, key).split_once('/') else {
            panic!("invalid nested fixture bounds");
        };
        ok(Window::new(instant(start), instant(end)))
    };
    let parent = parse_window("parent");
    let child = parse_window("child");
    let result = ok(nested(parent, child));
    assert_eq!(result.parent, parent);
    assert_eq!(result.child, child);
}

#[test]
fn golden_w11_rolling_calendar() {
    let fixture = include_str!("golden/W-11.txt");
    let evaluation = ok(rolling_calendar(
        &context("Etc/UTC"),
        instant("2026-03-31T12:00:00Z"),
        1,
        CalendarUnit::Month,
        MonthClamp::ClampToLastDay,
        ok(OccupancyCertificate::new(1)),
        &[],
    ));
    assert_eq!(
        evaluation.window.lower_exclusive(),
        expected_instant(fixture, "lower_exclusive")
    );
    assert_eq!(
        evaluation.window.upper_inclusive(),
        expected_instant(fixture, "upper_inclusive")
    );
}

#[test]
fn golden_w12_grace_lateness_and_split() {
    let fixture = include_str!("golden/W-12.txt");
    let base = ok(Window::new(
        instant("2026-07-01T00:00:00Z"),
        instant("2026-07-02T00:00:00Z"),
    ));
    let obligation = ok(Window::new(
        instant("2026-07-01T23:30:00Z"),
        instant("2026-07-02T00:30:00Z"),
    ));
    let start = WindowExtensions::new(3_600, 86_400, StraddleRule::ObligationStart);
    assert_eq!(
        ok(classify_obligation(base, obligation, start)),
        ObligationDisposition::InsideGrace
    );
    assert_eq!(value(fixture, "governing"), "inside_grace");
    let split = WindowExtensions::new(3_600, 86_400, StraddleRule::Split);
    assert_eq!(
        ok(classify_obligation(base, obligation, split)),
        ObligationDisposition::SplitAt(expected_instant(fixture, "split_at"))
    );
    assert_eq!(
        ok(finalization_deadline(base, start)),
        expected_instant(fixture, "finalization_deadline")
    );
    let end_rule = WindowExtensions::new(0, 0, StraddleRule::ObligationEnd);
    let end_at_start = ok(Window::new(instant("2026-06-30T23:30:00Z"), base.start()));
    assert_eq!(
        ok(classify_obligation(base, end_at_start, end_rule)),
        ObligationDisposition::Inside
    );
    assert_eq!(value(fixture, "obligation_end_at_start"), "inside");
    let end_at_end = ok(Window::new(instant("2026-07-01T23:30:00Z"), base.end()));
    assert_eq!(
        ok(classify_obligation(base, end_at_end, end_rule)),
        ObligationDisposition::Outside
    );
    assert_eq!(value(fixture, "obligation_end_at_end"), "outside");
}

#[test]
fn conformance_edge_dst_service_days() {
    let fixture = include_str!("golden/CF-EDGE-DST.txt");
    let context = context("Europe/Helsinki");
    for (prefix, at) in [
        ("spring", "2026-03-29T12:00:00Z"),
        ("fall", "2026-10-25T12:00:00Z"),
    ] {
        let window = ok(service_day(&context, instant(at), LocalTime::MIDNIGHT));
        assert_eq!(
            window.start(),
            expected_instant(fixture, &format!("{prefix}_start"))
        );
        assert_eq!(
            window.end(),
            expected_instant(fixture, &format!("{prefix}_end"))
        );
        assert_eq!(
            ok(window.duration_seconds()).to_string(),
            value(fixture, &format!("{prefix}_seconds"))
        );
    }
}

#[test]
fn conformance_edge_dst_anchored_windows() {
    let fixture = include_str!("golden/CF-EDGE-DST.txt");
    let context = context("Europe/Helsinki");
    let transition_time = ok(LocalTime::new(3, 30, 0));
    let epoch = LocalDateTime::new(ok(LocalDate::new(2026, 1, 29)), transition_time);
    let recurring = ok(set_date(
        &context,
        instant("2026-04-01T00:00:00Z"),
        epoch,
        1,
        MonthClamp::ClampToLastDay,
    ));
    assert_eq!(
        recurring.start(),
        expected_instant(fixture, "w07_nonexistent_start")
    );
    let reject_context = ok(CalendarContext::new(
        ok(TimeZoneDatabase::load("2026a")),
        "Europe/Helsinki",
        LocalTimeResolution::REJECT,
    ));
    assert_eq!(
        set_date(
            &reject_context,
            instant("2026-04-01T00:00:00Z"),
            epoch,
            1,
            MonthClamp::ClampToLastDay,
        ),
        Err(WindowError::Time(timebase::TimeError::NonexistentLocalTime))
    );

    let count = ok(n_of_m_service_days(
        &context,
        instant("2026-03-29T12:00:00Z"),
        transition_time,
        1,
        1,
        ok(OccupancyCertificate::new(1)),
        &[],
    ));
    assert_eq!(
        count.window.start(),
        expected_instant(fixture, "w09_nonexistent_start")
    );
    assert_eq!(
        count.window.end(),
        expected_instant(fixture, "w09_nonexistent_end")
    );
    assert_eq!(
        n_of_m_service_days(
            &reject_context,
            instant("2026-03-29T12:00:00Z"),
            transition_time,
            1,
            1,
            ok(OccupancyCertificate::new(1)),
            &[],
        ),
        Err(WindowError::Time(timebase::TimeError::NonexistentLocalTime))
    );
}

#[test]
fn conformance_edge_dst_rolling_calendar() {
    let fixture = include_str!("golden/CF-EDGE-DST.txt");
    let context = context("Europe/Helsinki");
    let nonexistent = ok(rolling_calendar(
        &context,
        instant("2026-04-29T00:30:00Z"),
        1,
        CalendarUnit::Month,
        MonthClamp::ClampToLastDay,
        ok(OccupancyCertificate::new(1)),
        &[],
    ));
    assert_eq!(
        nonexistent.window.lower_exclusive(),
        expected_instant(fixture, "w11_nonexistent_lower")
    );

    for (ambiguity, key) in [
        (AmbiguousTime::Earlier, "w11_ambiguous_earlier_lower"),
        (AmbiguousTime::Later, "w11_ambiguous_later_lower"),
    ] {
        let ambiguous_context = ok(CalendarContext::new(
            ok(TimeZoneDatabase::load("2026a")),
            "Europe/Helsinki",
            LocalTimeResolution::new(ambiguity, NonexistentTime::ShiftForward),
        ));
        let evaluation = ok(rolling_calendar(
            &ambiguous_context,
            instant("2026-11-25T01:30:00Z"),
            1,
            CalendarUnit::Month,
            MonthClamp::ClampToLastDay,
            ok(OccupancyCertificate::new(1)),
            &[],
        ));
        assert_eq!(
            evaluation.window.lower_exclusive(),
            expected_instant(fixture, key)
        );
    }
    let reject_context = ok(CalendarContext::new(
        ok(TimeZoneDatabase::load("2026a")),
        "Europe/Helsinki",
        LocalTimeResolution::REJECT,
    ));
    assert_eq!(
        rolling_calendar(
            &reject_context,
            instant("2026-11-25T01:30:00Z"),
            1,
            CalendarUnit::Month,
            MonthClamp::ClampToLastDay,
            ok(OccupancyCertificate::new(1)),
            &[],
        ),
        Err(WindowError::Time(timebase::TimeError::AmbiguousLocalTime))
    );
}

#[test]
fn conformance_edge_month_clamp() {
    let fixture = include_str!("golden/CF-EDGE-MONTHCLAMP.txt");
    for (year, clamp_key, overflow_key) in [
        (2026, "clamp_2026", "overflow_2026"),
        (2028, "clamp_leap", "overflow_leap"),
    ] {
        let january = ok(LocalDate::new(year, 1, 31));
        assert_eq!(
            ok(add_months(january, 1, MonthClamp::ClampToLastDay)),
            parse_date(value(fixture, clamp_key))
        );
        assert_eq!(
            ok(add_months(january, 1, MonthClamp::OverflowToNext)),
            parse_date(value(fixture, overflow_key))
        );
    }
}
