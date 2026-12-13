// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The parts of an IIO context description (the XML that the IIOD `PRINT`
//! command sends) that the PlutoSDR driver needs: the context attributes,
//! and each device's id, name and channels, with the scan index and sample
//! format of the channels that stream.
//!
//! The channel order is libiio's (`reorder_channels` in its `context.c`):
//! the streaming channels by scan index (then by shift), the others after
//! them in the order of the text. The bit of a channel in the mask of the
//! IIOD `OPEN` command is its place in this order.

/// One channel of a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub id: String,
    pub output: bool,
    /// The scan index, for a channel that streams.
    pub index: Option<i64>,
    /// The scan element format ("le:S12/16>>0").
    pub format: String,
}

impl Channel {
    /// The bytes per sample of a streaming channel (16 for "le:S12/16>>0" is 2).
    pub fn storage_bytes(&self) -> Option<usize> {
        let bits = self.format.split('/').nth(1)?;
        let bits: usize = bits.split(">>").next()?.trim().parse().ok()?;
        (bits > 0 && bits.is_multiple_of(8)).then_some(bits / 8)
    }

    fn shift(&self) -> i64 {
        self.format
            .split(">>")
            .nth(1)
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0)
    }
}

/// One device of the context.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub channels: Vec<Channel>,
}

impl Device {
    /// The channel `id` of the direction `output`, and its place in the
    /// channel order (the mask bit).
    pub fn channel(&self, id: &str, output: bool) -> Option<(usize, &Channel)> {
        self.channels
            .iter()
            .enumerate()
            .find(|(_, c)| c.id == id && c.output == output)
    }

    /// The mask text of the `OPEN` command for the channels at `bits`:
    /// 32-bit words in hex, the highest word first.
    pub fn mask(&self, bits: &[usize]) -> String {
        let words = self.channels.len().div_ceil(32).max(1);
        let mut w = vec![0u32; words];
        for &b in bits {
            if b / 32 < words {
                w[b / 32] |= 1 << (b % 32);
            }
        }
        w.iter().rev().map(|x| format!("{x:08x}")).collect()
    }

    fn reorder(&mut self) {
        // a stable sort: streaming channels by (index, shift), then the others
        self.channels.sort_by_key(|c| match c.index {
            Some(i) if i >= 0 => (0, i, c.shift()),
            _ => (1, 0, 0),
        });
    }
}

/// An IIO context description.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Context {
    pub attrs: Vec<(String, String)>,
    pub devices: Vec<Device>,
}

impl Context {
    /// Reads the XML text. Tags it does not know are skipped.
    pub fn parse(text: &str) -> Result<Context, String> {
        let mut ctx = Context::default();
        let mut seen_context = false;
        let mut dev: Option<Device> = None;
        let mut chan: Option<Channel> = None;
        let mut rest = text;
        while let Some(start) = rest.find('<') {
            let (tag, after) =
                tag_at(&rest[start..]).ok_or("the IIO context description is cut short")?;
            rest = after;
            let Some(name) = tag_name(tag) else {
                continue;
            };
            match name {
                "context" => seen_context = true,
                "context-attribute" => {
                    ctx.attrs.push((
                        attr(tag, "name").unwrap_or_default(),
                        attr(tag, "value").unwrap_or_default(),
                    ));
                }
                "device" => {
                    if let Some(d) = dev.take() {
                        ctx.push(d);
                    }
                    dev = Some(Device {
                        id: attr(tag, "id").unwrap_or_default(),
                        name: attr(tag, "name").unwrap_or_default(),
                        channels: Vec::new(),
                    });
                }
                "/device" => {
                    if let (Some(d), Some(c)) = (dev.as_mut(), chan.take()) {
                        d.channels.push(c);
                    }
                    if let Some(d) = dev.take() {
                        ctx.push(d);
                    }
                }
                "channel" => {
                    if let (Some(d), Some(c)) = (dev.as_mut(), chan.take()) {
                        d.channels.push(c);
                    }
                    chan = Some(Channel {
                        id: attr(tag, "id").unwrap_or_default(),
                        output: attr(tag, "type").as_deref() == Some("output"),
                        index: None,
                        format: String::new(),
                    });
                    if tag.trim_end_matches('>').ends_with('/')
                        && let (Some(d), Some(c)) = (dev.as_mut(), chan.take())
                    {
                        d.channels.push(c);
                    }
                }
                "/channel" => {
                    if let (Some(d), Some(c)) = (dev.as_mut(), chan.take()) {
                        d.channels.push(c);
                    }
                }
                "scan-element" => {
                    if let Some(c) = chan.as_mut() {
                        c.index = attr(tag, "index").and_then(|v| v.trim().parse().ok());
                        c.format = attr(tag, "format").unwrap_or_default();
                    }
                }
                _ => {}
            }
        }
        if let Some(d) = dev.take() {
            ctx.push(d);
        }
        if !seen_context {
            return Err("the answer is not an IIO context description".into());
        }
        Ok(ctx)
    }

    fn push(&mut self, mut d: Device) {
        d.reorder();
        self.devices.push(d);
    }

