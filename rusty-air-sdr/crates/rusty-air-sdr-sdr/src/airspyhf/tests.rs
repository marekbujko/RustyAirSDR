// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;
use crate::usb::fake::ChanStream;
use std::sync::mpsc;
use std::time::Instant;

type Answer = std::result::Result<Vec<u8>, String>;

/// What the driver did to the radio, in order.
#[derive(Debug, Clone, PartialEq)]
enum Ev {
    Alt(u8),
    ClearHalt,
    Stream(usize, usize),
    /// Request, wIndex.
    In(u8, u16),
    /// Request, wValue, wIndex, data.
    Out(u8, u16, u16, Vec<u8>),
}

/// A radio that refuses every request that libairspyhf would not send: a
/// wrong direction, wValue, wIndex or length, a too low LO, a stream without
/// the alternate setting. Zero IF at 912 and 768 kHz, else low IF.
struct FakeHf {
    log: Arc<Mutex<Vec<Ev>>>,
    /// The answer to GET_FREQ_DELTA; the test may change it.
    delta: Arc<Mutex<Answer>>,
    lists_rates: bool,
    /// False: the request that switches the receiver on fails.
    starts: bool,
    filter_gain: Answer,
    /// Empty: old firmware, which does not know the request.
    att_steps: Vec<f32>,
    flash: Vec<u8>,
    rx: Option<mpsc::Receiver<Vec<u8>>>,
    alt: u8,
    khz: u32,
    rate: Option<usize>,
}

const RATES: [u32; 4] = [912_000, 768_000, 384_000, 192_000];
const LOW_IF: [u8; 4] = [0, 0, 1, 1];

fn stall() -> Answer {
    Err("the radio refused the request".into())
}

impl Control for FakeHf {
    fn vendor_in(&mut self, request: u8, value: u16, index: u16, len: usize) -> Answer {
        lock(&self.log).push(Ev::In(request, index));
        let steps = self.att_steps.len();
        match (request, value, index, len) {
            (req::GET_SAMPLERATES, 0, 0, 4) if self.lists_rates => Ok(4u32.to_le_bytes().to_vec()),
            (req::GET_SAMPLERATES, 0, 4, 16) if self.lists_rates => {
                Ok(RATES.iter().flat_map(|r| r.to_le_bytes()).collect())
            }
            (req::GET_SAMPLERATE_ARCHITECTURES, 0, 4, 4) => Ok(LOW_IF.to_vec()),
            (req::GET_ATT_STEPS, 0, 0, 4) if steps > 0 => Ok((steps as u32).to_le_bytes().to_vec()),
            (req::GET_ATT_STEPS, 0, n, len)
                if n > 0 && usize::from(n) == steps && len == 4 * steps =>
            {
                Ok(self
                    .att_steps
                    .iter()
                    .flat_map(|a| a.to_le_bytes())
                    .collect())
            }
            (req::CONFIG_READ, 0, 0, 256) => Ok(self.flash.clone()),
            (req::GET_FILTER_GAIN, 0, 0, 1) => self.filter_gain.clone(),
            (req::GET_FREQ_DELTA, 0, 0, 4) => lock(&self.delta).clone(),
            (req::GET_BIAS_TEE_COUNT, 0, 0, 4) => Ok(1i32.to_le_bytes().to_vec()),
            _ => stall(),
        }
    }

    fn vendor_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> std::result::Result<(), String> {
        lock(&self.log).push(Ev::Out(request, value, index, data.to_vec()));
        let zero_if = |i: usize| LOW_IF[i] == 0;
        let ok = match (request, value, index, data.len()) {
            (req::SET_FREQ, 0, 0, 4) => {
                self.khz = u32::from_be_bytes(data.try_into().unwrap());
                let zero = self.rate.is_none_or(zero_if);
                self.khz
                    >= if zero {
                        MIN_ZERO_IF_KHZ
                    } else {
                        MIN_LOW_IF_KHZ
                    }
            }
            (req::SET_SAMPLERATE, 0, 0..4, 0) => {
                let i = usize::from(index);
                self.rate = Some(i);
                !zero_if(i) || self.khz >= MIN_ZERO_IF_KHZ
            }
            (req::RECEIVER_MODE, 0, 0, 0) => true,
            // on: only once the stream is open
            (req::RECEIVER_MODE, 1, 0, 0) => self.starts && self.rx.is_none(),
            (
                req::SET_AGC | req::SET_AGC_THRESHOLD | req::SET_LNA | req::SET_BIAS_TEE,
                0..=1,
                0,
                0,
            ) => true,
            (req::SET_ATT, step, 0, 0) => {
                let known = [self.att_steps.len(), 9][usize::from(self.att_steps.is_empty())];
                usize::from(step) < known
            }
            (req::SET_VCTCXO_CALIBRATION, _, 0, 0) => true,
            (req::SET_FRONTEND_OPTIONS, _, _, 0) => true,
            _ => false,
        };
        if ok { Ok(()) } else { stall().map(|_| ()) }
    }
}

