//! The time formatter behind `format-time-string`.

mod locale_text;

#[doc(hidden)]
pub use locale_text::locale_conversion;

#[cfg(not(any(test, feature = "test-support")))]
/// Broken-down time fields computed from a Unix timestamp.
#[doc(hidden)]
pub struct BrokenDownTime {
    year: i64,
    month: u32,   // 1..=12
    day: u32,     // 1..=31
    hour: u32,    // 0..=23
    minute: u32,  // 0..=59
    second: u32,  // 0..=60 (leap second)
    weekday: u32, // 0=Sunday .. 6=Saturday
    yearday: u32, // 0..=365
}
#[cfg(any(test, feature = "test-support"))]
/// Broken-down time fields computed from a Unix timestamp.
#[doc(hidden)]
pub struct BrokenDownTime {
    year: i64,
    month: u32,   // 1..=12
    day: u32,     // 1..=31
    hour: u32,    // 0..=23
    minute: u32,  // 0..=59
    second: u32,  // 0..=60 (leap second)
    weekday: u32, // 0=Sunday .. 6=Saturday
    yearday: u32, // 0..=365
}

/// Whether a year is a leap year (Gregorian).
fn is_leap_year(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_year(y: i64) -> i32 {
    if is_leap_year(y) { 366 } else { 365 }
}

fn iso_week_days(yday: i32, wday: i32) -> i32 {
    const ISO_WEEK_START_WDAY: i32 = 1;
    const ISO_WEEK1_WDAY: i32 = 4;
    const YDAY_MINIMUM: i32 = -366;
    let big_enough_multiple_of_7 = (-YDAY_MINIMUM / 7 + 2) * 7;
    yday - (yday - wday + ISO_WEEK1_WDAY + big_enough_multiple_of_7) % 7 + ISO_WEEK1_WDAY
        - ISO_WEEK_START_WDAY
}

fn iso_week_year_and_number(tm: &BrokenDownTime) -> (i64, i32) {
    let mut year_adjust = 0;
    let mut days = iso_week_days(tm.yearday as i32, tm.weekday as i32);

    if days < 0 {
        year_adjust = -1;
        days = iso_week_days(
            tm.yearday as i32 + days_in_year(tm.year - 1),
            tm.weekday as i32,
        );
    } else {
        let next_year_days =
            iso_week_days(tm.yearday as i32 - days_in_year(tm.year), tm.weekday as i32);
        if next_year_days >= 0 {
            year_adjust = 1;
            days = next_year_days;
        }
    }

    (tm.year + year_adjust, days / 7 + 1)
}

/// Convert a Unix timestamp (seconds since 1970-01-01 00:00:00 UTC) into
/// broken-down UTC time fields.  No external crate needed.
#[doc(hidden)]
pub fn unix_to_broken_down(timestamp: i64) -> BrokenDownTime {
    let days = timestamp.div_euclid(86_400);
    let second_of_day = timestamp.rem_euclid(86_400) as u32;
    // 1970-01-01 was a Thursday (4).
    let weekday = (days + 4).rem_euclid(7) as u32;

    // Howard Hinnant's `civil_from_days`: years start in March, so the leap
    // day is the last day of a year and 400 of them are one era.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * march_month + 2) / 5 + 1) as u32;
    let (month, next_year) = if march_month < 10 {
        (march_month as u32 + 3, 0)
    } else {
        (march_month as u32 - 9, 1)
    };
    let year = era * 400 + year_of_era + next_year;
    let yearday = if month > 2 {
        day_of_year + 59 + i64::from(is_leap_year(year))
    } else {
        day_of_year - 306
    } as u32;

    BrokenDownTime {
        year,
        month,
        day,
        hour: second_of_day / 3600,
        minute: second_of_day % 3600 / 60,
        second: second_of_day % 60,
        weekday,
        yearday,
    }
}

impl BrokenDownTime {
    /// Whether the year fits the `int` that a C `struct tm` counts from 1900.
    #[doc(hidden)]
    pub fn fits_c_time(&self) -> bool {
        i32::try_from(self.year - 1900).is_ok()
    }
}

/// Where an underfull field gets its padding, GNU `enum pad_style`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pad {
    /// No flag: zeros for numbers, spaces for text.
    Default,
    Space,
    None,
    Sign,
    Zero,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LetterCase {
    Keep,
    Upper,
    Lower,
}

/// The flags and width in front of a conversion.
#[derive(Clone, Copy)]
struct Field {
    pad: Pad,
    /// Bytes, or -1 when the directive has none.
    width: i64,
    case: LetterCase,
}

/// The longest result of a format; a longer one is an error as in GNU, where
/// it exceeds the memory of the machine.
const MAX_FORMATTED_TIME: i64 = 1 << 31;

/// The time `format_time` prints and the zone it is in.
#[doc(hidden)]
pub struct TimeToFormat<'a> {
    pub local: &'a BrokenDownTime,
    /// Seconds since the epoch, for `%s`.
    pub seconds: i64,
    pub nanos: i64,
    /// Seconds east of UTC.
    pub zone_offset: i64,
    /// The zone's abbreviation in the C library's encoding.
    pub zone_name: &'a [u8],
}

