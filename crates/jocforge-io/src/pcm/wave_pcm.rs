// pattern: Imperative Shell
//! Reads fixed-layout WAVE headers and seeks over unrelated chunk bodies.

use std::io::{self, Read, Seek, SeekFrom};

use jocforge_domain::frontend::channel_scene::SpeakerRole;

use super::fixed_layout::{PcmSampleFormat, invalid};

pub(super) struct WaveHeader {
    pub(super) channels: u16,
    pub(super) channel_mask: u32,
    pub(super) valid_bits: u16,
    pub(super) format: PcmSampleFormat,
    pub(super) frames: u64,
}

/// RF64/BW64 size-table entries are ordered by occurrence. Read entries on
/// demand so even very large ancillary chunks and size tables stay on disk.
struct LargeChunkSizes {
    data: u64,
    samples: u64,
    next_entry: u64,
    entries_left: u32,
}

impl LargeChunkSizes {
    fn next_size(&mut self, source: &mut (impl Read + Seek), chunk_id: [u8; 4]) -> io::Result<u64> {
        if self.entries_left == 0 {
            return Err(invalid("unresolved RF64/BW64 chunk length"));
        }
        source.seek(SeekFrom::Start(self.next_entry))?;
        let mut entry = [0; 12];
        source.read_exact(&mut entry)?;
        if entry[..4] != chunk_id {
            return Err(invalid("RF64/BW64 size table disagrees with chunk order"));
        }
        self.next_entry += 12;
        self.entries_left -= 1;
        Ok(le_u64(&entry[4..]))
    }
}

pub(super) fn read_header(source: &mut (impl Read + Seek)) -> io::Result<WaveHeader> {
    let resource_len = source.seek(SeekFrom::End(0))?;
    source.seek(SeekFrom::Start(0))?;
    let mut header = [0; 12];
    source.read_exact(&mut header)?;
    if &header[8..] != b"WAVE" {
        return Err(invalid("expected WAVE form type"));
    }
    let short_riff_size = le_u32(&header[4..]);
    let (riff_size, mut position, mut large_sizes) = match &header[..4] {
        b"RIFF" => (u64::from(short_riff_size), 12, None),
        b"RF64" | b"BW64" => {
            let mut ds64 = [0; 36];
            source.read_exact(&mut ds64)?;
            let size = u64::from(le_u32(&ds64[4..]));
            let entries = le_u32(&ds64[32..]);
            if &ds64[..4] != b"ds64" || size < 28 + 12 * u64::from(entries) {
                return Err(invalid("expected a complete leading RF64/BW64 ds64 chunk"));
            }
            let riff_size = resolved_size(short_riff_size, le_u64(&ds64[8..]))?;
            let sizes = LargeChunkSizes {
                data: le_u64(&ds64[16..]),
                // In BW64 these are dummy words that readers must ignore (BS.2088 §4.2).
                samples: if &header[..4] == b"RF64" {
                    le_u64(&ds64[24..])
                } else {
                    0
                },
                next_entry: 48,
                entries_left: entries,
            };
            (riff_size, 20 + size + size % 2, Some(sizes))
        }
        _ => return Err(invalid("expected RIFF, RF64 or BW64 WAVE")),
    };
    if riff_size.checked_add(8) != Some(resource_len) || position > resource_len {
        return Err(invalid(
            "WAVE declared extent disagrees with the input length",
        ));
    }

    let mut format = None;
    let mut data = None;
    while position < resource_len {
        source.seek(SeekFrom::Start(position))?;
        let mut chunk = [0; 8];
        source.read_exact(&mut chunk)?;
        let id = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let declared_size = le_u32(&chunk[4..]);
        let size = match (&mut large_sizes, declared_size) {
            (Some(sizes), length) if id == *b"data" => resolved_size(length, sizes.data)?,
            (Some(sizes), u32::MAX) => sizes.next_size(source, id)?,
            (None, u32::MAX) => return Err(invalid("RIFF chunk uses an unresolved size")),
            _ => u64::from(declared_size),
        };
        let payload = position + 8;
        position = payload
            .checked_add(size)
            .and_then(|end| end.checked_add(size % 2))
            .filter(|&next| next <= resource_len)
            .ok_or_else(|| invalid("WAVE chunk extends past the declared container"))?;
        match &id {
            b"fmt " if format.is_none() => {
                source.seek(SeekFrom::Start(payload))?;
                format = Some(read_format(source, size)?);
            }
            b"data" if data.is_none() => data = Some((payload, size)),
            b"data" | b"fmt " => return Err(invalid("duplicate WAVE fmt or data chunk")),
            b"ds64" if large_sizes.is_some() => return Err(invalid("duplicate ds64 chunk")),
            _ => {}
        }
    }
    let mut format = format.ok_or_else(|| invalid("missing WAVE fmt chunk"))?;
    let (offset, size) = data.ok_or_else(|| invalid("missing WAVE data chunk"))?;
    let block_align = u64::from(format.channels) * u64::from(format.format.bits() / 8);
    if size % block_align != 0 {
        return Err(invalid("partial WAVE sample frame in data chunk"));
    }
    format.frames = size / block_align;
    if let Some(sizes) = large_sizes {
        if sizes.entries_left != 0 || (sizes.samples != 0 && sizes.samples != format.frames) {
            return Err(invalid(
                "ds64 size table or sample count disagrees with WAVE data",
            ));
        }
    }
    source.seek(SeekFrom::Start(offset))?;
    Ok(format)
}

