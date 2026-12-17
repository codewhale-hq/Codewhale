use super::{DEEPSEEK_ASR_MAX_BYTES, normalize_deepseek_asr_mime};

const MAX_SECONDS: u32 = 120;
const BAD_WAV: &str = "DeepSeek ASR requires a complete mono or stereo 16-bit PCM WAV file";
const BAD_OGG: &str = "DeepSeek ASR requires a complete mono or stereo Ogg Opus file";
const TOO_LONG: &str = "DeepSeek ASR audio exceeds 120 seconds";

pub(crate) struct AsrFile<'a> {
    bytes: &'a [u8],
    mime: &'static str,
}

impl<'a> AsrFile<'a> {
    pub(crate) fn parse(bytes: &'a [u8], mime: &str) -> Result<Self, String> {
        if bytes.is_empty() {
            return Err("DeepSeek ASR audio payload cannot be empty".into());
        }
        if bytes.len() > DEEPSEEK_ASR_MAX_BYTES {
            return Err(format!(
                "DeepSeek ASR audio payload exceeds maximum of {DEEPSEEK_ASR_MAX_BYTES} bytes"
            ));
        }
        let mime = normalize_deepseek_asr_mime(mime)?;
        match mime {
            "audio/wav" => validate_wav(bytes)?,
            "audio/ogg" => validate_opus(bytes)?,
            _ => return Err("unsupported DeepSeek ASR audio format".into()),
        }
        Ok(Self { bytes, mime })
    }

    pub(super) fn multipart(&self) -> (String, Vec<u8>) {
        let name = if self.mime == "audio/ogg" {
            "voice.ogg"
        } else {
            "voice.wav"
        };
        super::build_multipart_body(&[], "file", name, self.mime, self.bytes)
    }
}

fn le16(data: &[u8]) -> u16 {
    u16::from_le_bytes([data[0], data[1]])
}

fn le32(data: &[u8]) -> u32 {
    u32::from_le_bytes([data[0], data[1], data[2], data[3]])
}

fn validate_wav(data: &[u8]) -> Result<(), &'static str> {
    if data.len() < 12
        || &data[..4] != b"RIFF"
        || &data[8..12] != b"WAVE"
        || le32(&data[4..]) as usize != data.len() - 8
    {
        return Err(BAD_WAV);
    }
    let mut chunks = &data[12..];
    let mut format = None;
    let mut audio = false;
    while !chunks.is_empty() {
        let (header, tail) = chunks.split_at_checked(8).ok_or(BAD_WAV)?;
        let size = le32(&header[4..]) as usize;
        let (body, tail) = tail.split_at_checked(size).ok_or(BAD_WAV)?;
        chunks = tail.get(size % 2..).ok_or(BAD_WAV)?;
        match &header[..4] {
            b"fmt " => {
                if format.is_some() || size < 16 || le16(body) != 1 || le16(&body[14..]) != 16 {
                    return Err(BAD_WAV);
                }
                let channels = le16(&body[2..]);
                let rate = le32(&body[4..]);
                if !matches!(rate, 8000 | 16000 | 22050 | 24000 | 32000 | 44100 | 48000) {
                    return Err("unsupported DeepSeek ASR WAV sample rate");
                }
                if !matches!(channels, 1 | 2)
                    || le16(&body[12..]) != 2 * channels
                    || le32(&body[8..]) != rate * 2 * u32::from(channels)
                {
                    return Err(BAD_WAV);
                }
                format = Some((rate, 2 * usize::from(channels)));
            }
            b"data" => {
                let (rate, align) = format.ok_or(BAD_WAV)?;
                if audio || size == 0 || !size.is_multiple_of(align) {
                    return Err(BAD_WAV);
                }
                if size / align > (MAX_SECONDS * rate) as usize {
                    return Err(TOO_LONG);
                }
                audio = true;
            }
            _ => {}
        }
    }
    audio.then_some(()).ok_or(BAD_WAV)
}

const OGG_CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut reg = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            reg = (reg << 1) ^ if reg >> 31 != 0 { 0x04c11db7 } else { 0 };
            bit += 1;
        }
        table[i] = reg;
        i += 1;
    }
    table
};

