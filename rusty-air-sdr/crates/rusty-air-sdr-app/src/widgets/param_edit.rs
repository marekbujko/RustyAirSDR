// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the control of a setting shows, between the user's hand and the value that the engine reports.
//!
//! A control of a filter width sends while it is held (`channel_width::is_live`). The engine answers some
//! milliseconds later, so its answers are older than the control: they must not pull it back.

/// The engine has this long to report a value that was sent, seconds. Then its own value counts (it refused).
pub(crate) const ANSWER_TIME: f64 = 0.6;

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
    fn a_refused_value_goes_back_after_a_while() {
        let mut e = ParamEdit::new("10");
        e.value = "11".into();
        assert!(e.send_live(0.0));
        e.follow("10", 0.1);
        assert_eq!(e.value, "11");
        e.follow("10", 1.0);
        assert_eq!(e.value, "10");
        // the engine has another value meanwhile
        e.value = "12".into();
        assert!(e.send_live(2.0));
        e.follow("9", 3.0);
        assert_eq!(e.value, "9");
    }
}
