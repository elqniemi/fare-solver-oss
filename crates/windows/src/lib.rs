//! Pure window-boundary evaluation for W-01..W-12.
//!
//! Inputs supply all time and policy context. The crate performs no I/O and never reads an OS
//! timezone database.

#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt::{self, Display, Formatter};

use timebase::{
    add_months, Instant, LocalDate, LocalDateTime, LocalTime, LocalTimeResolution, MonthClamp,
    ServiceDayCalendar, TimeError, TimeZoneDatabase, UtcOffset,
};

const NANOS_PER_SECOND: i128 = 1_000_000_000;

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Typed failures from exact window evaluation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WindowError {
    /// A timebase operation failed.
    Time(TimeError),
    /// A duration, count, or period that must be positive was zero.
    ZeroValue,
    /// A half-open interval does not have a strictly increasing end.
    InvalidInterval,
    /// Checked integer arithmetic overflowed.
    ArithmeticOverflow,
    /// W-06 state has an active interval without its required original anchor.
    MissingAnchor,
    /// W-06 active anchor precedes its immutable original anchor.
    InvalidFirstUseState,
    /// The evaluation instant precedes the immutable original anchor.
    BeforeAnchor,
    /// Billing-cycle boundaries were not strictly increasing or did not enclose the instant.
    InvalidBillingBoundaries,
    /// A nested child interval is not wholly contained in its parent.
    ChildOutsideParent,
    /// Eligible events exceeded the compiler-certified occupancy bound.
    OccupancyExceeded {
        /// Maximum number of events certified at policy compilation.
        certified: usize,
        /// Exact number of eligible events found at evaluation.
        actual: usize,
    },
}

impl Display for WindowError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Time(error) => write!(formatter, "time evaluation failed: {error}"),
            Self::ZeroValue => formatter.write_str("value must be positive"),
            Self::InvalidInterval => formatter.write_str("interval must have start before end"),
            Self::ArithmeticOverflow => formatter.write_str("window arithmetic overflowed"),
            Self::MissingAnchor => formatter.write_str("active window requires original anchor"),
            Self::InvalidFirstUseState => {
                formatter.write_str("active anchor precedes original anchor")
            }
            Self::BeforeAnchor => formatter.write_str("instant precedes original anchor"),
            Self::InvalidBillingBoundaries => {
                formatter.write_str("billing boundaries are invalid or do not enclose instant")
            }
            Self::ChildOutsideParent => formatter.write_str("child window is outside parent"),
            Self::OccupancyExceeded { certified, actual } => write!(
                formatter,
                "eligible event count {actual} exceeds certified bound {certified}"
            ),
        }
    }
}

impl Error for WindowError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Time(error) => Some(error),
            _ => None,
        }
    }
}

impl From<TimeError> for WindowError {
    fn from(error: TimeError) -> Self {
        Self::Time(error)
    }
}

/// A validated half-open interval `[start, end)`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    start: Instant,
    end: Instant,
}

impl Window {
    /// Construct a strictly increasing interval.
    ///
    /// # Errors
    ///
    /// Returns [`WindowError::InvalidInterval`] unless `start < end`.
    pub fn new(start: Instant, end: Instant) -> Result<Self, WindowError> {
        if start < end {
            Ok(Self { start, end })
        } else {
            Err(WindowError::InvalidInterval)
        }
    }

    /// Inclusive start instant.
    #[must_use]
    pub const fn start(self) -> Instant {
        self.start
    }

    /// Exclusive end instant.
    #[must_use]
    pub const fn end(self) -> Instant {
        self.end
    }

    /// Whether the instant belongs to this half-open interval.
    #[must_use]
    pub fn contains(self, instant: Instant) -> bool {
        self.start <= instant && instant < self.end
    }

    /// Exact duration in integral seconds.
    ///
    /// # Errors
    ///
    /// Returns a typed error for fractional-second durations or overflow.
    pub fn duration_seconds(self) -> Result<i64, WindowError> {
        let nanos = instant_nanos(self.end)
            .checked_sub(instant_nanos(self.start))
            .ok_or(WindowError::ArithmeticOverflow)?;
        if nanos % NANOS_PER_SECOND != 0 {
            return Err(WindowError::Time(TimeError::NonIntegralSecondDuration));
        }
        i64::try_from(nanos / NANOS_PER_SECOND).map_err(|_| WindowError::ArithmeticOverflow)
    }
}

/// Explicit timezone inputs shared by calendar window families.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CalendarContext {
    tzdb: TimeZoneDatabase,
    zone: String,
    resolution: LocalTimeResolution,
}

impl CalendarContext {
    /// Construct calendar context and verify that the zone exists in the selected tzdb.
    ///
    /// # Errors
    ///
    /// Returns a typed time error for an unknown zone.
    pub fn new(
        tzdb: TimeZoneDatabase,
        zone: impl Into<String>,
        resolution: LocalTimeResolution,
    ) -> Result<Self, WindowError> {
        let zone = zone.into();
        let probe = Instant::from_unix_seconds(0, utc()?);
        tzdb.instant_to_local(&zone, probe)?;
        Ok(Self {
            tzdb,
            zone,
            resolution,
        })
    }

    fn local(&self, instant: Instant) -> Result<LocalDateTime, WindowError> {
        self.tzdb
            .instant_to_local(&self.zone, instant)
            .map_err(Into::into)
    }

    fn instant(&self, local: LocalDateTime) -> Result<Instant, WindowError> {
        self.tzdb
            .local_to_instant(&self.zone, local, self.resolution)
            .map_err(Into::into)
    }
}

