//! Fragmented MP4 parsing for the Apple Music stream.
//!
//! Only what is strictly needed: read `trun` sample sizes, retype the init segment
//! from `enca` to the real codec, and drop encryption boxes when rebuilding.
//!
//! ## Why the sample sizes matter
//!
//! FairPlay SAMPLE-AES encrypts an aligned prefix of each sample and leaves the
//! tail in clear. The decryptor is driven by *sample boundaries from `trun`*, so the
//! parser has to hand it exact lengths — a wrong size decrypts the wrong bytes
//! silently instead of erroring.

use crate::error::{AppleError, Result};

/// Four-character box type.
pub type FourCc = [u8; 4];

/// One box in the byte stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoxRef {
    pub fourcc: FourCc,
    /// Offset of the box header.
    pub start: usize,
    /// Header length (8, or 16 for `uuid` boxes with a 64-bit size).
    pub header_len: usize,
    /// Size of the body (excluding the header).
    pub body_len: usize,
}

impl BoxRef {
    /// The box body.
    pub fn body<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        &data[self.start + self.header_len..self.start + self.header_len + self.body_len]
    }

    pub fn end(&self) -> usize {
        self.start + self.header_len + self.body_len
    }
}

/// Iterates boxes in `data[start..end]`.
///
/// Tolerates `size == 1` (64-bit largesize) and `size == 0` (to end of data).
pub fn boxes(data: &[u8], start: usize, end: usize) -> Result<Vec<BoxRef>> {
    if end > data.len() || start > end {
        return Err(AppleError::Manifest(format!(
            "range {start}..{end} outside {} bytes",
            data.len()
        )));
    }
    let mut out = Vec::new();
    let mut off = start;
    while off + 8 <= end {
        let size =
            u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]) as usize;
        let fourcc: FourCc = [data[off + 4], data[off + 5], data[off + 6], data[off + 7]];
        let (header_len, body_len) = match size {
            0 => (8, end - off - 8),
            1 => {
                if off + 16 > end {
                    return Err(AppleError::Manifest("truncated 64-bit box header".into()));
                }
                let large = u64::from_be_bytes([
                    data[off + 8],
                    data[off + 9],
                    data[off + 10],
                    data[off + 11],
                    data[off + 12],
                    data[off + 13],
                    data[off + 14],
                    data[off + 15],
                ]);
                let large = usize::try_from(large)
                    .map_err(|_| AppleError::Manifest("box too large".into()))?;
                if large < 16 {
                    return Err(AppleError::Manifest("bad 64-bit box size".into()));
                }
                (16, large - 16)
            }
            n if n < 8 => return Err(AppleError::Manifest(format!("box size {n} < 8"))),
            n => (8, n - 8),
        };
        if off + header_len + body_len > end {
            return Err(AppleError::Manifest(format!(
                "box {fourcc:?} overruns the stream"
            )));
        }
        out.push(BoxRef {
            fourcc,
            start: off,
            header_len,
            body_len,
        });
        off += header_len + body_len;
    }
    Ok(out)
}

/// First direct child of `parent` with `fourcc`.
pub fn descend(data: &[u8], parent: &BoxRef, fourcc: FourCc) -> Option<BoxRef> {
    boxes(data, parent.start + parent.header_len, parent.end())
        .ok()?
        .into_iter()
        .find(|b| b.fourcc == fourcc)
}

#[allow(dead_code)]
fn children(data: &[u8], parent: &BoxRef, fourcc: FourCc) -> Vec<BoxRef> {
    boxes(data, parent.start + parent.header_len, parent.end())
        .unwrap_or_default()
        .into_iter()
        .filter(|b| b.fourcc == fourcc)
        .collect()
}

/// Audio sample entry found in `stsd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleEntry {
    /// Four-character codec (`alac`, `mp4a`, `ec-3`, ...).
    pub format: FourCc,
    pub channels: u16,
    pub sample_size: u16,
    pub sample_rate: u32,
    /// Trailing bytes of an `alac` entry: the magic cookie.
    pub alac_cookie: Option<Vec<u8>>,
    /// True when the entry is `enca` and therefore still encrypted.
    pub encrypted: bool,
}

