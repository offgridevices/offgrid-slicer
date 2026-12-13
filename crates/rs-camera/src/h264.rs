//! RTP (RFC 3550) packet parsing and H.264 depacketization (RFC 6184):
//! single NAL unit, STAP-A and FU-A packets are reassembled into access
//! units in AVCC form (each NAL prefixed by its 4-byte big-endian length),
//! which is what VideoToolbox decodes.
//!
//! SPS and PPS NAL units are taken out of the stream and kept as the
//! current parameter sets; access-unit delimiters are dropped. After a
//! sequence gap the damaged picture is dropped and decoding waits for the
//! next IDR picture, so the viewer never shows a smeared frame.

use std::time::Instant;

/// One RTP packet, borrowed from the receive buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtpPacket<'a> {
    pub marker: bool,
    pub payload_type: u8,
    pub sequence: u16,
    pub timestamp: u32,
    pub ssrc: u32,
    pub payload: &'a [u8],
}

/// Parse an RTP packet. Header extensions, CSRCs and padding are skipped.
pub fn parse_rtp(b: &[u8]) -> Result<RtpPacket<'_>, &'static str> {
    if b.len() < 12 {
        return Err("RTP packet shorter than its header");
    }
    if b[0] >> 6 != 2 {
        return Err("not RTP version 2");
    }
    let csrc = usize::from(b[0] & 0x0f);
    let mut start = 12 + 4 * csrc;
    if b[0] & 0x10 != 0 {
        let ext = b
            .get(start + 2..start + 4)
            .ok_or("RTP header extension cut off")?;
        start += 4 + 4 * usize::from(u16::from_be_bytes([ext[0], ext[1]]));
    }
    let mut end = b.len();
    if b[0] & 0x20 != 0 {
        end = end
            .checked_sub(usize::from(b[end - 1]))
            .ok_or("RTP padding longer than packet")?;
    }
    if start > end {
        return Err("RTP header longer than packet");
    }
    Ok(RtpPacket {
        marker: b[1] & 0x80 != 0,
        payload_type: b[1] & 0x7f,
        sequence: u16::from_be_bytes([b[2], b[3]]),
        timestamp: u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        ssrc: u32::from_be_bytes([b[8], b[9], b[10], b[11]]),
        payload: &b[start..end],
    })
}

fn starts_with_start_code(b: &[u8]) -> bool {
    b.starts_with(&[0, 0, 1]) || b.starts_with(&[0, 0, 0, 1])
}

/// NAL units of an Annex-B byte stream (separated by `00 00 01` start
/// codes), without start codes or trailing zero bytes. A NAL unit never
/// ends in a zero byte (its last bit is the RBSP stop bit), so trailing
/// zeros belong to a 4-byte start code or are padding.
pub fn annex_b_units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = stream;
    std::iter::from_fn(move || {
        loop {
            let begin = rest.windows(3).position(|w| w == [0, 0, 1])? + 3;
            rest = &rest[begin..];
            let end = rest
                .windows(3)
                .position(|w| w == [0, 0, 1])
                .unwrap_or(rest.len());
            let mut unit = &rest[..end];
            rest = &rest[end..];
            while let [head @ .., 0] = unit {
                unit = head;
            }
            if !unit.is_empty() {
                return Some(unit);
            }
        }
    })
}

/// A complete picture, ready for the decoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessUnit<'a> {
    /// NAL units, each prefixed by a 4-byte big-endian length.
    pub avcc: &'a [u8],
    /// RTP timestamp (90 kHz).
    pub timestamp: u32,
    /// Contains an IDR slice (decoding can start here).
    pub idr: bool,
    /// When the first packet of this picture arrived.
    pub first_packet: Instant,
    /// SPS and PPS in force for this picture, once both are known.
    pub parameter_sets: Option<(&'a [u8], &'a [u8])>,
    /// Changes whenever the SPS or PPS changes (see
    /// [`Depacketizer::parameters_generation`]).
    pub parameters_generation: u64,
}

/// Counters for the viewer's statistics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DepacketizerStats {
    pub packets: u64,
    /// Missing sequence numbers seen.
    pub lost_packets: u64,
    /// Pictures dropped because they were damaged or could not be decoded
    /// without an earlier picture.
    pub dropped_pictures: u64,
}