/// Policy-declared first weekday for W-02.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Weekday {
    /// Monday.
    Monday,
    /// Tuesday.
    Tuesday,
    /// Wednesday.
    Wednesday,
    /// Thursday.
    Thursday,
    /// Friday.
    Friday,
    /// Saturday.
    Saturday,
    /// Sunday.
    Sunday,
}

impl Weekday {
    const fn index(self) -> i64 {
        match self {
            Self::Monday => 0,
            Self::Tuesday => 1,
            Self::Wednesday => 2,
            Self::Thursday => 3,
            Self::Friday => 4,
            Self::Saturday => 5,
            Self::Sunday => 6,
        }
    }
}

/// Calendar-aligned W-04 period.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalendarPeriod {
    /// Three calendar months, aligned to January/April/July/October.
    Quarter,
    /// One calendar year, aligned to January 1.
    Year,
}

/// Evaluate W-01 for the service day containing `at`.
///
/// # Errors
///
/// Returns typed timezone, transition, calendar, or arithmetic failures.
pub fn service_day(
    context: &CalendarContext,
    at: Instant,
    start_time: LocalTime,
) -> Result<Window, WindowError> {
    let calendar = ServiceDayCalendar::new(
        context.tzdb,
        context.zone.clone(),
        start_time,
        context.resolution,
    )?;
    let interval = calendar.bounds(calendar.service_date_at(at)?)?;
    Window::new(interval.start, interval.end)
}

/// Evaluate W-02 for the calendar week containing `at`.
///
/// # Errors
///
/// Returns typed timezone, transition, calendar, or arithmetic failures.
pub fn calendar_week(
    context: &CalendarContext,
    at: Instant,
    week_start: Weekday,
) -> Result<Window, WindowError> {
    let date = context.local(at)?.date();
    let distance = (weekday_index(date)? - week_start.index()).rem_euclid(7);
    let start_date = add_days(date, -distance)?;
    local_date_window(context, start_date, add_days(start_date, 7)?)
}

/// Evaluate W-03 for the calendar month containing `at`.
///
/// # Errors
///
/// Returns typed timezone, transition, calendar, or arithmetic failures.
pub fn calendar_month(context: &CalendarContext, at: Instant) -> Result<Window, WindowError> {
    let local = context.local(at)?;
    let start = LocalDate::new(local.date().year(), local.date().month(), 1)?;
    let end = add_months(start, 1, MonthClamp::ClampToLastDay)?;
    local_date_window(context, start, end)
}

/// Evaluate W-04 for the aligned quarter or year containing `at`.
///
/// # Errors
///
/// Returns typed timezone, transition, calendar, or arithmetic failures.
pub fn calendar_period(
    context: &CalendarContext,
    at: Instant,
    period: CalendarPeriod,
) -> Result<Window, WindowError> {
    let local = context.local(at)?;
    let (start_month, months) = match period {
        CalendarPeriod::Quarter => (((local.date().month() - 1) / 3) * 3 + 1, 3),
        CalendarPeriod::Year => (1, 12),
    };
    let start = LocalDate::new(local.date().year(), start_month, 1)?;
    let end = add_months(start, months, MonthClamp::ClampToLastDay)?;
    local_date_window(context, start, end)
}

/// A rolling interval with exact `(lower, upper]` membership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RollingWindow {
    lower: Instant,
    upper: Instant,
}

impl RollingWindow {
    /// Exclusive lower endpoint.
    #[must_use]
    pub const fn lower_exclusive(self) -> Instant {
        self.lower
    }

    /// Inclusive upper endpoint.
    #[must_use]
    pub const fn upper_inclusive(self) -> Instant {
        self.upper
    }

    /// Whether an event belongs to `(lower, upper]`.
    #[must_use]
    pub fn contains(self, event: Instant) -> bool {
        self.lower < event && event <= self.upper
    }
}

/// Compiler-provided maximum eligible-event occupancy for rolling evaluation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OccupancyCertificate {
    max_eligible_events: usize,
}

impl OccupancyCertificate {
    /// Construct a positive occupancy certificate.
    ///
    /// # Errors
    ///
    /// Returns [`WindowError::ZeroValue`] for a zero bound.
    pub const fn new(max_eligible_events: usize) -> Result<Self, WindowError> {
        if max_eligible_events == 0 {
            Err(WindowError::ZeroValue)
        } else {
            Ok(Self {
                max_eligible_events,
            })
        }
    }

    /// Certified maximum eligible events.
    #[must_use]
    pub const fn max_eligible_events(self) -> usize {
        self.max_eligible_events
    }
}

/// A rolling window paired with its exact eligible-event count.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RollingEvaluation {
    /// Exact rolling interval.
    pub window: RollingWindow,
    /// Number of supplied eligible events in the interval.
    pub eligible_count: usize,
}

/// Evaluate W-05 and enforce its occupancy certificate.
///
/// # Errors
///
/// Returns typed zero-duration, arithmetic, or occupancy failures.
pub fn rolling_fixed(
    at: Instant,
    duration_seconds: u64,
    certificate: OccupancyCertificate,
    eligible_events: &[Instant],
) -> Result<RollingEvaluation, WindowError> {
    let seconds = positive_seconds(duration_seconds)?;
    let window = RollingWindow {
        lower: shift_seconds(at, -seconds)?,
        upper: at,
    };
    certified_count(window, certificate, eligible_events).map(|eligible_count| RollingEvaluation {
        window,
        eligible_count,
    })
}

