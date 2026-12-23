// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The guide `docs/PLUGINS.md` must stay true: its manifests are correct, and the plugin that it
//! prints builds, installs and runs as printed.

mod common;

use common::TempDir;
use rusty_air_sdr_core::{Complex32, Receiver, RxOutput};
use rusty_air_sdr_plugin::Plugin;
use rusty_air_sdr_plugin::manage::install;
use rusty_air_sdr_plugin::manifest::parse;
use std::path::Path;

const GUIDE: &str = include_str!("../../../docs/PLUGINS.md");
const GIT: &str = "git = \"https://github.com/ruslanjan/RustyAirSDR\"";

/// The code blocks of the guide of one language, with the last line of text before each.
fn blocks(language: &str) -> Vec<(&'static str, &'static str)> {
    let fence = format!("```{language}\n");
    GUIDE
        .split(fence.as_str())
        .collect::<Vec<_>>()
        .windows(2)
        .map(|w| (w[0].trim_end().lines().last().unwrap_or(""), w[1].split("```").next().unwrap()))
        .collect()
}

/// The contents of the file that the guide prints below the line `` `acme-loud/<name>`: ``.
fn file(language: &str, name: &str) -> &'static str {
    let title = format!("`acme-loud/{name}`:");
    blocks(language).iter().find(|b| b.0 == title).unwrap_or_else(|| panic!("no block {title}")).1
}

#[test]
fn the_manifests_of_the_guide_are_correct() {
    let manifests: Vec<_> = blocks("toml")
        .into_iter()
        .map(|b| b.1)
        .filter(|t| t.contains("abi = ") || t.starts_with("[[codec]]") || t.starts_with("[[signature]]"))
        .collect();
    assert_eq!(manifests.len(), 3, "the plugin, the codec and the signature");
    for t in manifests {
        // a part of a manifest gets the lines that each manifest has
        let head = if t.contains("abi = ") { "" } else { "abi = 1\nid = \"part\"\nwasm = \"p.wasm\"\n" };
        let m = parse(&format!("{head}{t}")).unwrap_or_else(|e| panic!("{e}\n{t}"));
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        // released programs of interface version 1 take a default only as text
        let mut defaults = t.lines().filter_map(|l| l.strip_prefix("default = "));
        assert!(defaults.all(|d| d.starts_with('"')), "{t}");
    }
}

#[test]
fn each_field_of_the_guide_is_known() {
    let known = include_str!("../src/known.rs");
    let manifest = GUIDE.split("\n## 4. ").nth(1).unwrap().split("\n## 5. ").next().unwrap();
    let signature = GUIDE.split("\n## 8. ").nth(1).unwrap().split("\n## 9. ").next().unwrap();
    let mut n = 0;
    for row in manifest.lines().chain(signature.lines()).filter(|l| l.starts_with("| `")) {
        for field in row.split('|').nth(1).unwrap().split('`').skip(1).step_by(2) {
            assert!(known.contains(&format!("\"{field}\"")), "{field}");
            n += 1;
        }
    }
    assert!(n > 40, "{n} fields");
}

#[test]
fn the_printed_plugin_builds_installs_and_runs() {
    let (t, user) = (TempDir::new("guide"), TempDir::new("guide-user"));
    let dir = t.0.join("acme-loud");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    // the only change: the SDK of this source tree, not the one on the network
    let cargo = file("toml", "Cargo.toml");
    assert!(cargo.contains(GIT));
    let sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/sdk/rust");
    let cargo = cargo.replace(GIT, &format!("path = '{}'", sdk.display()));
    std::fs::write(dir.join("Cargo.toml"), cargo).unwrap();
    std::fs::write(dir.join("plugin.toml"), file("toml", "plugin.toml")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), file("rust", "src/lib.rs")).unwrap();
    if !common::build_wasm(&dir, &dir.join("target")) {
        return;
    }
    assert_eq!(install(&dir, &user.0).unwrap().id, "acme_loud");
    let p = Plugin::load(&user.0.join("acme_loud")).unwrap();
    let mut rx = p.receiver(0).unwrap();
    let mut out = RxOutput::default();
    rx.process(&vec![Complex32::new(0.9, 0.0); 4096], &mut out);
    assert_eq!((rx.error(), out.decodes[0].summary.as_str()), ("", "strong signal"));
    rx.set_param("threshold", "2").unwrap();
    rx.process(&vec![Complex32::new(0.9, 0.0); 4096], &mut out);
    assert_eq!((out.decodes.len(), rx.status().text.as_str()), (1, "no signal"));
}
