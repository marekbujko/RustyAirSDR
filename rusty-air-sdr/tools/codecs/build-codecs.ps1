# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

# Voice codec build helper of the RustyAirSDR Rust port, for Windows (PowerShell).
# It builds the speech codec plug-ins (rusty-air-sdr-codec-<id>.dll) on your computer from the pinned source of mbelib-neo.
# The plug-ins are the same files as the C++ OnAir uses. They are not part of the repository and must not be committed.
#
# Interactive:      powershell -ExecutionPolicy Bypass -File rusty-air-sdr\tools\codecs\build-codecs.ps1
# Not interactive:  powershell -ExecutionPolicy Bypass -File rusty-air-sdr\tools\codecs\build-codecs.ps1 -Ids all -Yes -Out C:\path\codecs\windows
#
#   -Ids   "all" or a list in one string: "tetra ambe2 ambe imbe ysf" ("all" is these five); with -Rust or -Use also
#          "aeroambe" (Inmarsat Aero voice), "iridium" (Iridium voice) and "tetrapol" (TETRAPOL voice), which this
#          script builds only in Rust (their C plug-ins come from tools/codec-builder/build-codecs.sh, for example in
#          an MSYS2 shell; tetrapol's needs its decoder file there, --tetrapol-src)
#   -Yes   you have read the notice below and you accept it (no question is asked)
#   -Out   the folder for the DLL files (default: %LOCALAPPDATA%\RustyAirSDR\codecs, the first folder that RustyAirSDR searches)
#   -Src   an mbelib-neo source folder or .tar.gz that you already have (nothing is downloaded then)
#   -Rust  also build the Rust plug-ins (rusty-air-sdr-codecs: ambe2, tetra, ysf, imbe, ambe, aeroambe, iridium, tetrapol) and put them
#          in use. The C plug-ins are built as before; both are kept in <Out>\c and <Out>\rust (the app does not
#          look there). Needs Rust (https://rustup.rs) and MSYS2's MINGW64 gcc (mingw-w64-x86_64-gcc).
#   -Use c|rust   build nothing: copy the C or the Rust plug-ins of -Ids from <Out>\c or <Out>\rust into <Out>, so the
#          app loads those. Use -Use c to go back to the C plug-ins if a Rust one sounds wrong.
#
# Prerequisite: MSYS2 (https://www.msys2.org) with gcc, cmake and ninja or make. This script installs nothing.
# The wrapper source is tools\codec-builder\rusty_air_sdr_codec_wrapper.c of the RustyAirSDR repository (it holds no codec).
# See rusty-air-sdr\docs\CODECS.md.

param(
    [string]$Ids = '',
    [switch]$Yes,
    [string]$Out = '',
    [string]$Src = '',
    [switch]$Rust,
    [string]$Use = ''
)

$ErrorActionPreference = 'Stop'

$RepoUrl = 'https://github.com/arancormonk/mbelib-neo'
# Pinned upstream commit (mbelib-neo 2.6.2, GPL-2.0-or-later), the same as tools\codec-builder. No other commit is built.
$PinCommit = 'a3c7bbdae9eb21cbfab57006c1a5daca7bdcba7f'
$AllIds = @('tetra', 'ambe2', 'ambe', 'imbe', 'ysf')
# PFFFT, which mbelib-neo needs. Its build downloads commit 77a7ecda from arancormonk/pffft, which is gone since
# December 2026 (the author moved to pffft-neo, a new history). The mirror has a commit with the same tree (the same files).
$PffftPin = '77a7ecda1f58f041168636c99be3e6e968d984d7'
$PffftUrl = 'https://github.com/ruslanjan/pffft'
$PffftCommit = 'b59626585a4e1e5f40cbfdfdead545eb3d7d8023'
$PffftTree = '56d27654d291daace894cd9ec2a1205f6f7b5ce9'
# The Rust plug-ins (same file names and C interface as the C ones). GPL-2.0-or-later (aeroambe and tetrapol
# GPL-3.0-or-later, iridium AGPL-3.0-or-later).
# No other commit is built.
$RustUrl = 'https://github.com/ruslanjan/rusty-air-sdr-codecs'
$RustPin = '2f4f454875b7989567e582e33e57181ba4dacbfa'
$RustIds = @('ambe2', 'tetra', 'ysf', 'imbe', 'ambe', 'aeroambe', 'iridium', 'tetrapol')
# Ids that this script builds only in Rust (their C plug-in is not from mbelib-neo; build-codecs.sh makes it)
$RustOnlyIds = @('aeroambe', 'iridium', 'tetrapol')