/// Reassembles RTP packets into [`AccessUnit`]s.
pub struct Depacketizer {
    payload_type: u8,
    cur: Vec<u8>,
    done: Vec<u8>,
    cur_ts: Option<u32>,
    cur_first: Option<Instant>,
    cur_idr: bool,
    /// Current picture is damaged; drop it when it ends.
    broken: bool,
    /// Drop pictures until an IDR one arrives.
    need_idr: bool,
    /// Byte offset in `cur` of the FU-A NAL being reassembled.
    fu_start: Option<usize>,
    last_seq: Option<u16>,
    ssrc: Option<u32>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    params_generation: u64,
    stats: DepacketizerStats,
}

impl Depacketizer {
    /// Accept packets with this RTP payload type only.
    pub fn new(payload_type: u8) -> Self {
        Self {
            payload_type,
            cur: Vec::with_capacity(256 * 1024),
            done: Vec::with_capacity(256 * 1024),
            cur_ts: None,
            cur_first: None,
            cur_idr: false,
            broken: false,
            need_idr: true,
            fu_start: None,
            last_seq: None,
            ssrc: None,
            sps: None,
            pps: None,
            params_generation: 0,
            stats: DepacketizerStats::default(),
        }
    }

    /// Seed the parameter sets (from the SDP's `sprop-parameter-sets`).
    pub fn set_parameter_sets(&mut self, sps: Option<Vec<u8>>, pps: Option<Vec<u8>>) {
        if let Some(s) = sps {
            self.store_param(true, s);
        }
        if let Some(p) = pps {
            self.store_param(false, p);
        }
    }

    /// Current SPS and PPS, once both are known.
    pub fn parameter_sets(&self) -> Option<(&[u8], &[u8])> {
        Some((self.sps.as_deref()?, self.pps.as_deref()?))
    }

    /// Increases whenever the SPS or PPS changes.
    pub fn parameters_generation(&self) -> u64 {
        self.params_generation
    }

    pub fn stats(&self) -> DepacketizerStats {
        self.stats
    }

