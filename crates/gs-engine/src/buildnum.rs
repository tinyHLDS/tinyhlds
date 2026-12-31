//! The build number the server reports.
//!
//! It is a fixed constant rather than a compile-date value, so two builds of
//! tinyhlds report the same build and the transcripts stay comparable.
//!
//! The reference formula is kept below as documentation: days since 12
//! Apr 2014 over the `__BUILD_DATE__` string, minus FIXES_BASE. `build_number_for` is that formula,
//! used only by the tests.

/// The build number reported in the `BUILD` print and the connect reply base. The original engine
/// makes it from the date of its commit; no date goes into this binary.
pub const BUILD_NUMBER: u32 = 10211;
/// Added to the build number in the connect reply `B` so clients do not see an old server.
pub const CONNECT_REPLY_OFFSET: u32 = 5970;

#[cfg(test)]
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
#[cfg(test)]
const MONTH_DAYS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
/// Days from 1900 to 12 Apr 2014, minus the base.
#[cfg(test)]
const FIXES_BASE: i64 = 41_374;

/// The build number for this server.
pub fn build_number() -> u32 {
    BUILD_NUMBER
}

/// Over a `__BUILD_DATE__` string such as "Apr 12 2014", the formula of build_number.
#[cfg(test)]
pub fn build_number_for(date: &str) -> u32 {
    use gs_proto::strtools::atoi;
    use gs_proto::text::Text as _;
    let bytes = date.raw();
    let mut d: i64 = 0;
    let mut m = 0;
    while m < 11 {
        if bytes
            .get(..3)
            .is_some_and(|s| s.eq_ignore_ascii_case(&MONTHS[m].raw()))
        {
            break;
        }
        d += MONTH_DAYS[m];
        m += 1;
    }
    d += i64::from(atoi(&date[4..])) - 1;
    let y = i64::from(atoi(&date[7..])) - 1900;
    let mut b = d + ((y - 1) as f64 * 365.25) as i64;
    if y % 4 == 0 && m > 1 {
        b += 1;
    }
    (b - FIXES_BASE) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_date_is_zero() {
        assert_eq!(build_number_for("Apr 12 2014"), 0);
    }

    #[test]
    fn counts_days_after_the_base() {
        assert_eq!(build_number_for("Apr 13 2014"), 1);
        assert_eq!(build_number_for("Dec 31 2014"), 263);
        // 2016 is a leap year: 29 Feb is after the leap-day fix-up.
        assert_eq!(
            build_number_for("Mar  1 2016") - build_number_for("Feb 28 2016"),
            2
        );
    }

    #[test]
    fn the_build_date_is_parsed_with_a_space_padded_day() {
        // __BUILD_DATE__ pads a one-digit day with a space, so the year sits at column 7.
        assert_eq!(
            build_number_for("Jan  1 2015"),
            build_number_for("Dec 31 2014") + 1
        );
    }

    #[test]
    fn the_reported_build_number_is_the_fixed_constant() {
        assert_eq!(build_number(), BUILD_NUMBER);
    }
}
