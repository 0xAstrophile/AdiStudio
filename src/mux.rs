//! Multi-track recording muxers, written from scratch (std only):
//! Matroska (MKV/EBML) and FLV, plus a unifying [`TrackMuxer`] that
//! delegates MP4 to the existing single-audio-track [`crate::mp4::Mp4Muxer`].
//!
//! Input contract (same as `mp4.rs`):
//! - Video samples are H.264 in AVCC format (4-byte length-prefixed NAL
//!   units, SPS/PPS already extracted and passed to [`TrackMuxer::new`]).
//! - Audio samples are raw AAC access units (no ADTS header); the
//!   AudioSpecificConfig is passed to [`TrackMuxer::new`]. All audio
//!   tracks share that config / sample rate / channel count.
//! - `pts_ms` is presentation time in milliseconds and is assumed to be
//!   non-decreasing across the interleaved video/audio stream. There is
//!   no separate DTS: B-frame reordering (CTS != 0) is not represented.
//!
//! Format limits:
//! - MKV: one video track + `1 + extra_audio_tracks` AAC tracks, all
//!   written. Segment size is "unknown" (streaming style); clusters are
//!   buffered (flushed on a video keyframe after >= 2 s, at 10 s, or at
//!   16 MiB) and written with known sizes. No SeekHead/Cues are written,
//!   so seeking relies on the player scanning clusters; duration in Info
//!   is patched at finalize. TimestampScale is 1 ms.
//! - FLV: the format has no official multi-track audio, so only audio
//!   track 0 is written; samples for tracks > 0 are dropped and counted
//!   in [`TrackMuxer::dropped_extra_count`]. `onMetaData` duration and
//!   filesize are patched at finalize.
//! - MP4: delegated to `Mp4Muxer`, which supports one audio track, so
//!   audio tracks > 0 are likewise dropped and counted.
//! - Audio samples addressed to a track index that was not declared in
//!   [`TrackMuxer::new`] are also dropped and counted, never an error,
//!   so a live recording is not killed by a routing mistake.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::mp4::{Mp4Muxer, Sample};

/// Container format for a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordFormat {
    Mp4,
    Mkv,
    Flv,
}

impl RecordFormat {
    /// Parse a file extension, with or without the leading dot,
    /// case-insensitively: `"mp4"`, `".MKV"`, `"flv"`, ...
    pub fn from_extension(ext: &str) -> Option<Self> {
        let ext = ext.strip_prefix('.').unwrap_or(ext);
        if ext.eq_ignore_ascii_case("mp4") {
            Some(Self::Mp4)
        } else if ext.eq_ignore_ascii_case("mkv") {
            Some(Self::Mkv)
        } else if ext.eq_ignore_ascii_case("flv") {
            Some(Self::Flv)
        } else {
            None
        }
    }

    /// Format implied by a path's extension, if any.
    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Self::from_extension)
    }

    /// Human-readable label, e.g. for a format picker.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
            Self::Flv => "FLV",
        }
    }

    /// Canonical lowercase file extension (no dot).
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Flv => "flv",
        }
    }
}

/// Build an avcC (AVCDecoderConfigurationRecord) from SPS/PPS.
/// Used as MKV CodecPrivate and as the FLV AVC sequence header payload.
fn build_avcc(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let (profile, compat, level) = if sps.len() >= 4 {
        (sps[1], sps[2], sps[3])
    } else {
        // Caller should pass a real SPS; fall back to High@4.0 markers so
        // the container stays structurally valid if it does not.
        (0x64, 0x00, 0x28)
    };
    let mut out = vec![1u8, profile, compat, level, 0xFF, 0xE1];
    out.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1); // numOfPictureParameterSets
    out.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    out.extend_from_slice(pps);
    out
}

// ---------------------------------------------------------------------------
// EBML primitives
// ---------------------------------------------------------------------------

