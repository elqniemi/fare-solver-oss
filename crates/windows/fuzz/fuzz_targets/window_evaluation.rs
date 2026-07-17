#![no_main]

use libfuzzer_sys::fuzz_target;
use timebase::{
    AmbiguousTime, Instant, LocalDate, LocalDateTime, LocalTime, LocalTimeResolution, MonthClamp,
    NonexistentTime, TimeZoneDatabase, UtcOffset,
};
use windows::{
    calendar_month, calendar_period, calendar_week, classify_obligation, first_use,
    n_of_m_service_days, rolling_calendar, rolling_fixed, service_day, set_date, CalendarContext,
    CalendarPeriod, CalendarUnit, FirstUseAction, FirstUseExpiry, FirstUseState,
    OccupancyCertificate, StraddleRule, Weekday, Window, WindowExtensions,
};

fn offset() -> Option<UtcOffset> {
    UtcOffset::from_seconds(0).ok()
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 8 {
        return;
    }
    let Some(offset) = offset() else {
        return;
    };
    let seconds = 1_767_225_600_i64
        + i64::from(u32::from_le_bytes([data[0], data[1], data[2], data[3]])) % (365 * 86_400);
    let at = Instant::from_unix_seconds(seconds, offset);
    let duration = u64::from(u16::from_le_bytes([data[4], data[5]])) + 1;
    let max_events = usize::from(data[6] % 32) + 1;
    let Ok(certificate) = OccupancyCertificate::new(max_events) else {
        return;
    };
    let mut events = Vec::new();
    for (index, byte) in data[8..].iter().take(40).enumerate() {
        let displacement = i64::from(*byte) * 60 - i64::try_from(index).unwrap_or(0) * 30;
        events.push(Instant::from_unix_seconds(seconds - displacement, offset));
    }
    let _ = rolling_fixed(at, duration, certificate, &events);

    let anchor = Instant::from_unix_seconds(seconds - i64::from(data[7]) * 86_400, offset);
    let state = FirstUseState {
        original_anchor: Some(anchor),
        active_anchor: Some(anchor),
    };
    let expiry = match data[6] % 3 {
        0 => FirstUseExpiry::RestartOnNextUse,
        1 => FirstUseExpiry::TileFromAnchor,
        _ => FirstUseExpiry::Dormant,
    };
    let action = match data[7] % 3 {
        0 => FirstUseAction::Observe,
        1 => FirstUseAction::EligibleUse,
        _ => FirstUseAction::Activate,
    };
    let _ = first_use(state, at, duration, expiry, action);

    let Ok(tzdb) = TimeZoneDatabase::load(if data[0] & 1 == 0 { "2024a" } else { "2026a" }) else {
        return;
    };
    let zone = match data[1] % 3 {
        0 => "Etc/UTC",
        1 => "Europe/Helsinki",
        _ => "America/New_York",
    };
    let resolution = LocalTimeResolution::new(
        if data[2] & 1 == 0 {
            AmbiguousTime::Earlier
        } else {
            AmbiguousTime::Later
        },
        if data[3] & 1 == 0 {
            NonexistentTime::ShiftForward
        } else {
            NonexistentTime::ShiftBackward
        },
    );
    let Ok(context) = CalendarContext::new(tzdb, zone, resolution) else {
        return;
    };
    let hour = data[4] % 24;
    let minute = data[5] % 60;
    let Ok(start_time) = LocalTime::new(hour, minute, 0) else {
        return;
    };
    let _ = service_day(&context, at, start_time);
    let weekdays = [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ];
    let _ = calendar_week(&context, at, weekdays[usize::from(data[6] % 7)]);
    let _ = calendar_month(&context, at);
    let _ = calendar_period(
        &context,
        at,
        if data[7] & 1 == 0 {
            CalendarPeriod::Quarter
        } else {
            CalendarPeriod::Year
        },
    );

    let year = 2020 + i32::from(data[0] % 20);
    let month = data[1] % 12 + 1;
    let day = data[2] % 28 + 1;
    let Ok(epoch_date) = LocalDate::new(year, month, day) else {
        return;
    };
    let epoch = LocalDateTime::new(epoch_date, start_time);
    let clamp = if data[3] & 1 == 0 {
        MonthClamp::ClampToLastDay
    } else {
        MonthClamp::OverflowToNext
    };
    let _ = set_date(&context, at, epoch, u32::from(data[4] % 24) + 1, clamp);
    let _ = rolling_calendar(
        &context,
        at,
        u32::from(data[5] % 24) + 1,
        if data[6] & 1 == 0 {
            CalendarUnit::Month
        } else {
            CalendarUnit::Year
        },
        clamp,
        certificate,
        &events,
    );
    let _ = n_of_m_service_days(
        &context,
        at,
        start_time,
        usize::from(data[6] % 16) + 1,
        u32::from(data[7] % 31) + 1,
        certificate,
        &events,
    );

    let end = Instant::from_unix_seconds(seconds + i64::from(data[4]) + 1, offset);
    if let Ok(base) = Window::new(anchor, at) {
        if let Ok(obligation) = Window::new(at, end) {
            let rule = match data[5] % 3 {
                0 => StraddleRule::ObligationStart,
                1 => StraddleRule::ObligationEnd,
                _ => StraddleRule::Split,
            };
            let extensions =
                WindowExtensions::new(u64::from(data[6]) * 60, u64::from(data[7]) * 60, rule);
            let _ = classify_obligation(base, obligation, extensions);
        }
    }
});
