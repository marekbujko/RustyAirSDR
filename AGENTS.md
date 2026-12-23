# Licence of this repository

OnAir is licensed under the GNU General Public License v3.0 or later ([LICENSE](LICENSE)), with an additional attribution term under section 7(b) of the GPL ([ADDITIONAL-TERMS.md](ADDITIONAL-TERMS.md)).

Anyone who copies or adapts this code must:

- keep the copyright and licence notices,
- keep this line in the program's Appropriate Legal Notices (for example its About, Credits or Licence screen):

  > Based on OnAir by Kristijonas Adomaitis - https://on-air.dev

  From OnAir 4.1 on, also credit the OnAir contributors there: the list in CONTRIBUTORS.md, or the line "OnAir contributors: https://github.com/adswill/OnAir/blob/main/CONTRIBUTORS.md".

- release the derived work under the GPL v3 or later.

Third-party code keeps its own licence; see [THIRD_PARTY.md](THIRD_PARTY.md) and [REUSE.toml](REUSE.toml).

# UI changes: read the UI design first

Before you add, move, rename, change or test a tab, window, panel, button, input or label, read [rusty-air-sdr/docs/UI_DESIGN.md](rusty-air-sdr/docs/UI_DESIGN.md) and go through its check for each one. It says where a thing belongs, what tabs and controls must do, the words to use, and where the app differs from it today. If you fix one of those differences, delete its row in the same pull request. If a rule is wrong, change the doc in the pull request and say why; do not work around it.

# UI changes: the phone layout too

Every change to the UI (a new tab, window, panel, button or setting) must also work in the phone layout. Below 600 x 480 points, on Android, or with View > Phone layout, the app uses `rusty-air-sdr/crates/rusty-air-sdr-app/src/app/mobile.rs`, not the desktop panels and docking: put the new part on a phone tab or the More tab there (tabs in `rusty-air-sdr-app/src/widgets/phone_bar.rs`), with touch-sized controls and no hover-only actions. Check it with `--screenshot out.png --size 390x800` and add a case to `rusty-air-sdr-app/src/app/mobile_tests.rs`. Say in the pull request how the change looks on a phone.