/// Encode an EBML data size (or a SimpleBlock track number, which uses the
/// same vint encoding) in the shortest form that fits.
fn ebml_vint(value: usize) -> Vec<u8> {
    let mut len = 1usize;
    while len < 8 && value >= (1usize << (7 * len)) - 1 {
        len += 1;
    }
    let encoded = (value as u64) | (1u64 << (7 * len));
    encoded.to_be_bytes()[8 - len..].to_vec()
}

/// One EBML element: ID bytes + vint size + payload.
fn ebml_elem(id: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(id.len() + 8 + payload.len());
    out.extend_from_slice(id);
    out.extend_from_slice(&ebml_vint(payload.len()));
    out.extend_from_slice(payload);
    out
}

fn ebml_uint(id: &[u8], value: u64) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    ebml_elem(id, &bytes[first..])
}

fn ebml_float64(id: &[u8], value: f64) -> Vec<u8> {
    ebml_elem(id, &value.to_be_bytes())
}

fn ebml_str(id: &[u8], value: &str) -> Vec<u8> {
    ebml_elem(id, value.as_bytes())
}

// ---------------------------------------------------------------------------
// MKV (Matroska) writer
// ---------------------------------------------------------------------------

const MKV_MAX_CLUSTER_MS: i64 = 10_000;
const MKV_KEYFRAME_CLUSTER_MS: i64 = 2_000;
const MKV_MAX_CLUSTER_BYTES: usize = 16 << 20;

struct MkvWriter {
    file: File,
    bytes_written: u64,
    /// Buffered SimpleBlocks for the current cluster (Timestamp element is
    /// prepended at flush time so the cluster can carry a known size).
    cluster_buf: Vec<u8>,
    cluster_start_ms: Option<u64>,
    max_pts_ms: u64,
    frame_ms: u64,
    /// Absolute file offset of the Info/Duration float64 payload.
    duration_offset: u64,
}

impl MkvWriter {
    #[allow(clippy::too_many_arguments)]
    fn new(
        path: &Path,
        width: u32,
        height: u32,
        fps: u32,
        sps: &[u8],
        pps: &[u8],
        asc: &[u8],
        sample_rate: u32,
        channels: u16,
        audio_tracks: usize,
    ) -> io::Result<Self> {
        let mut file = File::create(path)?;
        let mut head: Vec<u8> = Vec::new();

        // EBML header.
        let mut ebml = Vec::new();
        ebml.extend(ebml_uint(&[0x42, 0x86], 1)); // EBMLVersion
        ebml.extend(ebml_uint(&[0x42, 0xF7], 1)); // EBMLReadVersion
        ebml.extend(ebml_uint(&[0x42, 0xF2], 4)); // EBMLMaxIDLength
        ebml.extend(ebml_uint(&[0x42, 0xF3], 8)); // EBMLMaxSizeLength
        ebml.extend(ebml_str(&[0x42, 0x82], "matroska")); // DocType
        ebml.extend(ebml_uint(&[0x42, 0x87], 4)); // DocTypeVersion
        ebml.extend(ebml_uint(&[0x42, 0x85], 2)); // DocTypeReadVersion
        head.extend(ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &ebml));

