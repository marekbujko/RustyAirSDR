# RustyAirSDR on F-Droid

F-Droid builds every app itself, from the public source, on its build server, and signs the APK with its own key.
It takes only free software, and it builds only what a recipe in [fdroiddata](https://gitlab.com/fdroid/fdroiddata)
tells it to build. This page says what the F-Droid build of RustyAirSDR is and how a release gets to F-Droid.

## The F-Droid build

`FDROID=1 UNSIGNED=1 android/build-apk.sh` makes `android/build/rustyairsdr-<version>-unsigned.apk`. `FDROID=1` turns on
the Cargo feature `fdroid` (`rusty-air-sdr-android` > `rusty-air-sdr-app` > `rusty-air-sdr-sdr`). Left out:

| Left out | Why |
|---|---|
| The radio drivers that need a closed library of the radio's maker: SDRplay's API (`sdrplay`), Perseus, Tektronix RSA, Signal Hound, WiNRADiO G33DDC (`CLOSED_LIBRARY_DRIVERS` in `crates/rusty-air-sdr-sdr/src/lib.rs`) | F-Droid takes no app that needs a non-free library. SDRplay radios that the built-in Mirics driver knows still work. |
| SimTX, the closed online game service (`ANDROID_LEFT_OUT` in the same file); this one is left out of every Android build, not only F-Droid's | F-Droid marks an app that uses a closed network service with the anti-feature `NonFreeNet`. The desktop programs keep SimTX. |
| **Check for updates** (`update_check.rs`) | F-Droid brings the updates. An APK from GitHub has another signature, so Android would not install it over the F-Droid one. |

The voice codecs are not in any build of the app ([`CODECS.md`](CODECS.md)): the user imports them
(**More > Help > Voice codecs**). The import takes a file that the user picks; the app downloads no program code.

`UNSIGNED=1` leaves the APK unsigned, because F-Droid signs it. The script cuts the paths of the checkout and of Cargo's
registry from the library and gives every file in the APK the same time (`SOURCE_DATE_EPOCH`), so that two builds of
one commit can give the same file. Nobody has compared two builds yet, so F-Droid signs with its own key (no
reproducible build with our signature for now). Users cannot install the F-Droid APK over the APK of a GitHub release
or the other way round: they must remove the app first.

## The recipe

[`android/fdroid/io.github.ruslanjan.rustyairsdr.yml`](../android/fdroid/io.github.ruslanjan.rustyairsdr.yml) is the
recipe for fdroiddata, kept here so that CI can test it. It:

- builds a tag (`commit: v<version>`) in `rusty-air-sdr/`;
- deletes `legacy/` before the scan (`scandelete`): the C++ reference holds prebuilt files (Gradle wrapper, RX888
  firmware, fonts) and is not part of the app;
- installs Rust with a pinned `rustup-init` (its SHA-256 is checked) and the NDK r27c, and runs `build-apk.sh`;
- reads new versions from the tags (`UpdateCheckMode: Tags`) and the version code from
  [`android/version.properties`](../android/version.properties) in the tag;
- declares no anti-feature: the Android app has no SimTX (a closed online game service).

The texts and pictures of the F-Droid page are in [`fastlane/metadata/android/en-US/`](../fastlane/metadata/android/en-US/):
`title.txt`, `short_description.txt`, `full_description.txt`, `images/` and `changelogs/<versionCode>.txt`.

### The CI check

The workflow `.github/workflows/fdroid.yml` runs `fdroid lint`, `fdroid rewritemeta` and `fdroid build --on-server`
with this recipe exactly as it is in the repository (the file is not edited), in F-Droid's own build server image
(`registry.gitlab.com/fdroid/fdroidserver:buildserver-trixie`), as the "fdroid build" job of fdroiddata does. That
build includes F-Droid's source scanner. The unsigned APK is an artifact of the run. It first checks that the recipe's
last build, `CurrentVersion` and the changelog match `android/version.properties`, and that `commit` is
`v<versionName>`.

- On the push of a `v*` tag, and when started by hand, the build fetches the recipe's tag from GitHub, as F-Droid does.
- On a pull request (Android files changed) the tag is not made yet. The run serves the repository from a copy in the
  container, in which the recipe's tag is the commit of the pull request (git's `url.<copy>.insteadOf <Repo>`), so the
  recipe still builds "its" tag. When that tag exists already on GitHub, the run warns: the published recipe builds
  the old tag, so raise `version.properties` for the next F-Droid release.

A second job runs `build-apk.sh` on macOS with the system's `/bin/bash` (3.2), `touch` and `date` (BSD), and checks the
file times in the APK.

## A release on F-Droid

F-Droid looks at the tags of the repository about once a day. It builds a new tag only when the version code in
`android/version.properties` of that tag is larger than the one it has. So:

1. Change both lines of `android/version.properties` (`versionCode` = major × 1000000 + minor × 10000 + patch × 100;
   `build-apk.sh` stops when the two do not match), pick a version that has no tag yet, and add
   `fastlane/metadata/android/en-US/changelogs/<versionCode>.txt` (at most 500 characters). In the recipe here, set the
   last build's `versionName`, `versionCode` and `commit: v<versionName>`, and `CurrentVersion`/`CurrentVersionCode`
   (the CI check stops when they differ).
2. Merge, then make the tag `v<versionName>` (lowercase `v`) as usual. The push of the tag runs the F-Droid check on
   the real tag.

A tag without a new `version.properties` is released on GitHub as before, and F-Droid skips it.

## Getting in (once)

1. Merge the F-Droid build and make the tag of the version in `version.properties`.
2. Fork fdroiddata on gitlab.com, copy the recipe to `metadata/io.github.ruslanjan.rustyairsdr.yml`, and open a merge
   request with the template "App inclusion". F-Droid's reviewers then build it and ask questions in the merge request.
3. After the merge, the app shows in the F-Droid client within a few days.

F-Droid's inclusion policy wants an app that has been developed in public for some months, or that has users. Say in
the merge request that RustyAirSDR is a fork of OnAir SDR, with releases and users since December 2026.