/// W-06 behavior after the initial fixed-duration interval expires.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FirstUseExpiry {
    /// The next eligible use opens a fresh interval.
    RestartOnNextUse,
    /// Fixed intervals tile continuously from the immutable original anchor.
    TileFromAnchor,
    /// The window remains closed until an explicit activation.
    Dormant,
}

/// Event presented to the W-06 state transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FirstUseAction {
    /// Inspect state without opening a window.
    Observe,
    /// An ordinary eligible use, which can start or restart applicable modes.
    EligibleUse,
    /// Explicitly establish a new first-use anchor, including dormant mode.
    Activate,
}

/// Explicit W-06 state retained by the caller.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FirstUseState {
    /// Immutable anchor used for tiling.
    pub original_anchor: Option<Instant>,
    /// Anchor of the currently active fixed interval.
    pub active_anchor: Option<Instant>,
}

/// Result of one W-06 transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FirstUseEvaluation {
    /// State to retain for the next evaluation.
    pub state: FirstUseState,
    /// Active interval, or `None` while closed.
    pub window: Option<Window>,
}

/// Evaluate one W-06 state transition.
///
/// # Errors
///
/// Returns typed zero-duration, missing-anchor, ordering, or arithmetic failures.
pub fn first_use(
    mut state: FirstUseState,
    at: Instant,
    duration_seconds: u64,
    expiry: FirstUseExpiry,
    action: FirstUseAction,
) -> Result<FirstUseEvaluation, WindowError> {
    let duration = positive_seconds(duration_seconds)?;
    if state.original_anchor.is_none() && state.active_anchor.is_some() {
        return Err(WindowError::MissingAnchor);
    }
    if let Some(original_anchor) = state.original_anchor {
        if at < original_anchor {
            return Err(WindowError::BeforeAnchor);
        }
        if state
            .active_anchor
            .is_some_and(|active_anchor| active_anchor < original_anchor)
        {
            return Err(WindowError::InvalidFirstUseState);
        }
    }
    let opens_initial = matches!(
        action,
        FirstUseAction::EligibleUse | FirstUseAction::Activate
    );
    if state.original_anchor.is_none() && opens_initial {
        state.original_anchor = Some(at);
        state.active_anchor = Some(at);
    }
    match expiry {
        FirstUseExpiry::TileFromAnchor => {
            let Some(anchor) = state.original_anchor else {
                return Ok(FirstUseEvaluation {
                    state,
                    window: None,
                });
            };
            if at < anchor {
                return Err(WindowError::BeforeAnchor);
            }
            let elapsed = instant_nanos(at)
                .checked_sub(instant_nanos(anchor))
                .ok_or(WindowError::ArithmeticOverflow)?;
            let tile_nanos = i128::from(duration)
                .checked_mul(NANOS_PER_SECOND)
                .ok_or(WindowError::ArithmeticOverflow)?;
            let tile = elapsed / tile_nanos;
            let tile_seconds = tile
                .checked_mul(i128::from(duration))
                .ok_or(WindowError::ArithmeticOverflow)?;
            let tile_seconds =
                i64::try_from(tile_seconds).map_err(|_| WindowError::ArithmeticOverflow)?;
            let start = shift_seconds(anchor, tile_seconds)?;
            let window = fixed_window(start, duration)?;
            state.active_anchor = Some(start);
            Ok(FirstUseEvaluation {
                state,
                window: Some(window),
            })
        }
        FirstUseExpiry::RestartOnNextUse | FirstUseExpiry::Dormant => {
            let current = state
                .active_anchor
                .map(|anchor| fixed_window(anchor, duration));
            if let Some(window) = current.transpose()? {
                if window.contains(at) {
                    return Ok(FirstUseEvaluation {
                        state,
                        window: Some(window),
                    });
                }
                if at < window.start() {
                    return Err(WindowError::BeforeAnchor);
                }
            }
            state.active_anchor = None;
            let opens = match expiry {
                FirstUseExpiry::RestartOnNextUse => matches!(
                    action,
                    FirstUseAction::EligibleUse | FirstUseAction::Activate
                ),
                FirstUseExpiry::Dormant => matches!(action, FirstUseAction::Activate),
                FirstUseExpiry::TileFromAnchor => false,
            };
            let window = if opens {
                if state.original_anchor.is_none() {
                    state.original_anchor = Some(at);
                }
                state.active_anchor = Some(at);
                Some(fixed_window(at, duration)?)
            } else {
                None
            };
            Ok(FirstUseEvaluation { state, window })
        }
    }
}

/// Evaluate W-07 for a recurring local epoch and positive month period.
///
/// Each recurrence is computed directly from `epoch`, avoiding drift after a clamped month.
///
/// # Errors
///
/// Returns typed zero-period, timezone, transition, calendar, or arithmetic failures.
pub fn set_date(
    context: &CalendarContext,
    at: Instant,
    epoch: LocalDateTime,
    period_months: u32,
    clamping: MonthClamp,
) -> Result<Window, WindowError> {
    if period_months == 0 {
        return Err(WindowError::ZeroValue);
    }
    let local_at = context.local(at)?;
    let at_index = month_index(local_at.date())?;
    let epoch_index = month_index(epoch.date())?;
    let period = i64::from(period_months);
    let mut recurrence = at_index
        .checked_sub(epoch_index)
        .ok_or(WindowError::ArithmeticOverflow)?
        .div_euclid(period);
    let mut start = recurrence_instant(context, epoch, recurrence, period, clamping)?;
    while start > at {
        recurrence = recurrence
            .checked_sub(1)
            .ok_or(WindowError::ArithmeticOverflow)?;
        start = recurrence_instant(context, epoch, recurrence, period, clamping)?;
    }
    let mut next_recurrence = recurrence
        .checked_add(1)
        .ok_or(WindowError::ArithmeticOverflow)?;
    let mut next = recurrence_instant(context, epoch, next_recurrence, period, clamping)?;
    while next <= at {
        recurrence = recurrence
            .checked_add(1)
            .ok_or(WindowError::ArithmeticOverflow)?;
        start = next;
        next_recurrence = recurrence
            .checked_add(1)
            .ok_or(WindowError::ArithmeticOverflow)?;
        next = recurrence_instant(context, epoch, next_recurrence, period, clamping)?;
    }
    Window::new(start, next)
}