        // Segment with unknown size (streaming style).
        head.extend_from_slice(&[0x18, 0x53, 0x80, 0x67]);
        head.extend_from_slice(&[0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);

        // Info. Duration is a placeholder patched at finalize.
        let mut info = Vec::new();
        info.extend(ebml_uint(&[0x2A, 0xD7, 0xB1], 1_000_000)); // TimestampScale: 1 ms
        info.extend(ebml_str(&[0x4D, 0x80], "AdiStudio")); // MuxingApp
        info.extend(ebml_str(&[0x57, 0x41], "AdiStudio")); // WritingApp
                                                           // Duration element: 2-byte ID + 1-byte size (0x88) + f64 payload.
        let duration_rel_in_info = info.len() + 2 + 1;
        info.extend(ebml_float64(&[0x44, 0x89], 0.0)); // Duration
        let info_elem = ebml_elem(&[0x15, 0x49, 0xA9, 0x66], &info);
        let duration_offset =
            head.len() as u64 + (info_elem.len() - info.len()) as u64 + duration_rel_in_info as u64;
        head.extend(info_elem);

        // Tracks: 1 = video, 2.. = audio tracks 0..
        let mut tracks = Vec::new();
        {
            let mut entry = Vec::new();
            entry.extend(ebml_uint(&[0xD7], 1)); // TrackNumber
            entry.extend(ebml_uint(&[0x73, 0xC5], 1)); // TrackUID
            entry.extend(ebml_uint(&[0x83], 1)); // TrackType: video
            entry.extend(ebml_uint(&[0x88], 1)); // FlagDefault
            entry.extend(ebml_str(&[0x53, 0x6E], "Video")); // Name
            entry.extend(ebml_str(&[0x22, 0xB5, 0x9C], "und")); // Language
            entry.extend(ebml_str(&[0x86], "V_MPEG4/ISO/AVC")); // CodecID
            entry.extend(ebml_elem(&[0x63, 0xA2], &build_avcc(sps, pps))); // CodecPrivate
            entry.extend(ebml_uint(
                &[0x23, 0xE3, 0x83], // DefaultDuration (ns)
                1_000_000_000 / fps.max(1) as u64,
            ));
            let mut video = Vec::new();
            video.extend(ebml_uint(&[0xB0], width as u64)); // PixelWidth
            video.extend(ebml_uint(&[0xBA], height as u64)); // PixelHeight
            entry.extend(ebml_elem(&[0xE0], &video)); // Video
            tracks.extend(ebml_elem(&[0xAE], &entry)); // TrackEntry
        }
        for i in 0..audio_tracks {
            let number = 2 + i as u64;
            let mut entry = Vec::new();
            entry.extend(ebml_uint(&[0xD7], number)); // TrackNumber
            entry.extend(ebml_uint(&[0x73, 0xC5], number)); // TrackUID
            entry.extend(ebml_uint(&[0x83], 2)); // TrackType: audio
            entry.extend(ebml_uint(&[0x88], u64::from(i == 0))); // FlagDefault
            let name = if i == 0 {
                "Audio".to_string()
            } else {
                format!("Audio {}", i + 1)
            };
            entry.extend(ebml_str(&[0x53, 0x6E], &name)); // Name
            entry.extend(ebml_str(&[0x22, 0xB5, 0x9C], "und")); // Language
            entry.extend(ebml_str(&[0x86], "A_AAC")); // CodecID
            entry.extend(ebml_elem(&[0x63, 0xA2], asc)); // CodecPrivate = AudioSpecificConfig
            entry.extend(ebml_uint(
                &[0x23, 0xE3, 0x83], // DefaultDuration (ns): 1024 samples per AAC frame
                1024 * 1_000_000_000 / sample_rate.max(1) as u64,
            ));
            let mut audio = Vec::new();
            audio.extend(ebml_float64(&[0xB5], sample_rate as f64)); // SamplingFrequency
            audio.extend(ebml_uint(&[0x9F], channels.max(1) as u64)); // Channels
            audio.extend(ebml_uint(&[0x62, 0x64], 16)); // BitDepth
            entry.extend(ebml_elem(&[0xE1], &audio)); // Audio
            tracks.extend(ebml_elem(&[0xAE], &entry)); // TrackEntry
        }
        head.extend(ebml_elem(&[0x16, 0x54, 0xAE, 0x6B], &tracks)); // Tracks

        file.write_all(&head)?;
        Ok(Self {
            file,
            bytes_written: head.len() as u64,
            cluster_buf: Vec::new(),
            cluster_start_ms: None,
            max_pts_ms: 0,
            frame_ms: 1000 / fps.max(1) as u64,
            duration_offset,
        })
    }

