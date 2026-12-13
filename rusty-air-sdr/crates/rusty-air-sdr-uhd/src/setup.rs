// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Setting a USRP up: clock and time sources, channel and input, rate,
//! frequency and gain.

use super::api::cstr;
use super::ffi;
use super::source::Options;
use super::source::{Element, UsrpSource};
use rusty_air_sdr_core::{Error, Hz, Result};
use std::time::Duration;

impl UsrpSource {
    /// Picks a clock or time source the radio offers.
    fn pick_source(&mut self, time: bool, want: &str) -> Result<()> {
        if want.is_empty() || want == "default" {
            return Ok(());
        }
        let (list, set, what) = if time {
            (
                self.api.get_time_sources,
                self.api.set_time_source,
                "time source",
            )
        } else {
            (
                self.api.get_clock_sources,
                self.api.set_clock_source,
                "reference clock",
            )
        };
        let dev = self.dev;
        // SAFETY: the open handle; the vector is the library's
        let offered = list
            .and_then(|f| self.api.strings(|v| unsafe { f(dev, 0, v) }))
            .unwrap_or_default();
        if !offered.is_empty() && !offered.iter().any(|x| x == want) {
            return Err(Error::Unsupported(format!(
                "USRP: this radio has no {what} \"{want}\" (it offers: {})",
                offered.join(", ")
            )));
        }
        let Some(set) = set else {
            return Err(Error::Unsupported(format!(
                "USRP: this UHD cannot set the {what}"
            )));
        };
        let c = cstr(want);
        // SAFETY: a plain call on the open handle
        if unsafe { set(dev, c.as_ptr(), 0) } != ffi::ERROR_NONE {
            return Err(self.fail(&format!("the {what} \"{want}\" was refused")));
        }
        Ok(())
    }