/// Evaluate W-08 using explicit account billing boundaries.
///
/// # Errors
///
/// Returns [`WindowError::InvalidBillingBoundaries`] unless boundaries are strictly increasing
/// and one adjacent pair contains `at`.
pub fn billing_cycle(at: Instant, boundaries: &[Instant]) -> Result<Window, WindowError> {
    if boundaries.len() < 2 || boundaries.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(WindowError::InvalidBillingBoundaries);
    }
    boundaries
        .windows(2)
        .find(|pair| pair[0] <= at && at < pair[1])
        .ok_or(WindowError::InvalidBillingBoundaries)
        .and_then(|pair| Window::new(pair[0], pair[1]))
}

/// Exact W-09 count result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CountEvaluation {
    /// `M` consecutive service-day interval.
    pub window: Window,
    /// Exact eligible-event count in the interval.
    pub eligible_count: usize,
    /// Whether `eligible_count >= N`.
    pub threshold_reached: bool,
}

/// Evaluate W-09 over `M` consecutive service days ending with the day containing `at`.
///
/// # Errors
///
/// Returns typed zero-count, timezone, calendar, arithmetic, or occupancy failures.
pub fn n_of_m_service_days(
    context: &CalendarContext,
    at: Instant,
    service_day_start: LocalTime,
    n: usize,
    m: u32,
    certificate: OccupancyCertificate,
    eligible_events: &[Instant],
) -> Result<CountEvaluation, WindowError> {
    if n == 0 || m == 0 {
        return Err(WindowError::ZeroValue);
    }
    let calendar = ServiceDayCalendar::new(
        context.tzdb,
        context.zone.clone(),
        service_day_start,
        context.resolution,
    )?;
    let final_date = calendar.service_date_at(at)?;
    let first_date = add_days(final_date, -(i64::from(m) - 1))?;
    let start = calendar.bounds(first_date)?.start;
    let end = calendar.bounds(add_days(final_date, 1)?)?.start;
    let window = Window::new(start, end)?;
    let eligible_count = eligible_events
        .iter()
        .filter(|event| window.contains(**event))
        .count();
    enforce_certificate(certificate, eligible_count)?;
    Ok(CountEvaluation {
        window,
        eligible_count,
        threshold_reached: eligible_count >= n,
    })
}

/// Validated W-10 parent/child relationship.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NestedWindow {
    /// Containing interval.
    pub parent: Window,
    /// Contained interval.
    pub child: Window,
}

/// Validate W-10 containment.
///
/// # Errors
///
/// Returns [`WindowError::ChildOutsideParent`] when either child endpoint lies outside.
pub fn nested(parent: Window, child: Window) -> Result<NestedWindow, WindowError> {
    if parent.start() <= child.start() && child.end() <= parent.end() {
        Ok(NestedWindow { parent, child })
    } else {
        Err(WindowError::ChildOutsideParent)
    }
}

/// Calendar unit for W-11 subtraction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalendarUnit {
    /// Calendar months.
    Month,
    /// Calendar years.
    Year,
}

/// Evaluate W-11 and enforce its occupancy certificate.
///
/// # Errors
///
/// Returns typed zero-amount, timezone, transition, calendar, arithmetic, or occupancy failures.
pub fn rolling_calendar(
    context: &CalendarContext,
    at: Instant,
    amount: u32,
    unit: CalendarUnit,
    clamping: MonthClamp,
    certificate: OccupancyCertificate,
    eligible_events: &[Instant],
) -> Result<RollingEvaluation, WindowError> {
    if amount == 0 {
        return Err(WindowError::ZeroValue);
    }
    let multiplier = match unit {
        CalendarUnit::Month => 1_i64,
        CalendarUnit::Year => 12_i64,
    };
    let months = i64::from(amount)
        .checked_mul(multiplier)
        .and_then(i64::checked_neg)
        .ok_or(WindowError::ArithmeticOverflow)?;
    let months = i32::try_from(months).map_err(|_| WindowError::ArithmeticOverflow)?;
    let local_at = context.local(at)?;
    let lower_date = add_months(local_at.date(), months, clamping)?;
    let lower = context.instant(LocalDateTime::new(lower_date, local_at.time()))?;
    let window = RollingWindow { lower, upper: at };
    certified_count(window, certificate, eligible_events).map(|eligible_count| RollingEvaluation {
        window,
        eligible_count,
    })
}

/// Explicit W-12 rule for an obligation crossing a boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StraddleRule {
    /// The obligation start determines its window.
    ObligationStart,
    /// The obligation end determines its window.
    ObligationEnd,
    /// Split the obligation exactly at the crossed boundary.
    Split,
}