    /// Feed one RTP packet (the raw packet, header included). `emit` is
    /// called for each picture this packet completes: the previous picture
    /// when this packet's timestamp starts a new one, and this picture when
    /// the packet carries the marker bit.
    pub fn push(&mut self, packet: &[u8], arrival: Instant, mut emit: impl FnMut(AccessUnit<'_>)) {
        let Ok(p) = parse_rtp(packet) else {
            return;
        };
        if p.payload_type != self.payload_type {
            return;
        }
        self.stats.packets += 1;

        if self.ssrc != Some(p.ssrc) {
            // New or restarted stream: forget the old sequence.
            if self.ssrc.is_some() {
                self.reset_picture();
                self.need_idr = true;
            }
            self.ssrc = Some(p.ssrc);
            self.last_seq = None;
        }
        if let Some(last) = self.last_seq {
            let delta = p.sequence.wrapping_sub(last);
            if delta == 0 || delta >= 0x8000 {
                return; // duplicate or late
            }
            if delta > 1 {
                self.stats.lost_packets += u64::from(delta - 1);
                self.broken = true;
                self.need_idr = true;
                self.fu_start = None;
            }
        }
        self.last_seq = Some(p.sequence);

        if self.cur_ts.is_some_and(|ts| ts != p.timestamp)
            && let Some(au) = self.finish_picture()
        {
            emit(au);
        }
        if self.cur_ts.is_none() {
            self.cur_ts = Some(p.timestamp);
            self.cur_first = Some(arrival);
        }
        self.add_payload(p.payload);
        if p.marker
            && let Some(au) = self.finish_picture()
        {
            emit(au);
        }
    }

    fn add_payload(&mut self, payload: &[u8]) {
        let Some(&indicator) = payload.first() else {
            return;
        };
        match indicator & 0x1f {
            1..=23 => self.add_nal(payload),
            0 if starts_with_start_code(payload) => self.add_nal(payload), // see `end_nal`
            24 => {
                // STAP-A: [indicator] ([size16][nal])*
                let mut rest = &payload[1..];
                while rest.len() >= 2 {
                    let size = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
                    let Some(nal) = rest.get(2..2 + size) else {
                        self.broken = true;
                        return;
                    };
                    if size > 0 {
                        self.add_nal(nal);
                    }
                    rest = &rest[2 + size..];
                }
            }
            28 => {
                // FU-A: [indicator][header] fragment
                let Some(&header) = payload.get(1) else {
                    self.broken = true;
                    return;
                };
                let fragment = &payload[2..];
                if header & 0x80 != 0 {
                    if self.fu_start.is_some() {
                        self.broken = true; // previous fragment never ended
                    }
                    let start = self.cur.len();
                    self.cur.extend_from_slice(&[0; 4]);
                    self.cur.push((indicator & 0xe0) | (header & 0x1f));
                    self.cur.extend_from_slice(fragment);
                    self.fu_start = Some(start);
                } else if self.fu_start.is_some() {
                    self.cur.extend_from_slice(fragment);
                } else {
                    self.broken = true; // middle of a NAL whose start was lost
                    return;
                }
                if header & 0x40 != 0
                    && let Some(start) = self.fu_start.take()
                {
                    self.end_nal(start);
                }
            }
            // STAP-B, MTAP16/24, FU-B: interleaved mode, never negotiated.
            25..=27 | 29 => self.broken = true,
            _ => {} // 0, 30, 31: reserved, ignore
        }
    }

    fn add_nal(&mut self, nal: &[u8]) {
        let start = self.cur.len();
        self.cur.extend_from_slice(&[0; 4]);
        self.cur.extend_from_slice(nal);
        self.end_nal(start);
    }

    /// The NAL starting (with its length placeholder) at `start` is complete:
    /// fill in the length, or move it out if it is a parameter set.
    fn end_nal(&mut self, start: usize) {
        let nal = start + 4;
        match self.cur.get(nal).map(|h| h & 0x1f) {
            Some(t @ (7 | 8)) => {
                let set = self.cur[nal..].to_vec();
                self.cur.truncate(start);
                self.store_param(t == 7, set);
            }
            Some(9) | None => self.cur.truncate(start),
            Some(0) if starts_with_start_code(&self.cur[nal..]) => {
                // Annex-B data packetized as if it were one NAL unit (the
                // Saturn 4 Ultra's camera does this: its "NAL header" is
                // the first byte of a start code). Split it properly.
                let stream = self.cur.split_off(nal);
                self.cur.truncate(start);
                for unit in annex_b_units(&stream) {
                    self.add_nal(unit);
                }
            }
            Some(t) => {
                let len = u32::try_from(self.cur.len() - nal).unwrap_or(u32::MAX);
                self.cur[start..nal].copy_from_slice(&len.to_be_bytes());
                self.cur_idr |= t == 5;
            }
        }
    }

    fn store_param(&mut self, sps: bool, set: Vec<u8>) {
        let slot = if sps { &mut self.sps } else { &mut self.pps };
        if slot.as_deref() != Some(&set[..]) {
            *slot = Some(set);
            self.params_generation += 1;
        }
    }

    fn reset_picture(&mut self) {
        self.cur.clear();
        self.cur_ts = None;
        self.cur_first = None;
        self.cur_idr = false;
        self.broken = false;
        self.fu_start = None;
    }
}

impl Depacketizer {
    /// End the current picture. Returns it if it is usable.
    fn finish_picture(&mut self) -> Option<AccessUnit<'_>> {
        if self.fu_start.is_some() {
            self.broken = true; // FU-A never ended
        }
        let usable = !self.broken && !self.cur.is_empty() && (self.cur_idr || !self.need_idr);
        let unit = (self.cur_ts.unwrap_or(0), self.cur_idr, self.cur_first);
        if usable {
            if self.cur_idr {
                self.need_idr = false;
            }
            std::mem::swap(&mut self.cur, &mut self.done);
        } else if !self.cur.is_empty() || self.broken {
            self.stats.dropped_pictures += 1;
        }
        self.reset_picture();
        let (timestamp, idr, first) = unit;
        usable.then_some(AccessUnit {
            avcc: &self.done,
            timestamp,
            idr,
            first_packet: first?,
            parameter_sets: self.parameter_sets(),
            parameters_generation: self.params_generation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPS: &[u8] = &[0x67, 0x42, 0x00, 0x1f, 0x95];
    const PPS: &[u8] = &[0x68, 0xce, 0x3c, 0x80];
    const IDR: &[u8] = &[0x65, 0x88, 0x84, 0x00, 0x33];
    const P: &[u8] = &[0x41, 0x9a, 0x02];

    fn rtp(seq: u16, ts: u32, marker: bool, payload: &[u8]) -> Vec<u8> {
        let mut b = vec![0x80, 96 | if marker { 0x80 } else { 0 }];
        b.extend_from_slice(&seq.to_be_bytes());
        b.extend_from_slice(&ts.to_be_bytes());
        b.extend_from_slice(&0x1234_5678u32.to_be_bytes());
        b.extend_from_slice(payload);
        b
    }

    fn avcc(nals: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for n in nals {
            out.extend_from_slice(&(n.len() as u32).to_be_bytes());
            out.extend_from_slice(n);
        }
        out
    }

    fn stap_a(nals: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0x18];
        for n in nals {
            out.extend_from_slice(&(n.len() as u16).to_be_bytes());
            out.extend_from_slice(n);
        }
        out
    }

    /// Split a NAL into FU-A payloads of at most `size` fragment bytes.
    fn fu_a(nal: &[u8], size: usize) -> Vec<Vec<u8>> {
        let chunks: Vec<&[u8]> = nal[1..].chunks(size).collect();
        let n = chunks.len();
        chunks
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let mut h = nal[0] & 0x1f;
                if i == 0 {
                    h |= 0x80;
                }
                if i == n - 1 {
                    h |= 0x40;
                }
                let mut p = vec![(nal[0] & 0xe0) | 28, h];
                p.extend_from_slice(c);
                p
            })
            .collect()
    }

