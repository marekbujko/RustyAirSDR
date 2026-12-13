// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The two ways to the dongle's HID (control) interface:
//!
//! - [`UsbHid`], ours: the interface is claimed over `nusb` (on Linux the
//!   kernel's HID driver is detached while the radio is open and attached
//!   again after), and the reports go over its interrupt endpoints. On
//!   Windows this needs the WinUSB driver on the dongle's HID interface
//!   (Zadig: "FUNcube Dongle V2.0 (Interface 2)"); on macOS the system keeps
//!   the interface, so there only the system path works.
//! - `SysHid` (feature `hid`), the system's own HID driver through `hidapi`:
//!   nothing to install on Windows and macOS; on Linux it needs access to the
//!   dongle's `/dev/hidraw` node (the udev rules give it).

use super::proto::{HidLink, REPORT_LEN};
use crate::usb::Found;
use rusty_air_sdr_source::usbhost;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_millis(1000);

/// Our HID path over `nusb`.
pub struct UsbHid {
    _device: nusb::Device,
    iface: nusb::Interface,
    number: u8,
    ep_in: nusb::Endpoint<nusb::transfer::Interrupt, nusb::transfer::In>,
    ep_out: Option<nusb::Endpoint<nusb::transfer::Interrupt, nusb::transfer::Out>>,
}

/// What to tell the user when our path cannot open the dongle.
fn our_path_hint() -> &'static str {
    if cfg!(windows) {
        "Windows' HID driver holds the dongle's control interface: choose Driver: System HID driver, or install WinUSB for its Interface 2 with Zadig"
    } else if cfg!(target_os = "macos") {
        "macOS keeps the dongle's control interface: choose Driver: System HID driver"
    } else {
        "allow USB access to the dongle (the udev rules), close other programs that use it, or choose Driver: System HID driver"
    }
}

impl UsbHid {
    pub fn open(f: &Found) -> std::result::Result<UsbHid, String> {
        let device = f
            .info
            .open()
            .map_err(|e| format!("cannot open the dongle over USB: {e}; {}", our_path_hint()))?;
        let cfg = device
            .active_configuration()
            .map_err(|e| format!("cannot read the dongle's USB configuration: {e}"))?;
        // the HID interface (class 3) and its interrupt endpoints
        let mut found = None;
        for alt in cfg.interface_alt_settings() {
            if alt.class() != 3 {
                continue;
            }
            let mut ep_in = None;
            let mut ep_out = None;
            for e in alt.endpoints() {
                if e.transfer_type() != nusb::descriptors::TransferType::Interrupt {
                    continue;
                }
                match e.direction() {
                    nusb::transfer::Direction::In => ep_in = ep_in.or(Some(e.address())),
                    nusb::transfer::Direction::Out => ep_out = ep_out.or(Some(e.address())),
                }
            }
            if let Some(i) = ep_in {
                found = Some((alt.interface_number(), i, ep_out));
                break;
            }
        }
        let (number, ep_in, ep_out) =
            found.ok_or("the dongle shows no HID interface with an interrupt endpoint")?;
        let iface = usbhost::claim(&device, number).map_err(|e| {
            format!(
                "cannot claim the dongle's control interface {number}: {e}; {}",
                our_path_hint()
            )
        })?;
        let ep_in = iface
            .endpoint::<nusb::transfer::Interrupt, nusb::transfer::In>(ep_in)
            .map_err(|e| format!("cannot open endpoint {ep_in:#04x}: {e}"))?;
        let ep_out = match ep_out {
            Some(a) => Some(
                iface
                    .endpoint::<nusb::transfer::Interrupt, nusb::transfer::Out>(a)
                    .map_err(|e| format!("cannot open endpoint {a:#04x}: {e}"))?,
            ),
            None => None,
        };
        Ok(UsbHid {
            _device: device,
            iface,
            number,
            ep_in,
            ep_out,
        })
    }

    fn put(&mut self, report: &[u8; REPORT_LEN]) -> std::result::Result<(), String> {
        use nusb::MaybeFuture;
        match self.ep_out.as_mut() {
            Some(ep) => {
                let mut b = ep.allocate(REPORT_LEN);
                b.extend_from_slice(report);
                ep.submit(b);
                match ep.wait_next_complete(TIMEOUT) {
                    Some(c) => c
                        .status
                        .map_err(|e| format!("sending a command failed: {e}")),
                    None => {
                        cancel(ep);
                        Err("the dongle took no command for 1 s".into())
                    }
                }
            }
            None => {
                // no OUT endpoint: SET_REPORT (output report) on the control pipe
                use nusb::transfer::{ControlOut, ControlType, Recipient};
                self.iface
                    .control_out(
                        ControlOut {
                            control_type: ControlType::Class,
                            recipient: Recipient::Interface,
                            request: 0x09,
                            value: 0x0200,
                            index: u16::from(self.number),
                            data: report,
                        },
                        TIMEOUT,
                    )
                    .wait()
                    .map_err(|e| format!("sending a command failed: {e}"))
            }
        }
    }