fn page_crc(page: &[u8]) -> u32 {
    page.iter().enumerate().fold(0u32, |crc, (i, &byte)| {
        let byte = if (22..26).contains(&i) { 0 } else { byte };
        (crc << 8) ^ OGG_CRC[((crc >> 24) as u8 ^ byte) as usize]
    })
}

fn opus_samples(packet: &[u8]) -> Result<u64, &'static str> {
    let toc = *packet.first().ok_or(BAD_OGG)?;
    let frame_samples: u64 = match toc >> 3 {
        0..=11 => [480, 960, 1920, 2880][usize::from((toc >> 3) & 3)],
        12..=15 => [480, 960][usize::from((toc >> 3) & 1)],
        _ => 120 << ((toc >> 3) & 3),
    };
    let count = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => packet.get(1).ok_or(BAD_OGG)? & 0x3f,
    };
    let samples = frame_samples * u64::from(count);
    (1..=5760)
        .contains(&samples)
        .then_some(samples)
        .ok_or(BAD_OGG)
}

fn validate_opus(mut data: &[u8]) -> Result<(), &'static str> {
    let mut serial = None;
    let mut seq = 0;
    let mut packet = Vec::new();
    let mut packets = 0;
    let mut skip = 0;
    let mut granule = 0;
    let mut decoded = 0;
    let max_samples = u64::from(MAX_SECONDS) * 48_000;
    while !data.is_empty() {
        let (header, tail) = data.split_at_checked(27).ok_or(BAD_OGG)?;
        let flags = header[5];
        if &header[..5] != b"OggS\0"
            || flags & !7 != 0
            || (flags & 2 != 0) != (seq == 0)
            || (flags & 1 != 0) != !packet.is_empty()
            || le32(&header[18..]) != seq
            || *serial.get_or_insert(le32(&header[14..])) != le32(&header[14..])
        {
            return Err(BAD_OGG);
        }
        let position = u64::from_le_bytes(header[6..14].try_into().map_err(|_| BAD_OGG)?);
        let (laces, tail) = tail
            .split_at_checked(usize::from(header[26]))
            .ok_or(BAD_OGG)?;
        let size = laces.iter().map(|&v| usize::from(v)).sum();
        let (mut payload, rest) = tail.split_at_checked(size).ok_or(BAD_OGG)?;
        if laces.is_empty() || le32(&header[22..]) != page_crc(&data[..data.len() - rest.len()]) {
            return Err(BAD_OGG);
        }
        let before = packets;
        for (index, &len) in laces.iter().enumerate() {
            let (chunk, remaining) = payload.split_at(usize::from(len));
            payload = remaining;
            packet.extend_from_slice(chunk);
            if len == 255 {
                continue;
            }
            match packets {
                0 => {
                    if packet.len() != 19
                        || !packet.starts_with(b"OpusHead\x01")
                        || !matches!(packet[9], 1 | 2)
                        || packet[18] != 0
                        || laces.len() != 1
                    {
                        return Err(BAD_OGG);
                    }
                    skip = u64::from(le16(&packet[10..]));
                }
                1 => {
                    if packet.len() < 16
                        || !packet.starts_with(b"OpusTags")
                        || index + 1 != laces.len()
                    {
                        return Err(BAD_OGG);
                    }
                }
                _ => {
                    decoded += opus_samples(&packet)?;
                    if decoded > max_samples + skip + 5760 {
                        return Err(TOO_LONG);
                    }
                }
            }
            packets += 1;
            packet.clear();
        }
        if packets == before {
            if position != u64::MAX || seq == 0 {
                return Err(BAD_OGG);
            }
        } else {
            if position < granule || position > decoded {
                return Err(BAD_OGG);
            }
            granule = position;
        }
        if flags & 4 != 0 {
            if !rest.is_empty()
                || !packet.is_empty()
                || packets <= 2
                || granule <= skip
                || decoded - granule > 5760
            {
                return Err(BAD_OGG);
            }
            return (granule - skip <= max_samples)
                .then_some(())
                .ok_or(TOO_LONG);
        }
        seq += 1;
        data = rest;
    }
    Err(BAD_OGG)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_validates_complete_pcm_frames_and_sample_clock() {
        let wav = crate::voice::encode_wav(&[1, 2, 3, 4]);
        for rate in [8000u32, 16000, 22050, 24000, 32000, 44100, 48000] {
            for channels in [1u16, 2] {
                let mut fixture = wav.clone();
                fixture[22..24].copy_from_slice(&channels.to_le_bytes());
                fixture[24..28].copy_from_slice(&rate.to_le_bytes());
                fixture[28..32].copy_from_slice(&(rate * 2 * u32::from(channels)).to_le_bytes());
                fixture[32..34].copy_from_slice(&(2 * channels).to_le_bytes());
                assert!(AsrFile::parse(&fixture, "audio/wav").is_ok());
            }
        }
        for offset in [0, 4, 8, 16, 20, 22, 24, 28, 32, 34, 36, 40] {
            let mut corrupt = wav.clone();
            corrupt[offset] ^= 0xff;
            assert!(AsrFile::parse(&corrupt, "audio/wav").is_err(), "{offset}");
        }
        for prefix in 0..wav.len() {
            assert!(AsrFile::parse(&wav[..prefix], "audio/wav").is_err());
        }
        assert!(AsrFile::parse(&wav, "audio/ogg").is_err());
        assert!(AsrFile::parse(&crate::voice::encode_wav(&[]), "audio/wav").is_err());
        assert!(AsrFile::parse(&vec![0; DEEPSEEK_ASR_MAX_BYTES + 1], "audio/wav").is_err());

        let samples = vec![0; 16000 * 120 + 1];
        assert_eq!(
            validate_wav(&crate::voice::encode_wav(&samples)),
            Err(TOO_LONG)
        );
        assert_eq!(
            validate_wav(&crate::voice::encode_wav(&samples[1..])),
            Ok(())
        );
    }

    fn page(seq: u32, flags: u8, position: u64, packets: &[&[u8]]) -> Vec<u8> {
        let mut page = b"OggS\0".to_vec();
        page.push(flags);
        page.extend_from_slice(&position.to_le_bytes());
        page.extend_from_slice(&7u32.to_le_bytes());
        page.extend_from_slice(&seq.to_le_bytes());
        page.extend_from_slice(&[0; 4]);
        page.push(packets.len() as u8);
        page.extend(packets.iter().map(|p| p.len() as u8));
        page.extend_from_slice(&packets.concat());
        let checksum = page_crc(&page);
        page[22..26].copy_from_slice(&checksum.to_le_bytes());
        page
    }

    fn opus_file(channels: u8, frames: usize) -> Vec<u8> {
        let mut head = b"OpusHead\x01".to_vec();
        head.push(channels);
        head.extend_from_slice(&312u16.to_le_bytes());
        head.extend_from_slice(&48000u32.to_le_bytes());
        head.extend_from_slice(&[0; 3]);
        let mut data = page(0, 2, 0, &[&head]);
        data.extend(page(1, 0, 0, &[b"OpusTags\0\0\0\0\0\0\0\0"]));
        let audio = vec![&[0xf8, 0xff, 0xfe][..]; frames];
        let mut position = 0;
        for (index, packets) in audio.chunks(100).enumerate() {
            position += packets.len() as u64 * 960;
            let eos = position == frames as u64 * 960;
            data.extend(page(
                index as u32 + 2,
                if eos { 4 } else { 0 },
                position,
                packets,
            ));
        }
        data
    }

    #[test]
    fn opus_requires_headers_crc_single_stream_and_bounded_duration() {
        let good = opus_file(1, 1);
        assert!(AsrFile::parse(&good, "audio/ogg; codecs=opus").is_ok());
        for prefix in 0..good.len() {
            assert!(AsrFile::parse(&good[..prefix], "audio/ogg").is_err());
        }
        assert!(AsrFile::parse(&good, "audio/wav").is_err());
        assert!(validate_opus(&opus_file(3, 1)).is_err());
        assert!(validate_opus(&[good.as_slice(), good.as_slice()].concat()).is_err());
        let mut bad_crc = good;
        *bad_crc.last_mut().unwrap() ^= 1;
        assert!(validate_opus(&bad_crc).is_err());
        assert_eq!(validate_opus(&opus_file(2, 6000)), Ok(()));
        assert_eq!(validate_opus(&opus_file(2, 6001)), Err(TOO_LONG));
    }
}