    /// Push packets; collect `(avcc, timestamp, idr)` of emitted pictures.
    fn run(d: &mut Depacketizer, packets: &[Vec<u8>]) -> Vec<(Vec<u8>, u32, bool)> {
        let mut out = Vec::new();
        for p in packets {
            d.push(p, Instant::now(), |au| {
                out.push((au.avcc.to_vec(), au.timestamp, au.idr))
            });
        }
        out
    }

    #[test]
    fn parses_rtp_header_with_csrc_extension_and_padding() {
        let mut b = vec![0xb1, 0xe0, 0x00, 0x07, 0, 0, 0, 9, 0, 0, 0, 1];
        b.extend_from_slice(&[0xaa; 4]); // one CSRC
        b.extend_from_slice(&[0xbe, 0xde, 0x00, 0x01, 1, 2, 3, 4]); // extension
        b.extend_from_slice(&[0x41, 0x01, 0x00, 0x00, 0x03]); // payload + 3 padding
        let p = parse_rtp(&b).unwrap();
        assert!(p.marker);
        assert_eq!(
            (p.payload_type, p.sequence, p.timestamp, p.ssrc),
            (96, 7, 9, 1)
        );
        assert_eq!(p.payload, &[0x41, 0x01]);
        assert!(parse_rtp(&b[..11]).is_err());
        assert!(parse_rtp(&[0x40; 12]).is_err());
        let mut bad_pad = rtp(1, 1, false, &[0x41]);
        bad_pad[0] |= 0x20;
        *bad_pad.last_mut().unwrap() = 200;
        assert!(parse_rtp(&bad_pad).is_err());
    }

    #[test]
    fn stap_a_parameter_sets_and_single_nal_pictures() {
        let mut d = Depacketizer::new(96);
        let out = run(
            &mut d,
            &[
                rtp(1, 100, false, &stap_a(&[SPS, PPS])),
                rtp(2, 100, true, IDR),
                rtp(3, 3100, true, P),
            ],
        );
        assert_eq!(
            out,
            vec![(avcc(&[IDR]), 100, true), (avcc(&[P]), 3100, false)]
        );
        assert_eq!(d.parameter_sets(), Some((SPS, PPS)));
        assert_eq!(d.parameters_generation(), 2);
        // Same sets again: no new generation.
        run(&mut d, &[rtp(4, 6100, false, &stap_a(&[SPS, PPS]))]);
        assert_eq!(d.parameters_generation(), 2);
    }

    #[test]
    fn waits_for_an_idr_picture() {
        let mut d = Depacketizer::new(96);
        let out = run(&mut d, &[rtp(1, 0, true, P), rtp(2, 1, true, IDR)]);
        assert_eq!(out, vec![(avcc(&[IDR]), 1, true)]);
        assert_eq!(d.stats().dropped_pictures, 1);
    }

    #[test]
    fn reassembles_fu_a_and_drops_access_unit_delimiters() {
        let big: Vec<u8> = [0x65]
            .into_iter()
            .chain((0..=255).cycle().take(3000))
            .collect();
        let mut packets = vec![rtp(10, 5, false, &[0x09, 0xf0])];
        for (i, frag) in fu_a(&big, 1000).iter().enumerate() {
            packets.push(rtp(11 + i as u16, 5, i == 2, frag));
        }
        let out = run(&mut Depacketizer::new(96), &packets);
        assert_eq!(out, vec![(avcc(&[&big]), 5, true)]);
    }