fn resolved_size(short: u32, extended: u64) -> io::Result<u64> {
    if short == u32::MAX {
        return Ok(extended);
    }
    let size = u64::from(short);
    if extended != 0 && extended != size {
        return Err(invalid("WAVE 32-bit length conflicts with the ds64 extent"));
    }
    Ok(size)
}

fn read_format(source: &mut impl Read, size: u64) -> io::Result<WaveHeader> {
    if size < 16 || size == 17 {
        return Err(invalid("truncated WAVE fmt chunk"));
    }
    let mut bytes = [0; 40];
    let read_len = size.min(40) as usize;
    source.read_exact(&mut bytes[..read_len])?;
    let tag = le_u16(&bytes);
    let channels = le_u16(&bytes[2..]);
    let rate = le_u32(&bytes[4..]);
    let bits = le_u16(&bytes[14..]);
    let extension = le_u16(&bytes[16..]);
    if size >= 18 && u64::from(extension) > size - 18 {
        return Err(invalid("WAVE fmt extension exceeds chunk size"));
    }
    let (encoding, valid_bits, channel_mask) = if tag == 0xfffe {
        // The PCM/IEEE_FLOAT GUIDs share the KSDATAFORMAT_SUBTYPE suffix.
        const SUBTYPE_SUFFIX: [u8; 14] =
            [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71];
        if extension < 22 || size < 40 || bytes[26..40] != SUBTYPE_SUFFIX {
            return Err(invalid(
                "invalid WAVE_FORMAT_EXTENSIBLE subformat or extension",
            ));
        }
        (
            le_u16(&bytes[24..]),
            le_u16(&bytes[18..]),
            le_u32(&bytes[20..]),
        )
    } else {
        (tag, bits, 0)
    };
    let format = match (encoding, bits) {
        (1, 16) => PcmSampleFormat::S16Le,
        (1, 24) => PcmSampleFormat::S24Le,
        (1, 32) => PcmSampleFormat::S32Le,
        (3, 32) if valid_bits == 32 => PcmSampleFormat::F32Le,
        _ => return Err(invalid("unsupported WAVE PCM format or sample width")),
    };
    let block_align = u32::from(channels) * u32::from(bits / 8);
    if channels == 0
        || rate != 48_000
        || valid_bits == 0
        || valid_bits > bits
        || u32::from(le_u16(&bytes[12..])) != block_align
        || rate.checked_mul(block_align) != Some(le_u32(&bytes[8..]))
        || (channel_mask != 0 && channel_mask.count_ones() != u32::from(channels))
    {
        return Err(invalid(
            "invalid 48 kHz WAVE channel, alignment, rate, mask or valid-bit fields",
        ));
    }
    Ok(WaveHeader {
        channels,
        channel_mask,
        valid_bits,
        format,
        frames: 0,
    })
}

pub(super) fn mask_roles(mask: u32) -> io::Result<Vec<SpeakerRole>> {
    use SpeakerRole::{
        BackLeft, BackRight, FrontCenter, FrontLeft, FrontRight, Lfe, SideLeft, SideRight,
        TopBackLeft, TopBackRight, TopFrontLeft, TopFrontRight,
    };
    // WAVEFORMATEXTENSIBLE orders the interleaved slots by ascending bit.
    // Front-of-center is a distinct location from wide. Top-middle left and
    // right likewise need an explicit order on a maskless resource.
    (0..32)
        .filter(|bit| mask & (1u32 << bit) != 0)
        .map(|bit| match bit {
            0 => Ok(FrontLeft),
            1 => Ok(FrontRight),
            2 => Ok(FrontCenter),
            3 => Ok(Lfe),
            4 => Ok(BackLeft),
            5 => Ok(BackRight),
            9 => Ok(SideLeft),
            10 => Ok(SideRight),
            12 => Ok(TopFrontLeft),
            14 => Ok(TopFrontRight),
            15 => Ok(TopBackLeft),
            17 => Ok(TopBackRight),
            _ => Err(invalid(
                "WAVE mask contains an unsupported speaker position",
            )),
        })
        .collect()
}

fn le_u16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn le_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn le_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ])
}
