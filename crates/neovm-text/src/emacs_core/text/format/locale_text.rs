//! Day and month names, AM/PM and the date formats of a locale.

use super::TimeToFormat;

std::cfg_select! {
    unix => {
        use std::ffi::CString;
        use std::sync::{Mutex, PoisonError};

        /// The locale `system-time-locale` names, kept from one call to the
        /// next because loading one reads files.
        struct TimeLocale {
            name: Option<Vec<u8>>,
            /// Null for the locale of the process.
            handle: libc::locale_t,
        }

        // SAFETY: a `locale_t` belongs to no thread, and the mutex around this
        // value keeps the handle alive while a thread formats with it.
        unsafe impl Send for TimeLocale {}

        static TIME_LOCALE: Mutex<TimeLocale> = Mutex::new(TimeLocale {
            name: None,
            handle: std::ptr::null_mut(),
        });

        impl TimeLocale {
            /// GNU `synchronize_locale`: a name the C library does not know
            /// leaves the locale before it in place.
            fn select(&mut self, name: Option<&[u8]>) {
                if self.name.as_deref() == name {
                    return;
                }
                self.name = name.map(<[u8]>::to_vec);
                let handle = match name {
                    None => std::ptr::null_mut(),
                    Some(name) => {
                        let Ok(name) = CString::new(name) else {
                            return;
                        };
                        // SAFETY: NAME is NUL-terminated, and a null base asks
                        // for a new locale object.
                        let handle = unsafe {
                            libc::newlocale(libc::LC_TIME_MASK, name.as_ptr(), std::ptr::null_mut())
                        };
                        if handle.is_null() {
                            return;
                        }
                        handle
                    }
                };
                let previous = std::mem::replace(&mut self.handle, handle);
                if !previous.is_null() {
                    // SAFETY: PREVIOUS came from `newlocale` and nothing else
                    // holds it.
                    unsafe { libc::freelocale(previous) };
                }
            }
        }

        /// What `strftime` gives for `%` MODIFIER CONVERSION in the locale
        /// LOCALE_NAME, or in the locale of the process.
        #[doc(hidden)]
        pub fn locale_conversion(
            locale_name: Option<&[u8]>,
            time: &TimeToFormat<'_>,
            modifier: Option<u8>,
            conversion: u8,
        ) -> Vec<u8> {
            let zone_name = CString::new(time.zone_name).unwrap_or_default();
            let local = time.local;
            // SAFETY: `libc::tm` is a C struct of integers and pointers where
            // all-zero bits are valid.
            let mut tm: libc::tm = unsafe { std::mem::zeroed() };
            tm.tm_year = (local.year - 1900) as libc::c_int;
            tm.tm_mon = local.month as libc::c_int - 1;
            tm.tm_mday = local.day as libc::c_int;
            tm.tm_hour = local.hour as libc::c_int;
            tm.tm_min = local.minute as libc::c_int;
            tm.tm_sec = local.second as libc::c_int;
            tm.tm_wday = local.weekday as libc::c_int;
            tm.tm_yday = local.yearday as libc::c_int;
            tm.tm_gmtoff = time.zone_offset as libc::c_long;
            tm.tm_zone = zone_name.as_ptr().cast_mut();

            // The space tells an empty text from a failure.
            let mut format = vec![b' ', b'%'];
            format.extend(modifier);
            format.extend([conversion, 0]);
            let mut text = [0u8; 1024];

            let mut locale = TIME_LOCALE.lock().unwrap_or_else(PoisonError::into_inner);
            locale.select(locale_name);
            // SAFETY: FORMAT and the zone name are NUL-terminated and outlive
            // the call, TEXT has the size it is given, and the lock keeps the
            // locale alive.
            let len = unsafe {
                if locale.handle.is_null() {
                    libc::strftime(
                        text.as_mut_ptr().cast(),
                        text.len(),
                        format.as_ptr().cast(),
                        &tm,
                    )
                } else {
                    libc::strftime_l(
                        text.as_mut_ptr().cast(),
                        text.len(),
                        format.as_ptr().cast(),
                        &tm,
                        locale.handle,
                    )
                }
            };
            text.get(1..len).unwrap_or_default().to_vec()
        }
    }
    _ => {
        const DAY_NAMES: [&str; 7] = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];

        const MONTH_NAMES: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];

        /// What `strftime` gives for `%` MODIFIER CONVERSION in the C locale.
        #[doc(hidden)]
        pub fn locale_conversion(
            _locale_name: Option<&[u8]>,
            time: &TimeToFormat<'_>,
            _modifier: Option<u8>,
            conversion: u8,
        ) -> Vec<u8> {
            let day = DAY_NAMES[time.local.weekday as usize % 7];
            let month = MONTH_NAMES[(time.local.month as usize).saturating_sub(1) % 12];
            let composite: &[u8] = match conversion {
                b'a' => return day.as_bytes()[..3].to_vec(),
                b'A' => return day.into(),
                b'b' | b'h' => return month.as_bytes()[..3].to_vec(),
                b'B' => return month.into(),
                b'p' if time.local.hour < 12 => return b"AM".to_vec(),
                b'p' => return b"PM".to_vec(),
                b'c' => b"%a %b %e %H:%M:%S %-Y",
                b'x' => b"%m/%d/%y",
                b'X' => b"%H:%M:%S",
                b'C' => b"%C",
                b'y' => b"%y",
                b'Y' => b"%-Y",
                _ => return Vec::new(),
            };
            super::format_time(composite, time, &|modifier, conversion| {
                locale_conversion(None, time, modifier, conversion)
            })
            .unwrap_or_default()
        }
    }
}
