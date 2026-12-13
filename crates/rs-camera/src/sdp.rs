//! The parts of an SDP session description (RFC 8866) an H.264 viewer needs:
//! the session-level `a=control`, and for the first H.264 video stream its
//! payload type, clock rate, control URL and `sprop-parameter-sets`
//! (RFC 6184 §8.1).

use crate::error::{Error, Result};

/// The H.264 video stream announced by `DESCRIBE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H264Track {
    /// `a=control` of the media section (absolute or relative URL), if any.
    pub control: Option<String>,
    pub payload_type: u8,
    pub clock_rate: u32,
    /// `packetization-mode` (0 single NAL, 1 non-interleaved). Missing means 0.
    pub packetization_mode: u8,
    /// First SPS and PPS from `sprop-parameter-sets`, without start codes.
    pub sps: Option<Vec<u8>>,
    pub pps: Option<Vec<u8>>,
}

/// A parsed session description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDescription {
    /// Session-level `a=control`.
    pub control: Option<String>,
    pub video: Option<H264Track>,
    /// Media kinds and encodings we skipped, for error messages
    /// (for example `"video H265"`, `"audio PCMA"`).
    pub skipped: Vec<String>,
}

struct Section {
    kind: String,
    formats: Vec<u8>,
    control: Option<String>,
    rtpmap: Vec<(u8, String, u32)>,
    fmtp: Vec<(u8, String)>,
}