/// Reads the first audio sample entry of the init segment.
pub fn parse_init(data: &[u8]) -> Result<SampleEntry> {
    let moov = boxes(data, 0, data.len())?
        .into_iter()
        .find(|b| b.fourcc == *b"moov")
        .ok_or_else(|| AppleError::Manifest("no moov box".into()))?;
    let trak =
        descend(data, &moov, *b"trak").ok_or_else(|| AppleError::Manifest("no trak".into()))?;
    let mdia =
        descend(data, &trak, *b"mdia").ok_or_else(|| AppleError::Manifest("no mdia".into()))?;
    let minf =
        descend(data, &mdia, *b"minf").ok_or_else(|| AppleError::Manifest("no minf".into()))?;
    let stbl =
        descend(data, &minf, *b"stbl").ok_or_else(|| AppleError::Manifest("no stbl".into()))?;
    let stsd =
        descend(data, &stbl, *b"stsd").ok_or_else(|| AppleError::Manifest("no stsd".into()))?;

    let stsd_body = stsd.body(data);
    // stsd: version/flags (4) + entry_count (4), then entries.
    if stsd_body.len() < 8 {
        return Err(AppleError::Manifest("stsd too short".into()));
    }
    let entry = boxes(stsd_body, 8, stsd_body.len())?
        .into_iter()
        .next()
        .ok_or_else(|| AppleError::Manifest("stsd has no entries".into()))?;
    // Audio sample entry: 8 byte header + 20 bytes of audio fields.
    if entry.body_len < 28 {
        return Err(AppleError::Manifest("sample entry too short".into()));
    }
    let body = entry.body(stsd_body);
    let format: FourCc = [body[4], body[5], body[6], body[7]];
    let channels = u16::from_be_bytes([body[16], body[17]]);
    let sample_size = u16::from_be_bytes([body[18], body[19]]);
    let sample_rate = u32::from_be_bytes([body[24], body[25], body[26], body[27]]) >> 16;
    let alac_cookie = (&format == b"alac").then(|| body[28..].to_vec());

    Ok(SampleEntry {
        format,
        channels,
        sample_size,
        sample_rate,
        alac_cookie,
        encrypted: &format == b"enca",
    })
}

/// Retypes `enca` to `alac` (or another codec) and strips the `sinf` child.
///
/// The result keeps `stsd` structurally valid: the entry size is recomputed.
pub fn retype_init(data: &[u8], target: FourCc, keep_cookie: bool) -> Result<Vec<u8>> {
    let out = data.to_vec();
    let moov = boxes(&out, 0, out.len())?
        .into_iter()
        .find(|b| b.fourcc == *b"moov")
        .ok_or_else(|| AppleError::Manifest("no moov box".into()))?;
    let trak =
        descend(&out, &moov, *b"trak").ok_or_else(|| AppleError::Manifest("no trak".into()))?;
    let mdia =
        descend(&out, &trak, *b"mdia").ok_or_else(|| AppleError::Manifest("no mdia".into()))?;
    let minf =
        descend(&out, &mdia, *b"minf").ok_or_else(|| AppleError::Manifest("no minf".into()))?;
    let stbl =
        descend(&out, &minf, *b"stbl").ok_or_else(|| AppleError::Manifest("no stbl".into()))?;
    let stsd =
        descend(&out, &stbl, *b"stsd").ok_or_else(|| AppleError::Manifest("no stsd".into()))?;

    if stsd.body(&out).len() < 8 {
        return Err(AppleError::Manifest("stsd too short".into()));
    }
    let entries = boxes(&out, stsd.start + stsd.header_len, stsd.end())?;
    let entry = entries
        .into_iter()
        .next()
        .ok_or_else(|| AppleError::Manifest("no sample entry".into()))?;
    if entry.body_len < 28 {
        return Err(AppleError::Manifest("sample entry too short".into()));
    }

    // Rebuild the entry: header + audio fields + new fourcc + kept payload.
    let mut new_entry: Vec<u8> = Vec::new();
    new_entry.extend_from_slice(&16u32.to_be_bytes());
    new_entry.extend_from_slice(&target);
    new_entry.extend_from_slice(&entry.body(&out)[8..28]);
    if keep_cookie {
        new_entry.extend_from_slice(&entry.body(&out)[28..]);
    }

    let mut rebuilt = Vec::new();
    rebuilt.extend_from_slice(&out[..stsd.start + stsd.header_len]);
    rebuilt.extend_from_slice(&16u32.to_be_bytes());
    rebuilt.extend_from_slice(&1u32.to_be_bytes());
    rebuilt.extend_from_slice(&new_entry);
    let after = stsd.end();
    rebuilt.extend_from_slice(&out[after..]);
    Ok(rebuilt)
}