    /// "reference locked" after a clock source was picked (polled for 3 s).
    fn ref_lock_note(&self) -> Option<String> {
        let (get, make, free, to_bool) = (
            self.api.get_mboard_sensor?,
            self.api.sensor_make?,
            self.api.sensor_free?,
            self.api.sensor_to_bool?,
        );
        let name = cstr("ref_locked");
        for i in 0..12 {
            let mut sv: ffi::Sensor = std::ptr::null_mut();
            let mut locked = false;
            // SAFETY: a sensor value made, filled and freed here
            let got = unsafe {
                if make(&mut sv) != ffi::ERROR_NONE || sv.is_null() {
                    return None;
                }
                let ok = get(self.dev, name.as_ptr(), 0, &mut sv) == ffi::ERROR_NONE
                    && to_bool(sv, &mut locked) == ffi::ERROR_NONE;
                free(&mut sv);
                ok
            };
            if !got {
                return None;
            }
            if locked {
                return Some("USRP: reference locked".into());
            }
            if i < 11 {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        Some("USRP: the reference clock is NOT locked (check the 10 MHz / GPSDO cable and that the signal is present)".into())
    }

    pub(crate) fn setup(&mut self, o: &Options, want: f64) -> Result<()> {
        let (api, dev, ch) = (self.api, self.dev, self.ch);
        self.pick_source(false, &o.clock)?;
        self.pick_source(true, &o.time)?;
        if !o.clock.is_empty() && o.clock != "default" {
            self.notes.extend(self.ref_lock_note());
        }
        let mut n = 0usize;
        // SAFETY: plain calls on the open handle
        if let Some(f) = api.get_rx_num_channels
            && unsafe { f(dev, &mut n) } == ffi::ERROR_NONE
            && ch >= n
        {
            return Err(Error::Unsupported(format!(
                "USRP: this radio has {n} receive channel(s), channel={ch} was asked for (they count from 0)"
            )));
        }
        if !o.antenna.is_empty() {
            // SAFETY: as above
            let offered = api
                .get_rx_antennas
                .and_then(|f| api.strings(|v| unsafe { f(dev, ch, v) }))
                .unwrap_or_default();
            if !offered.is_empty() && !offered.iter().any(|a| a.eq_ignore_ascii_case(&o.antenna)) {
                return Err(Error::Unsupported(format!(
                    "USRP: this channel has no input \"{}\" (it offers: {})",
                    o.antenna,
                    offered.join(", ")
                )));
            }
            let name = offered
                .iter()
                .find(|a| a.eq_ignore_ascii_case(&o.antenna))
                .cloned()
                .unwrap_or(o.antenna.clone());
            let Some(set) = api.set_rx_antenna else {
                return Err(Error::Unsupported(
                    "USRP: this UHD cannot pick the antenna input".into(),
                ));
            };
            let c = cstr(&name);
            // SAFETY: as above
            if unsafe { set(dev, c.as_ptr(), ch) } != ffi::ERROR_NONE {
                return Err(self.fail(&format!("the input {name} was refused")));
            }
        }
        // SAFETY: as above
        self.freq_range = api
            .get_rx_freq_range
            .and_then(|f| api.range(|r| unsafe { f(dev, ch, r) }));
        self.gain_range = api
            .range(|r| unsafe { (api.get_rx_gain_range)(dev, std::ptr::null(), ch, r) })
            .unwrap_or((0.0, 76.0));
        self.elements = self.read_elements();
        self.set_rate(want)?;
        let bw = o.bandwidth.unwrap_or(self.rate * 0.95).max(0.2e6);
        // SAFETY: as above (UHD clips a filter it does not have; not an error)
        unsafe { (api.set_rx_bandwidth)(dev, bw, ch) };
        self.tune(self.center)?;
        self.apply_gain(o.gain_db.map(|g| g as f32))
    }

    fn read_elements(&self) -> Vec<Element> {
        let (api, dev, ch) = (self.api, self.dev, self.ch);
        let Some(f) = api.get_rx_gain_names else {
            return Vec::new();
        };
        // SAFETY: plain calls on the open handle
        let names = api
            .strings(|v| unsafe { f(dev, ch, v) })
            .unwrap_or_default();
        names
            .into_iter()
            .take(12)
            .filter_map(|name| {
                let c = cstr(&name);
                let (lo, hi) =
                    api.range(|r| unsafe { (api.get_rx_gain_range)(dev, c.as_ptr(), ch, r) })?;
                (hi > lo).then_some(Element { name, lo, hi })
            })
            .collect()
    }

    fn set_rate(&mut self, want: f64) -> Result<()> {
        let (api, dev, ch) = (self.api, self.dev, self.ch);
        // SAFETY: plain calls on the open handle
        let (lo, hi) = api
            .range(|r| unsafe { (api.get_rx_rates)(dev, ch, r) })
            .unwrap_or((0.2e6, 61.44e6));
        let want = if want > 0.0 { want } else { 2.4e6 };
        // The range is the one of the master clock in use: a B2xx raises its
        // clock for a faster rate, so the rate is asked for as it is first
        // and the range's end only when it is refused.
        let ok = unsafe { (api.set_rx_rate)(dev, want, ch) } == ffi::ERROR_NONE
            || unsafe { (api.set_rx_rate)(dev, want.clamp(lo, hi), ch) } == ffi::ERROR_NONE;
        if !ok {
            return Err(self.fail(&format!(
                "the sample rate {:.3} Msps was refused",
                want / 1e6
            )));
        }
        let mut actual = want;
        unsafe { (api.get_rx_rate)(dev, ch, &mut actual) };
        if actual <= 0.0 {
            actual = want;
        }
        if (actual - want).abs() > 1.0 {
            self.notes.push(format!(
                "USRP: runs at {:.4} Msps ({:.4} Msps was asked for)",
                actual / 1e6,
                want / 1e6
            ));
        }
        self.rate = actual;
        Ok(())
    }

    /// Tunes to `f` (the clock correction taken out: UHD has none of its own).
    pub(crate) fn tune(&mut self, f: Hz) -> Result<Hz> {
        if let Some((lo, hi)) = self.freq_range
            && !(lo..=hi).contains(&f)
        {
            return Err(Error::Unsupported(format!(
                "USRP: {:.3} MHz is outside this radio's range ({:.0}-{:.0} MHz)",
                f / 1e6,
                lo / 1e6,
                hi / 1e6
            )));
        }
        let hz = if self.ppm == 0.0 {
            f
        } else {
            f / (1.0 + self.ppm * 1e-6)
        };
        let mut req = ffi::TuneRequest {
            target_freq: hz,
            rf_freq_policy: ffi::POLICY_AUTO,
            rf_freq: 0.0,
            dsp_freq_policy: ffi::POLICY_AUTO,
            dsp_freq: 0.0,
            args: c"".as_ptr() as *mut _,
        };
        let mut res = ffi::TuneResult::default();
        // SAFETY: a plain call on the open handle; UHD only reads req.args
        if unsafe { (self.api.set_rx_freq)(self.dev, &mut req, self.ch, &mut res) }
            != ffi::ERROR_NONE
        {
            return Err(self.fail(&format!("the frequency {:.6} MHz was refused", f / 1e6)));
        }
        self.center = f;
        Ok(f)
    }

    /// The overall gain in dB, or None: the radio's own AGC where it has
    /// one (B2xx), else two thirds of the range.
    pub(crate) fn apply_gain(&mut self, db: Option<f32>) -> Result<()> {
        let (api, dev, ch) = (self.api, self.dev, self.ch);
        let (lo, hi) = self.gain_range;
        if db.is_none()
            && let Some(agc) = api.set_rx_agc
            // SAFETY: a plain call on the open handle (refused by radios without AGC)
            && unsafe { agc(dev, true, ch) } == ffi::ERROR_NONE
        {
            self.agc = true;
            return Ok(());
        }
        self.agc_off();
        let g = db
            .map_or(lo + (hi - lo) * 2.0 / 3.0, f64::from)
            .clamp(lo, hi);
        // SAFETY: as above
        if unsafe { (api.set_rx_gain)(dev, g, ch, c"".as_ptr()) } != ffi::ERROR_NONE {
            return Err(self.fail("the gain was refused"));
        }
        Ok(())
    }

    pub(crate) fn agc_off(&mut self) {
        if self.agc
            && let Some(agc) = self.api.set_rx_agc
        {
            // SAFETY: a plain call on the open handle
            unsafe { agc(self.dev, false, self.ch) };
        }
        self.agc = false;
    }
}
