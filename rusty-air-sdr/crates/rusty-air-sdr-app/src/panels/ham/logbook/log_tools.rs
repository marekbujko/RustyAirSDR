// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The log tools of the Log page: the QSOs that the other pages finished,
//! the Cabrillo export of the whole log, QSL confirmations from an ADIF
//! file, and a country file (cty.dat) instead of the built-in table. Files
//! only: nothing is sent or downloaded.

use super::*;
use rusty_air_sdr_ham::contest::{CONTESTS, ContestLog, ContestQso, ContestStation, cabrillo_mode};
use rusty_air_sdr_ham::log::{QslSource, merge_confirmations, qsl_summary};

/// "Undo add K1ABC", or `plain` when there is nothing to undo.
pub(super) fn label_or(label: String, plain: &str) -> String {
    if label.is_empty() { plain.to_owned() } else { label }
}

/// The whole log as a Cabrillo file (every QSO, with its exchange).
pub(super) fn cabrillo_all(qsos: &[LogQso], my_call: &str, my_grid: &str) -> String {
    let def = CONTESTS.iter().find(|d| d.id == "serial").unwrap_or(&CONTESTS[0]);
    let mut cl = ContestLog::new(def);
    for q in qsos {
        let join = |a: &str, b: &str| format!("{a} {b}").trim().to_owned();
        cl.add(ContestQso {
            call: q.call.clone(),
            band: q.band.clone(),
            mode: cabrillo_mode(&q.mode).into(),
            freq_hz: q.freq_hz,
            utc: q.start_utc,
            sent: join(&q.rst_sent, &q.stx),
            rcvd: join(&q.rst_rcvd, &q.srx),
        });
    }
    let st = ContestStation { my_call: my_call.into(), my_grid: my_grid.into(), ..Default::default() };
    cl.cabrillo(&st).replace("CONTEST: \n", "")
}

impl LogPanel {
    /// The enrich step of the logbook: the loaded country file or the built-in table.
    pub(super) fn enricher(&self) -> Option<rusty_air_sdr_ham::log::Enrich> {
        match &self.cty {
            Some(db) => {
                let db = db.clone();
                Some(Box::new(move |q: &mut LogQso| db.enrich(q)))
            }
            None => Some(Box::new(|q: &mut LogQso| DxccDb::builtin().enrich(q))),
        }
    }

    /// "Country file...": the new file takes the place of the one in use only when it can be read.
    fn pick_cty(&mut self, path: String) {
        match read_cty(&path) {
            Ok(_) => {
                self.s.cty_path = path;
                self.load_cty();
            }
            Err(e) => {
                crate::filedlg::forget_kept(std::path::Path::new(&path));
                let name = std::path::Path::new(&path).file_name().unwrap_or_default().to_string_lossy();
                self.status = format!("{name} was not taken: {e}. The country table is the same as before.");
            }
        }
    }

    /// Read the country file of the settings (a small file: read here).
    pub(super) fn load_cty(&mut self) {
        self.cty = None;
        self.cty_info.clear();
        if self.s.cty_path.is_empty() {
            self.book.enrich = self.enricher();
            return;
        }
        match read_cty(&self.s.cty_path) {
            Ok(db) => {
                self.cty_info = format!("{} entities, {} prefixes", db.entities().len(), db.prefix_count());
                self.cty = Some(Arc::new(db));
            }
            Err(e) => self.cty_info = format!("Cannot read {}: {e}", self.s.cty_path),
        }
        self.book.enrich = self.enricher();
    }

    /// Add the QSOs that the other pages finished.
    pub(super) fn take_inbox(&mut self) {
        let qs = std::mem::take(&mut self.hub.borrow_mut().inbox);
        if qs.is_empty() {
            return;
        }
        for mut q in qs {
            if q.my_grid.is_empty() {
                q.my_grid = self.s.my_grid.clone();
            }
            self.book.add(q);
        }
        self.changed();
    }

    pub(super) fn tools_ui(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Export Cabrillo...").on_hover_text("Writes the whole log as a Cabrillo 3.0 file").clicked()
                && let Some(p) = save_file("Export Cabrillo", "log.cbr")
            {
                let call = self.book.qsos().iter().rev().find(|q| !q.my_call.is_empty()).map(|q| q.my_call.clone()).unwrap_or_default();
                let text = cabrillo_all(self.book.qsos(), &call, &self.s.my_grid);
                self.export_job = Job::start(move || saved(p, text));
            }
            ui.separator();
            egui::ComboBox::from_id_salt("ham_qsl_src").selected_text(QslSource::ALL[self.qsl_src.min(2)].name()).show_ui(ui, |ui| {
                for (i, s) in QslSource::ALL.iter().enumerate() {
                    ui.selectable_value(&mut self.qsl_src, i, s.name());
                }
            });
            let clicked = ui
                .button("Import QSL confirmations...")
                .on_hover_text("Reads a downloaded ADIF file (LoTW, eQSL, a card list) and marks the matching QSOs confirmed")
                .clicked();
            if let Some(p) = read_file(clicked, "QSL confirmations", &["adi", "adif"]) {
                match std::fs::read(&p) {
                    Ok(b) => {
                        let r = merge_confirmations(&mut self.book, &String::from_utf8_lossy(&b), QslSource::ALL[self.qsl_src.min(2)]);
                        self.status = if r.matched + r.unmatched == 0 {
                            format!("No QSOs in {}: it is not an ADIF file, or it is empty.", p.file_name().unwrap_or_default().to_string_lossy())
                        } else {
                            format!("{} matched, {} newly confirmed, {} not in the log", r.matched, r.newly_confirmed, r.unmatched)
                        };
                        self.changed();
                    }
                    Err(e) => self.status = e.to_string(),
                }
            }
            let q = qsl_summary(self.book.qsos());
            ui.label(RichText::new(format!("QSL: {} confirmed, {} LoTW, {} sent and waiting", q.confirmed, q.lotw, q.pending)).weak());
            ui.separator();
            let clicked = ui.button("Country file...").on_hover_text("Load a cty.dat file you have; this program never downloads it").clicked();
            if let Some(p) = keep_file(clicked, "Country file", &["dat"]) {
                self.pick_cty(p.to_string_lossy().into_owned());
            }
            if !self.s.cty_path.is_empty() && ui.small_button("Built-in").on_hover_text("Use the built-in country table again").clicked() {
                self.s.cty_path.clear();
                self.load_cty();
            }
            let info = if self.s.cty_path.is_empty() { "built-in country table".to_owned() } else { self.cty_info.clone() };
            ui.label(RichText::new(info).weak());
        });
    }
}