/// One audio fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fragment {
    /// Bytes of the `moof` box, kept as-is so the caller can adjust offsets.
    pub moof: Vec<u8>,
    /// Offset of the first sample, relative to the start of the stream.
    pub data_offset: usize,
    /// Size of every sample in declaration order.
    pub sample_sizes: Vec<u32>,
    /// Offset of the `mdat` payload and its length.
    pub mdat_payload: usize,
    pub mdat_len: usize,
    /// Offset of the `senc` body, when the fragment is encrypted.
    pub senc: Option<(usize, usize)>,
}

/// Parses the next `moof`+`mdat` pair starting at `start`.
///
/// Returns `None` at end of stream.
pub fn parse_fragment(data: &[u8], start: usize) -> Result<Option<(Fragment, usize)>> {
    let remaining = boxes(data, start, data.len())?;
    let Some(moof) = remaining.into_iter().next() else {
        return Ok(None);
    };
    if moof.fourcc != *b"moof" {
        return Ok(None);
    }
    let traf = descend(data, &moof, *b"traf")
        .ok_or_else(|| AppleError::Manifest("moof without traf".into()))?;
    let trun =
        descend(data, &traf, *b"trun").ok_or_else(|| AppleError::Manifest("no trun".into()))?;
    let tfhd =
        descend(data, &traf, *b"tfhd").ok_or_else(|| AppleError::Manifest("no tfhd".into()))?;

    let trun_body = trun.body(data);
    let (sample_count, data_offset) = parse_trun(trun_body)?;
    let tfhd_body = tfhd.body(data);
    let base_data_offset = parse_tfhd_base(tfhd_body);

    let senc = descend(data, &traf, *b"senc").map(|b| (b.start + b.header_len, b.body_len));

    // The mdat that follows the moof carries the payload.
    let moof_end = moof.end();
    let mdat = descend(
        data,
        &BoxRef {
            fourcc: *b"mdat",
            start: moof_end,
            header_len: 0,
            body_len: 0,
        },
        *b"mdat",
    )
    .ok_or_else(|| AppleError::Manifest("no mdat after moof".into()))?;
    let _ = mdat;
    let mdat_box = boxes(data, moof_end, data.len())?
        .into_iter()
        .next()
        .filter(|b| b.fourcc == *b"mdat")
        .ok_or_else(|| AppleError::Manifest("missing mdat".into()))?;

    let payload = base_data_offset.unwrap_or(mdat_box.start + mdat_box.header_len) + data_offset;

    Ok(Some((
        Fragment {
            moof: data[moof.start..moof.end()].to_vec(),
            data_offset: payload,
            sample_sizes: sample_count,
            mdat_payload: mdat_box.start + mdat_box.header_len,
            mdat_len: mdat_box.body_len,
            senc,
        },
        mdat_box.end(),
    )))
}