/// W-12 extensions carried by every policy window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowExtensions {
    grace_seconds: u64,
    finalization_lateness_seconds: u64,
    straddle_rule: StraddleRule,
}

impl WindowExtensions {
    /// Construct explicit extensions.
    #[must_use]
    pub const fn new(
        grace_seconds: u64,
        finalization_lateness_seconds: u64,
        straddle_rule: StraddleRule,
    ) -> Self {
        Self {
            grace_seconds,
            finalization_lateness_seconds,
            straddle_rule,
        }
    }
}

/// W-12 classification of an obligation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObligationDisposition {
    /// The obligation belongs wholly to the base interval.
    Inside,
    /// The obligation belongs to the base interval through its grace extension.
    InsideGrace,
    /// The obligation does not belong to the base interval.
    Outside,
    /// The obligation must be split at this instant.
    SplitAt(Instant),
}

/// Evaluate W-12 straddling and grace for a validated obligation interval.
///
/// # Errors
///
/// Returns a typed arithmetic failure when the grace boundary is unrepresentable.
pub fn classify_obligation(
    base: Window,
    obligation: Window,
    extensions: WindowExtensions,
) -> Result<ObligationDisposition, WindowError> {
    let grace = positive_or_zero_seconds(extensions.grace_seconds)?;
    let grace_end = shift_seconds(base.end(), grace)?;
    let crosses = obligation.start() < base.end() && base.end() < obligation.end();
    if matches!(extensions.straddle_rule, StraddleRule::Split) && crosses {
        return Ok(ObligationDisposition::SplitAt(base.end()));
    }
    let governing_inside = match extensions.straddle_rule {
        StraddleRule::ObligationStart | StraddleRule::Split => base.contains(obligation.start()),
        StraddleRule::ObligationEnd => base.contains(obligation.end()),
    };
    if governing_inside && obligation.end() <= base.end() {
        Ok(ObligationDisposition::Inside)
    } else if matches!(extensions.straddle_rule, StraddleRule::ObligationStart)
        && base.contains(obligation.start())
        && obligation.end() <= grace_end
    {
        Ok(ObligationDisposition::InsideGrace)
    } else {
        Ok(ObligationDisposition::Outside)
    }
}

/// Compute the W-12 finalization deadline.
///
/// # Errors
///
/// Returns a typed arithmetic failure when the deadline is unrepresentable.
pub fn finalization_deadline(
    base: Window,
    extensions: WindowExtensions,
) -> Result<Instant, WindowError> {
    shift_seconds(
        base.end(),
        positive_or_zero_seconds(extensions.finalization_lateness_seconds)?,
    )
}

fn local_date_window(
    context: &CalendarContext,
    start: LocalDate,
    end: LocalDate,
) -> Result<Window, WindowError> {
    let start = context.instant(LocalDateTime::new(start, LocalTime::MIDNIGHT))?;
    let end = context.instant(LocalDateTime::new(end, LocalTime::MIDNIGHT))?;
    Window::new(start, end)
}

fn recurrence_instant(
    context: &CalendarContext,
    epoch: LocalDateTime,
    recurrence: i64,
    period: i64,
    clamping: MonthClamp,
) -> Result<Instant, WindowError> {
    let months = recurrence
        .checked_mul(period)
        .ok_or(WindowError::ArithmeticOverflow)?;
    let months = i32::try_from(months).map_err(|_| WindowError::ArithmeticOverflow)?;
    let date = add_months(epoch.date(), months, clamping)?;
    context.instant(LocalDateTime::new(date, epoch.time()))
}

fn month_index(date: LocalDate) -> Result<i64, WindowError> {
    i64::from(date.year())
        .checked_mul(12)
        .and_then(|value| value.checked_add(i64::from(date.month()) - 1))
        .ok_or(WindowError::ArithmeticOverflow)
}

fn fixed_window(start: Instant, duration: i64) -> Result<Window, WindowError> {
    Window::new(start, shift_seconds(start, duration)?)
}

fn certified_count(
    window: RollingWindow,
    certificate: OccupancyCertificate,
    eligible_events: &[Instant],
) -> Result<usize, WindowError> {
    let actual = eligible_events
        .iter()
        .filter(|event| window.contains(**event))
        .count();
    enforce_certificate(certificate, actual)?;
    Ok(actual)
}

fn enforce_certificate(
    certificate: OccupancyCertificate,
    actual: usize,
) -> Result<(), WindowError> {
    if actual > certificate.max_eligible_events {
        Err(WindowError::OccupancyExceeded {
            certified: certificate.max_eligible_events,
            actual,
        })
    } else {
        Ok(())
    }
}

fn positive_seconds(value: u64) -> Result<i64, WindowError> {
    if value == 0 {
        return Err(WindowError::ZeroValue);
    }
    i64::try_from(value).map_err(|_| WindowError::ArithmeticOverflow)
}

fn positive_or_zero_seconds(value: u64) -> Result<i64, WindowError> {
    i64::try_from(value).map_err(|_| WindowError::ArithmeticOverflow)
}

fn instant_nanos(instant: Instant) -> i128 {
    i128::from(instant.unix_seconds()) * NANOS_PER_SECOND + i128::from(instant.nanosecond())
}

