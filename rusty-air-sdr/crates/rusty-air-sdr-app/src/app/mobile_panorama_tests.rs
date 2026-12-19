// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Panorama tab of the Scan page in the phone layout.

use super::*;

#[test]
fn panorama_fits_a_phone_with_finger_sized_controls() {
    let mut app = new_app();
    app.s.workspace = Workspace::Scan;
    app.s.scan_tab = "Panorama".into();
    let mut h = harness(app, PHONE);
    h.run();
    for label in ["Start panorama", "Whole span", "Around tuned"] {
        let r = h.get_by_label(label).rect();
        assert!(r.height() >= 44.0 && r.left() >= 0.0 && r.right() <= PHONE.x + 0.5 && r.bottom() <= PHONE.y, "{label}: {r:?}");
    }
    h.get_by_label("Options").click();
    h.run();
    for label in ["Random order", "Low to high", "Clear", "Save CSV…"] {
        let r = h.get_by_label(label).rect();
        assert!(r.left() >= 0.0 && r.right() <= PHONE.x + 0.5, "{label}: inside the screen: {r:?}");
    }
    let r = h.get_by_label("Clear").rect();
    assert!(r.height() >= 44.0, "finger sized: {r:?}");
    // the sliders' labels are inside the screen too
    for label in ["noise floor dB", "contrast dB", "kept part %"] {
        for n in h.get_all_by_label_contains(label) {
            assert!(n.rect().right() <= PHONE.x + 0.5, "{label}: {:?}", n.rect());
        }
    }
}
