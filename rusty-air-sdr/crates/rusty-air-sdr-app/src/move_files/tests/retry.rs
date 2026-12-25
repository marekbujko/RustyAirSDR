// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;

fn notes(dir: &Path) -> BTreeMap<String, String> {
    serde_json::from_slice(&std::fs::read(dir.join(NOTES)).unwrap()).unwrap()
}

#[test]
fn a_move_leaves_unrelated_files_in_shared_storage_alone() {
    let (t, old, new) = folders("unrelated");
    write(&new, &[("user.moving", "mine"), ("a.wav.77.moving", "also mine")]);
    write(&old, &[("a.wav", "first"), ("b.wav", "second")]);
    move_file(&old.join("a.wav"), &new.join("a.wav")).unwrap();
    assert_eq!(run(&old, &new), (1, 0));
    assert_eq!(std::fs::read(new.join("user.moving")).unwrap(), b"mine");
    assert_eq!(std::fs::read(new.join("a.wav.77.moving")).unwrap(), b"also mine");
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn only_notes_of_completed_recordings_move() {
    let (t, old, new) = folders("partial_notes");
    write(&old, &[("a.wav", "first"), ("b.wav", "second"), (NOTES, r#"{"a.wav":"mine","b.wav":"other"}"#)]);
    write(&new, &[("a.wav", "existing"), (NOTES, r#"{"a.wav":"theirs"}"#)]);
    // Fail the number write for just a.wav on every platform.
    let block = old.join("a.move-number");
    std::fs::create_dir(&block).unwrap();
    let mut done = Moved::default();
    move_top(&old, &new, &mut done, &mut |_| {});
    assert_eq!((done.moved, done.failed), (1, 1));
    assert_eq!(notes(&old), BTreeMap::from([("a.wav".into(), "mine".into())]));
    assert_eq!(notes(&new)["a.wav"], "theirs");
    assert_eq!(notes(&new)["b.wav"], "other");
    std::fs::remove_dir(&block).unwrap();
    assert_eq!(run(&old, &new), (1, 0));
    assert_eq!(notes(&new)["a.wav"], "theirs");
    assert_eq!(notes(&new)["a_2.wav"], "mine");
    assert!(!old.exists());
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn after_a_stop_the_number_still_belongs_to_the_note() {
    let (t, old, new) = folders("paused_notes");
    write(&old, &[("a.move-number", "2"), (NOTES, r#"{"a.wav":"mine"}"#)]);
    write(&new, &[("a.wav", "existing"), ("a_2.wav", "new"), (NOTES, r#"{"a.wav":"theirs"}"#)]);
    assert_eq!(run(&old, &new), (0, 0));
    assert_eq!(notes(&new)["a.wav"], "theirs");
    assert_eq!(notes(&new)["a_2.wav"], "mine");
    assert!(!old.exists());
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_failed_notes_write_keeps_the_number_for_retry() {
    let (t, old, new) = folders("bad_notes");
    write(&old, &[("a.1.wav", "first"), (NOTES, r#"{"a.1.wav":"mine"}"#)]);
    write(&new, &[("a.1.wav", "existing"), (NOTES, "unreadable json")]);
    assert_eq!(run(&old, &new), (1, 1));
    assert_eq!(notes(&old)["a.1.wav"], "mine");
    assert_eq!(std::fs::read_to_string(old.join("a.1.move-number")).unwrap(), "2");
    write(&new, &[(NOTES, r#"{"a.1.wav":"theirs"}"#)]);
    assert_eq!(run(&old, &new), (0, 0));
    assert_eq!(notes(&new)["a.1.wav"], "theirs");
    assert_eq!(notes(&new)["a.1_2.wav"], "mine");
    assert!(!old.exists());
    let _ = std::fs::remove_dir_all(&t);
}