    fn get(&mut self) -> std::result::Result<[u8; REPORT_LEN], String> {
        let ep = &mut self.ep_in;
        let mps = ep.max_packet_size().max(1);
        let b = ep.allocate(REPORT_LEN.div_ceil(mps) * mps);
        ep.submit(b);
        let Some(c) = ep.wait_next_complete(TIMEOUT) else {
            cancel(ep);
            return Err("the dongle did not answer for 1 s".into());
        };
        c.status
            .map_err(|e| format!("reading the answer failed: {e}"))?;
        let mut r = [0u8; REPORT_LEN];
        let n = c.actual_len.min(REPORT_LEN).min(c.buffer.len());
        r[..n].copy_from_slice(&c.buffer[..n]);
        Ok(r)
    }
}

fn cancel<D: nusb::transfer::EndpointDirection>(
    ep: &mut nusb::Endpoint<nusb::transfer::Interrupt, D>,
) {
    ep.cancel_all();
    let until = Instant::now() + Duration::from_millis(500);
    while ep.pending() > 0 && Instant::now() < until {
        let _ = ep.wait_next_complete(Duration::from_millis(100));
    }
}

impl HidLink for UsbHid {
    fn exchange(
        &mut self,
        report: &[u8; REPORT_LEN],
    ) -> std::result::Result<[u8; REPORT_LEN], String> {
        self.put(report)?;
        // an answer left from an earlier, timed-out command is skipped
        for _ in 0..3 {
            let a = self.get()?;
            if a[0] == report[0] {
                return Ok(a);
            }
        }
        Err("the dongle's answers do not match the commands".into())
    }
}

impl Drop for UsbHid {
    fn drop(&mut self) {
        cancel(&mut self.ep_in);
        if let Some(ep) = self.ep_out.as_mut() {
            cancel(ep);
        }
    }
}

/// Whether the system HID path can run here (the Driver list greys it out otherwise).
pub fn system_status() -> std::result::Result<(), String> {
    if SYSTEM_HID {
        Ok(())
    } else {
        Err("this build has no system HID path".to_owned())
    }
}

/// True when this build has the system HID path.
pub const SYSTEM_HID: bool = cfg!(all(
    feature = "hid",
    any(windows, target_os = "linux", target_os = "macos")
));

#[cfg(all(
    feature = "hid",
    any(windows, target_os = "linux", target_os = "macos")
))]
pub use sys::SysHid;

#[cfg(all(
    feature = "hid",
    any(windows, target_os = "linux", target_os = "macos")
))]
mod sys {
    use super::*;

    /// The system's HID driver, through `hidapi`.
    pub struct SysHid {
        dev: hidapi::HidDevice,
    }

    impl SysHid {
        /// Opens the `index`-th dongle with USB id `vid`:`pid` (the HID
        /// interface; the dongle has one).
        pub fn open(vid: u16, pid: u16, index: usize) -> std::result::Result<SysHid, String> {
            let hint = if cfg!(target_os = "linux") {
                "; allow access to the dongle's /dev/hidraw node (the udev rules), or choose Driver: Built-in (Rust)"
            } else {
                ""
            };
            let mut api =
                hidapi::HidApi::new().map_err(|e| format!("the system HID library failed: {e}"))?;
            api.reset_devices().map_err(|e| e.to_string())?;
            api.add_devices(vid, pid)
                .map_err(|e| format!("cannot list HID devices: {e}"))?;
            let mut paths: Vec<std::ffi::CString> =
                api.device_list().map(|d| d.path().to_owned()).collect();
            paths.sort();
            paths.dedup();
            let path = paths.get(index).ok_or_else(|| {
                format!(
                    "the system shows no HID interface of the dongle ({} found){hint}",
                    paths.len()
                )
            })?;
            let dev = api
                .open_path(path)
                .map_err(|e| format!("cannot open the dongle's HID interface: {e}{hint}"))?;
            Ok(SysHid { dev })
        }
    }

    impl HidLink for SysHid {
        fn exchange(
            &mut self,
            report: &[u8; REPORT_LEN],
        ) -> std::result::Result<[u8; REPORT_LEN], String> {
            // report id 0 (the dongle has one report), then the 64 bytes
            let mut out = [0u8; REPORT_LEN + 1];
            out[1..].copy_from_slice(report);
            self.dev
                .write(&out)
                .map_err(|e| format!("sending a command failed: {e}"))?;
            let until = Instant::now() + TIMEOUT;
            loop {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err("the dongle did not answer for 1 s".into());
                }
                let mut a = [0u8; REPORT_LEN];
                let n = self
                    .dev
                    .read_timeout(&mut a, left.as_millis().clamp(1, 1000) as i32)
                    .map_err(|e| format!("reading the answer failed: {e}"))?;
                // an answer left from an earlier, timed-out command is skipped
                if n > 0 && a[0] == report[0] {
                    return Ok(a);
                }
            }
        }
    }
}