$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $Here))
$Wrapper = Join-Path $RepoRoot 'tools\codec-builder\rusty_air_sdr_codec_wrapper.c'
if ($Out -eq '') { $Out = Join-Path $env:LOCALAPPDATA 'RustyAirSDR\codecs' }

function Stop-Here($msg) {
    Write-Host "ERROR: $msg" -ForegroundColor Red
    exit 1
}

function Run-Checked($exe, $argList, $what) {
    & $exe @argList
    if ($LASTEXITCODE -ne 0) { Stop-Here "$what failed" }
}

Write-Host 'RustyAirSDR voice codec build helper (Rust port)'
Write-Host '=========================================='
Write-Host ''
Write-Host 'Plug-ins you can build:'
Write-Host '  tetra  TETRA voice (unencrypted calls only)'
Write-Host '  ambe2  AMBE+2 for DMR, NXDN, dPMR, P25 phase 2'
Write-Host '  ambe   AMBE for D-STAR'
Write-Host '  imbe   IMBE for P25 phase 1'
Write-Host '  ysf    Yaesu System Fusion (only the 7-byte V/D mode 2 frames)'
Write-Host ''
if ($Ids -eq '') { $Ids = Read-Host 'Which ones? Type ids separated by spaces, or "all"' }
if ($Ids.Trim() -eq 'all') { $Ids = $AllIds -join ' ' }
$list = @($Ids -split '[\s,]+' | Where-Object { $_ -ne '' })
foreach ($id in $list) {
    if ($RustOnlyIds -contains $id) {
        if (-not $Rust -and $Use -eq '') { Stop-Here "$id is built only in Rust by this script: add -Rust (its C plug-in comes from tools/codec-builder/build-codecs.sh)" }
    } elseif ($AllIds -notcontains $id) { Stop-Here "unknown plug-in id: $id" }
}
if ($list.Count -eq 0) { Stop-Here 'nothing chosen' }

if ($Use -ne '') {
    # Switch between the C and the Rust plug-ins: nothing is built or downloaded.
    if (@('c', 'rust') -notcontains $Use) { Stop-Here '-Use takes c or rust' }
    Write-Host "Switching to the $Use plug-ins in ${Out}:"
    $n = 0
    foreach ($id in $list) {
        $f = Join-Path $Out "$Use\rusty-air-sdr-codec-$id.dll"
        if (Test-Path $f) {
            try { Copy-Item $f $Out -Force; Write-Host "  ${id}: $Use plug-in in use"; $n++ }
            catch { Write-Host "  ${id}: the file in $Out is in use by a program; close RustyAirSDR and try again" -ForegroundColor Yellow }
        } elseif (($Use -eq 'rust') -and ($RustIds -notcontains $id)) {
            Write-Host "  ${id}: has no Rust version yet, stays as it is"
        } elseif (($Use -eq 'c') -and ($RustOnlyIds -contains $id)) {
            Write-Host "  ${id}: no C plug-in in $Out\c (this script builds $id only in Rust; put a C one built by build-codecs.sh there)"
        } else {
            Write-Host "  ${id}: no $Use plug-in in $Out\$Use (build it first, with -Rust for the Rust one)"
        }
    }
    if ($n -eq 0) { Stop-Here 'nothing was switched' }
    Write-Host 'Next: open RustyAirSDR, Help > Voice codecs, press Rescan.'
    exit 0
}
$rustList = @()
if ($Rust) {
    $rustList = @($list | Where-Object { $RustIds -contains $_ })
    if ($rustList.Count -eq 0) { Write-Host '(-Rust: none of the chosen plug-ins has a Rust version yet; they are built in C)' }
}
# The plug-ins built in C here (from mbelib-neo)
$cList = @($list | Where-Object { $AllIds -contains $_ })