    fn flush_cluster(&mut self) -> io::Result<()> {
        let Some(start_ms) = self.cluster_start_ms.take() else {
            return Ok(());
        };
        if self.cluster_buf.is_empty() {
            return Ok(());
        }
        let timestamp = ebml_uint(&[0xE7], start_ms); // Cluster Timestamp
        let payload_len = timestamp.len() + self.cluster_buf.len();
        let mut header = vec![0x1F, 0x43, 0xB6, 0x75]; // Cluster ID
        header.extend(ebml_vint(payload_len));
        self.file.write_all(&header)?;
        self.file.write_all(&timestamp)?;
        self.file.write_all(&self.cluster_buf)?;
        self.bytes_written += (header.len() + payload_len) as u64;
        self.cluster_buf.clear();
        Ok(())
    }

    fn add_block(
        &mut self,
        track_number: u64,
        pts_ms: u64,
        keyframe: bool,
        is_video: bool,
        data: &[u8],
    ) -> io::Result<()> {
        match self.cluster_start_ms {
            None => self.cluster_start_ms = Some(pts_ms),
            Some(start) => {
                let delta = pts_ms as i64 - start as i64;
                let roll = delta > MKV_MAX_CLUSTER_MS
                    || delta < -30_000
                    || (is_video && keyframe && delta >= MKV_KEYFRAME_CLUSTER_MS)
                    || self.cluster_buf.len() >= MKV_MAX_CLUSTER_BYTES;
                if roll {
                    self.flush_cluster()?;
                    self.cluster_start_ms = Some(pts_ms);
                }
            }
        }
        let start = self.cluster_start_ms.unwrap_or(pts_ms);
        let rel = (pts_ms as i64 - start as i64).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
        // SimpleBlock: track vint + int16 relative timecode + flags + frame.
        let mut payload = ebml_vint(track_number as usize);
        payload.extend_from_slice(&rel.to_be_bytes());
        payload.push(if keyframe { 0x80 } else { 0x00 });
        payload.extend_from_slice(data);
        self.cluster_buf.extend(ebml_elem(&[0xA3], &payload));
        self.max_pts_ms = self.max_pts_ms.max(pts_ms);
        Ok(())
    }

    fn finalize(mut self) -> io::Result<u64> {
        self.flush_cluster()?;
        // Patch Info/Duration (in TimestampScale units = ms).
        let duration_ms = self.max_pts_ms + self.frame_ms;
        self.file.seek(SeekFrom::Start(self.duration_offset))?;
        self.file.write_all(&(duration_ms as f64).to_be_bytes())?;
        self.file.flush()?;
        Ok(self.bytes_written)
    }
}

// ---------------------------------------------------------------------------
// FLV writer
// ---------------------------------------------------------------------------

const FLV_TAG_AUDIO: u8 = 8;
const FLV_TAG_VIDEO: u8 = 9;
const FLV_TAG_SCRIPT: u8 = 18;

struct FlvWriter {
    file: File,
    bytes_written: u64,
    max_pts_ms: u64,
    frame_ms: u64,
    /// Absolute offsets of the onMetaData duration/filesize f64 payloads.
    duration_offset: u64,
    filesize_offset: u64,
}

