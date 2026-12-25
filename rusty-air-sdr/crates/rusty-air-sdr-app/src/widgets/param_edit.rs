// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the control of a setting shows, between the user's hand and the value that the engine reports.
//!
//! A control of a filter width sends while it is held (`channel_width::is_live`). The engine answers some
//! milliseconds later, so its answers are older than the control: they must not pull it back.

/// The engine has this long to report a value that was sent, seconds. Then its own value counts (it refused). Longer
/// than a busy computer takes: a control that goes back and then forth is worse than a refusal that shows late.
pub(crate) const ANSWER_TIME: f64 = 3.0;

/// A typed number for a setting with the name `name`: also with a decimal comma, and with "Hz" or "kHz" after it. The
/// result is in the unit of the name ("Bandwidth (kHz)").
pub(super) fn typed_number(name: &str, text: &str) -> Option<f64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\u{2212}' { '-' } else { c.to_ascii_lowercase() }).collect();
    let (number, unit) = match text.strip_suffix("hz") {
        Some(t) => t.strip_suffix('k').map_or((t, Some(1.0)), |t| (t, Some(1e3))),
        None => (text.as_str(), None),
    };
    let own = [("(kHz)", 1e3), ("(Hz)", 1.0)].into_iter().find(|u| name.contains(u.0)).map(|u| u.1);
    let k = match (unit, own) {
        (Some(unit), Some(own)) => unit / own,
        (Some(_), None) => return None,
        (None, _) => 1.0,
    };
    // "2,400" Hz has a comma between the thousands: nobody wants 2.4 Hz. "2.4,5" stays wrong
    let thousands = unit.or(own) == Some(1.0) && number.split_once(',').is_some_and(|(_, t)| t.len() == 3);
    let number = if number.contains('.') { number.to_owned() } else { number.replacen(',', if thousands { "" } else { "." }, 1) };
    number.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v * k)
}

/// One setting.
#[derive(Default)]
pub(super) struct ParamEdit {
    /// The value last taken from the engine.
    seen: String,
    /// The value in the control.
    pub value: String,
    /// The control is held.
    pub held: bool,
    /// The last value sent that the engine did not report yet, and until when to wait for it.
    sent: Option<(String, f64)>,
}

/// The same number (the receiver keeps fewer digits), or the same text.
pub(crate) fn same(a: &str, b: &str) -> bool {
    match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        (Ok(a), Ok(b)) => (a - b).abs() <= 1e-5 * a.abs().max(b.abs()),
        _ => a == b,
    }
}

impl ParamEdit {
    pub fn new(engine: &str) -> ParamEdit {
        ParamEdit { seen: engine.to_owned(), value: engine.to_owned(), ..ParamEdit::default() }
    }

    /// The engine reports `engine` at the time `now`: the control takes it when it is news.
    pub fn follow(&mut self, engine: &str, now: f64) {
        if self.held {
            return;
        }
        if let Some((v, until)) = &self.sent {
            let taken = same(v, engine);
            if !taken && now < *until {
                return;
            }
            self.sent = None;
            if !taken {
                self.value = engine.to_owned(); // refused
            }
        }
        if self.seen != engine {
            self.seen = engine.to_owned();
            self.value = engine.to_owned();
        }
    }

    /// The live control was moved or let go: true when its value is to be sent, which is so once for each value.
    pub fn send_live(&mut self, now: f64) -> bool {
        let last = self.sent.as_ref().map_or(&self.seen, |s| &s.0);
        if same(last, &self.value) {
            return false;
        }
        self.sent = Some((self.value.clone(), now + ANSWER_TIME));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_value_does_not_pull_the_control_back() {
        let mut e = ParamEdit::new("10");
        e.held = true;
        for (v, t) in [("10.5", 0.0), ("11", 0.02), ("11.123456789", 0.04)] {
            e.value = v.into();
            assert!(e.send_live(t));
            assert!(!e.send_live(t), "{v} went twice");
            e.follow("10.5", t);
            assert_eq!(e.value, v);
        }
        // let go: the answers on their way are still older
        e.held = false;
        e.follow("11", 0.05);
        assert_eq!(e.value, "11.123456789");
        // the answer, with the digits that the receiver has; then a new value from elsewhere
        e.follow("11.123457", 0.06);
        assert_eq!(e.value, "11.123457");
        e.follow("6", 0.07);
        assert_eq!(e.value, "6");
    }

    #[test]
    fn a_typed_number_can_have_a_comma_and_a_unit() {
        for (name, text, want) in [
            ("Bandwidth (kHz)", "6,5", Some(6.5)),
            ("Bandwidth (kHz)", "7.5kHz", Some(7.5)),
            ("Bandwidth (kHz)", " 7,5 KHZ ", Some(7.5)),
            ("Bandwidth (kHz)", "7500 Hz", Some(7.5)),
            ("High cut (Hz)", "2,4 kHz", Some(2_400.0)),
            ("High cut (Hz)", "2400hz", Some(2_400.0)),
            ("High cut (Hz)", "2 400", Some(2_400.0)),
            ("High cut (Hz)", "2,400", Some(2_400.0)),
            ("High cut (Hz)", "2,400 kHz", Some(2_400.0)),
            ("Level (dB)", "\u{2212}3,5", Some(-3.5)),
            ("Level (dB)", "3 Hz", None),
            ("Bandwidth (kHz)", "1,2,3", None),
            ("Bandwidth (kHz)", "1.2,3", None),
            ("Bandwidth (kHz)", "kHz", None),
            ("Bandwidth (kHz)", "inf", None),
        ] {
            assert_eq!(typed_number(name, text), want, "{name} {text}");
        }
    }

    #[test]
    fn a_refused_value_goes_back_after_a_while() {
        let mut e = ParamEdit::new("10");
        e.value = "11".into();
        assert!(e.send_live(0.0));
        // a slow answer is no refusal
        e.follow("10", 2.0);
        assert_eq!(e.value, "11");
        e.follow("10", 4.0);
        assert_eq!(e.value, "10");
        // the engine has another value meanwhile
        e.value = "12".into();
        assert!(e.send_live(5.0));
        e.follow("9", 9.0);
        assert_eq!(e.value, "9");
    }
}
