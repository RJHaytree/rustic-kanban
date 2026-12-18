//! How dates are worded in the interface.

use jiff::civil::Date;

/// "today", "tomorrow", or a short date such as "Fri 19 Dec".
pub(crate) fn relative_day(date: Date, today: Date) -> String {
    match today.until(date).map(|span| span.get_days()) {
        Ok(0) => "today".to_owned(),
        Ok(1) => "tomorrow".to_owned(),
        _ => date.strftime("%a %-d %b").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::relative_day;
    use jiff::civil::Date;

    const TODAY: Date = jiff::civil::date(2026, 12, 15);

    #[test]
    fn names_today_and_tomorrow() {
        assert_eq!(relative_day(TODAY, TODAY), "today");
        assert_eq!(
            relative_day(jiff::civil::date(2026, 12, 16), TODAY),
            "tomorrow"
        );
    }

    #[test]
    fn shows_other_dates_with_the_weekday() {
        assert_eq!(
            relative_day(jiff::civil::date(2026, 12, 19), TODAY),
            "Sat 19 Dec"
        );
        assert_eq!(
            relative_day(jiff::civil::date(2026, 12, 14), TODAY),
            "Mon 14 Dec"
        );
    }
}