/// AMF0 helpers for the onMetaData script tag.
fn amf0_string(out: &mut Vec<u8>, s: &str) {
    out.push(0x02);
    out.extend_from_slice(&(s.len() as u16).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn amf0_key(out: &mut Vec<u8>, key: &str) {
    out.extend_from_slice(&(key.len() as u16).to_be_bytes());
    out.extend_from_slice(key.as_bytes());
}

/// Returns (payload, duration f64 offset within payload, filesize ditto).
#[allow(clippy::too_many_arguments)]
fn flv_metadata(
    width: u32,
    height: u32,
    fps: u32,
    sample_rate: u32,
    channels: u16,
) -> (Vec<u8>, usize, usize) {
    let mut out = Vec::new();
    amf0_string(&mut out, "onMetaData");
    out.push(0x08); // ECMA array
    out.extend_from_slice(&11u32.to_be_bytes()); // pair count

    let number = |out: &mut Vec<u8>, key: &str, value: f64| -> usize {
        amf0_key(out, key);
        out.push(0x00); // AMF0 number
        let offset = out.len();
        out.extend_from_slice(&value.to_be_bytes());
        offset
    };
    let duration_rel = number(&mut out, "duration", 0.0);
    number(&mut out, "width", width as f64);
    number(&mut out, "height", height as f64);
    number(&mut out, "videocodecid", 7.0); // AVC
    number(&mut out, "framerate", fps as f64);
    number(&mut out, "audiocodecid", 10.0); // AAC
    number(&mut out, "audiosamplerate", sample_rate as f64);
    number(&mut out, "audiosamplesize", 16.0);
    amf0_key(&mut out, "stereo");
    out.push(0x01); // AMF0 boolean
    out.push(u8::from(channels >= 2));
    amf0_key(&mut out, "encoder");
    amf0_string(&mut out, "AdiStudio");
    let filesize_rel = number(&mut out, "filesize", 0.0);

    out.extend_from_slice(&[0x00, 0x00, 0x09]); // ECMA array end marker
    (out, duration_rel, filesize_rel)
}

impl FlvWriter {
    #[allow(clippy::too_many_arguments)]
    fn new(
        path: &Path,
        width: u32,
        height: u32,
        fps: u32,
        sps: &[u8],
        pps: &[u8],
        asc: &[u8],
        sample_rate: u32,
        channels: u16,
    ) -> io::Result<Self> {
        let mut writer = Self {
            file: File::create(path)?,
            bytes_written: 0,
            max_pts_ms: 0,
            frame_ms: 1000 / fps.max(1) as u64,
            duration_offset: 0,
            filesize_offset: 0,
        };
        // Header: signature, version 1, audio+video flags, header size,
        // then PreviousTagSize0 = 0.
        writer.write_counted(b"FLV\x01\x05\x00\x00\x00\x09\x00\x00\x00\x00")?;

        let (metadata, duration_rel, filesize_rel) =
            flv_metadata(width, height, fps, sample_rate, channels);
        // Tag data starts after the 11-byte tag header.
        writer.duration_offset = writer.bytes_written + 11 + duration_rel as u64;
        writer.filesize_offset = writer.bytes_written + 11 + filesize_rel as u64;
        writer.write_tag(FLV_TAG_SCRIPT, 0, &metadata)?;

        // AVC sequence header: keyframe|AVC, packet type 0, CTS 0, avcC.
        let mut seq = vec![0x17, 0x00, 0x00, 0x00, 0x00];
        seq.extend_from_slice(&build_avcc(sps, pps));
        writer.write_tag(FLV_TAG_VIDEO, 0, &seq)?;

        // AAC sequence header: 0xAF = AAC, 44 kHz flag bits, 16-bit,
        // stereo (rate/size/type bits are ignored for AAC per spec),
        // packet type 0, then AudioSpecificConfig.
        let mut aac_seq = vec![0xAF, 0x00];
        aac_seq.extend_from_slice(asc);
        writer.write_tag(FLV_TAG_AUDIO, 0, &aac_seq)?;
        Ok(writer)
    }

    fn write_counted(&mut self, data: &[u8]) -> io::Result<()> {
        self.file.write_all(data)?;
        self.bytes_written += data.len() as u64;
        Ok(())
    }

    fn write_tag(&mut self, tag_type: u8, pts_ms: u64, data: &[u8]) -> io::Result<()> {
        if data.len() > 0xFF_FFFF {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "FLV tag payload exceeds 24-bit size field",
            ));
        }
        let ts = pts_ms as u32;
        let mut header = [0u8; 11];
        header[0] = tag_type;
        header[1..4].copy_from_slice(&(data.len() as u32).to_be_bytes()[1..]);
        header[4..7].copy_from_slice(&ts.to_be_bytes()[1..]); // low 24 bits
        header[7] = ts.to_be_bytes()[0]; // extended timestamp byte
                                         // header[8..11] stream ID stays 0.
        self.write_counted(&header)?;
        self.write_counted(data)?;
        self.write_counted(&((11 + data.len()) as u32).to_be_bytes())?; // PreviousTagSize
        Ok(())
    }

    fn add_video(&mut self, s: &Sample) -> io::Result<()> {
        let mut data = Vec::with_capacity(5 + s.data.len());
        data.push(if s.keyframe { 0x17 } else { 0x27 }); // frame type | AVC
        data.push(0x01); // AVCPacketType: NALU
        data.extend_from_slice(&[0x00, 0x00, 0x00]); // composition time offset
        data.extend_from_slice(&s.data);
        self.write_tag(FLV_TAG_VIDEO, s.pts_ms, &data)?;
        self.max_pts_ms = self.max_pts_ms.max(s.pts_ms);
        Ok(())
    }

    fn add_audio(&mut self, s: &Sample) -> io::Result<()> {
        let mut data = Vec::with_capacity(2 + s.data.len());
        data.push(0xAF);
        data.push(0x01); // AACPacketType: raw AAC frame
        data.extend_from_slice(&s.data);
        self.write_tag(FLV_TAG_AUDIO, s.pts_ms, &data)?;
        self.max_pts_ms = self.max_pts_ms.max(s.pts_ms);
        Ok(())
    }

    fn finalize(mut self) -> io::Result<u64> {
        // AVC end-of-sequence tag.
        self.write_tag(FLV_TAG_VIDEO, self.max_pts_ms, &[0x17, 0x02, 0, 0, 0])?;
        let total = self.bytes_written;
        let duration_s = (self.max_pts_ms + self.frame_ms) as f64 / 1000.0;
        self.file.seek(SeekFrom::Start(self.duration_offset))?;
        self.file.write_all(&duration_s.to_be_bytes())?;
        self.file.seek(SeekFrom::Start(self.filesize_offset))?;
        self.file.write_all(&(total as f64).to_be_bytes())?;
        self.file.flush()?;
        Ok(total)
    }
}