    #[test]
    fn timestamp_change_ends_a_picture_without_marker() {
        let out = run(
            &mut Depacketizer::new(96),
            &[
                rtp(1, 10, false, IDR),
                rtp(2, 20, false, P),
                rtp(3, 20, true, P),
            ],
        );
        assert_eq!(
            out,
            vec![(avcc(&[IDR]), 10, true), (avcc(&[P, P]), 20, false)]
        );
    }

    #[test]
    fn a_lost_fragment_drops_pictures_until_the_next_idr() {
        let big: Vec<u8> = [0x41]
            .into_iter()
            .chain(std::iter::repeat_n(7, 2500))
            .collect();
        let frags = fu_a(&big, 1000);
        let mut d = Depacketizer::new(96);
        let out = run(
            &mut d,
            &[
                rtp(1, 0, true, IDR),
                rtp(2, 1, false, &frags[0]),
                // seq 3 (middle fragment) lost
                rtp(4, 1, true, &frags[2]),
                rtp(5, 2, true, P),
                rtp(6, 3, true, IDR),
            ],
        );
        assert_eq!(out, vec![(avcc(&[IDR]), 0, true), (avcc(&[IDR]), 3, true)]);
        let s = d.stats();
        assert_eq!((s.lost_packets, s.dropped_pictures, s.packets), (1, 2, 5));
    }

    #[test]
    fn ignores_other_payload_types_duplicates_and_late_packets() {
        let mut other = rtp(2, 0, true, P);
        other[1] = 0x80 | 97;
        let out = run(
            &mut Depacketizer::new(96),
            &[
                rtp(5, 0, false, IDR),
                other,
                rtp(5, 0, false, IDR),
                rtp(4, 0, false, IDR),
                rtp(6, 0, true, P),
            ],
        );
        assert_eq!(out, vec![(avcc(&[IDR, P]), 0, true)]);
    }

    #[test]
    fn splits_annex_b_units() {
        let stream = [
            0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 0, 0, 1, 0x65, 3, 0, 0, 3, 1,
        ];
        let units: Vec<&[u8]> = annex_b_units(&stream).collect();
        assert_eq!(units, [&[0x67, 1][..], &[0x68, 2], &[0x65, 3, 0, 0, 3, 1]]);
        assert_eq!(annex_b_units(&[1, 2, 3]).count(), 0);
        assert_eq!(annex_b_units(&[0, 0, 1, 0, 0, 1]).count(), 0);
    }

    /// The Saturn 4 Ultra (firmware V1.5.2) packetizes its Annex-B stream
    /// with the start codes inside: parameter sets as "single NAL" packets
    /// starting `00 00 00 01`, slices as FU-A with NAL type 0 whose
    /// fragments carry `00 00 01 65 ...`, and no marker bits.
    #[test]
    fn elegoo_annex_b_in_rtp_packetization() {
        let with_sc = |nal: &[u8]| [&[0u8, 0, 0, 1][..], nal].concat();
        let big: Vec<u8> = [0x65]
            .into_iter()
            .chain((1..=255).cycle().take(2000))
            .collect();
        // FU-A of the start-code-prefixed slice, as the printer does it.
        let mut packets = vec![
            rtp(21, 16500, false, &with_sc(SPS)),
            rtp(22, 16500, false, &with_sc(PPS)),
        ];
        for (i, f) in fu_a(&with_sc(&big), 900).iter().enumerate() {
            assert_eq!(f[0], 0x1c);
            packets.push(rtp(23 + i as u16, 16500, false, f));
        }
        let n = packets.len() as u16;
        packets.push(rtp(21 + n, 19800, false, &fu_a(&with_sc(P), 900)[0]));
        packets.push(rtp(22 + n, 23100, false, &with_sc(P)));
        let mut d = Depacketizer::new(96);
        let out = run(&mut d, &packets);
        assert_eq!(
            out,
            vec![(avcc(&[&big]), 16500, true), (avcc(&[P]), 19800, false)]
        );
        assert_eq!(d.parameter_sets(), Some((SPS, PPS)));
    }

    #[test]
    fn truncated_stap_a_and_fu_a_without_start_are_dropped() {
        let mut d = Depacketizer::new(96);
        let out = run(
            &mut d,
            &[
                rtp(1, 0, true, &[0x18, 0x00, 0x09, 0x65]),
                rtp(2, 1, true, &[0x7c, 0x45, 0x01]),
                rtp(3, 2, true, IDR),
            ],
        );
        assert_eq!(out, vec![(avcc(&[IDR]), 2, true)]);
        assert_eq!(d.stats().dropped_pictures, 2);
    }
}
