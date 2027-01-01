use std::cmp::Reverse;

use chrono::{DateTime, Datelike, Local, NaiveDate, Utc};
use codewhale_localization::{Locale, MessageId, tr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum HistoryDate {
    Today,
    Yesterday,
    Week,
    Month,
    Calendar(Reverse<(i32, u32)>, bool),
    Earlier,
}

impl HistoryDate {
    pub(crate) fn at(updated: DateTime<Utc>, today: NaiveDate) -> Self {
        Self::on(updated.with_timezone(&Local).date_naive(), today)
    }

    pub(crate) fn at_timestamp(updated: i64, now: i64) -> Self {
        let Some(now) = DateTime::from_timestamp(now, 0) else {
            return Self::Earlier;
        };
        let Some(updated) = DateTime::from_timestamp(updated, 0).filter(|_| updated > 0) else {
            return Self::Earlier;
        };
        Self::at(updated, now.with_timezone(&Local).date_naive())
    }

    fn on(day: NaiveDate, today: NaiveDate) -> Self {
        match today.signed_duration_since(day).num_days() {
            ..=0 => Self::Today,
            1 => Self::Yesterday,
            2..7 => Self::Week,
            7..30 => Self::Month,
            _ => Self::Calendar(
                Reverse((day.year(), day.month0())),
                day.year() != today.year(),
            ),
        }
    }

    pub(crate) fn label(self, locale: Locale) -> String {
        const MONTHS: [MessageId; 12] = [
            MessageId::HistoryMonth1,
            MessageId::HistoryMonth2,
            MessageId::HistoryMonth3,
            MessageId::HistoryMonth4,
            MessageId::HistoryMonth5,
            MessageId::HistoryMonth6,
            MessageId::HistoryMonth7,
            MessageId::HistoryMonth8,
            MessageId::HistoryMonth9,
            MessageId::HistoryMonth10,
            MessageId::HistoryMonth11,
            MessageId::HistoryMonth12,
        ];
        let id = match self {
            Self::Today => MessageId::HistoryToday,
            Self::Yesterday => MessageId::HistoryYesterday,
            Self::Week => MessageId::HistoryWeek,
            Self::Month => MessageId::HistoryMonth,
            Self::Earlier => MessageId::HistoryEarlier,
            Self::Calendar(Reverse((year, index)), show_year) => {
                let month = tr(locale, MONTHS[index as usize]);
                return if show_year {
                    tr(locale, MessageId::HistoryMonthYear)
                        .replace("{year}", &year.to_string())
                        .replace("{month}", &month)
                } else {
                    month.into_owned()
                };
            }
        };
        tr(locale, id).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Days;

    #[test]
    fn local_midnight_and_rolling_range_boundaries_match_desktop() {
        let today = NaiveDate::from_ymd_opt(2027, 3, 19).unwrap();
        for (days, label) in [
            (0, "Today"),
            (1, "Yesterday"),
            (2, "Last 7 days"),
            (6, "Last 7 days"),
            (7, "Last 30 days"),
            (29, "Last 30 days"),
            (30, "February"),
            (370, "March 2026"),
        ] {
            assert_eq!(
                HistoryDate::on(today - Days::new(days), today).label(Locale::En),
                label
            );
        }
        assert_eq!(
            HistoryDate::on(today + Days::new(1), today),
            HistoryDate::Today
        );
        assert_eq!(HistoryDate::at_timestamp(0, 1), HistoryDate::Earlier);
        let march = HistoryDate::on(today - Days::new(370), today);
        assert_eq!(march.label(Locale::Ja), "2026年3月");
        for &locale in Locale::shipped() {
            for label in [
                HistoryDate::Today,
                HistoryDate::Yesterday,
                HistoryDate::Week,
                HistoryDate::Month,
                march,
            ] {
                let text = label.label(locale);
                assert!(!text.is_empty() && !text.contains('{'), "{text}");
            }
        }
    }
}