/// Parse an SDP body.
pub fn parse(text: &str) -> Result<SessionDescription> {
    if !text.lines().any(|l| l.trim_start().starts_with("v=")) {
        return Err(Error::Protocol(
            "DESCRIBE body is not a session description".into(),
        ));
    }
    let mut control = None;
    let mut sections: Vec<Section> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "m" => {
                let mut parts = value.split_whitespace();
                let kind = parts.next().unwrap_or_default().to_ascii_lowercase();
                // Skip port and protocol; the rest are payload formats.
                let formats = parts.skip(2).filter_map(|f| f.parse().ok()).collect();
                sections.push(Section {
                    kind,
                    formats,
                    control: None,
                    rtpmap: Vec::new(),
                    fmtp: Vec::new(),
                });
            }
            "a" => {
                let (name, arg) = value.split_once(':').unwrap_or((value, ""));
                let target = sections.last_mut();
                match (name.trim(), target) {
                    ("control", None) => control = Some(arg.trim().to_string()),
                    ("control", Some(s)) => s.control = Some(arg.trim().to_string()),
                    ("rtpmap", Some(s)) => {
                        if let Some(entry) = parse_rtpmap(arg) {
                            s.rtpmap.push(entry);
                        }
                    }
                    ("fmtp", Some(s)) => {
                        let (pt, params) = arg.trim().split_once(' ').unwrap_or((arg, ""));
                        if let Ok(pt) = pt.trim().parse() {
                            s.fmtp.push((pt, params.trim().to_string()));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    let mut video = None;
    let mut skipped = Vec::new();
    for s in &sections {
        let h264 = s.formats.iter().find_map(|&pt| {
            let (_, enc, clock) = s.rtpmap.iter().find(|(p, ..)| *p == pt)?;
            enc.eq_ignore_ascii_case("H264").then_some((pt, *clock))
        });
        match h264 {
            Some((pt, clock_rate)) if s.kind == "video" && video.is_none() => {
                let fmtp = s
                    .fmtp
                    .iter()
                    .find(|(p, _)| *p == pt)
                    .map_or("", |(_, f)| f.as_str());
                let (sps, pps, mode) = parse_h264_fmtp(fmtp)?;
                video = Some(H264Track {
                    control: s.control.clone(),
                    payload_type: pt,
                    clock_rate,
                    packetization_mode: mode,
                    sps,
                    pps,
                });
            }
            _ => {
                let enc = s
                    .rtpmap
                    .first()
                    .map_or("?".to_string(), |(_, e, _)| e.clone());
                skipped.push(format!("{} {enc}", s.kind));
            }
        }
    }
    Ok(SessionDescription {
        control,
        video,
        skipped,
    })
}

/// `96 H264/90000` → `(96, "H264", 90000)`.
fn parse_rtpmap(arg: &str) -> Option<(u8, String, u32)> {
    let (pt, rest) = arg.trim().split_once(' ')?;
    let mut enc = rest.trim().split('/');
    let name = enc.next()?.to_string();
    let clock = enc.next()?.parse().ok()?;
    Some((pt.parse().ok()?, name, clock))
}

type Fmtp = (Option<Vec<u8>>, Option<Vec<u8>>, u8);

fn parse_h264_fmtp(fmtp: &str) -> Result<Fmtp> {
    let (mut sps, mut pps, mut mode) = (None, None, 0);
    for param in fmtp.split(';') {
        let Some((k, v)) = param.split_once('=') else {
            continue;
        };
        let k = k.trim();
        if k.eq_ignore_ascii_case("packetization-mode") {
            mode = v.trim().parse().unwrap_or(0);
        } else if k.eq_ignore_ascii_case("sprop-parameter-sets") {
            for set in v.trim().split(',').filter(|s| !s.is_empty()) {
                let nal = base64(set).ok_or_else(|| {
                    Error::Protocol(format!("sprop-parameter-sets entry {set:?} is not base64"))
                })?;
                match nal.first().map(|b| b & 0x1f) {
                    Some(7) if sps.is_none() => sps = Some(nal),
                    Some(8) if pps.is_none() => pps = Some(nal),
                    _ => {}
                }
            }
        }
    }
    Ok((sps, pps, mode))
}

/// Standard base64 (RFC 4648), padding optional.
pub(crate) fn base64(text: &str) -> Option<Vec<u8>> {
    let text = text.trim().trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SDP: &str = "v=0\r\n\
o=- 1 1 IN IP4 192.168.1.50\r\n\
s=Session streamed by printer\r\n\
t=0 0\r\n\
a=control:*\r\n\
m=audio 0 RTP/AVP 8\r\n\
a=rtpmap:8 PCMA/8000\r\n\
a=control:track0\r\n\
m=video 0 RTP/AVP 96\r\n\
c=IN IP4 0.0.0.0\r\n\
a=rtpmap:96 H264/90000\r\n\
a=fmtp:96 profile-level-id=42001f; packetization-mode=1; sprop-parameter-sets=Z0IAH5WoFAFuQA==,aM48gA==\r\n\
a=control:track1\r\n";

    #[test]
    fn finds_the_h264_track_and_its_parameter_sets() {
        let sd = parse(SDP).unwrap();
        assert_eq!(sd.control.as_deref(), Some("*"));
        assert_eq!(sd.skipped, vec!["audio PCMA".to_string()]);
        let v = sd.video.unwrap();
        assert_eq!(v.control.as_deref(), Some("track1"));
        assert_eq!(
            (v.payload_type, v.clock_rate, v.packetization_mode),
            (96, 90000, 1)
        );
        assert_eq!(
            v.sps.unwrap(),
            [0x67, 0x42, 0x00, 0x1f, 0x95, 0xa8, 0x14, 0x01, 0x6e, 0x40]
        );
        assert_eq!(v.pps.unwrap(), [0x68, 0xce, 0x3c, 0x80]);
    }

    #[test]
    fn video_without_sprop_and_with_lf_line_ends() {
        let sd = parse("v=0\nm=video 0 RTP/AVP 97\na=rtpmap:97 h264/90000\n").unwrap();
        let v = sd.video.unwrap();
        assert_eq!(v.payload_type, 97);
        assert_eq!((v.sps, v.pps, v.control), (None, None, None));
    }

    #[test]
    fn other_codecs_are_reported_not_chosen() {
        let sd = parse("v=0\nm=video 0 RTP/AVP 96\na=rtpmap:96 H265/90000\n").unwrap();
        assert_eq!(sd.video, None);
        assert_eq!(sd.skipped, vec!["video H265".to_string()]);
    }

    #[test]
    fn rejects_non_sdp_and_bad_base64() {
        assert!(parse("<html>").is_err());
        assert!(
            parse("v=0\nm=video 0 RTP/AVP 96\na=rtpmap:96 H264/90000\na=fmtp:96 sprop-parameter-sets=Z0*A\n")
                .is_err()
        );
    }

    #[test]
    fn base64_decodes_with_and_without_padding() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("aGVsbG8").unwrap(), b"hello");
        assert_eq!(base64("").unwrap(), b"");
        assert_eq!(base64("a-b"), None);
    }
}