/// The C library's text for one conversion that depends on the locale, given
/// its modifier (`E` or `O`) and conversion character.
#[doc(hidden)]
pub type LocaleConversion<'a> = dyn Fn(Option<u8>, u8) -> Vec<u8> + 'a;

/// Format TIME by the strftime format FORMAT, both in the encoding of the
/// locale, as GNU's `nstrftime` (`lib/strftime.c`) does. `None` when the
/// result would be too large.
#[doc(hidden)]
pub fn format_time(
    format: &[u8],
    time: &TimeToFormat<'_>,
    locale: &LocaleConversion<'_>,
) -> Option<Vec<u8>> {
    let mut writer = TimeWriter {
        time,
        locale,
        out: Vec::with_capacity(format.len() * 2 + 17),
    };
    writer.format(format, LetterCase::Keep, Pad::Default, -1)?;
    Some(writer.out)
}

struct TimeWriter<'a> {
    time: &'a TimeToFormat<'a>,
    locale: &'a LocaleConversion<'a>,
    out: Vec<u8>,
}

impl TimeWriter<'_> {
    /// Append FORMAT's expansion. YEAR_PAD replaces the default padding of
    /// years, and FIRST_WIDTH is the width of the first conversion.
    fn format(
        &mut self,
        format: &[u8],
        case: LetterCase,
        year_pad: Pad,
        first_width: i64,
    ) -> Option<()> {
        let at = |index: usize| format.get(index).copied().unwrap_or(0);
        let mut first_width = first_width;
        let mut i = 0;
        while i < format.len() {
            if format[i] != b'%' {
                self.out.push(format[i]);
                i += 1;
                first_width = -1;
                continue;
            }
            let percent = i;
            i += 1;

            let mut field = Field {
                pad: Pad::Default,
                width: std::mem::replace(&mut first_width, -1),
                case,
            };
            let mut change_case = false;
            loop {
                match at(i) {
                    b'_' => field.pad = Pad::Space,
                    b'-' => field.pad = Pad::None,
                    b'+' => field.pad = Pad::Sign,
                    b'0' => field.pad = Pad::Zero,
                    b'^' => field.case = LetterCase::Upper,
                    b'#' => change_case = true,
                    _ => break,
                }
                i += 1;
            }
            if at(i).is_ascii_digit() {
                field.width = 0;
                while at(i).is_ascii_digit() {
                    field.width = field.width * 10 + i64::from(at(i) - b'0');
                    if field.width > MAX_FORMATTED_TIME {
                        return None;
                    }
                    i += 1;
                }
            }
            let modifier = match at(i) {
                modifier @ (b'E' | b'O') => {
                    i += 1;
                    Some(modifier)
                }
                _ => None,
            };

            // `%` after a flag and the end of the format print what came
            // before them; that `%` then starts a directive of its own.
            let mut conversion = at(i);
            let mut colons = 0;
            if conversion == 0 || (conversion == b'%' && i - 1 != percent) {
                self.text(field, &format[percent..i])?;
                continue;
            }
            if change_case && matches!(conversion, b'b' | b'h') {
                field.case = LetterCase::Upper;
            }
            let accepted = match conversion {
                b'a' | b'A' | b'D' | b'F' => modifier.is_none(),
                b'b' | b'h' | b'B' | b'd' | b'e' | b'H' | b'I' | b'k' | b'l' | b'j' | b'M'
                | b'm' | b'N' | b'S' | b'U' | b'V' | b'g' | b'G' | b'W' | b'w' => {
                    modifier != Some(b'E')
                }
                b'c' | b'x' | b'X' => modifier != Some(b'O'),
                b'%' | b'C' | b'n' | b'p' | b'P' | b'q' | b'R' | b'r' | b's' | b'T' | b't'
                | b'u' | b'Y' | b'y' | b'Z' | b'z' => true,
                b':' => {
                    let count = format[i..].iter().take_while(|&&byte| byte == b':').count();
                    if at(i + count) == b'z' {
                        i += count;
                        conversion = b'z';
                        colons = count;
                    }
                    (1..=3).contains(&colons)
                }
                _ => false,
            };
            if !accepted {
                self.text(field, &format[percent..=i])?;
                i += 1;
                continue;
            }
            self.conversion(field, change_case, modifier, conversion, colons, year_pad)?;
            i += 1;
        }
        Some(())
    }

    fn conversion(
        &mut self,
        mut field: Field,
        change_case: bool,
        modifier: Option<u8>,
        conversion: u8,
        colons: usize,
        year_pad: Pad,
    ) -> Option<()> {
        let time = self.time;
        let tm = time.local;
        let hour12 = match tm.hour % 12 {
            0 => 12,
            hour => hour,
        };
        let year = tm.year;
        match conversion {
            b'%' => self.text(field, b"%"),
            b'n' => self.text(field, b"\n"),
            b't' => self.text(field, b"\t"),

            b'a' | b'A' | b'B' | b'b' | b'h' => {
                if change_case {
                    field.case = LetterCase::Upper;
                }
                self.locale_text(field, modifier, conversion)
            }
            b'p' | b'P' => {
                if change_case || conversion == b'P' {
                    field.case = LetterCase::Lower;
                }
                self.locale_text(field, modifier, b'p')
            }
            b'c' | b'x' | b'X' => self.locale_text(field, modifier, conversion),
            b'C' | b'Y' | b'y' if modifier == Some(b'E') => {
                self.locale_text(field, modifier, conversion)
            }
            b'r' => {
                std::cfg_select! {
                    any(target_vendor = "apple", target_os = "freebsd", windows) => {
                        self.composite(field, b"%I:%M:%S %p", -1)
                    }
                    _ => self.locale_text(field, modifier, conversion),
                }
            }
            b'Z' => {
                if change_case {
                    field.case = LetterCase::Lower;
                }
                self.text(field, time.zone_name)
            }

            b'D' => self.composite(field, b"%m/%d/%y", -1),
            b'R' => self.composite(field, b"%H:%M", -1),
            b'T' => self.composite(field, b"%H:%M:%S", -1),
            b'F' => {
                let year_width = if field.pad == Pad::Default && field.width < 0 {
                    field.pad = Pad::Sign;
                    4
                } else {
                    (field.width - 6).max(0)
                };
                self.composite(field, b"%Y-%m-%d", year_width)
            }

            b'C' => {
                let years = year - 1900;
                let in_first_centuries = (0..1900).contains(&year);
                let century = (years - 99 * i64::from(in_first_centuries)) / 100 + 19;
                self.yearish(field, year_pad, 2, year < 0, century)
            }
            b'Y' => self.yearish(field, year_pad, 4, year < 0, year),
            b'y' => {
                let of_century = (year - 1900) % 100;
                let of_century = if of_century >= 0 {
                    of_century
                } else if year < 0 {
                    -of_century
                } else {
                    of_century + 100
                };
                self.yearish(field, year_pad, 2, false, of_century)
            }
            b'G' | b'g' | b'V' => {
                let (iso_year, week) = iso_week_year_and_number(tm);
                match conversion {
                    b'G' => self.yearish(field, year_pad, 4, iso_year < 0, iso_year),
                    b'g' => {
                        let of_century = ((year - 1900) % 100 + (iso_year - year)) % 100;
                        let of_century = if of_century >= 0 {
                            of_century
                        } else if iso_year < 0 {
                            -of_century
                        } else {
                            of_century + 100
                        };
                        self.yearish(field, year_pad, 2, false, of_century)
                    }
                    _ => self.number(field, 2, i64::from(week)),
                }
            }

            b'd' => self.number(field, 2, i64::from(tm.day)),
            b'e' => self.space_padded_number(field, i64::from(tm.day)),
            b'H' => self.number(field, 2, i64::from(tm.hour)),
            b'k' => self.space_padded_number(field, i64::from(tm.hour)),
            b'I' => self.number(field, 2, i64::from(hour12)),
            b'l' => self.space_padded_number(field, i64::from(hour12)),
            b'j' => self.number(field, 3, i64::from(tm.yearday) + 1),
            b'M' => self.number(field, 2, i64::from(tm.minute)),
            b'm' => self.number(field, 2, i64::from(tm.month)),
            b'S' => self.number(field, 2, i64::from(tm.second)),
            b'q' => self.number(field, 1, i64::from(((tm.month - 1) * 11) >> 5) + 1),
            b's' => self.number(field, 1, time.seconds),
            b'u' => self.number(field, 1, i64::from((tm.weekday + 6) % 7) + 1),
            b'w' => self.number(field, 1, i64::from(tm.weekday)),
            b'U' => self.number(field, 2, i64::from((tm.yearday + 7 - tm.weekday) / 7)),
            b'W' => {
                let since_monday = (tm.weekday + 6) % 7;
                self.number(field, 2, i64::from((tm.yearday + 7 - since_monday) / 7))
            }
            b'N' => self.subseconds(field),
            b'z' => self.zone_offset(field, colons),
            _ => unreachable!("the caller prints unknown conversions"),
        }
    }

    /// Padding up to the field's width for LEN bytes, `width_add` in GNU.
    fn pad(&mut self, field: Field, len: usize) -> Option<()> {
        let missing = field.width - len as i64;
        if field.pad == Pad::None || missing <= 0 {
            return Some(());
        }
        if missing + self.out.len() as i64 > MAX_FORMATTED_TIME {
            return None;
        }
        let byte = match field.pad {
            Pad::Zero | Pad::Sign => b'0',
            _ => b' ',
        };
        self.out.resize(self.out.len() + missing as usize, byte);
        Some(())
    }

    fn text(&mut self, field: Field, text: &[u8]) -> Option<()> {
        self.pad(field, text.len())?;
        let start = self.out.len();
        self.out.extend_from_slice(text);
        match field.case {
            LetterCase::Keep => {}
            LetterCase::Upper => self.out[start..].make_ascii_uppercase(),
            LetterCase::Lower => self.out[start..].make_ascii_lowercase(),
        }
        Some(())
    }

    fn locale_text(&mut self, field: Field, modifier: Option<u8>, conversion: u8) -> Option<()> {
        let text = (self.locale)(modifier, conversion);
        self.text(field, &text)
    }

    /// The expansion of FORMAT, padded as a whole.
    fn composite(&mut self, field: Field, format: &[u8], first_width: i64) -> Option<()> {
        let start = self.out.len();
        self.format(format, field.case, field.pad, first_width)?;
        let end = self.out.len();
        self.pad(field, end - start)?;
        let padding = self.out.len() - end;
        self.out[start..].rotate_right(padding);
        Some(())
    }

    fn number(&mut self, field: Field, digits: i64, value: i64) -> Option<()> {
        self.signed_number(field, digits, value < 0, false, value, 0)
    }

    fn space_padded_number(&mut self, mut field: Field, value: i64) -> Option<()> {
        if field.pad == Pad::Default {
            field.pad = Pad::Space;
        }
        self.number(field, 2, value)
    }

    /// A year or a part of one, which `+` gives a sign when it is longer than
    /// usual.
    fn yearish(
        &mut self,
        mut field: Field,
        year_pad: Pad,
        digits: i64,
        negative: bool,
        value: i64,
    ) -> Option<()> {
        if field.pad == Pad::Default {
            field.pad = year_pad;
        }
        let usual = if digits == 2 { 99 } else { 9999 };
        let plus = field.pad == Pad::Sign && (value > usual || digits < field.width);
        self.signed_number(field, digits, negative, plus, value, 0)
    }

    /// VALUE in at least DIGITS places. Bit N of COLONS puts a `:` before the
    /// Nth digit from the end.
    fn signed_number(
        &mut self,
        mut field: Field,
        digits: i64,
        negative: bool,
        plus: bool,
        value: i64,
        mut colons: u32,
    ) -> Option<()> {
        let mut rest = value.unsigned_abs();
        // A u64 has at most 20 digits, and the zone offsets two colons.
        let mut buffer = [0u8; 24];
        let mut start = buffer.len();
        loop {
            if colons & 1 != 0 {
                start -= 1;
                buffer[start] = b':';
            }
            colons >>= 1;
            start -= 1;
            buffer[start] = b'0' + (rest % 10) as u8;
            rest /= 10;
            if rest == 0 && colons == 0 {
                break;
            }
        }
        let number = &buffer[start..];

        if field.pad == Pad::Default {
            field.pad = Pad::Zero;
        }
        if field.width < 0 {
            field.width = digits;
        }
        let sign = match (negative, plus) {
            (true, _) => Some(b'-'),
            (false, true) => Some(b'+'),
            (false, false) => None,
        };
        if let Some(sign) = sign {
            if field.pad == Pad::Space {
                self.pad(field, number.len() + 1)?;
                field.pad = Pad::None;
            }
            self.out.push(sign);
            field.width -= 1;
        }
        self.pad(field, number.len())?;
        self.out.extend_from_slice(number);
        Some(())
    }

    /// `%N`: the leading digits of the nanoseconds, padded on the right.
    fn subseconds(&mut self, mut field: Field) -> Option<()> {
        let mut value = self.time.nanos.clamp(0, 999_999_999);
        if field.width <= 0 {
            field.width = 9;
        }
        let mut digits = 9;
        while field.width < digits as i64 || (digits > 1 && value % 10 == 0) {
            digits -= 1;
            value /= 10;
        }
        let start = self.out.len();
        self.out.resize(start + digits, b'0');
        for byte in self.out[start..].iter_mut().rev() {
            *byte = b'0' + (value % 10) as u8;
            value /= 10;
        }
        if field.pad == Pad::Default {
            field.pad = Pad::Zero;
        }
        self.pad(field, digits)
    }

    fn zone_offset(&mut self, field: Field, colons: usize) -> Option<()> {
        let offset = self.time.zone_offset;
        let negative = offset < 0 || (offset == 0 && self.time.zone_name.first() == Some(&b'-'));
        let hours = offset / 3600;
        let minutes = offset / 60 % 60;
        let seconds = offset % 60;
        let colons = match colons {
            3 if seconds != 0 => 2,
            3 if minutes != 0 => 1,
            colons => colons,
        };
        let (digits, value, mask) = match colons {
            0 => (5, hours * 100 + minutes, 0),
            1 => (6, hours * 100 + minutes, 0o4),
            2 => (9, hours * 10000 + minutes * 100 + seconds, 0o24),
            _ => (3, hours, 0),
        };
        self.signed_number(field, digits, negative, true, value, mask)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// VIS read rows (lead #1052): the broken-down time fields stay private;
/// these copy getters are the cross-crate test route.
#[cfg(any(test, feature = "test-support"))]
impl BrokenDownTime {
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn year(&self) -> i64 {
        self.year
    }
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn month(&self) -> u32 {
        self.month
    }
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn day(&self) -> u32 {
        self.day
    }
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn hour(&self) -> u32 {
        self.hour
    }
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn minute(&self) -> u32 {
        self.minute
    }
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn second(&self) -> u32 {
        self.second
    }
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn weekday(&self) -> u32 {
        self.weekday
    }
    #[cfg_attr(feature = "test-support", visibility::make(pub))]
    pub(crate) fn yearday(&self) -> u32 {
        self.yearday
    }
}