impl Port for FakeHf {
    fn select_alt(&mut self, alt: u8) -> Result<()> {
        lock(&self.log).push(Ev::Alt(alt));
        self.alt = alt;
        Ok(())
    }

    fn clear_rx_halt(&mut self) -> Result<()> {
        lock(&self.log).push(Ev::ClearHalt);
        Ok(())
    }

    fn rx_stream(&mut self, transfers: usize, size: usize) -> Result<Box<dyn ByteStream>> {
        lock(&self.log).push(Ev::Stream(transfers, size));
        match self.rx.take() {
            Some(rx) if self.alt == ALT_RX => Ok(Box::new(ChanStream(rx))),
            _ => Err(Error::Device("specified endpoint does not exist".into())),
        }
    }
}

fn flash(magic: u32, ppb: i32, vctcxo: u32, frontend: u32) -> Vec<u8> {
    let mut v = [magic, ppb as u32, vctcxo, frontend]
        .map(u32::to_le_bytes)
        .concat();
    v.resize(256, 0xff);
    v
}

/// A fake with a blank flash and an exact LO, and the sender of its samples.
fn fake() -> (FakeHf, mpsc::Sender<Vec<u8>>) {
    let (tx, rx) = mpsc::channel();
    let f = FakeHf {
        log: Arc::default(),
        delta: Arc::new(Mutex::new(Ok(vec![0; 4]))),
        lists_rates: true,
        starts: true,
        filter_gain: Ok(vec![0]),
        att_steps: DEFAULT_ATT_STEPS.to_vec(),
        flash: vec![0xff; 256],
        rx: Some(rx),
        alt: 0,
        khz: 0,
        rate: None,
    };
    (f, tx)
}

fn start(f: FakeHf, args: &str) -> AirspyHfSource {
    let cfg = HfConfig::from_args(&Args::parse(args), 768e3).unwrap();
    AirspyHfSource::start(Box::new(f), "Airspy HF+ 1".into(), cfg).unwrap()
}

/// The values of the OUT request `r`, in order.
fn sent(log: &Mutex<Vec<Ev>>, r: u8) -> Vec<u16> {
    let values = |e: &Ev| match e {
        Ev::Out(q, v, ..) if *q == r => Some(*v),
        _ => None,
    };
    lock(log).iter().filter_map(values).collect()
}

/// The LOs set (kHz), in order.
fn tuned(log: &Mutex<Vec<Ev>>) -> Vec<u32> {
    let khz = |e: &Ev| match e {
        Ev::Out(req::SET_FREQ, _, _, d) => Some(u32::from_be_bytes(d[..].try_into().unwrap())),
        _ => None,
    };
    lock(log).iter().filter_map(khz).collect()
}

fn offset(s: &AirspyHfSource) -> f64 {
    s.mix.offset()
}

/// `n` samples of a tone at `hz` as the radio sends them: Q, then I.
fn wire_tone(hz: f64, rate: f64, n: usize) -> Vec<u8> {
    (0..n)
        .flat_map(|k| {
            let p = 2.0 * std::f64::consts::PI * hz * k as f64 / rate;
            let i = (16000.0 * p.cos()) as i16;
            let q = (16000.0 * p.sin()) as i16;
            [q.to_le_bytes(), i.to_le_bytes()].concat()
        })
        .collect()
}

fn read_n(s: &mut AirspyHfSource, n: usize) -> Vec<Complex32> {
    let mut got = Vec::new();
    let mut buf = vec![Complex32::default(); 4096];
    let until = Instant::now() + Duration::from_secs(5);
    while got.len() < n && Instant::now() < until {
        let k = s.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..k]);
    }
    assert_eq!(got.len(), n);
    got
}

/// The frequency of a clean tone, from the mean phase step.
fn tone_hz(v: &[Complex32], rate: f64) -> f64 {
    let step: Complex32 = v.windows(2).map(|w| w[1] * w[0].conj()).sum();
    f64::from(step.arg()) * rate / (2.0 * std::f64::consts::PI)
}

