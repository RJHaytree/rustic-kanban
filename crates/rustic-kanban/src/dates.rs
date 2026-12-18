//! How dates are worded in the interface.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

/// "today", "tomorrow", or a short date such as "Fri 19 Dec".
pub(crate) fn relative_day(date: Date, today: Date) -> String {
    match today.until(date).map(|span| span.get_days()) {
        Ok(0) => "today".to_owned(),
        Ok(1) => "tomorrow".to_owned(),
        _ => date.strftime("%a %-d %b").to_string(),
    }
}

/// The day an instant falls on in the user's time zone.
pub(crate) fn local_day(instant: Timestamp) -> Date {
    TimeZone::system().to_datetime(instant).date()
}

/// "Edited today", "Edited yesterday", or "Edited Mon 14 Dec", for a note last
/// saved on `day`.
pub(crate) fn edited(day: Date, today: Date) -> String {
    match day.until(today).map(|span| span.get_days()) {
        Ok(0) => "Edited today".to_owned(),
        Ok(1) => "Edited yesterday".to_owned(),
        _ => format!("Edited {}", day.strftime("%a %-d %b")),
    }
}

#[cfg(test)]
mod tests {
    use super::{edited, relative_day};
    use jiff::civil::{Date, date};

    const TODAY: Date = date(2026, 12, 15);

    #[test]
    fn names_today_and_tomorrow() {
        assert_eq!(relative_day(TODAY, TODAY), "today");
        assert_eq!(relative_day(date(2026, 12, 16), TODAY), "tomorrow");
    }

    #[test]
    fn shows_other_dates_with_the_weekday() {
        assert_eq!(relative_day(date(2026, 12, 19), TODAY), "Sat 19 Dec");
        assert_eq!(relative_day(date(2026, 12, 14), TODAY), "Mon 14 Dec");
    }

    #[test]
    fn edits_are_worded_relative_to_today() {
        assert_eq!(edited(TODAY, TODAY), "Edited today");
        assert_eq!(edited(date(2026, 12, 14), TODAY), "Edited yesterday");
        assert_eq!(edited(date(2026, 12, 1), TODAY), "Edited Tue 1 Dec");
    }
}