Write-Host ''
Write-Host 'IMPORTANT, please read.'
Write-Host ' - These speech codecs (TETRA ACELP, IMBE, AMBE, AMBE+2, Aero AMBE, Iridium AMBE, TETRAPOL RP-CELP) may be covered by patents in some countries.'
Write-Host ' - Building and using them is your own choice and your own responsibility. Check the rules where you live,'
Write-Host '   including the rules on listening to radio traffic. RustyAirSDR never decodes encrypted calls.'
Write-Host ' - RustyAirSDR does not include, download or link these codecs, and the RustyAirSDR project hosts no codec files.'
if ($cList.Count -eq 0) {
    Write-Host ' - Nothing is built in C (no chosen plug-in comes from mbelib-neo here).'
} elseif ($Src -eq '') {
    Write-Host ' - If you continue, THIS script (on your computer, at your request) downloads the source of mbelib-neo from'
    Write-Host "   $RepoUrl"
    Write-Host "   at commit $PinCommit. That source is GPL-2.0-or-later: you get it from its authors under their licence."
    Write-Host "   It also downloads the PFFFT library that mbelib-neo needs (BSD-style licence) from $PffftUrl"
} else {
    Write-Host " - If you continue, THIS script uses the mbelib-neo source that you gave: $Src"
    Write-Host '   The mbelib-neo build can download one small library (PFFFT) when the source does not include it.'
}
Write-Host ' - It then compiles the source on your computer and copies the plug-in files into:'
Write-Host "   $Out"
if ($rustList.Count -gt 0) {
    Write-Host (' - Rust: ' + ($rustList -join ' ') + ": the script also downloads rusty-air-sdr-codecs from $RustUrl")
    Write-Host "   at commit $RustPin (GPL-2.0-or-later, aeroambe and tetrapol GPL-3.0-or-later, iridium AGPL-3.0-or-later; the tetra codebooks are ETSI data under"
    Write-Host "   their own terms) and builds it with cargo. The Rust plug-ins become the ones the"
    Write-Host ("   app loads; the C ones stay in $Out\c (go back with: -Use c -Ids `"" + ($rustList -join ' ') + '").')
}
Write-Host ' - Do not commit the plug-in files to a repository.'
Write-Host (' - Chosen plug-ins: ' + ($list -join ' '))
Write-Host ''
if ($Yes) {
    Write-Host '(-Yes given: notice accepted)'
} else {
    $answer = Read-Host 'Type yes to continue (anything else stops here, nothing is downloaded)'
    if ($answer -ne 'yes') {
        Write-Host 'Stopped. Nothing was downloaded.'
        exit 0
    }
}

# Tools: look in PATH, then in the usual MSYS2 folders (the installer's folder and the scoop folder).
$roots = @('C:\msys64', (Join-Path $env:USERPROFILE 'scoop\apps\msys2\current'))
foreach ($r in $roots) {
    foreach ($sub in @('ucrt64\bin', 'mingw64\bin', 'usr\bin')) {
        $d = "$r\$sub"
        if ((Test-Path $d) -and ($env:PATH -notlike "*$d*")) { $env:PATH = "$env:PATH;$d" }
    }
}
function Have($t) { return [bool](Get-Command $t -ErrorAction SilentlyContinue) }
$missing = @()
if ($cList.Count -gt 0) { foreach ($t in @('cmake', 'gcc')) { if (-not (Have $t)) { $missing += $t } } }
if (((($Src -eq '') -and ($cList.Count -gt 0)) -or ($rustList.Count -gt 0)) -and -not (Have 'git')) { $missing += 'git' }
$mingw64Gcc = ''
if ($rustList.Count -gt 0) {
    if (-not (Have 'cargo')) { $missing += 'cargo (Rust, https://rustup.rs)' }
    # The Rust plug-in is linked by MINGW64 gcc, so its math comes from the same mingw-w64 as the C plug-ins
    # (the MSVC toolchain and rustup's own MinGW files round some results differently).
    foreach ($r in $roots) { $g = "$r\mingw64\bin\gcc.exe"; if (($mingw64Gcc -eq '') -and (Test-Path $g)) { $mingw64Gcc = $g } }
    if ($mingw64Gcc -eq '') { $missing += 'MINGW64 gcc (pacman -S mingw-w64-x86_64-gcc)' }
}
$generator = ''
if (Have 'ninja') { $generator = 'Ninja' }
elseif (Have 'mingw32-make') { $generator = 'MinGW Makefiles' }
elseif (Have 'make') { $generator = 'MSYS Makefiles' }
elseif ($cList.Count -gt 0) { $missing += 'ninja (or mingw32-make)' }
if ($missing.Count -gt 0) {
    Write-Host ('Missing tools: ' + ($missing -join ', ')) -ForegroundColor Yellow
    Write-Host 'Install MSYS2 from https://www.msys2.org, open the "MSYS2 UCRT64" shell and run:'
    Write-Host '  pacman -S --needed mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-cmake mingw-w64-ucrt-x86_64-ninja git'
    Write-Host 'Nothing was installed or downloaded. Run this script again afterwards.'
    exit 1
}
if (($cList.Count -gt 0) -and -not (Test-Path $Wrapper)) { Stop-Here "rusty_air_sdr_codec_wrapper.c not found ($Wrapper). Run this script from a complete RustyAirSDR source tree." }