/// Reads `sample_count` and `data_offset` from a `trun` body.
fn parse_trun(body: &[u8]) -> Result<(Vec<u32>, usize)> {
    if body.len() < 8 {
        return Err(AppleError::Manifest("trun too short".into()));
    }
    let flags = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let count = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
    let mut sizes = Vec::new();
    let mut off = 8;
    for _ in 0..count {
        let size = if flags & 0x200 != 0 {
            // sample_size_present in the low 32 bits of the flags
            if off + 4 > body.len() {
                return Err(AppleError::Manifest("trun entry truncated".into()));
            }
            let v = u32::from_be_bytes([body[off], body[off + 1], body[off + 2], body[off + 3]]);
            off += 4;
            v
        } else {
            0
        };
        sizes.push(size);
        if flags & 0x400 != 0 {
            // sample_flags
            off += 4;
        }
        if flags & 0x800 != 0 {
            // sample_composition_time_offset
            off += 4;
        }
    }
    // data_offset is the last field when present.
    let data_offset = if flags & 0x1 != 0 {
        if off + 4 > body.len() {
            return Err(AppleError::Manifest("trun data_offset truncated".into()));
        }
        u32::from_be_bytes([body[off], body[off + 1], body[off + 2], body[off + 3]]) as usize
    } else {
        0
    };
    Ok((sizes, data_offset))
}

/// Reads `base_data_offset` from a `tfhd` body.
fn parse_tfhd_base(body: &[u8]) -> Option<usize> {
    if body.len() < 4 {
        return None;
    }
    let flags = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    if flags & 0x1 == 0 {
        return None;
    }
    let mut off = 4;
    if flags & 0x2 != 0 {
        off += 4;
    }
    if flags & 0x8 != 0 {
        off += 4;
    }
    if flags & 0x10 != 0 {
        off += 4;
    }
    if flags & 0x20 != 0 {
        off += 4;
    }
    if off + 8 > body.len() {
        return None;
    }
    Some(u64::from_be_bytes([
        body[off],
        body[off + 1],
        body[off + 2],
        body[off + 3],
        body[off + 4],
        body[off + 5],
        body[off + 6],
        body[off + 7],
    ]) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iterates_simple_boxes() {
        let mut data = Vec::new();
        data.extend_from_slice(&12u32.to_be_bytes());
        data.extend_from_slice(b"ftyp");
        data.extend_from_slice(b"isom");
        data.extend_from_slice(&8u32.to_be_bytes());
        data.extend_from_slice(b"free");
        let found = boxes(&data, 0, data.len()).expect("boxes");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].fourcc, *b"ftyp");
        assert_eq!(found[1].fourcc, *b"free");
    }

    #[test]
    fn rejects_short_size() {
        let mut data = Vec::new();
        data.extend_from_slice(&4u32.to_be_bytes());
        data.extend_from_slice(b"junk");
        assert!(boxes(&data, 0, data.len()).is_err());
    }

    #[test]
    fn rejects_overrun() {
        let mut data = Vec::new();
        data.extend_from_slice(&64u32.to_be_bytes());
        data.extend_from_slice(b"mdat");
        data.extend_from_slice(b"xx");
        assert!(boxes(&data, 0, data.len()).is_err());
    }

    #[test]
    fn handles_zero_size_to_end() {
        let mut data = Vec::new();
        data.extend_from_slice(&0u32.to_be_bytes());
        data.extend_from_slice(b"mdat");
        data.extend_from_slice(b"payload!");
        let found = boxes(&data, 0, data.len()).expect("boxes");
        assert_eq!(found[0].body_len, 8);
    }

    #[test]
    fn handles_64bit_size() {
        let mut data = Vec::new();
        data.extend_from_slice(&1u32.to_be_bytes());
        data.extend_from_slice(b"mdat");
        data.extend_from_slice(&20u64.to_be_bytes());
        data.extend_from_slice(b"0123");
        let found = boxes(&data, 0, data.len()).expect("boxes");
        assert_eq!(found[0].header_len, 16);
        assert_eq!(found[0].body_len, 4);
    }
}
