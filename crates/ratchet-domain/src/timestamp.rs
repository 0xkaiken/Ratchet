//! Ledger timestamps in the reference's text format: Python
//! `datetime.now(UTC).isoformat()`, i.e. `YYYY-MM-DDTHH:MM:SS[.ffffff]+00:00`
//! with microsecond precision and the fraction omitted when it is zero.

use std::fmt;

use time::OffsetDateTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Timestamp(OffsetDateTime);

impl Timestamp {
    pub fn now() -> Timestamp {
        let now = OffsetDateTime::now_utc();
        // Python datetimes carry microseconds; drop the sub-microsecond part
        // so a value round-trips through the ledger unchanged.
        let micros = now.nanosecond() / 1_000;
        Timestamp(now.replace_nanosecond(micros * 1_000).unwrap_or(now))
    }

    pub fn from_offset_datetime(value: OffsetDateTime) -> Timestamp {
        Timestamp(value)
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let t = self.0.to_offset(time::UtcOffset::UTC);
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            t.year(),
            u8::from(t.month()),
            t.day(),
            t.hour(),
            t.minute(),
            t.second()
        )?;
        let micros = t.nanosecond() / 1_000;
        if micros != 0 {
            write!(f, ".{micros:06}")?;
        }
        f.write_str("+00:00")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn formats_like_python_isoformat() {
        let with_micros = Timestamp(datetime!(2026-09-30 07:05:03.000120 UTC));
        assert_eq!(with_micros.to_string(), "2026-09-30T07:05:03.000120+00:00");
        let whole_second = Timestamp(datetime!(2026-01-02 03:04:05 UTC));
        assert_eq!(whole_second.to_string(), "2026-01-02T03:04:05+00:00");
    }
}