#[test]
fn gain_and_tuning_words() {
    let att = |db| att_for(&DEFAULT_ATT_STEPS, db);
    assert_eq!(att(48.0), (0, 48.0));
    assert_eq!(att(50.0), (0, 48.0));
    assert_eq!(att(42.0), (1, 42.0));
    // halfway: the step that attenuates more
    assert_eq!(att(45.0), (1, 42.0));
    assert_eq!(att(45.5), (0, 48.0));
    assert_eq!(att(0.0), (8, 0.0));
    assert_eq!(att(f32::NAN), (8, 0.0));
    // each whole step as before: (48 - gain) / 6
    assert!((0..=8).all(|i| att(48.0 - 6.0 * f32::from(i)).0 == i));
    // zero IF: 5 kHz above; low IF: on the centre
    assert_eq!(tuning(7_100_000.0, 0, false), (7105, -5000.0));
    assert_eq!(tuning(7_100_300.0, 0, false), (7105, -4700.0));
    assert_eq!(tuning(7_100_300.0, 0, true), (7100, 300.0));
    assert_eq!(tuning(7_100_700.0, 0, true), (7101, -300.0));
    // the lowest LO
    assert_eq!(tuning(100_000.0, 0, false), (180, -80_000.0));
    assert_eq!(tuning(60_000.0, 0, true), (84, -24_000.0));
    assert_eq!(tuning(f64::NAN, 0, true), (84, -84_000.0));
    // 10 MHz + 50 ppm
    let (k, off) = tuning(10e6, 50_000, true);
    assert_eq!(k, 10_001);
    assert!((off + 500.0).abs() < 1e-6);
    // the sizes of libairspyhf
    assert_eq!(transfer_bytes(768_000), 39 * 512);
    assert_eq!(transfer_bytes(192_000), 10 * 512);
    assert_eq!(transfer_bytes(1), 512);
    assert!(HfConfig::from_args(&Args::parse("agc=sometimes"), 1e6).is_err());
}

#[test]
fn start_sequence() {
    let (mut f, _tx) = fake();
    f.flash = flash(CALIBRATION_MAGIC, 0, 0x8123, 0x0002_0005);
    let log = f.log.clone();
    let s = start(f, "freq=7.1M,gain=30");
    let out = |r, v| Ev::Out(r, v, 0, vec![]);
    let freq = |khz: u32| Ev::Out(req::SET_FREQ, 0, 0, khz.to_be_bytes().to_vec());
    let want = vec![
        Ev::Alt(1),
        out(req::RECEIVER_MODE, 0),
        Ev::In(req::GET_SAMPLERATES, 0),
        Ev::In(req::GET_SAMPLERATES, 4),
        Ev::In(req::GET_SAMPLERATE_ARCHITECTURES, 4),
        Ev::In(req::GET_ATT_STEPS, 0),
        Ev::In(req::GET_ATT_STEPS, 9),
        Ev::In(req::CONFIG_READ, 0),
        out(req::SET_VCTCXO_CALIBRATION, 0x8123),
        Ev::Out(req::SET_FRONTEND_OPTIONS, 5, 2, vec![]),
        Ev::ClearHalt,
        freq(180),
        Ev::Out(req::SET_SAMPLERATE, 0, 1, vec![]),
        Ev::In(req::GET_FILTER_GAIN, 0),
        freq(7105),
        Ev::In(req::GET_FREQ_DELTA, 0),
        out(req::SET_AGC, 0),
        out(req::SET_ATT, 3),
        // after the front end options
        out(req::SET_LNA, 0),
        Ev::In(req::GET_BIAS_TEE_COUNT, 0),
        out(req::SET_BIAS_TEE, 0),
        out(req::RECEIVER_MODE, 0),
        Ev::ClearHalt,
        Ev::Stream(16, 39 * 512),
        out(req::RECEIVER_MODE, 1),
    ];
    assert_eq!(*lock(&log), want);
    drop(s);
    assert_eq!(lock(&log)[want.len()..], [out(req::RECEIVER_MODE, 0)]);
}

#[test]
fn a_tone_above_the_centre_stays_above_it() {
    // zero IF and low IF, with an LO that is 250 Hz off
    for (rate, lo) in [(768e3, 7_105_000.0), (192e3, 7_100_000.0)] {
        let (f, tx) = fake();
        *lock(&f.delta) = Ok(vec![2, 1, 0, 0]);
        let mut s = start(f, &format!("freq=7.1003M,rate={rate}"));
        assert_eq!(s.sample_rate(), rate);
        assert_eq!(s.low_if(), rate < 700e3);
        for tone in [0.0, 12_000.0, -12_000.0] {
            let raw = 7_100_300.0 + tone - lo + 250.0;
            tx.send(wire_tone(raw, rate, 4000)).unwrap();
            let v = read_n(&mut s, 4000);
            let hz = tone_hz(&v, rate);
            assert!((hz - tone).abs() < 5.0, "{rate} {tone}: {hz}");
            assert!((v[100].norm() - 16000.0 / 32768.0).abs() < 5e-3);
        }
    }
}