// ---------------------------------------------------------------------------
// TrackMuxer: one API over MP4 / MKV / FLV
// ---------------------------------------------------------------------------

enum Inner {
    Mp4(Mp4Muxer),
    Mkv(MkvWriter),
    Flv(FlvWriter),
}

/// Recording muxer with one video track and `1 + extra_audio_tracks`
/// declared AAC audio tracks. MKV writes every audio track; MP4 and FLV
/// write only audio track 0 and count the rest as dropped (see module
/// docs). Samples are written/spooled as they arrive; [`Self::finalize`]
/// finishes the file and returns its total size in bytes.
pub struct TrackMuxer {
    format: RecordFormat,
    path: PathBuf,
    inner: Inner,
    audio_tracks: usize,
    dropped_extra: u64,
}

impl TrackMuxer {
    /// Create the output file at `path` and write its header.
    /// `sps`/`pps` are the raw H.264 parameter sets (no start codes),
    /// `asc` the AAC AudioSpecificConfig shared by all audio tracks.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        path: PathBuf,
        format: RecordFormat,
        width: u32,
        height: u32,
        fps: u32,
        sps: Vec<u8>,
        pps: Vec<u8>,
        asc: Vec<u8>,
        sample_rate: u32,
        channels: u16,
        extra_audio_tracks: usize,
    ) -> io::Result<Self> {
        let audio_tracks = 1 + extra_audio_tracks;
        let inner = match format {
            RecordFormat::Mp4 => {
                let spool_path = PathBuf::from(format!("{}.spool", path.display()));
                Inner::Mp4(Mp4Muxer::new(
                    spool_path,
                    width,
                    height,
                    fps,
                    sps,
                    pps,
                    asc,
                    sample_rate,
                    channels,
                )?)
            }
            RecordFormat::Mkv => Inner::Mkv(MkvWriter::new(
                &path,
                width,
                height,
                fps,
                &sps,
                &pps,
                &asc,
                sample_rate,
                channels,
                audio_tracks,
            )?),
            RecordFormat::Flv => Inner::Flv(FlvWriter::new(
                &path,
                width,
                height,
                fps,
                &sps,
                &pps,
                &asc,
                sample_rate,
                channels,
            )?),
        };
        Ok(Self {
            format,
            path,
            inner,
            audio_tracks,
            dropped_extra: 0,
        })
    }

    pub fn format(&self) -> RecordFormat {
        self.format
    }

    /// Number of declared audio tracks (`1 + extra_audio_tracks`).
    pub fn audio_track_count(&self) -> usize {
        self.audio_tracks
    }

    /// Audio samples dropped because the container cannot carry them:
    /// tracks > 0 in MP4/FLV, or an undeclared track index in any format.
    pub fn dropped_extra_count(&self) -> u64 {
        self.dropped_extra
    }

    pub fn add_video(&mut self, s: &Sample) -> io::Result<()> {
        match &mut self.inner {
            Inner::Mp4(m) => m.add_video(s),
            // MKV track 1 is video.
            Inner::Mkv(w) => w.add_block(1, s.pts_ms, s.keyframe, true, &s.data),
            Inner::Flv(w) => w.add_video(s),
        }
    }

    /// Add a raw AAC access unit to audio track `track_index`
    /// (0 = main track, 1.. = extra tracks declared at creation).
    pub fn add_audio(&mut self, track_index: usize, s: &Sample) -> io::Result<()> {
        if track_index >= self.audio_tracks {
            self.dropped_extra += 1;
            return Ok(());
        }
        match &mut self.inner {
            Inner::Mp4(m) => {
                if track_index == 0 {
                    m.add_audio(s)
                } else {
                    self.dropped_extra += 1;
                    Ok(())
                }
            }
            // MKV track numbers: 2 = audio 0, 3 = audio 1, ...
            // AAC frames are always keyframes.
            Inner::Mkv(w) => w.add_block(2 + track_index as u64, s.pts_ms, true, false, &s.data),
            Inner::Flv(w) => {
                if track_index == 0 {
                    w.add_audio(s)
                } else {
                    self.dropped_extra += 1;
                    Ok(())
                }
            }
        }
    }

    /// Finish the file; returns its total size in bytes.
    pub fn finalize(self) -> io::Result<u64> {
        let Self { path, inner, .. } = self;
        match inner {
            Inner::Mp4(m) => m.finalize(&path),
            Inner::Mkv(w) => w.finalize(),
            Inner::Flv(w) => w.finalize(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Plausible parameter sets; container structure is what is tested here
    // (real-stream probing is done by the caller with real encoder output).
    fn fake_sps() -> Vec<u8> {
        vec![
            0x67, 0x64, 0x00, 0x28, 0xAC, 0xD9, 0x80, 0x78, 0x02, 0x27, 0xE5, 0x84,
        ]
    }
    fn fake_pps() -> Vec<u8> {
        vec![0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0]
    }
    fn fake_asc() -> Vec<u8> {
        vec![0x12, 0x10] // AAC LC, 44.1 kHz, stereo
    }

    fn video_sample(pts_ms: u64, keyframe: bool) -> Sample {
        // One length-prefixed NAL unit (IDR type 5 / non-IDR type 1).
        let nal = [if keyframe { 0x65 } else { 0x41 }, 0x88, 0x84, 0x00, 0x21];
        let mut data = (nal.len() as u32).to_be_bytes().to_vec();
        data.extend_from_slice(&nal);
        Sample {
            data,
            pts_ms,
            keyframe,
        }
    }

    fn audio_sample(pts_ms: u64) -> Sample {
        Sample {
            data: vec![0x21, 0x10, 0x04, 0x60, 0x8C, 0x1C],
            pts_ms,
            keyframe: true,
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "adistudio_mux_test_{}_{}_{}",
            std::process::id(),
            nanos,
            name
        ))
    }

    fn count_occurrences(haystack: &[u8], needle: &[u8]) -> usize {
        haystack
            .windows(needle.len())
            .filter(|w| *w == needle)
            .count()
    }

    #[test]
    fn record_format_parsing() {
        assert_eq!(RecordFormat::from_extension("mp4"), Some(RecordFormat::Mp4));
        assert_eq!(
            RecordFormat::from_extension(".MKV"),
            Some(RecordFormat::Mkv)
        );
        assert_eq!(RecordFormat::from_extension("Flv"), Some(RecordFormat::Flv));
        assert_eq!(RecordFormat::from_extension("webm"), None);
        assert_eq!(RecordFormat::Mkv.label(), "MKV");
        assert_eq!(RecordFormat::Flv.extension(), "flv");
        assert_eq!(
            RecordFormat::from_path(Path::new("rec.mkv")),
            Some(RecordFormat::Mkv)
        );
    }

    #[test]
    fn mkv_two_audio_tracks() {
        let path = temp_path("two_audio.mkv");
        let mut mux = TrackMuxer::new(
            path.clone(),
            RecordFormat::Mkv,
            1280,
            720,
            30,
            fake_sps(),
            fake_pps(),
            fake_asc(),
            44_100,
            2,
            1, // one extra audio track -> two total
        )
        .unwrap();
        assert_eq!(mux.audio_track_count(), 2);
        // ~5 s of interleaved samples; a later keyframe rolls a new cluster.
        for i in 0..150u64 {
            let pts = i * 33;
            mux.add_video(&video_sample(pts, i % 60 == 0)).unwrap();
            if i % 2 == 0 {
                mux.add_audio(0, &audio_sample(pts)).unwrap();
                mux.add_audio(1, &audio_sample(pts)).unwrap();
            }
        }
        assert_eq!(mux.dropped_extra_count(), 0);
        let size = mux.finalize().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(size, bytes.len() as u64);
        assert!(size > 1_000);
        assert_eq!(&bytes[0..4], &[0x1A, 0x45, 0xDF, 0xA3]); // EBML magic
        assert_eq!(count_occurrences(&bytes, b"matroska"), 1);
        assert_eq!(count_occurrences(&bytes, b"V_MPEG4/ISO/AVC"), 1);
        assert_eq!(count_occurrences(&bytes, b"A_AAC"), 2);
        // Two clusters were rolled (keyframe at ~2 s).
        assert_eq!(count_occurrences(&bytes, &[0x1F, 0x43, 0xB6, 0x75]), 2);
    }

    #[test]
    fn flv_drops_extra_audio() {
        let path = temp_path("extra.flv");
        let mut mux = TrackMuxer::new(
            path.clone(),
            RecordFormat::Flv,
            1280,
            720,
            30,
            fake_sps(),
            fake_pps(),
            fake_asc(),
            44_100,
            2,
            1,
        )
        .unwrap();
        for i in 0..30u64 {
            let pts = i * 33;
            mux.add_video(&video_sample(pts, i == 0)).unwrap();
            mux.add_audio(0, &audio_sample(pts)).unwrap();
            mux.add_audio(1, &audio_sample(pts)).unwrap(); // dropped: FLV
        }
        assert_eq!(mux.dropped_extra_count(), 30);
        let size = mux.finalize().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(&bytes[0..3], b"FLV");
        assert_eq!(bytes[3], 1); // version
        assert_eq!(bytes[4], 0x05); // audio + video flags
        assert_eq!(count_occurrences(&bytes, b"onMetaData"), 1);
        assert!(size > 500);
    }

    #[test]
    fn mp4_delegates_and_drops_extra_audio() {
        let path = temp_path("delegated.mp4");
        let mut mux = TrackMuxer::new(
            path.clone(),
            RecordFormat::Mp4,
            640,
            360,
            30,
            fake_sps(),
            fake_pps(),
            fake_asc(),
            44_100,
            2,
            1,
        )
        .unwrap();
        mux.add_video(&video_sample(0, true)).unwrap();
        mux.add_audio(0, &audio_sample(0)).unwrap();
        mux.add_audio(1, &audio_sample(0)).unwrap(); // dropped: MP4 muxer
        mux.add_audio(7, &audio_sample(0)).unwrap(); // dropped: undeclared
        assert_eq!(mux.dropped_extra_count(), 2);
        let size = mux.finalize().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(&bytes[4..8], b"ftyp");
    }
}
