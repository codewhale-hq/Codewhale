use chrono::{FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone};

/// A deterministic America/New_York-compatible zone for the 2026 DST
/// boundary tests. Keeping the transition table local avoids mutating the
/// process-wide `TZ` setting while the test binary runs in parallel.
#[derive(Debug, Clone, Copy)]
pub(super) struct Eastern2026;

impl Eastern2026 {
    fn standard_offset() -> FixedOffset {
        FixedOffset::west_opt(5 * 60 * 60).expect("valid standard offset")
    }

    fn daylight_offset() -> FixedOffset {
        FixedOffset::west_opt(4 * 60 * 60).expect("valid daylight offset")
    }

    fn time(month: u32, day: u32, hour: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, month, day)
            .expect("valid transition date")
            .and_hms_opt(hour, 0, 0)
            .expect("valid transition time")
    }
}

impl TimeZone for Eastern2026 {
    type Offset = FixedOffset;

    fn from_offset(_offset: &Self::Offset) -> Self {
        Self
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<Self::Offset> {
        self.offset_from_local_datetime(
            &local
                .and_hms_opt(12, 0, 0)
                .expect("valid local date midpoint"),
        )
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<Self::Offset> {
        let gap_start = Self::time(3, 8, 2);
        let gap_end = Self::time(3, 8, 3);
        let fold_start = Self::time(11, 1, 1);
        let fold_end = Self::time(11, 1, 2);

        if *local >= gap_start && *local < gap_end {
            LocalResult::None
        } else if *local >= fold_start && *local < fold_end {
            LocalResult::Ambiguous(Self::daylight_offset(), Self::standard_offset())
        } else if *local >= gap_end && *local < fold_start {
            LocalResult::Single(Self::daylight_offset())
        } else {
            LocalResult::Single(Self::standard_offset())
        }
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> Self::Offset {
        self.offset_from_utc_datetime(&utc.and_hms_opt(12, 0, 0).expect("valid UTC date midpoint"))
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> Self::Offset {
        let daylight_start = Self::time(3, 8, 7);
        let daylight_end = Self::time(11, 1, 6);
        if *utc >= daylight_start && *utc < daylight_end {
            Self::daylight_offset()
        } else {
            Self::standard_offset()
        }
    }
}