#[test]
fn the_filter_gain_scales_the_samples() {
    for (answer, k) in [(Ok(vec![20]), 0.1), (stall(), 1.0), (Ok(vec![]), 1.0)] {
        let (mut f, tx) = fake();
        f.filter_gain = answer;
        let mut s = start(f, "freq=7M");
        tx.send(wire_tone(0.0, 768e3, 10)).unwrap();
        let v = read_n(&mut s, 10);
        // the balancer starts with an amplitude correction of 0.45 %
        assert!(
            (v[5].norm() - k * 16000.0 / 32768.0).abs() < 3e-3 * k,
            "{k}"
        );
    }
}

#[test]
fn retune_uses_the_reported_delta() {
    let (f, _tx) = fake();
    let (log, delta) = (f.log.clone(), f.delta.clone());
    // -1.5 kHz: -3 with one bit of fraction
    *lock(&delta) = Ok(vec![1, 0xfd, 0xff, 0xff]);
    let mut s = start(f, "freq=14M,rate=192k");
    assert_eq!(tuned(&log), [14_000]);
    assert_eq!(offset(&s), -1500.0);
    // the same kHz: only the mixer moves
    s.set_center_frequency(14_000_200.0).unwrap();
    assert_eq!(tuned(&log), [14_000]);
    assert_eq!(offset(&s), -1300.0);
    // the balancer measures again only after the LO moved
    assert!(s.mix.take_lo_moved());
    s.set_center_frequency(14_000_300.0).unwrap();
    assert!(!s.mix.take_lo_moved());
    // no answer or a short one: the last delta stays
    for (answer, khz) in [(stall(), 14_074), (Ok(vec![0; 3]), 14_080)] {
        *lock(&delta) = answer;
        s.set_center_frequency(f64::from(khz) * 1e3).unwrap();
        assert_eq!(tuned(&log).last(), Some(&khz));
        assert_eq!(offset(&s), -1500.0);
    }
    *lock(&delta) = Ok(vec![8, 0x00, 0x01, 0x00]);
    s.set_center_frequency(50_000.0).unwrap();
    assert_eq!(tuned(&log).last(), Some(&84));
    assert_eq!(offset(&s), -33_000.0);
}

#[test]
fn stored_calibration_is_used() {
    // 10 MHz * (1 + 50 ppm - 10 ppm) = 10.0004 MHz
    let (mut f, _tx) = fake();
    f.flash = flash(CALIBRATION_MAGIC, 50_000, 7, 0);
    let log = f.log.clone();
    let s = start(f, "freq=10M,rate=192k,ppm=10");
    assert_eq!(tuned(&log), [10_000]);
    assert!((offset(&s) - 400.0).abs() < 1e-6);
    assert_eq!(sent(&log, req::SET_VCTCXO_CALIBRATION), [7]);
    assert_eq!(sent(&log, req::SET_FRONTEND_OPTIONS), [0]);
    // another magic, or a short answer: nothing of it is used
    let short = flash(CALIBRATION_MAGIC, 50_000, 7, 1)[..16].to_vec();
    for flash in [flash(1, 50_000, 7, 1), short] {
        let (mut f, _tx) = fake();
        f.flash = flash;
        let log = f.log.clone();
        let s = start(f, "freq=10M,rate=192k");
        assert_eq!(offset(&s), 0.0);
        assert!(sent(&log, req::SET_VCTCXO_CALIBRATION).is_empty());
        assert!(sent(&log, req::SET_FRONTEND_OPTIONS).is_empty());
    }
}

#[test]
fn a_radio_without_a_rate_list_runs_at_768k() {
    let (mut f, _tx) = fake();
    f.lists_rates = false;
    let log = f.log.clone();
    let s = start(f, "freq=7M,rate=192k");
    assert_eq!(s.sample_rate(), 768e3);
    assert!(!s.low_if());
    assert!(lock(&log).contains(&Ev::Out(req::SET_SAMPLERATE, 0, 0, vec![])));
    assert_eq!(tuned(&log), [180, 7005]);
}