$Work = Join-Path $env:TEMP ('rusty-air-sdr-codecs-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Path $Work | Out-Null
Write-Host "Work folder: $Work (you can delete it afterwards)"
$SrcDir = Join-Path $Work 'src'
$Build = Join-Path $Work 'build'
$sourceNote = ''

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$done = @()
$inUse = @()
if ($cList.Count -gt 0) {   # the C plug-ins, from mbelib-neo
    if ($Src -eq '') {
        Write-Host 'Fetching mbelib-neo source ...'
        Run-Checked 'git' @('clone', '--quiet', $RepoUrl, $SrcDir) 'download'
        Run-Checked 'git' @('-C', $SrcDir, 'checkout', '--quiet', $PinCommit) 'checkout of the pinned commit'
        $head = (& git -C $SrcDir rev-parse HEAD).Trim()
        if ($head -ne $PinCommit) { Stop-Here 'commit check failed' }
        $sourceNote = "$RepoUrl commit $PinCommit"
    } elseif (Test-Path $Src -PathType Container) {
        if (-not (Test-Path (Join-Path $Src 'CMakeLists.txt'))) { Stop-Here "-Src $Src is not an mbelib-neo source folder" }
        Copy-Item $Src $SrcDir -Recurse
        $sourceNote = "folder $Src"
    } elseif (Test-Path $Src -PathType Leaf) {
        $unpack = Join-Path $Work 'unpack'
        New-Item -ItemType Directory -Path $unpack | Out-Null
        # tar.exe of Windows 10 and later reads .tar.gz
        $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
        if (-not (Test-Path $tar)) { $tar = 'tar' }
        Run-Checked $tar @('-xzf', $Src, '-C', $unpack) 'unpacking the source archive'
        $cm = Get-ChildItem -Path $unpack -Recurse -Depth 2 -Filter 'CMakeLists.txt' | Sort-Object { $_.FullName.Length } | Select-Object -First 1
        if (-not $cm) { Stop-Here "no CMakeLists.txt in $Src" }
        Move-Item $cm.Directory.FullName $SrcDir
        $sourceNote = ('archive ' + (Split-Path -Leaf $Src) + ' SHA256 ' + (Get-FileHash $Src -Algorithm SHA256).Hash.ToLower())
    } else {
        Stop-Here "-Src $Src not found"
    }

    # PFFFT from the mirror when the source pins 77a7ecda and does not bundle it (third_party\pffft-<sha>.tar.gz)
    $pffftArgs = @()
    $pins = Join-Path $SrcDir 'tools\ci-dependency-pins.env'
    $pffftSha = ''
    if (Test-Path $pins) {
        $line = Select-String -Path $pins -Pattern '^PFFFT_SHA=' | Select-Object -First 1
        if ($line) { $pffftSha = $line.Line.Substring(10).Trim() }
    }
    if ($pffftSha -eq $PffftPin -and -not (Test-Path (Join-Path $SrcDir "third_party\pffft-$pffftSha.tar.gz"))) {
        Write-Host 'Fetching PFFFT source ...'
        $PffftDir = Join-Path $Work 'pffft'
        Run-Checked 'git' @('init', '-q', $PffftDir) 'git init'
        $env:GIT_TERMINAL_PROMPT = '0'
        & git -C $PffftDir fetch -q --depth 1 $PffftUrl $PffftCommit
        if ($LASTEXITCODE -ne 0) { Run-Checked 'git' @('-C', $PffftDir, 'fetch', '-q', '--depth', '1', $PffftUrl, $PffftCommit) "PFFFT download ($PffftUrl)" }
        Run-Checked 'git' @('-C', $PffftDir, 'checkout', '-q', 'FETCH_HEAD') 'PFFFT checkout'
        $tree = (& git -C $PffftDir rev-parse 'HEAD^{tree}').Trim()
        if ($tree -ne $PffftTree) { Stop-Here "PFFFT check failed: not the files of $PffftPin" }
        $pffftArgs = @("-DFETCHCONTENT_SOURCE_DIR_MBELIB_PFFFT=$PffftDir")
    }

    Write-Host "Building mbelib-neo ($generator) ..."
    # MBELIB_ENABLE_NATIVE=OFF: without it mbelib-neo's Release build uses -march=native, so a plug-in built on a CPU with
    # AVX-512 crashes on load (exit code -1073741795, illegal instruction) on any CPU without it, for example when the files
    # are copied to another computer. SIMD stays on: SSE2, which every x86-64 CPU has, and AVX2 kernels picked at run time.
    Run-Checked 'cmake' (@('-S', $SrcDir, '-B', $Build, '-G', $generator, '-DCMAKE_BUILD_TYPE=Release', '-DCMAKE_C_COMPILER=gcc',
        '-DMBELIB_ENABLE_NATIVE=OFF',
        '-DBUILD_SHARED_LIBS=OFF', '-DMBELIB_BUILD_TESTS=OFF', '-DMBELIB_BUILD_EXAMPLES=OFF', '-DMBELIB_WARNINGS_AS_ERRORS=OFF') + $pffftArgs) 'cmake configure'
    Run-Checked 'cmake' @('--build', $Build) 'build'

    $lib = Get-ChildItem -Path $Build -Recurse -Filter 'libmbe*static*.a' | Select-Object -First 1
    if (-not $lib) { $lib = Get-ChildItem -Path $Build -Recurse -Filter 'libmbe*.a' | Where-Object { $_.Name -notlike '*.dll.a' } | Select-Object -First 1 }
    if (-not $lib) { Stop-Here "static library not found in $Build" }
    $ver = Get-ChildItem -Path $Build -Recurse -Filter 'version.h' | Where-Object { $_.FullName -like '*mbelib-neo*' } | Select-Object -First 1
    if (-not $ver) { Stop-Here "generated version.h not found in $Build" }
    $GenInc = Split-Path -Parent (Split-Path -Parent $ver.FullName)
}
$info = @("RustyAirSDR voice codec plug-ins, built by rusty-air-sdr\tools\codecs\build-codecs.ps1")
if ($cList.Count -gt 0) {
    $info += @("Source: mbelib-neo, $sourceNote", ('Compiler: ' + ((& gcc --version) | Select-Object -First 1)))
}
$info += 'SHA256 of the files:'
foreach ($id in $cList) {
    $dll = Join-Path $Work "rusty-air-sdr-codec-$id.dll"
    Write-Host "Building plug-in $id ..."
    # MBE_STATIC: the plug-in links the static mbelib-neo, so its header must not mark the functions dllimport.
    # -static: the DLL needs no MinGW runtime DLL (libgcc, libwinpthread) next to it.
    & gcc -shared -static -O2 -DMBE_STATIC=1 ("-DCODEC_" + $id.ToUpper()) ("-I" + (Join-Path $SrcDir 'include')) ("-I" + $GenInc) $Wrapper $lib.FullName -lm -o $dll
    if ($LASTEXITCODE -eq 0) {
        try {
            Copy-Item $dll $Out -Force
            $done += $id
            $info += ('  ' + (Get-FileHash $dll -Algorithm SHA256).Hash.ToLower() + "  rusty-air-sdr-codec-$id.dll")
        } catch {
            # Windows locks a DLL while a program has it loaded
            $inUse += $id
            Write-Host "  plug-in $id was built, but the old file in $Out is in use by a program: not copied" -ForegroundColor Yellow
            Write-Host "  the new file is $dll"
        }
    } else {
        Write-Host "  plug-in $id failed (see above)" -ForegroundColor Yellow
    }
}

if ($rustList.Count -gt 0) {
    # Keep the C plug-ins in c\, build the Rust ones into rust\ and put them in use.
    New-Item -ItemType Directory -Force -Path (Join-Path $Out 'c'), (Join-Path $Out 'rust') | Out-Null
    foreach ($id in $rustList) {
        $c = Join-Path $Out "rusty-air-sdr-codec-$id.dll"
        if ($done -contains $id) { Copy-Item $c (Join-Path $Out 'c') -Force }
    }
    $RustSrc = Join-Path $Work 'rust-src'
    Write-Host 'Fetching rusty-air-sdr-codecs source ...'
    & git clone --quiet $RustUrl $RustSrc
    if ($LASTEXITCODE -ne 0) {
        Write-Host '  download failed: the Rust plug-ins were not built, the C plug-ins stay in use' -ForegroundColor Yellow
        $rustList = @()
    } else {
        Run-Checked 'git' @('-C', $RustSrc, 'checkout', '--quiet', $RustPin) 'checkout of the pinned Rust codecs commit'
        if ((& git -C $RustSrc rev-parse HEAD).Trim() -ne $RustPin) { Stop-Here 'Rust codecs: commit check failed' }
    }
    & rustup target add x86_64-pc-windows-gnu | Out-Null
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $mingw64Gcc
    $env:PATH = (Split-Path -Parent $mingw64Gcc) + ";$env:PATH"
    $info += "Rust plug-ins: $RustUrl commit $RustPin, x86_64-pc-windows-gnu linked by $mingw64Gcc"
    foreach ($id in $rustList) {
        Write-Host "Building Rust plug-in $id ..."
        Push-Location $RustSrc
        & cargo build --quiet --release --locked --target x86_64-pc-windows-gnu -p "rusty-air-sdr-codec-$id"
        $ok = ($LASTEXITCODE -eq 0)
        Pop-Location
        $dll = Join-Path $RustSrc "target\x86_64-pc-windows-gnu\release\rusty_air_sdr_codec_$id.dll"
        if ($ok -and (Test-Path $dll)) {
            Copy-Item $dll (Join-Path $Out "rust\rusty-air-sdr-codec-$id.dll") -Force
            try {
                Copy-Item $dll (Join-Path $Out "rusty-air-sdr-codec-$id.dll") -Force
                Write-Host "  ${id}: the app now loads the Rust plug-in"
                $info += ('  ' + (Get-FileHash $dll -Algorithm SHA256).Hash.ToLower() + "  rusty-air-sdr-codec-$id.dll (Rust, in use)")
                if ($RustOnlyIds -contains $id) { $done += $id }
            } catch {
                Write-Host "  ${id}: the file in $Out is in use; the Rust plug-in is in $Out\rust" -ForegroundColor Yellow
            }
        } else {
            if ($RustOnlyIds -contains $id) { Write-Host "  Rust plug-in $id failed (see above)" -ForegroundColor Yellow }
            else { Write-Host "  Rust plug-in $id failed (see above); the C plug-in stays in use" -ForegroundColor Yellow }
        }
    }
}

Write-Host ''
if ($done.Count -gt 0) {
    Set-Content -Path (Join-Path $Out 'BUILD-INFO.txt') -Value $info -Encoding UTF8
    Write-Host ("Installed into ${Out}: " + ($done -join ' '))
    $info | Select-Object -Skip 1 | ForEach-Object { Write-Host $_ }
    Write-Host 'Next: open RustyAirSDR, Help > Voice codecs, press Rescan. The table must show "working".'
} else {
    Write-Host 'No plug-in was built.'
}
if ($inUse.Count -gt 0) {
    Write-Host ('Not copied, because the old file is in use: ' + ($inUse -join ' ')) -ForegroundColor Yellow
    Write-Host 'Close OnAir (the C++ app and the Rust app), then run this script again, or copy the new files yourself from:'
    Write-Host "  $Work"
    exit 1
}
Write-Host "You can delete $Work now."
if ($done.Count -ne $list.Count) { exit 1 }
