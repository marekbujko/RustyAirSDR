// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The commands of the stock firmware radio (libfobos `fobos_rx_*`).

use super::*;

impl Radio for StockRadio {
    fn rates(&self) -> Vec<f64> {
        let mut v = RATES.to_vec();
        v.sort_by(f64::total_cmp);
        v
    }

    fn info(&self) -> String {
        format!("hardware {}, firmware {}", self.hw, self.fw)
    }

    /// `fobos_rx_set_samplerate`: the nearest listed rate.
    fn set_rate(&mut self, hz: f64) -> Result<f64> {
        let mut i_min = 0;
        let mut df_min = RATES[0];
        for (i, r) in RATES.iter().enumerate() {
            if (hz - r).abs() < df_min {
                df_min = (hz - r).abs();
                i_min = i;
            }
        }
        let p1 = P1S[i_min] * 128 - 512;
        self.si_msynth(2, p1, 0, 1, 0)?;
        self.si_msynth(3, p1, 0, 1, 0)?;
        let value = RATES[i_min];
        self.set_lpf(value * 0.8)?;
        self.set_bandwidth(value * 0.8)?;
        Ok(value)
    }

    fn set_direct(&mut self, on: bool) -> Result<()> {
        if self.direct == on {
            return Ok(());
        }
        self.gpo &= !(LPF_A0 | LPF_A1);
        let rev2 = self.hw.starts_with('2');
        if on {
            if rev2 {
                self.gpo |= LPF_A0 | LPF_A1;
            }
            self.gpo &= !NENBL_HF;
            self.commit_gpo()?;
            self.si_clock(16, false)?;
            self.si_clock(20, false)?;
            self.rffc_enable(false)?;
        } else {
            self.lpf_idx = self.lpf_idx.min(2);
            self.gpo |= if rev2 {
                self.lpf_bits()
            } else {
                LPF_A0 | LPF_A1
            };
            self.gpo |= NENBL_HF;
            self.commit_gpo()?;
            self.si_clock(16, true)?;
            self.si_clock(20, true)?;
            self.rffc_enable(true)?;
        }
        self.direct = on;
        Ok(())
    }

    /// `fobos_rx_set_frequency`: the band's switches, then the MAX2830 and
    /// the RFFC5071 so that their sum or difference is `hz`.
    fn set_freq(&mut self, hz: f64) -> Result<f64> {
        if self.frequency == hz {
            return Ok(self.frequency);
        }
        let Some(idx) = band_of(hz) else {
            return Err(Error::Unsupported(format!(
                "Fobos SDR: {:.3} MHz is outside the tuner's 50-6900 MHz",
                hz / 1e6
            )));
        };
        let b = &BANDS[idx];
        if self.band != Some(idx) {
            let g = &mut self.gpo;
            match b.presel {
                Presel::Bypass => *g &= !(PRESEL_V1 | PRESEL_V2 | LNA_LP_SHD | LNA_HP_SHD),
                Presel::Low => *g = (*g | PRESEL_V1 | LNA_HP_SHD) & !(PRESEL_V2 | LNA_LP_SHD),
                Presel::High => *g = (*g | PRESEL_V2 | LNA_LP_SHD) & !(PRESEL_V1 | LNA_HP_SHD),
            }
            match b.filter {
                IfFilter::None => *g = (*g | MAX2830_ANTSEL) & !(IF_V1 | IF_V2),
                IfFilter::Low => *g = (*g | IF_V1) & !(IF_V2 | MAX2830_ANTSEL),
                IfFilter::High => *g = (*g | IF_V2) & !(IF_V1 | MAX2830_ANTSEL),
            }
            self.commit_gpo()?;
            self.si_clock(16, b.mixer)?;
            self.rffc_enable(b.mixer)?;
            self.band = Some(idx);
        }
        self.swap_iq = b.swap_iq;
        let actual = match b.inject {
            Inject::None => self.max2830_freq(hz)?,
            Inject::Low => {
                let ifa = self.max2830_freq(f64::from(b.if_mhz) * 1e6)?;
                let lo = self.rffc_lo(ifa as u64 + hz as u64)?;
                lo as f64 - ifa
            }
            Inject::High => {
                let ifa = self.max2830_freq(f64::from(b.if_mhz) * 1e6)?;
                let lo = self.rffc_lo((hz as u64).saturating_sub(ifa as u64))?;
                lo as f64 + ifa
            }
        };
        self.frequency = actual;
        Ok(actual)
    }

    fn set_gain(&mut self, lna: u8, vga: u8) -> Result<()> {
        let (lna, vga) = (u32::from(lna.min(3)), u32::from(vga.min(31)));
        if lna != self.lna {
            self.lna = lna;
            self.max2830_gain()?;
        }
        if vga != self.vga {
            self.vga = vga;
            self.max2830_gain()?;
        }
        Ok(())
    }

    fn set_clock(&mut self, external: bool) -> Result<()> {
        if external {
            self.gpo &= !CLKSEL;
        } else {
            self.gpo |= CLKSEL;
        }
        self.commit_gpo()
    }

    fn start(&mut self) -> Result<()> {
        self.out(req::FX3_START, 1, &[], "the stream did not start")?;
        self.gpo &= !ADC_SDI;
        self.commit_gpo()
    }

    fn stop(&mut self) {
        let _ = self.out(req::FX3_START, 0, &[], "stop");
        self.gpo |= ADC_SDI;
        let _ = self.commit_gpo();
    }

    /// `fobos_rx_close`: the converter, the HF path, the mixer and the
    /// clocks off.
    fn close(&mut self) {
        let _ = self.out(req::FX3_START, 0, &[], "stop");
        self.gpo = (self.gpo | ADC_SDI | NENBL_HF) & !(LPF_A0 | LPF_A1);
        let _ = self.commit_gpo();
        let _ = self.rffc_enable(false);
        let _ = self.si_clock(16, false);
        let _ = self.si_clock(20, false);
    }

    fn agile(&self) -> bool {
        false
    }

    fn band_swap(&self) -> bool {
        self.swap_iq
    }
}