#[test]
fn only_the_user_switches_the_preamp() {
    let (mut f, _tx) = fake();
    f.flash = flash(CALIBRATION_MAGIC, 0, 0, u32::MAX);
    let log = f.log.clone();
    let mut s = start(f, "freq=7M,gain=48,bias=on");
    s.set_gain(None).unwrap();
    assert!(s.describe().contains("AGC low"));
    s.set_gain(Some(48.0)).unwrap();
    s.set_center_frequency(14e6).unwrap();
    assert_eq!(sent(&log, req::SET_LNA), [0]);
    assert_eq!(sent(&log, req::SET_AGC), [0, 1, 0]);
    assert_eq!(sent(&log, req::SET_AGC_THRESHOLD), [0]);
    s.set_amp(true).unwrap();
    assert_eq!(sent(&log, req::SET_LNA), [0, 1]);
    drop(s);
    assert_eq!(sent(&log, req::SET_BIAS_TEE), [1, 0]);
    assert_eq!(sent(&log, req::RECEIVER_MODE), [0, 0, 1, 0]);
    // the flash is never written
    assert!(!lock(&log).iter().any(|e| matches!(e, Ev::Out(6, ..))));
}

#[test]
fn dc_is_removed_only_at_zero_if() {
    for (rate, left) in [(768e3, 0.0), (192e3, 16000.0 / 32768.0)] {
        let (f, tx) = fake();
        let mut s = start(f, &format!("freq=7M,rate={rate}"));
        let n = 100_000;
        tx.send(wire_tone(0.0, rate, n)).unwrap();
        let v = read_n(&mut s, n);
        assert!(
            (v[n - 1].norm() - left).abs() < 1e-3,
            "{rate}: {}",
            v[n - 1]
        );
    }
}

/// A tone with its I/Q gain 5 % off: only at zero IF is its image removed.
#[test]
fn the_image_is_removed_only_at_zero_if() {
    for (rate, clean) in [(768e3, true), (192e3, false)] {
        let (f, tx) = fake();
        let mut s = start(f, &format!("freq=7M,rate={rate}"));
        let n = 900_000;
        let mut b = wire_tone(rate / 8.0, rate, n);
        for p in b.chunks_exact_mut(4) {
            let i = f32::from(i16::from_le_bytes([p[2], p[3]])) * 1.05;
            p[2..].copy_from_slice(&(i as i16).to_le_bytes());
        }
        tx.send(b).unwrap();
        let v = read_n(&mut s, n);
        // without an image the level is the same in every sample
        let (lo, hi) = v[n - 64..]
            .iter()
            .fold((9f32, 0f32), |(a, b), s| (a.min(s.norm()), b.max(s.norm())));
        assert_eq!(hi / lo < 1.002, clean, "{rate}: {lo}..{hi}");
    }
}

#[test]
fn the_attenuator_steps_of_the_radio() {
    for (steps, gain, index, shown) in [
        (vec![0.0, 10.0, 20.0], "30", 2, "gain 28 dB"),
        (vec![0.0, 0.5, 1.0, 40.0], "47.4", 1, "gain 47.5 dB"),
        // none listed, or no numbers: 9 steps of 6 dB
        (vec![], "30", 3, "gain 30 dB"),
        (vec![0.0, f32::NAN, 1.0, 2.0], "30", 3, "gain 30 dB"),
    ] {
        let (mut f, _tx) = fake();
        f.att_steps = steps;
        let log = f.log.clone();
        let mut s = start(f, &format!("freq=7M,gain={gain}"));
        assert_eq!(sent(&log, req::SET_ATT), [index]);
        assert!(s.describe().contains(shown), "{}", s.describe());
        s.set_gain(Some(48.0)).unwrap();
        assert_eq!(sent(&log, req::SET_ATT), [index, 0]);
    }
}

#[test]
fn a_failed_start_leaves_receiver_and_antenna_power_off() {
    // no stream; then a receiver that may be on although the request failed
    for stream in [false, true] {
        let (mut f, tx) = fake();
        if stream {
            f.starts = false;
        } else {
            f.rx = None;
        }
        let log = f.log.clone();
        let cfg = HfConfig::from_args(&Args::parse("freq=7M,bias=on"), 768e3).unwrap();
        assert!(AirspyHfSource::start(Box::new(f), "x".into(), cfg).is_err());
        assert_eq!(sent(&log, req::SET_BIAS_TEE), [1, 0]);
        let receiver: &[u16] = if stream { &[0, 0, 1, 0] } else { &[0, 0, 0] };
        assert_eq!(sent(&log, req::RECEIVER_MODE), receiver);
        // the reader has let go of the stream
        assert!(tx.send(vec![0; 4]).is_err());
    }
}