fn shift_seconds(instant: Instant, seconds: i64) -> Result<Instant, WindowError> {
    let total = instant_nanos(instant)
        .checked_add(
            i128::from(seconds)
                .checked_mul(NANOS_PER_SECOND)
                .ok_or(WindowError::ArithmeticOverflow)?,
        )
        .ok_or(WindowError::ArithmeticOverflow)?;
    let unix_seconds = i64::try_from(total.div_euclid(NANOS_PER_SECOND))
        .map_err(|_| WindowError::ArithmeticOverflow)?;
    let nanosecond = u32::try_from(total.rem_euclid(NANOS_PER_SECOND))
        .map_err(|_| WindowError::ArithmeticOverflow)?;
    Instant::from_unix_timestamp(unix_seconds, nanosecond, instant.source_offset())
        .map_err(Into::into)
}

fn utc() -> Result<UtcOffset, WindowError> {
    UtcOffset::from_seconds(0).map_err(Into::into)
}

fn weekday_index(date: LocalDate) -> Result<i64, WindowError> {
    let days = days_from_civil(date)?;
    Ok((days + 3).rem_euclid(7))
}

fn add_days(date: LocalDate, days: i64) -> Result<LocalDate, WindowError> {
    let epoch_days = days_from_civil(date)?
        .checked_add(days)
        .ok_or(WindowError::ArithmeticOverflow)?;
    civil_from_days(epoch_days)
}