fn read_cty(path: &str) -> Result<DxccDb, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > 16 << 20 {
        return Err("the file is too large for a country file".into());
    }
    std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| DxccDb::from_cty(&String::from_utf8_lossy(&b)))
}

/// "Open...": the log to open. The log is written in its place, so a copy from the picker of Android would not do: there
/// the button lists the logs of the shared folder.
#[cfg(not(any(target_os = "android", test)))]
pub(super) fn open_button(ui: &mut Ui) -> Option<PathBuf> {
    if ui.button("Open...").clicked() { dialog("Open log", &["adi", "adif"]).pick_file() } else { None }
}

#[cfg(any(target_os = "android", test))]
pub(super) fn open_button(ui: &mut Ui) -> Option<PathBuf> {
    let mut picked = None;
    crate::widgets::long_menu::long_menu(ui, "Open...", |ui| {
        // room for the text under the list
        ui.set_min_width(240.0);
        let Some(dir) = crate::filedlg::shared_dir().or_else(crate::filedlg::files_dir) else { return };
        let logs = crate::filedlg::list_files(&dir, &["adi", "adif"], MAX_LOGS);
        for p in &logs {
            if ui.button(p.file_name().unwrap_or_default().to_string_lossy()).clicked() {
                picked = Some(p.clone());
                ui.close();
            }
        }
        if logs.len() == MAX_LOGS {
            ui.weak(format!("The newest {MAX_LOGS} are shown."));
        }
        if logs.is_empty() {
            ui.label(format!("No logs in {}.", crate::filedlg::folder_text(&dir.to_string_lossy())));
        }
        ui.add(egui::Label::new(RichText::new("A log of another app: use Import ADIF...").weak()).wrap());
    });
    picked
}

/// Most logs in the list of "Open...", the newest first.
#[cfg(any(target_os = "android", test))]
const MAX_LOGS: usize = 200;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_cabrillo() {
        assert_eq!(label_or(String::new(), "Undo"), "Undo");
        assert_eq!(label_or("Undo add K1ABC".into(), "Undo"), "Undo add K1ABC");
        let q = LogQso {
            call: "W9XYZ".into(),
            band: "20m".into(),
            mode: "FT8".into(),
            freq_hz: 14.074e6,
            start_utc: 1_794_485_100.0,
            rst_sent: "-10".into(),
            rst_rcvd: "-05".into(),
            ..Default::default()
        };
        let c = cabrillo_all(&[q], "K1ABC", "FN42");
        assert!(c.contains("CALLSIGN: K1ABC\nGRID-LOCATOR: FN42\n"));
        assert!(c.contains("QSO: 14074 DG 2026-11-12 1205 K1ABC         -10        W9XYZ         -05"));
    }

    #[test]
    fn a_wrong_country_file_does_not_replace_the_good_one() {
        let dir = std::env::temp_dir().join(format!("rasdr_cty_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let put = |n: &str, t: &str| {
            std::fs::write(dir.join(n), t).unwrap();
            dir.join(n).to_string_lossy().into_owned()
        };
        let good = put("cty.dat", "Sov Mil Order of Malta: 15: 28: EU: 41.90: -12.43: -1.0: 1A:\n    1A;\n");
        let mut p = LogPanel::new(Default::default());
        p.pick_cty(good.clone());
        assert!(p.cty.is_some() && p.cty_info.starts_with("1 entities"), "{}", p.cty_info);
        for bad in [put("a.bin", "a:b:c:d:e:f:g:h: x,y;"), put("b.txt", "hello"), dir.join("none").to_string_lossy().into_owned()] {
            p.pick_cty(bad);
            assert!(p.s.cty_path == good && p.cty.is_some() && p.status.contains("was not taken"), "{}", p.status);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// On Android "Open..." did nothing, so after "New..." nothing led back to an older log.
    #[test]
    fn the_logs_of_the_folder_are_in_the_open_button() {
        use egui_kittest::kittest::Queryable;
        let dir = crate::filedlg::shared_dir().or_else(crate::filedlg::files_dir).expect("the tests have a files folder");
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("open-button-test.adi");
        std::fs::write(&log, "<EOH>").unwrap();
        let mut h = egui_kittest::Harness::new_ui_state(|ui, p: &mut Option<PathBuf>| *p = open_button(ui).or(p.take()), None);
        h.get_by_label("Open...").click();
        h.run();
        h.get_by_label("open-button-test.adi").click();
        h.run();
        assert_eq!(h.state().as_ref(), Some(&log));
        let _ = std::fs::remove_file(log);
    }
}