    /// The device with this name (or id).
    pub fn device(&self, name: &str) -> Option<&Device> {
        self.devices
            .iter()
            .find(|d| d.name == name)
            .or_else(|| self.devices.iter().find(|d| d.id == name))
    }

    /// A context attribute ("hw_model", "hw_serial", "fw_version" ...).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.0 == name)
            .map(|a| a.1.as_str())
    }
}

/// The tag at the start of `s` ("<...>", quotes respected), and the text after it.
fn tag_at(s: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    for (i, ch) in s.char_indices().skip(1) {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '>') => return Some((&s[..=i], &s[i + 1..])),
            _ => {}
        }
    }
    None
}

/// "device" of `<device id=...>`, "/device" of `</device>`; None for `<?xml`, `<!DOCTYPE`, comments.
fn tag_name(tag: &str) -> Option<&str> {
    let inner = tag.strip_prefix('<')?;
    if inner.starts_with('?') || inner.starts_with('!') {
        return None;
    }
    let end = inner
        .find(|c: char| c.is_whitespace() || c == '>' || (c == '/' && !inner.starts_with('/')))
        .unwrap_or(inner.len());
    Some(&inner[..end])
}

/// The value of attribute `key` in `tag`, with the XML entities read.
fn attr(tag: &str, key: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let at = rest.find(key)?;
        let before_ok = at > 0 && rest.as_bytes()[at - 1].is_ascii_whitespace();
        let after = rest[at + key.len()..].trim_start();
        if before_ok && let Some(v) = after.strip_prefix('=') {
            let v = v.trim_start();
            let q = v.chars().next()?;
            if q != '"' && q != '\'' {
                return None;
            }
            let end = v[1..].find(q)?;
            return Some(unescape(&v[1..=end]));
        }
        rest = &rest[at + key.len()..];
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLUTO: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE context [<!ELEMENT context (device | context-attribute)*>]>
<context name="network" description="192.168.2.1 Linux (none) 5.10.0" >
<context-attribute name="hw_model" value="Analog Devices PlutoSDR Rev.B (Z7010-AD9363A)" />
<context-attribute name="hw_serial" value="104473dc5993000f1a002200a1b2c3d4" />
<device id="iio:device0" name="ad9361-phy" >
<channel id="altvoltage1" name="TX_LO" type="output" ><attribute name="frequency" filename="out_altvoltage1_TX_LO_frequency" /></channel>
<channel id="voltage0" type="input" ><attribute name="hardwaregain" filename="in_voltage0_hardwaregain" /></channel>
<channel id="altvoltage0" name="RX_LO" type="output" ><attribute name="frequency" filename="out_altvoltage0_RX_LO_frequency" /></channel>
<attribute name="xo_correction" />
</device>
<device id="iio:device3" name="cf-ad9361-dds-core-lpc" >
<channel id="voltage0" type="output" ><scan-element index="0" format="le:S16/16&gt;&gt;0" /></channel>
</device>
<device id="iio:device4" name="cf-ad9361-lpc" >
<channel id="voltage1" type="input" ><scan-element index="1" format="le:S12/16&gt;&gt;0" scale="1.000000" /><attribute name="calibscale" /></channel>
<channel id="voltage0" type="input" ><scan-element index="0" format="le:S12/16&gt;&gt;0" scale="1.000000" /><attribute name="calibscale" /></channel>
<buffer-attribute name="watermark" />
</device>
</context>
"#;

    #[test]
    fn reads_the_pluto_description() {
        let c = Context::parse(PLUTO).unwrap();
        assert_eq!(
            c.attr("hw_model"),
            Some("Analog Devices PlutoSDR Rev.B (Z7010-AD9363A)")
        );
        assert_eq!(c.devices.len(), 3);
        let phy = c.device("ad9361-phy").unwrap();
        assert_eq!(phy.id, "iio:device0");
        assert!(phy.channel("altvoltage0", true).is_some());
        assert!(phy.channel("altvoltage0", false).is_none());
        let rx = c.device("cf-ad9361-lpc").unwrap();
        assert_eq!(rx.id, "iio:device4");
        // reordered by scan index: voltage0 is bit 0
        let (b0, v0) = rx.channel("voltage0", false).unwrap();
        let (b1, _) = rx.channel("voltage1", false).unwrap();
        assert_eq!((b0, b1), (0, 1));
        assert_eq!(v0.format, "le:S12/16>>0");
        assert_eq!(v0.storage_bytes(), Some(2));
        assert_eq!(rx.mask(&[b0, b1]), "00000003");
        assert!(c.device("iio:device3").is_some());
    }

    #[test]
    fn mask_has_a_word_per_32_channels() {
        let mut d = Device::default();
        for i in 0..40 {
            d.channels.push(Channel {
                id: format!("v{i}"),
                output: false,
                index: Some(i),
                format: String::new(),
            });
        }
        assert_eq!(d.mask(&[0, 33]), "0000000200000001");
    }

    #[test]
    fn bad_text_is_an_error() {
        assert!(Context::parse("hello").is_err());
        assert!(Context::parse("<context name=\"x").is_err());
        assert!(
            Context::parse("<context></context>")
                .unwrap()
                .devices
                .is_empty()
        );
    }
}