fn days_from_civil(date: LocalDate) -> Result<i64, WindowError> {
    let year = i64::from(date.year()) - i64::from(date.month() <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(date.month());
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + i64::from(date.day()) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era.checked_mul(146_097)
        .and_then(|value| value.checked_add(day_of_era))
        .and_then(|value| value.checked_sub(719_468))
        .ok_or(WindowError::ArithmeticOverflow)
}

fn civil_from_days(days: i64) -> Result<LocalDate, WindowError> {
    let shifted = days
        .checked_add(719_468)
        .ok_or(WindowError::ArithmeticOverflow)?;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    LocalDate::new(
        i32::try_from(year).map_err(|_| WindowError::ArithmeticOverflow)?,
        u8::try_from(month).map_err(|_| WindowError::ArithmeticOverflow)?,
        u8::try_from(day).map_err(|_| WindowError::ArithmeticOverflow)?,
    )
    .map_err(Into::into)
}

#[cfg(test)]
mod properties {
    use super::*;
    use timebase::{AmbiguousTime, NonexistentTime};

    fn ok<T, E: std::fmt::Debug>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("unexpected error: {error:?}"),
        }
    }

    fn instant(text: &str) -> Instant {
        ok(Instant::parse_rfc3339(text))
    }

    fn context(zone: &str) -> CalendarContext {
        ok(CalendarContext::new(
            ok(TimeZoneDatabase::load("2026a")),
            zone,
            LocalTimeResolution::new(AmbiguousTime::Earlier, NonexistentTime::ShiftForward),
        ))
    }

    mod property_w01 {
        use super::*;

        #[test]
        fn adjacent_service_days_share_a_boundary_and_preserve_dst_length() {
            let context = context("Europe/Helsinki");
            let spring = ok(service_day(
                &context,
                instant("2026-03-29T12:00:00Z"),
                LocalTime::MIDNIGHT,
            ));
            let next = ok(service_day(
                &context,
                instant("2026-03-30T12:00:00Z"),
                LocalTime::MIDNIGHT,
            ));
            assert_eq!(spring.end(), next.start());
            assert_eq!(ok(spring.duration_seconds()), 82_800);
            let outside_horizon = Instant::from_unix_seconds(-3_000_000_000, ok(utc()));
            assert!(matches!(
                service_day(&context, outside_horizon, LocalTime::MIDNIGHT),
                Err(WindowError::Time(TimeError::TzdbHorizonExceeded { .. }))
            ));
        }
    }

    mod property_w02 {
        use super::*;

        #[test]
        fn every_week_start_selects_a_seven_civil_day_interval() {
            let context = context("Etc/UTC");
            let starts = [
                Weekday::Monday,
                Weekday::Tuesday,
                Weekday::Wednesday,
                Weekday::Thursday,
                Weekday::Friday,
                Weekday::Saturday,
                Weekday::Sunday,
            ];
            for start in starts {
                let window = ok(calendar_week(
                    &context,
                    instant("2026-07-15T12:00:00Z"),
                    start,
                ));
                assert_eq!(ok(window.duration_seconds()), 7 * 86_400);
                assert!(window.contains(instant("2026-07-15T12:00:00Z")));
            }
        }
    }

    mod property_w03 {
        use super::*;

        #[test]
        fn month_boundaries_are_contiguous_for_every_month() {
            let context = context("Etc/UTC");
            for month in 1..=12_u8 {
                let date = format!("2026-{month:02}-15T00:00:00Z");
                let window = ok(calendar_month(&context, instant(&date)));
                assert!(window.contains(instant(&date)));
                assert!((28 * 86_400..=31 * 86_400).contains(&ok(window.duration_seconds())));
            }
        }
    }

    mod property_w04 {
        use super::*;

        #[test]
        fn aligned_period_always_contains_evaluation_instant() {
            let context = context("Etc/UTC");
            for period in [CalendarPeriod::Quarter, CalendarPeriod::Year] {
                for month in 1..=12_u8 {
                    let date = format!("2026-{month:02}-15T00:00:00Z");
                    let at = instant(&date);
                    assert!(ok(calendar_period(&context, at, period)).contains(at));
                }
            }
            let quarter = ok(calendar_period(
                &context,
                instant("2026-05-15T00:00:00Z"),
                CalendarPeriod::Quarter,
            ));
            assert_eq!(quarter.start(), instant("2026-04-01T00:00:00Z"));
            assert_eq!(quarter.end(), instant("2026-07-01T00:00:00Z"));
        }
    }

    mod property_w05 {
        use super::*;

        #[test]
        fn lower_is_excluded_upper_is_included_and_certificate_is_loud() {
            let at = instant("2026-07-17T12:00:00Z");
            let lower = instant("2026-07-16T12:00:00Z");
            let inside = instant("2026-07-16T12:00:00.000000001Z");
            let evaluation = ok(rolling_fixed(
                at,
                86_400,
                ok(OccupancyCertificate::new(2)),
                &[lower, inside, at],
            ));
            assert!(!evaluation.window.contains(lower));
            assert!(evaluation.window.contains(at));
            assert_eq!(
                rolling_fixed(at, 86_400, ok(OccupancyCertificate::new(1)), &[inside, at]),
                Err(WindowError::OccupancyExceeded {
                    certified: 1,
                    actual: 2,
                })
            );
            let minimum = Instant::from_unix_seconds(i64::MIN, ok(utc()));
            assert_eq!(
                rolling_fixed(minimum, 1, ok(OccupancyCertificate::new(1)), &[]),
                Err(WindowError::ArithmeticOverflow)
            );
        }
    }

    mod property_w06 {
        use super::*;

        #[test]
        fn expiry_modes_have_distinct_exact_transitions() {
            let anchor = instant("2026-07-01T00:00:00Z");
            let at = instant("2026-07-03T12:00:00Z");
            let state = FirstUseState {
                original_anchor: Some(anchor),
                active_anchor: Some(anchor),
            };
            let restart = ok(first_use(
                state,
                at,
                86_400,
                FirstUseExpiry::RestartOnNextUse,
                FirstUseAction::EligibleUse,
            ));
            assert_eq!(restart.window.map(Window::start), Some(at));
            let tiled = ok(first_use(
                state,
                at,
                86_400,
                FirstUseExpiry::TileFromAnchor,
                FirstUseAction::Observe,
            ));
            assert_eq!(
                tiled.window.map(Window::start),
                Some(instant("2026-07-03T00:00:00Z"))
            );
            let dormant = ok(first_use(
                state,
                at,
                86_400,
                FirstUseExpiry::Dormant,
                FirstUseAction::EligibleUse,
            ));
            assert_eq!(dormant.window, None);
            let empty = FirstUseState::default();
            let dormant_initial = ok(first_use(
                empty,
                at,
                86_400,
                FirstUseExpiry::Dormant,
                FirstUseAction::EligibleUse,
            ));
            assert_eq!(dormant_initial.window.map(Window::start), Some(at));
            let expired_dormant = FirstUseState {
                original_anchor: Some(anchor),
                active_anchor: None,
            };
            let dormant_after_expiry = ok(first_use(
                expired_dormant,
                at,
                86_400,
                FirstUseExpiry::Dormant,
                FirstUseAction::EligibleUse,
            ));
            assert_eq!(dormant_after_expiry.state, expired_dormant);
            assert_eq!(dormant_after_expiry.window, None);
            let tile_before_first_use = ok(first_use(
                empty,
                at,
                86_400,
                FirstUseExpiry::TileFromAnchor,
                FirstUseAction::Observe,
            ));
            assert_eq!(tile_before_first_use.state, empty);
            assert_eq!(tile_before_first_use.window, None);
        }

        #[test]
        fn malformed_or_backward_state_fails_for_every_mode() {
            let anchor = instant("2026-07-01T00:00:00Z");
            let at = instant("2026-07-03T12:00:00Z");
            assert_eq!(
                first_use(
                    FirstUseState {
                        original_anchor: None,
                        active_anchor: Some(at),
                    },
                    at,
                    86_400,
                    FirstUseExpiry::RestartOnNextUse,
                    FirstUseAction::Observe,
                ),
                Err(WindowError::MissingAnchor)
            );
            let future = instant("2026-07-04T00:00:00Z");
            for expiry in [
                FirstUseExpiry::RestartOnNextUse,
                FirstUseExpiry::TileFromAnchor,
                FirstUseExpiry::Dormant,
            ] {
                assert_eq!(
                    first_use(
                        FirstUseState {
                            original_anchor: Some(future),
                            active_anchor: None,
                        },
                        at,
                        86_400,
                        expiry,
                        FirstUseAction::Activate,
                    ),
                    Err(WindowError::BeforeAnchor)
                );
            }
            assert_eq!(
                first_use(
                    FirstUseState {
                        original_anchor: Some(at),
                        active_anchor: Some(anchor),
                    },
                    at,
                    86_400,
                    FirstUseExpiry::RestartOnNextUse,
                    FirstUseAction::Observe,
                ),
                Err(WindowError::InvalidFirstUseState)
            );
        }
    }

    mod property_w07 {
        use super::*;

        #[test]
        fn each_recurrence_is_derived_from_the_epoch() {
            let context = context("Etc/UTC");
            let epoch = LocalDateTime::new(ok(LocalDate::new(2026, 1, 31)), LocalTime::MIDNIGHT);
            let february = ok(set_date(
                &context,
                instant("2026-02-20T00:00:00Z"),
                epoch,
                1,
                MonthClamp::ClampToLastDay,
            ));
            assert_eq!(february.start(), instant("2026-01-31T00:00:00Z"));
            assert_eq!(february.end(), instant("2026-02-28T00:00:00Z"));
            let april = ok(set_date(
                &context,
                instant("2026-04-15T00:00:00Z"),
                epoch,
                1,
                MonthClamp::ClampToLastDay,
            ));
            assert_eq!(april.end(), instant("2026-04-30T00:00:00Z"));
        }
    }

    mod property_w08 {
        use super::*;

        #[test]
        fn only_strict_adjacent_account_boundaries_are_accepted() {
            let first = instant("2026-07-01T00:00:00Z");
            let second = instant("2026-08-01T00:00:00Z");
            let at = instant("2026-07-17T00:00:00Z");
            assert_eq!(ok(billing_cycle(at, &[first, second])).start(), first);
            assert_eq!(
                billing_cycle(at, &[second, first]),
                Err(WindowError::InvalidBillingBoundaries)
            );
        }
    }

    mod property_w09 {
        use super::*;

        #[test]
        fn threshold_is_monotonic_until_certificate_bound() {
            let context = context("Etc/UTC");
            let at = instant("2026-07-17T12:00:00Z");
            let events = [
                instant("2026-07-11T12:00:00Z"),
                instant("2026-07-12T12:00:00Z"),
                instant("2026-07-13T12:00:00Z"),
            ];
            let certificate = ok(OccupancyCertificate::new(3));
            for count in 1..=events.len() {
                let result = ok(n_of_m_service_days(
                    &context,
                    at,
                    LocalTime::MIDNIGHT,
                    3,
                    7,
                    certificate,
                    &events[..count],
                ));
                assert_eq!(result.threshold_reached, count >= 3);
            }
            assert_eq!(
                n_of_m_service_days(
                    &context,
                    at,
                    LocalTime::MIDNIGHT,
                    3,
                    7,
                    ok(OccupancyCertificate::new(2)),
                    &events,
                ),
                Err(WindowError::OccupancyExceeded {
                    certified: 2,
                    actual: 3,
                })
            );
        }
    }

    mod property_w10 {
        use super::*;

        #[test]
        fn containment_accepts_shared_edges_and_rejects_escape() {
            let parent = ok(Window::new(
                instant("2026-07-01T00:00:00Z"),
                instant("2026-08-01T00:00:00Z"),
            ));
            assert!(nested(parent, parent).is_ok());
            let outside = ok(Window::new(
                instant("2026-06-30T23:59:59Z"),
                instant("2026-07-02T00:00:00Z"),
            ));
            assert_eq!(
                nested(parent, outside),
                Err(WindowError::ChildOutsideParent)
            );
        }
    }

    mod property_w11 {
        use super::*;

        #[test]
        fn calendar_month_is_not_a_fixed_day_approximation() {
            let context = context("Etc/UTC");
            let at = instant("2026-03-31T12:00:00Z");
            let evaluation = ok(rolling_calendar(
                &context,
                at,
                1,
                CalendarUnit::Month,
                MonthClamp::ClampToLastDay,
                ok(OccupancyCertificate::new(1)),
                &[],
            ));
            assert_eq!(
                evaluation.window.lower_exclusive(),
                instant("2026-02-28T12:00:00Z")
            );
            assert_ne!(
                evaluation.window.lower_exclusive(),
                instant("2026-03-01T12:00:00Z")
            );
            let leap_day = instant("2028-02-29T12:00:00Z");
            let year = ok(rolling_calendar(
                &context,
                leap_day,
                1,
                CalendarUnit::Year,
                MonthClamp::ClampToLastDay,
                ok(OccupancyCertificate::new(1)),
                &[],
            ));
            assert_eq!(
                year.window.lower_exclusive(),
                instant("2027-02-28T12:00:00Z")
            );
            assert_eq!(
                rolling_calendar(
                    &context,
                    at,
                    1,
                    CalendarUnit::Month,
                    MonthClamp::ClampToLastDay,
                    ok(OccupancyCertificate::new(1)),
                    &[instant("2026-03-01T12:00:00Z"), at],
                ),
                Err(WindowError::OccupancyExceeded {
                    certified: 1,
                    actual: 2,
                })
            );
        }
    }

    mod property_w12 {
        use super::*;

        #[test]
        fn straddle_rule_and_grace_are_always_explicit() {
            let base = ok(Window::new(
                instant("2026-07-01T00:00:00Z"),
                instant("2026-07-02T00:00:00Z"),
            ));
            let obligation = ok(Window::new(
                instant("2026-07-01T23:30:00Z"),
                instant("2026-07-02T00:30:00Z"),
            ));
            let start_rule = WindowExtensions::new(3_600, 86_400, StraddleRule::ObligationStart);
            assert_eq!(
                ok(classify_obligation(base, obligation, start_rule)),
                ObligationDisposition::InsideGrace
            );
            let split_rule = WindowExtensions::new(3_600, 86_400, StraddleRule::Split);
            assert_eq!(
                ok(classify_obligation(base, obligation, split_rule)),
                ObligationDisposition::SplitAt(base.end())
            );
            let end_at_start = ok(Window::new(instant("2026-06-30T23:30:00Z"), base.start()));
            let end_at_end = ok(Window::new(instant("2026-07-01T23:30:00Z"), base.end()));
            let end_rule = WindowExtensions::new(0, 0, StraddleRule::ObligationEnd);
            assert_eq!(
                ok(classify_obligation(base, end_at_start, end_rule)),
                ObligationDisposition::Inside
            );
            assert_eq!(
                ok(classify_obligation(base, end_at_end, end_rule)),
                ObligationDisposition::Outside
            );
        }
    }
}
