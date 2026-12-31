// SPDX-FileCopyrightText: Copyright (C) 2026 Motlysuana and MotlySCL contributors
// SPDX-License-Identifier: GPL-3.0-only

//! Zero-dependency, memory-bounded pure-Rust audio metadata, duration, codec-validation,
//! and on-demand embedded artwork parser for MP3, FLAC, M4A/AAC, Ogg Opus, and WAV.
//!
//! Safety invariants:
//! - Always checks `metadata.is_file()` before reading (never hangs on FIFOs/devices).
//! - Never loads full audio files into RAM (uses `Seek` to skip MP4 `mdat` and caps all
//!   tag/picture allocations before reading).
//! - Rejects unplayable codecs sharing audio extensions: ALAC inside `.m4a`, Ogg Vorbis
//!   inside `.ogg`, and multichannel (>2ch) Ogg Opus.
//! - Fallback titles/artists use strictly `file_stem()` (never directory names or full paths).

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const MAX_EMBEDDED_ART_BYTES: usize = 8 * 1024 * 1024;
const MAX_ID3_TEXT_TAG_BYTES: usize = 512 * 1024;
const MAX_ID3_ART_TAG_BYTES: usize = 12 * 1024 * 1024;
const MAX_OPUS_TAGS_SCAN_BYTES: usize = 256 * 1024;
const MAX_OPUS_TAGS_ART_BYTES: usize = 12 * 1024 * 1024;
const MAX_MP4_MOOV_BYTES: usize = 16 * 1024 * 1024;
const MAX_ATOM_STEPS: usize = 512;
const MAX_FLAC_BLOCKS: usize = 128;
/// Bounds metadata strings read from untrusted tags so 10,000 tracks stay well below
/// `local_library.json`'s 16 MiB cap and keep UI RAM minimal.
const MAX_TAG_STR_CHARS: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedAudioMeta {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub duration_ms: u64,
    pub has_embedded_art: bool,
    /// `true` only when BOTH title and artist came from embedded tags (not filename fallback).
    pub has_real_tags: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TagParseError {
    NotRegularFile,
    Io,
    UnsupportedCodec,
}

pub fn is_supported_audio_extension(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("mp3" | "flac" | "m4a" | "opus" | "ogg" | "wav")
    )
}

/// Parses metadata, duration, and codec compatibility for a local audio file without
/// extracting/retaining cover-art bytes in RAM.
pub fn parse_audio_file_metadata(path: &Path) -> Result<ParsedAudioMeta, TagParseError> {
    let mut file = open_regular_file(path)?;
    let file_len = file.metadata().map_err(|_| TagParseError::Io)?.len();
    if file_len < 12 {
        return Err(TagParseError::UnsupportedCodec);
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let raw = match ext.as_str() {
        "mp3" => parse_mp3_reader(&mut file, file_len, false)?.0,
        "flac" => parse_flac_reader(&mut file, file_len, false)?.0,
        "m4a" => parse_m4a_reader(&mut file, file_len, false)?.0,
        "opus" | "ogg" => parse_ogg_opus_reader(&mut file, file_len, false)?.0,
        "wav" => parse_wav_reader(&mut file, file_len)?,
        _ => return Err(TagParseError::UnsupportedCodec),
    };

    Ok(finalize_meta(path, raw))
}

/// Lazily extracts embedded cover art bytes (JPEG/PNG/WebP, capped at `MAX_EMBEDDED_ART_BYTES`),
/// falling back to a regular non-symlink folder cover image (`cover.jpg`, `folder.jpg`, etc.).
pub fn extract_embedded_artwork(path: &Path) -> Option<Vec<u8>> {
    if let Ok(mut file) = open_regular_file(path) {
        if let Ok(meta) = file.metadata() {
            let file_len = meta.len();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let art = match ext.as_str() {
                "mp3" => parse_mp3_reader(&mut file, file_len, true)
                    .ok()
                    .and_then(|r| r.1),
                "flac" => parse_flac_reader(&mut file, file_len, true)
                    .ok()
                    .and_then(|r| r.1),
                "m4a" => parse_m4a_reader(&mut file, file_len, true)
                    .ok()
                    .and_then(|r| r.1),
                "opus" | "ogg" => parse_ogg_opus_reader(&mut file, file_len, true)
                    .ok()
                    .and_then(|r| r.1),
                _ => None,
            };
            if let Some(bytes) = art {
                if !bytes.is_empty() && bytes.len() <= MAX_EMBEDDED_ART_BYTES {
                    return Some(bytes);
                }
            }
        }
    }
    load_folder_cover_art(path)
}

fn open_regular_file(path: &Path) -> Result<File, TagParseError> {
    crate::local::open_regular_file_safe(path, false).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidInput {
            TagParseError::NotRegularFile
        } else {
            TagParseError::Io
        }
    })
}

const FOLDER_COVER_NAMES: &[&str] = &[
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "cover.webp",
    "folder.jpg",
    "folder.jpeg",
    "folder.png",
    "front.jpg",
    "front.png",
    "Cover.jpg",
    "Folder.jpg",
];

/// Fast per-directory check for a regular non-symlink folder cover image (`cover.jpg`, etc.).
pub fn dir_has_folder_cover(dir: &Path) -> bool {
    FOLDER_COVER_NAMES.iter().any(|name| {
        fs::symlink_metadata(dir.join(name))
            .map(|m| {
                m.file_type().is_file() && m.len() > 0 && m.len() <= MAX_EMBEDDED_ART_BYTES as u64
            })
            .unwrap_or(false)
    })
}

fn load_folder_cover_art(audio_path: &Path) -> Option<Vec<u8>> {
    let dir = audio_path.parent()?;
    for name in FOLDER_COVER_NAMES {
        let candidate = dir.join(name);
        let Ok(file) = crate::local::open_regular_file_safe(&candidate, true) else {
            continue;
        };
        let Ok(meta) = file.metadata() else {
            continue;
        };
        if meta.len() == 0 || meta.len() > MAX_EMBEDDED_ART_BYTES as u64 {
            continue;
        }
        let mut buf = Vec::with_capacity((meta.len() as usize).min(256 * 1024));
        if file
            .take(MAX_EMBEDDED_ART_BYTES as u64 + 1)
            .read_to_end(&mut buf)
            .is_ok()
            && !buf.is_empty()
            && buf.len() <= MAX_EMBEDDED_ART_BYTES
        {
            return Some(buf);
        }
    }
    None
}

#[derive(Default)]
struct RawTagFields {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    duration_ms: u64,
    has_embedded_art: bool,
}

fn clean_tag_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim_matches(|c: char| c == '\0' || c.is_control() || c.is_whitespace());
    if trimmed.is_empty() {
        return None;
    }
    let bounded: String = trimmed.chars().take(MAX_TAG_STR_CHARS).collect();
    let final_s = bounded.trim_end();
    (!final_s.is_empty()).then(|| final_s.to_string())
}

/// Derives fallback `(artist, title)` strictly from `path.file_stem()` — never parent dirs.
pub fn parse_filename_stem(path: &Path) -> (String, String) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Local Track")
        .trim();
    if let Some((left, right)) = stem.split_once(" - ") {
        let a = left.trim();
        let t = right.trim();
        if !a.is_empty() && !t.is_empty() {
            return (a.to_string(), t.to_string());
        }
    }
    (
        String::new(),
        if stem.is_empty() {
            "Local Track".to_string()
        } else {
            stem.to_string()
        },
    )
}

fn finalize_meta(path: &Path, raw: RawTagFields) -> ParsedAudioMeta {
    let tag_title = raw.title.as_deref().and_then(clean_tag_str);
    let tag_artist = raw.artist.as_deref().and_then(clean_tag_str);
    let has_real_tags = tag_title.is_some() && tag_artist.is_some();
    let (fb_artist, fb_title) = parse_filename_stem(path);

    let title = tag_title.unwrap_or(fb_title);
    let artist = tag_artist.unwrap_or(fb_artist);

    ParsedAudioMeta {
        title,
        artist,
        album: raw.album.as_deref().and_then(clean_tag_str),
        genre: raw.genre.as_deref().and_then(clean_tag_str),
        duration_ms: raw.duration_ms,
        has_embedded_art: raw.has_embedded_art,
        has_real_tags,
    }
}

// ── Shared binary helpers ────────────────────────────────────────────────────

#[inline]
fn read_syncsafe_u32(b: &[u8]) -> Option<u32> {
    if b.len() < 4 || (b[0] | b[1] | b[2] | b[3]) & 0x80 != 0 {
        return None;
    }
    Some(
        ((u32::from(b[0])) << 21)
            | ((u32::from(b[1])) << 14)
            | ((u32::from(b[2])) << 7)
            | u32::from(b[3]),
    )
}

#[inline]
fn read_be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

#[inline]
fn read_be_u64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

#[inline]
fn read_le_u16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

#[inline]
fn read_le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

#[inline]
fn read_le_u64(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

fn deunsync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        out.push(data[i]);
        if data[i] == 0xFF && i + 1 < data.len() && data[i + 1] == 0x00 {
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn decode_latin1(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    bytes[..end].iter().map(|&b| char::from(b)).collect()
}

fn decode_utf16(bytes: &[u8], default_be: bool) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let (be, slice) = if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        (true, &bytes[2..])
    } else if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        (false, &bytes[2..])
    } else {
        (default_be, bytes)
    };
    let pairs = slice.len() / 2;
    let mut units = Vec::with_capacity(pairs);
    for i in 0..pairs {
        let u = if be {
            u16::from_be_bytes([slice[i * 2], slice[i * 2 + 1]])
        } else {
            u16::from_le_bytes([slice[i * 2], slice[i * 2 + 1]])
        };
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units)
}

fn decode_id3_text(payload: &[u8]) -> Option<String> {
    let (&enc, data) = payload.split_first()?;
    let text = match enc {
        0 => decode_latin1(data),
        1 => decode_utf16(data, false),
        2 => decode_utf16(data, true),
        3 => {
            let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
            String::from_utf8_lossy(&data[..end]).into_owned()
        }
        _ => return None,
    };
    clean_tag_str(&text)
}

/// Returns the byte offset immediately after any leading ID3v2 header (0 if absent).
fn leading_id3v2_end<R: Read + Seek>(r: &mut R, file_len: u64) -> Result<u64, TagParseError> {
    r.seek(SeekFrom::Start(0)).map_err(|_| TagParseError::Io)?;
    let mut hdr = [0u8; 10];
    if r.read_exact(&mut hdr).is_err() {
        return Ok(0);
    }
    if &hdr[0..3] != b"ID3" {
        return Ok(0);
    }
    let Some(tag_size) = read_syncsafe_u32(&hdr[6..10]) else {
        return Ok(0);
    };
    let has_footer = (hdr[5] & 0x10) != 0;
    let end = 10u64
        .saturating_add(u64::from(tag_size))
        .saturating_add(if has_footer { 10 } else { 0 })
        .min(file_len);
    Ok(end)
}

// ── MP3 (ID3v2.3 / ID3v2.4 / ID3v1 + Xing/VBRI/CBR duration) ─────────────────

fn parse_mp3_reader<R: Read + Seek>(
    r: &mut R,
    file_len: u64,
    want_art: bool,
) -> Result<(RawTagFields, Option<Vec<u8>>), TagParseError> {
    let mut fields = RawTagFields::default();
    let mut art_bytes: Option<Vec<u8>> = None;

    r.seek(SeekFrom::Start(0)).map_err(|_| TagParseError::Io)?;
    let mut hdr = [0u8; 10];
    let audio_start = if r.read_exact(&mut hdr).is_ok() && &hdr[0..3] == b"ID3" {
        let ver = hdr[3];
        let flags = hdr[5];
        if let Some(tag_size) = read_syncsafe_u32(&hdr[6..10]) {
            let tag_size_u64 = u64::from(tag_size);
            let max_cap = if want_art {
                MAX_ID3_ART_TAG_BYTES
            } else {
                MAX_ID3_TEXT_TAG_BYTES
            };
            if (ver == 3 || ver == 4) && tag_size > 0 {
                parse_id3v2_frames(
                    r,
                    ver,
                    flags,
                    tag_size as usize,
                    max_cap,
                    want_art,
                    &mut fields,
                    &mut art_bytes,
                );
            }
            let has_footer = (flags & 0x10) != 0;
            10u64
                .saturating_add(tag_size_u64)
                .saturating_add(if has_footer { 10 } else { 0 })
                .min(file_len)
        } else {
            0
        }
    } else {
        0
    };

    // ID3v1 fallback at EOF when title or artist is still missing.
    if !want_art
        && (fields.title.is_none() || fields.artist.is_none())
        && file_len >= 128
        && r.seek(SeekFrom::Start(file_len - 128)).is_ok()
    {
        let mut tail = [0u8; 128];
        if r.read_exact(&mut tail).is_ok() && &tail[0..3] == b"TAG" {
            if fields.title.is_none() {
                fields.title = clean_tag_str(&decode_latin1(&tail[3..33]));
            }
            if fields.artist.is_none() {
                fields.artist = clean_tag_str(&decode_latin1(&tail[33..63]));
            }
            if fields.album.is_none() {
                fields.album = clean_tag_str(&decode_latin1(&tail[63..93]));
            }
        }
    }

    if !want_art {
        fields.duration_ms = estimate_mp3_duration_ms(r, audio_start, file_len)
            .ok_or(TagParseError::UnsupportedCodec)?;
    }

    Ok((fields, art_bytes))
}

#[allow(clippy::too_many_arguments)]
fn parse_id3v2_frames<R: Read + Seek>(
    r: &mut R,
    ver: u8,
    header_flags: u8,
    tag_size: usize,
    max_cap: usize,
    want_art: bool,
    fields: &mut RawTagFields,
    art_bytes: &mut Option<Vec<u8>>,
) {
    let global_unsync = (header_flags & 0x80) != 0;
    let has_ext_header = (header_flags & 0x40) != 0;

    // Stream frame-by-frame via Seek when tag_size exceeds max_cap (common when a 2 MB APIC
    // sits inside a text-only scan where max_cap = 512 KiB!) so text frames AFTER APIC are
    // still read and APIC presence is still detected with bounded memory. ID3v2.4 supports
    // streaming even with global unsync since frame sizes reflect unsynchronised lengths.
    if (ver == 4 || !global_unsync) && tag_size > max_cap {
        parse_id3v2_frames_streaming(
            r,
            ver,
            has_ext_header,
            global_unsync,
            tag_size as u64,
            want_art,
            fields,
            art_bytes,
        );
        return;
    }

    let read_len = tag_size.min(max_cap);
    let mut buf = vec![0u8; read_len];
    if r.read_exact(&mut buf).is_err() {
        return;
    }
    // In ID3v2.4, frame sizes reflect the unsynchronised byte length, so deunsync MUST run
    // per-frame after splitting rather than across the entire tag body (unlike ID3v2.3).
    let body = if global_unsync && ver != 4 {
        deunsync(&buf)
    } else {
        buf
    };
    let mut pos = 0usize;

    if has_ext_header && body.len() >= 4 {
        let ext_len = if ver == 4 {
            read_syncsafe_u32(&body[0..4]).unwrap_or(0) as usize
        } else {
            // ID3v2.3 extended header size excludes the 4-byte size field itself.
            (read_be_u32(&body[0..4]) as usize).saturating_add(4)
        };
        pos = pos.saturating_add(ext_len).min(body.len());
    }

    while pos + 10 <= body.len() {
        let fid = &body[pos..pos + 4];
        if fid == [0, 0, 0, 0] {
            break;
        }
        if !fid
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            break;
        }
        let raw_size = if ver == 4 {
            match read_syncsafe_u32(&body[pos + 4..pos + 8]) {
                Some(s) => s as usize,
                None => break,
            }
        } else {
            read_be_u32(&body[pos + 4..pos + 8]) as usize
        };
        let f_flags = u16::from_be_bytes([body[pos + 8], body[pos + 9]]);
        pos += 10;
        let Some(frame_end) = pos.checked_add(raw_size) else {
            break;
        };
        if raw_size == 0 || frame_end > body.len() {
            break;
        }
        let frame_slice = &body[pos..frame_end];
        pos += raw_size;

        handle_id3v2_frame(
            fid,
            ver,
            f_flags,
            global_unsync,
            frame_slice,
            want_art,
            fields,
            art_bytes,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_id3v2_frames_streaming<R: Read + Seek>(
    r: &mut R,
    ver: u8,
    has_ext_header: bool,
    global_unsync: bool,
    tag_size: u64,
    want_art: bool,
    fields: &mut RawTagFields,
    art_bytes: &mut Option<Vec<u8>>,
) {
    let tag_end = 10u64.saturating_add(tag_size);
    let mut pos = 10u64;
    if has_ext_header && pos + 4 <= tag_end {
        let mut sz = [0u8; 4];
        if r.read_exact(&mut sz).is_ok() {
            let ext_len = if ver == 4 {
                u64::from(read_syncsafe_u32(&sz).unwrap_or(4))
            } else {
                u64::from(read_be_u32(&sz)).saturating_add(4)
            };
            pos = pos.saturating_add(ext_len).min(tag_end);
            if r.seek(SeekFrom::Start(pos)).is_err() {
                return;
            }
        }
    }

    for _ in 0..MAX_ATOM_STEPS {
        if pos + 10 > tag_end {
            break;
        }
        let mut fhdr = [0u8; 10];
        if r.read_exact(&mut fhdr).is_err() {
            break;
        }
        let fid = &fhdr[0..4];
        if fid == [0, 0, 0, 0]
            || !fid
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            break;
        }
        let raw_size = if ver == 4 {
            match read_syncsafe_u32(&fhdr[4..8]) {
                Some(s) => u64::from(s),
                None => break,
            }
        } else {
            u64::from(read_be_u32(&fhdr[4..8]))
        };
        let f_flags = u16::from_be_bytes([fhdr[8], fhdr[9]]);
        pos += 10;
        if raw_size == 0 || pos.saturating_add(raw_size) > tag_end {
            break;
        }
        let next_pos = pos + raw_size;

        let is_text = matches!(fid, b"TIT2" | b"TPE1" | b"TPE2" | b"TALB" | b"TCON");
        let is_apic = fid == b"APIC";

        if is_apic && !want_art {
            fields.has_embedded_art = true;
        } else if (is_text && raw_size <= 64 * 1024)
            || (is_apic
                && want_art
                && art_bytes.is_none()
                && raw_size <= MAX_ID3_ART_TAG_BYTES as u64)
        {
            let mut payload = vec![0u8; raw_size as usize];
            if r.read_exact(&mut payload).is_ok() {
                handle_id3v2_frame(
                    fid,
                    ver,
                    f_flags,
                    global_unsync,
                    &payload,
                    want_art,
                    fields,
                    art_bytes,
                );
            }
        }

        pos = next_pos;
        if r.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_id3v2_frame(
    fid: &[u8],
    ver: u8,
    f_flags: u16,
    global_unsync: bool,
    raw_slice: &[u8],
    want_art: bool,
    fields: &mut RawTagFields,
    art_bytes: &mut Option<Vec<u8>>,
) {
    // Reject compressed or encrypted frames cleanly.
    let compressed_or_encrypted = if ver == 4 {
        (f_flags & 0x000C) != 0
    } else {
        (f_flags & 0x00C0) != 0
    };
    if compressed_or_encrypted {
        return;
    }

    let frame_unsync = ver == 4 && (global_unsync || (f_flags & 0x0002) != 0);
    let has_dli = ver == 4 && (f_flags & 0x0001) != 0;

    let decoded_owned;
    let mut slice = if frame_unsync {
        decoded_owned = deunsync(raw_slice);
        decoded_owned.as_slice()
    } else {
        raw_slice
    };
    if has_dli {
        if slice.len() < 4 {
            return;
        }
        slice = &slice[4..];
    }

    match fid {
        b"TIT2" => {
            if fields.title.is_none() {
                fields.title = decode_id3_text(slice);
            }
        }
        b"TPE1" => {
            if let Some(t) = decode_id3_text(slice) {
                fields.artist = Some(t);
            }
        }
        b"TPE2" => {
            if fields.artist.is_none() {
                fields.artist = decode_id3_text(slice);
            }
        }
        b"TALB" => {
            if fields.album.is_none() {
                fields.album = decode_id3_text(slice);
            }
        }
        b"TCON" => {
            if fields.genre.is_none() {
                fields.genre = decode_id3_text(slice);
            }
        }
        b"APIC" => {
            fields.has_embedded_art = true;
            if want_art && art_bytes.is_none() {
                *art_bytes = extract_apic_image(slice);
            }
        }
        _ => {}
    }
}

fn extract_apic_image(payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < 6 {
        return None;
    }
    let enc = payload[0];
    let mut p = 1usize;
    // MIME type: NUL-terminated ASCII
    while p < payload.len() && payload[p] != 0 {
        p += 1;
    }
    p += 1; // skip NUL
    if p >= payload.len() {
        return None;
    }
    p += 1; // skip picture type byte
            // Description: NUL-terminated (1 byte for enc 0/3, 2 bytes for enc 1/2)
    if enc == 1 || enc == 2 {
        while p + 1 < payload.len() {
            if payload[p] == 0 && payload[p + 1] == 0 {
                p += 2;
                break;
            }
            p += 2;
        }
    } else {
        while p < payload.len() && payload[p] != 0 {
            p += 1;
        }
        p += 1;
    }
    if p >= payload.len() {
        return None;
    }
    let img = &payload[p..];
    if img.len() > MAX_EMBEDDED_ART_BYTES || !looks_like_image(img) {
        return None;
    }
    Some(img.to_vec())
}

fn looks_like_image(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8, 0xFF])
        || b.starts_with(&[0x89, b'P', b'N', b'G'])
        || (b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP")
}

fn estimate_mp3_duration_ms<R: Read + Seek>(
    r: &mut R,
    audio_start: u64,
    file_len: u64,
) -> Option<u64> {
    if audio_start >= file_len || r.seek(SeekFrom::Start(audio_start)).is_err() {
        return None;
    }
    let scan_len = (file_len - audio_start).min(16 * 1024) as usize;
    let mut buf = vec![0u8; scan_len];
    if r.read_exact(&mut buf).is_err() {
        return None;
    }
    for i in 0..buf.len().saturating_sub(3) {
        if buf[i] != 0xFF || (buf[i + 1] & 0xE0) != 0xE0 {
            continue;
        }
        let ver_bits = (buf[i + 1] >> 3) & 0x03;
        let layer_bits = (buf[i + 1] >> 1) & 0x03;
        let br_idx = ((buf[i + 2] >> 4) & 0x0F) as usize;
        let sr_idx = ((buf[i + 2] >> 2) & 0x03) as usize;
        let ch_mode = (buf[i + 3] >> 6) & 0x03;
        if ver_bits == 1 || layer_bits != 1 || br_idx == 0 || br_idx == 15 || sr_idx == 3 {
            continue;
        }
        let is_mpeg1 = ver_bits == 3;
        let sr: u64 = match (ver_bits, sr_idx) {
            (3, 0) => 44_100,
            (3, 1) => 48_000,
            (3, 2) => 32_000,
            (2, 0) => 22_050,
            (2, 1) => 24_000,
            (2, 2) => 16_000,
            (0, 0) => 11_025,
            (0, 1) => 12_000,
            (0, 2) => 8_000,
            _ => continue,
        };
        const MPEG1_L3_BR: [u64; 15] = [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ];
        const MPEG2_L3_BR: [u64; 15] =
            [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        let kbps = if is_mpeg1 {
            MPEG1_L3_BR[br_idx]
        } else {
            MPEG2_L3_BR[br_idx]
        };
        let samples_per_frame: u64 = if is_mpeg1 { 1152 } else { 576 };

        // Check Xing / Info VBR header inside this frame.
        let side_info: usize = match (is_mpeg1, ch_mode == 3) {
            (true, false) => 32,
            (true, true) | (false, false) => 17,
            (false, true) => 9,
        };
        let xing_off = i + 4 + side_info;
        if xing_off + 12 <= buf.len()
            && (&buf[xing_off..xing_off + 4] == b"Xing" || &buf[xing_off..xing_off + 4] == b"Info")
        {
            let xflags = read_be_u32(&buf[xing_off + 4..xing_off + 8]);
            if (xflags & 0x01) != 0 {
                let frames = u64::from(read_be_u32(&buf[xing_off + 8..xing_off + 12]));
                if frames > 0 {
                    return Some(
                        frames
                            .saturating_mul(samples_per_frame)
                            .saturating_mul(1000)
                            / sr,
                    );
                }
            }
        }
        // Check Fraunhofer VBRI header at fixed offset +36 from frame start.
        let vbri_off = i + 36;
        if vbri_off + 18 <= buf.len() && &buf[vbri_off..vbri_off + 4] == b"VBRI" {
            let frames = u64::from(read_be_u32(&buf[vbri_off + 14..vbri_off + 18]));
            if frames > 0 {
                return Some(
                    frames
                        .saturating_mul(samples_per_frame)
                        .saturating_mul(1000)
                        / sr,
                );
            }
        }

        // Fallback CBR estimate.
        let audio_bytes = file_len.saturating_sub(audio_start + i as u64);
        if let Some(dur) = audio_bytes.saturating_mul(8).checked_div(kbps) {
            return Some(dur);
        }
    }
    None
}

// ── FLAC (supports leading ID3v2 wrapper, STREAMINFO, VORBIS_COMMENT, PICTURE) ─

fn parse_flac_reader<R: Read + Seek>(
    r: &mut R,
    file_len: u64,
    want_art: bool,
) -> Result<(RawTagFields, Option<Vec<u8>>), TagParseError> {
    let mut fields = RawTagFields::default();
    let mut art_bytes: Option<Vec<u8>> = None;

    let start = leading_id3v2_end(r, file_len)?;
    r.seek(SeekFrom::Start(start))
        .map_err(|_| TagParseError::Io)?;
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)
        .map_err(|_| TagParseError::UnsupportedCodec)?;
    if &magic != b"fLaC" {
        return Err(TagParseError::UnsupportedCodec);
    }

    let mut pos = start + 4;
    for _ in 0..MAX_FLAC_BLOCKS {
        if pos + 4 > file_len {
            break;
        }
        let mut bh = [0u8; 4];
        if r.read_exact(&mut bh).is_err() {
            break;
        }
        let is_last = (bh[0] & 0x80) != 0;
        let btype = bh[0] & 0x7F;
        let blen = ((u32::from(bh[1]) << 16) | (u32::from(bh[2]) << 8) | u32::from(bh[3])) as u64;
        pos += 4;
        let next_pos = pos.saturating_add(blen);
        if next_pos > file_len {
            break;
        }

        match btype {
            0 if blen >= 34 => {
                let mut si = [0u8; 34];
                if r.read_exact(&mut si).is_ok() {
                    let sr = (u64::from(si[10]) << 12)
                        | (u64::from(si[11]) << 4)
                        | (u64::from(si[12]) >> 4);
                    let total_samples = ((u64::from(si[13] & 0x0F)) << 32)
                        | (u64::from(si[14]) << 24)
                        | (u64::from(si[15]) << 16)
                        | (u64::from(si[16]) << 8)
                        | u64::from(si[17]);
                    if sr > 0 && total_samples > 0 {
                        fields.duration_ms = total_samples.saturating_mul(1000) / sr;
                    }
                }
            }
            4 if (!want_art && blen <= MAX_ID3_TEXT_TAG_BYTES as u64)
                || (want_art && art_bytes.is_none() && blen <= MAX_OPUS_TAGS_ART_BYTES as u64) =>
            {
                let mut vc = vec![0u8; blen as usize];
                if r.read_exact(&mut vc).is_ok() {
                    parse_vorbis_comment_block(&vc, &mut fields, want_art, &mut art_bytes);
                }
            }
            4 if !want_art
                && blen > MAX_ID3_TEXT_TAG_BYTES as u64
                && blen <= MAX_OPUS_TAGS_ART_BYTES as u64 =>
            {
                // Large VORBIS_COMMENT (> 512 KiB) typically embeds a base64 METADATA_BLOCK_PICTURE.
                // Parse the leading 512 KiB for text tags, then stream the remainder in small 16 KiB
                // chunks to detect `METADATA_BLOCK_PICTURE=` without allocating 12 MiB during scan.
                let mut head = vec![0u8; MAX_ID3_TEXT_TAG_BYTES];
                if r.read_exact(&mut head).is_ok() {
                    parse_vorbis_comment_block(&head, &mut fields, false, &mut art_bytes);
                    if !fields.has_embedded_art {
                        const NEEDLE: &[u8] = b"METADATA_BLOCK_PICTURE=";
                        if head
                            .windows(NEEDLE.len())
                            .any(|w| w.eq_ignore_ascii_case(NEEDLE))
                        {
                            fields.has_embedded_art = true;
                        } else {
                            let mut rem = blen - MAX_ID3_TEXT_TAG_BYTES as u64;
                            let mut buf = vec![0u8; 16 * 1024 + NEEDLE.len()];
                            let mut carry = NEEDLE.len().saturating_sub(1).min(head.len());
                            buf[..carry].copy_from_slice(&head[head.len() - carry..]);
                            while rem > 0 {
                                let to_read = rem.min(16 * 1024) as usize;
                                if r.read_exact(&mut buf[carry..carry + to_read]).is_err() {
                                    break;
                                }
                                let window_len = carry + to_read;
                                if buf[..window_len]
                                    .windows(NEEDLE.len())
                                    .any(|w| w.eq_ignore_ascii_case(NEEDLE))
                                {
                                    fields.has_embedded_art = true;
                                    break;
                                }
                                carry = NEEDLE.len().saturating_sub(1).min(window_len);
                                buf.copy_within(window_len - carry..window_len, 0);
                                rem -= to_read as u64;
                            }
                        }
                    }
                }
            }
            6 => {
                fields.has_embedded_art = true;
                if want_art && art_bytes.is_none() && blen <= (MAX_EMBEDDED_ART_BYTES + 4096) as u64
                {
                    let mut pb = vec![0u8; blen as usize];
                    if r.read_exact(&mut pb).is_ok() {
                        art_bytes = parse_flac_picture_block(&pb);
                    }
                }
            }
            _ => {}
        }

        pos = next_pos;
        if is_last || r.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
    }

    Ok((fields, art_bytes))
}

fn parse_flac_picture_block(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 32 {
        return None;
    }
    let mut p = 4usize; // skip picture type
    if p.checked_add(4).is_none_or(|end| end > data.len()) {
        return None;
    }
    let mime_len = read_be_u32(&data[p..p + 4]) as usize;
    p = p.checked_add(4)?.checked_add(mime_len)?;
    if p.checked_add(4).is_none_or(|end| end > data.len()) {
        return None;
    }
    let desc_len = read_be_u32(&data[p..p + 4]) as usize;
    p = p.checked_add(4)?.checked_add(desc_len)?.checked_add(16)?; // skip w, h, depth, colors
    if p.checked_add(4).is_none_or(|end| end > data.len()) {
        return None;
    }
    let img_len = read_be_u32(&data[p..p + 4]) as usize;
    p = p.checked_add(4)?;
    let img_end = p.checked_add(img_len)?;
    if img_len == 0 || img_len > MAX_EMBEDDED_ART_BYTES || img_end > data.len() {
        return None;
    }
    let img = &data[p..img_end];
    looks_like_image(img).then(|| img.to_vec())
}

fn parse_vorbis_comment_block(
    data: &[u8],
    fields: &mut RawTagFields,
    want_art: bool,
    art_bytes: &mut Option<Vec<u8>>,
) {
    if data.len() < 8 {
        return;
    }
    let vendor_len = read_le_u32(&data[0..4]) as usize;
    let Some(mut p) = 4usize.checked_add(vendor_len) else {
        return;
    };
    if p.checked_add(4).is_none_or(|end| end > data.len()) {
        return;
    }
    let count = (read_le_u32(&data[p..p + 4]) as usize).min(256);
    p += 4;
    for _ in 0..count {
        if p.checked_add(4).is_none_or(|end| end > data.len()) {
            break;
        }
        let clen = read_le_u32(&data[p..p + 4]) as usize;
        p += 4;
        let Some(end) = p.checked_add(clen) else {
            break;
        };
        if end > data.len() {
            break;
        }
        let entry = &data[p..end];
        p = end;

        let Some(eq) = entry.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key = &entry[..eq];
        let val = &entry[eq + 1..];
        if key.eq_ignore_ascii_case(b"METADATA_BLOCK_PICTURE") {
            fields.has_embedded_art = true;
            if want_art && art_bytes.is_none() && val.len() <= MAX_OPUS_TAGS_ART_BYTES {
                if let Some(decoded) = decode_base64_bounded(val, MAX_EMBEDDED_ART_BYTES + 4096) {
                    *art_bytes = parse_flac_picture_block(&decoded);
                }
            }
            continue;
        }
        if want_art {
            continue;
        }
        let Ok(val_str) = std::str::from_utf8(val) else {
            continue;
        };
        if key.eq_ignore_ascii_case(b"TITLE") && fields.title.is_none() {
            fields.title = clean_tag_str(val_str);
        } else if key.eq_ignore_ascii_case(b"ARTIST") {
            if let Some(a) = clean_tag_str(val_str) {
                fields.artist = Some(a);
            }
        } else if key.eq_ignore_ascii_case(b"ALBUMARTIST") && fields.artist.is_none() {
            fields.artist = clean_tag_str(val_str);
        } else if key.eq_ignore_ascii_case(b"ALBUM") && fields.album.is_none() {
            fields.album = clean_tag_str(val_str);
        } else if key.eq_ignore_ascii_case(b"GENRE") && fields.genre.is_none() {
            fields.genre = clean_tag_str(val_str);
        }
    }
}

fn decode_base64_bounded(input: &[u8], max_out: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(((input.len() / 4) * 3).min(max_out));
    let mut acc: u32 = 0;
    let mut bits: u8 = 0;
    for &b in input {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let v: u8 = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            if out.len() >= max_out {
                return None;
            }
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

// ── M4A / MP4 (Seek past `mdat` incl. 64-bit `largesize`, reject ALAC) ──────

fn read_mp4_atom_header<R: Read + Seek>(
    r: &mut R,
    pos: u64,
    bound_end: u64,
) -> Option<([u8; 4], u64, u64)> {
    if pos + 8 > bound_end {
        return None;
    }
    r.seek(SeekFrom::Start(pos)).ok()?;
    let mut hdr = [0u8; 8];
    r.read_exact(&mut hdr).ok()?;
    let size32 = u64::from(read_be_u32(&hdr[0..4]));
    let fourcc = [hdr[4], hdr[5], hdr[6], hdr[7]];
    let (data_start, atom_end) = match size32 {
        0 => (pos + 8, bound_end),
        1 => {
            if pos + 16 > bound_end {
                return None;
            }
            let mut ext = [0u8; 8];
            r.read_exact(&mut ext).ok()?;
            let size64 = read_be_u64(&ext);
            if size64 < 16 {
                return None;
            }
            let end = pos.checked_add(size64)?;
            if end > bound_end {
                return None;
            }
            (pos + 16, end)
        }
        2..=7 => return None,
        n => {
            let end = pos.checked_add(n)?;
            if end > bound_end {
                return None;
            }
            (pos + 8, end)
        }
    };
    Some((fourcc, data_start, atom_end))
}

fn parse_m4a_reader<R: Read + Seek>(
    r: &mut R,
    file_len: u64,
    want_art: bool,
) -> Result<(RawTagFields, Option<Vec<u8>>), TagParseError> {
    let mut fields = RawTagFields::default();
    let mut art_bytes: Option<Vec<u8>> = None;
    let mut saw_ftyp = false;
    let mut saw_moov = false;
    let mut saw_alac = false;
    let mut saw_aac = false;

    let mut pos = 0u64;
    for _ in 0..MAX_ATOM_STEPS {
        let Some((fourcc, data_start, atom_end)) = read_mp4_atom_header(r, pos, file_len) else {
            break;
        };
        if &fourcc == b"ftyp" {
            saw_ftyp = true;
        } else if &fourcc == b"moov" {
            saw_moov = true;
            let moov_len = atom_end.saturating_sub(data_start);
            if moov_len <= MAX_MP4_MOOV_BYTES as u64 {
                parse_mp4_container(
                    r,
                    data_start,
                    atom_end,
                    0,
                    want_art,
                    &mut fields,
                    &mut art_bytes,
                    &mut saw_aac,
                    &mut saw_alac,
                );
            }
            break;
        }
        if atom_end <= pos {
            break;
        }
        pos = atom_end;
    }

    if !saw_ftyp || !saw_moov {
        return Err(TagParseError::UnsupportedCodec);
    }
    if (!want_art && !saw_aac) || (saw_alac && !saw_aac) {
        // rodio `mp4` feature only decodes AAC (`mp4a`), not Apple Lossless (`alac`) or
        // audio-less / video-only MP4 containers.
        return Err(TagParseError::UnsupportedCodec);
    }
    Ok((fields, art_bytes))
}

#[allow(clippy::too_many_arguments)]
fn parse_mp4_container<R: Read + Seek>(
    r: &mut R,
    start: u64,
    end: u64,
    depth: u8,
    want_art: bool,
    fields: &mut RawTagFields,
    art_bytes: &mut Option<Vec<u8>>,
    saw_aac: &mut bool,
    saw_alac: &mut bool,
) {
    if depth >= 8 {
        return;
    }
    let mut pos = start;
    for _ in 0..MAX_ATOM_STEPS {
        let Some((fourcc, data_start, atom_end)) = read_mp4_atom_header(r, pos, end) else {
            break;
        };
        match &fourcc {
            b"mvhd" if !want_art => {
                if let Some(ms) = parse_mp4_mvhd(r, data_start, atom_end) {
                    fields.duration_ms = ms;
                }
            }
            b"stsd" => {
                inspect_mp4_stsd(r, data_start, atom_end, saw_aac, saw_alac);
            }
            b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" => {
                parse_mp4_container(
                    r,
                    data_start,
                    atom_end,
                    depth + 1,
                    want_art,
                    fields,
                    art_bytes,
                    saw_aac,
                    saw_alac,
                );
            }
            b"meta" => {
                // ISO/IEC 14496-12 `meta` is a FullBox with 4 bytes of version+flags before children.
                if data_start + 4 <= atom_end {
                    parse_mp4_container(
                        r,
                        data_start + 4,
                        atom_end,
                        depth + 1,
                        want_art,
                        fields,
                        art_bytes,
                        saw_aac,
                        saw_alac,
                    );
                }
            }
            b"ilst" => {
                parse_mp4_ilst(r, data_start, atom_end, want_art, fields, art_bytes);
            }
            _ => {}
        }
        if atom_end <= pos {
            break;
        }
        pos = atom_end;
    }
}

fn parse_mp4_mvhd<R: Read + Seek>(r: &mut R, start: u64, end: u64) -> Option<u64> {
    let len = end.saturating_sub(start);
    if len < 24 {
        return None;
    }
    r.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = [0u8; 32];
    let to_read = (len as usize).min(32);
    r.read_exact(&mut buf[..to_read]).ok()?;
    let ver = buf[0];
    if ver == 0 && to_read >= 20 {
        let timescale = u64::from(read_be_u32(&buf[12..16]));
        let duration = u64::from(read_be_u32(&buf[16..20]));
        (timescale > 0).then(|| duration.saturating_mul(1000) / timescale)
    } else if ver == 1 && to_read >= 32 {
        let timescale = u64::from(read_be_u32(&buf[20..24]));
        let duration = read_be_u64(&buf[24..32]);
        (timescale > 0).then(|| duration.saturating_mul(1000) / timescale)
    } else {
        None
    }
}

fn inspect_mp4_stsd<R: Read + Seek>(
    r: &mut R,
    start: u64,
    end: u64,
    saw_aac: &mut bool,
    saw_alac: &mut bool,
) {
    // FullBox: 4B version/flags + 4B entry_count, followed by child sample entry boxes.
    let mut pos = start.saturating_add(8);
    for _ in 0..16 {
        let Some((fourcc, _, atom_end)) = read_mp4_atom_header(r, pos, end) else {
            break;
        };
        if &fourcc == b"mp4a" {
            *saw_aac = true;
        } else if &fourcc == b"alac" {
            *saw_alac = true;
        }
        if atom_end <= pos {
            break;
        }
        pos = atom_end;
    }
}

fn parse_mp4_ilst<R: Read + Seek>(
    r: &mut R,
    start: u64,
    end: u64,
    want_art: bool,
    fields: &mut RawTagFields,
    art_bytes: &mut Option<Vec<u8>>,
) {
    let mut pos = start;
    for _ in 0..MAX_ATOM_STEPS {
        let Some((fourcc, data_start, atom_end)) = read_mp4_atom_header(r, pos, end) else {
            break;
        };
        let mut inner = data_start;
        for _ in 0..16 {
            let Some((sub_cc, sub_start, sub_end)) = read_mp4_atom_header(r, inner, atom_end)
            else {
                break;
            };
            if &sub_cc == b"data" && sub_start + 8 <= sub_end {
                let payload_start = sub_start + 8;
                let payload_len = sub_end - payload_start;
                if &fourcc == b"covr" {
                    fields.has_embedded_art = true;
                    if want_art
                        && art_bytes.is_none()
                        && payload_len <= MAX_EMBEDDED_ART_BYTES as u64
                        && r.seek(SeekFrom::Start(payload_start)).is_ok()
                    {
                        let mut img = vec![0u8; payload_len as usize];
                        if r.read_exact(&mut img).is_ok() && looks_like_image(&img) {
                            *art_bytes = Some(img);
                        }
                    }
                } else if !want_art
                    && payload_len <= 16 * 1024
                    && r.seek(SeekFrom::Start(payload_start)).is_ok()
                {
                    let mut txt = vec![0u8; payload_len as usize];
                    if r.read_exact(&mut txt).is_ok() {
                        let val = clean_tag_str(&String::from_utf8_lossy(&txt));
                        match &fourcc {
                            b"\xa9nam" if fields.title.is_none() => fields.title = val,
                            b"\xa9ART" => {
                                if val.is_some() {
                                    fields.artist = val;
                                }
                            }
                            b"aART" if fields.artist.is_none() => fields.artist = val,
                            b"\xa9alb" if fields.album.is_none() => fields.album = val,
                            b"\xa9gen" if fields.genre.is_none() => fields.genre = val,
                            _ => {}
                        }
                    }
                }
            }
            if sub_end <= inner {
                break;
            }
            inner = sub_end;
        }
        if atom_end <= pos {
            break;
        }
        pos = atom_end;
    }
}

// ── Ogg Opus (validates OpusHead mono/stereo, rejects Vorbis/5.1, tail granulepos) ─

fn read_ogg_page<R: Read>(r: &mut R) -> Option<(u32, u64, u8, Vec<u8>)> {
    let mut hdr = [0u8; 27];
    r.read_exact(&mut hdr).ok()?;
    if &hdr[0..4] != b"OggS" {
        return None;
    }
    let header_type = hdr[5];
    let granule = read_le_u64(&hdr[6..14]);
    let serial = read_le_u32(&hdr[14..18]);
    let seg_count = hdr[26] as usize;
    let mut lace = vec![0u8; seg_count];
    r.read_exact(&mut lace).ok()?;
    let body_len: usize = lace.iter().map(|&b| b as usize).sum();
    if body_len > 256 * 1024 {
        return None;
    }
    let mut body = vec![0u8; body_len];
    r.read_exact(&mut body).ok()?;
    Some((serial, granule, header_type, body))
}

fn parse_ogg_opus_reader<R: Read + Seek>(
    r: &mut R,
    file_len: u64,
    want_art: bool,
) -> Result<(RawTagFields, Option<Vec<u8>>), TagParseError> {
    let mut fields = RawTagFields::default();
    let mut art_bytes: Option<Vec<u8>> = None;

    r.seek(SeekFrom::Start(0)).map_err(|_| TagParseError::Io)?;
    let Some((serial, _, _, pkt0)) = read_ogg_page(r) else {
        return Err(TagParseError::UnsupportedCodec);
    };
    if pkt0.len() < 19 || &pkt0[0..8] != b"OpusHead" {
        // Rejects Ogg Vorbis (which has `\x01vorbis`) and malformed Ogg files cleanly.
        return Err(TagParseError::UnsupportedCodec);
    }
    let channels = pkt0[9];
    let pre_skip = u64::from(read_le_u16(&pkt0[10..12]));
    let mapping_family = pkt0[18];
    if channels == 0 || channels > 2 || mapping_family != 0 {
        // OpusSource only supports RFC 7845 mono/stereo single-stream Opus.
        return Err(TagParseError::UnsupportedCodec);
    }

    // Read second logical packet (`OpusTags`), potentially spanning multiple Ogg pages.
    let max_tags = if want_art {
        MAX_OPUS_TAGS_ART_BYTES
    } else {
        MAX_OPUS_TAGS_SCAN_BYTES
    };
    let mut tags_buf = Vec::new();
    let mut truncated_large_art = false;
    for _ in 0..512 {
        let Some((pg_serial, _, htype, body)) = read_ogg_page(r) else {
            break;
        };
        if pg_serial != serial {
            continue;
        }
        if !tags_buf.is_empty() && (htype & 0x01) == 0 {
            // Next fresh packet started; OpusTags complete.
            break;
        }
        if tags_buf.len().saturating_add(body.len()) > max_tags {
            // Large embedded METADATA_BLOCK_PICTURE exceeded scan cap: still note art presence!
            let remaining = max_tags.saturating_sub(tags_buf.len());
            tags_buf.extend_from_slice(&body[..remaining]);
            truncated_large_art = true;
            break;
        }
        tags_buf.extend_from_slice(&body);
    }

    if tags_buf.len() >= 16 && &tags_buf[0..8] == b"OpusTags" {
        parse_vorbis_comment_block(&tags_buf[8..], &mut fields, want_art, &mut art_bytes);
        if truncated_large_art
            && tags_buf
                .windows(b"METADATA_BLOCK_PICTURE=".len())
                .any(|w| w.eq_ignore_ascii_case(b"METADATA_BLOCK_PICTURE="))
        {
            fields.has_embedded_art = true;
        }
    }

    // Compute exact duration from the final OggS page matching `serial`.
    if !want_art {
        let tail_start = file_len.saturating_sub(65_536);
        let tail_cap = file_len.saturating_sub(tail_start).min(65_536);
        if r.seek(SeekFrom::Start(tail_start)).is_ok() {
            let mut tail = Vec::with_capacity(tail_cap as usize);
            if r.take(tail_cap).read_to_end(&mut tail).is_ok() {
                let mut best_granule: Option<u64> = None;
                let mut i = tail.len().saturating_sub(27);
                loop {
                    if i + 27 <= tail.len() && &tail[i..i + 4] == b"OggS" {
                        let pg_serial = read_le_u32(&tail[i + 14..i + 18]);
                        let granule = read_le_u64(&tail[i + 6..i + 14]);
                        if pg_serial == serial && granule != u64::MAX && granule > pre_skip {
                            best_granule = Some(granule);
                            break;
                        }
                    }
                    if i == 0 {
                        break;
                    }
                    i -= 1;
                }
                if let Some(g) = best_granule {
                    fields.duration_ms = g.saturating_sub(pre_skip) / 48;
                }
            }
        }
    }

    Ok((fields, art_bytes))
}

// ── WAV (RIFF/WAVE with 2-byte word-aligned chunks + LIST/INFO) ──────────────

fn parse_wav_reader<R: Read + Seek>(
    r: &mut R,
    file_len: u64,
) -> Result<RawTagFields, TagParseError> {
    let mut fields = RawTagFields::default();
    r.seek(SeekFrom::Start(0)).map_err(|_| TagParseError::Io)?;
    let mut hdr = [0u8; 12];
    r.read_exact(&mut hdr)
        .map_err(|_| TagParseError::UnsupportedCodec)?;
    if &hdr[0..4] != b"RIFF" || &hdr[8..12] != b"WAVE" {
        return Err(TagParseError::UnsupportedCodec);
    }

    let mut byte_rate: u64 = 0;
    let mut data_size: u64 = 0;
    let mut valid_fmt = false;

    let mut pos = 12u64;
    for _ in 0..MAX_ATOM_STEPS {
        if pos + 8 > file_len {
            break;
        }
        r.seek(SeekFrom::Start(pos))
            .map_err(|_| TagParseError::Io)?;
        let mut ch = [0u8; 8];
        if r.read_exact(&mut ch).is_err() {
            break;
        }
        let cid = &ch[0..4];
        let csize = u64::from(read_le_u32(&ch[4..8]));
        let body_start = pos + 8;
        let padded_next = body_start.saturating_add(csize).saturating_add(csize & 1);
        if body_start.saturating_add(csize) > file_len {
            break;
        }

        match cid {
            b"fmt " if csize >= 16 => {
                let mut fbuf = [0u8; 16];
                if r.read_exact(&mut fbuf).is_ok() {
                    let audio_fmt = read_le_u16(&fbuf[0..2]);
                    let channels = read_le_u16(&fbuf[2..4]);
                    let sr = read_le_u32(&fbuf[4..8]);
                    byte_rate = u64::from(read_le_u32(&fbuf[8..12]));
                    valid_fmt = matches!(audio_fmt, 1 | 3 | 0xFFFE) && channels > 0 && sr > 0;
                }
            }
            b"data" => {
                data_size = csize;
            }
            b"LIST" if (4..=64 * 1024).contains(&csize) => {
                let mut lbuf = vec![0u8; csize as usize];
                if r.read_exact(&mut lbuf).is_ok() && &lbuf[0..4] == b"INFO" {
                    let mut p = 4usize;
                    while p + 8 <= lbuf.len() {
                        let sub_id = &lbuf[p..p + 4];
                        let sub_sz = read_le_u32(&lbuf[p + 4..p + 8]) as usize;
                        p += 8;
                        if p.saturating_add(sub_sz) > lbuf.len() {
                            break;
                        }
                        let text = clean_tag_str(&String::from_utf8_lossy(&lbuf[p..p + sub_sz]));
                        match sub_id {
                            b"INAM" if fields.title.is_none() => fields.title = text,
                            b"IART" if fields.artist.is_none() => fields.artist = text,
                            b"IPRD" if fields.album.is_none() => fields.album = text,
                            b"IGNR" if fields.genre.is_none() => fields.genre = text,
                            _ => {}
                        }
                        p = p.saturating_add(sub_sz).saturating_add(sub_sz & 1);
                    }
                }
            }
            _ => {}
        }

        if padded_next <= pos {
            break;
        }
        pos = padded_next;
    }

    if !valid_fmt {
        return Err(TagParseError::UnsupportedCodec);
    }
    if byte_rate > 0 && data_size > 0 {
        fields.duration_ms = data_size.saturating_mul(1000) / byte_rate;
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn to_syncsafe(n: u32) -> [u8; 4] {
        [
            ((n >> 21) & 0x7F) as u8,
            ((n >> 14) & 0x7F) as u8,
            ((n >> 7) & 0x7F) as u8,
            (n & 0x7F) as u8,
        ]
    }

    #[test]
    fn mp3_id3v23_big_endian_utf16_bom_and_id3v24_syncsafe_utf8() {
        // ID3v2.3 frame with UTF-16LE BOM title + Latin-1 artist
        let mut t_payload = vec![1u8, 0xFF, 0xFE];
        for u in "Chạy Ngay Đi".encode_utf16() {
            t_payload.extend_from_slice(&u.to_le_bytes());
        }
        t_payload.extend_from_slice(&[0, 0]);
        let mut a_payload = vec![0u8];
        a_payload.extend_from_slice(b"Son Tung");

        let mut frames = Vec::new();
        frames.extend_from_slice(b"TIT2");
        frames.extend_from_slice(&(t_payload.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(&t_payload);
        frames.extend_from_slice(b"TPE1");
        frames.extend_from_slice(&(a_payload.len() as u32).to_be_bytes());
        frames.extend_from_slice(&[0, 0]);
        frames.extend_from_slice(&a_payload);

        let mut mp3_v23 = Vec::new();
        mp3_v23.extend_from_slice(b"ID3");
        mp3_v23.extend_from_slice(&[3, 0, 0]);
        mp3_v23.extend_from_slice(&to_syncsafe(frames.len() as u32));
        mp3_v23.extend_from_slice(&frames);
        mp3_v23.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]); // MPEG1 L3 128k 44.1kHz
        mp3_v23.resize(mp3_v23.len() + 16_000, 0);

        let len = mp3_v23.len() as u64;
        let (f, _) = parse_mp3_reader(&mut Cursor::new(mp3_v23), len, false).unwrap();
        assert_eq!(f.title.as_deref(), Some("Chạy Ngay Đi"));
        assert_eq!(f.artist.as_deref(), Some("Son Tung"));
        assert!(f.duration_ms >= 900);

        // ID3v2.4 syncsafe frame size (> 127 bytes to test syncsafe vs BE!) + UTF-8
        let long_title = "A".repeat(140);
        let mut p24 = vec![3u8];
        p24.extend_from_slice(long_title.as_bytes());
        let mut fr24 = Vec::new();
        fr24.extend_from_slice(b"TIT2");
        fr24.extend_from_slice(&to_syncsafe(p24.len() as u32));
        fr24.extend_from_slice(&[0, 0]);
        fr24.extend_from_slice(&p24);
        let mut mp3_v24 = Vec::new();
        mp3_v24.extend_from_slice(b"ID3");
        mp3_v24.extend_from_slice(&[4, 0, 0]);
        mp3_v24.extend_from_slice(&to_syncsafe(fr24.len() as u32));
        mp3_v24.extend_from_slice(&fr24);
        mp3_v24.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]); // Valid MPEG1 L3 frame

        let len24 = mp3_v24.len() as u64;
        let (f24, _) = parse_mp3_reader(&mut Cursor::new(mp3_v24), len24, false).unwrap();
        assert_eq!(f24.title.as_deref(), Some(long_title.as_str()));

        // ID3v2.4 with global unsynchronisation flag (0x80) must split frames on encoded size
        // before deunsyncing payloads so subsequent frames are preserved.
        let mut unsync_fr = Vec::new();
        let p_a = vec![0x00, 0xFF, 0x00, 0x41]; // unsynced payload with 0xFF 0x00
        unsync_fr.extend_from_slice(b"COMM");
        unsync_fr.extend_from_slice(&to_syncsafe(p_a.len() as u32));
        unsync_fr.extend_from_slice(&[0, 0]);
        unsync_fr.extend_from_slice(&p_a);
        let p_t = b"\x03After Unsync";
        unsync_fr.extend_from_slice(b"TIT2");
        unsync_fr.extend_from_slice(&to_syncsafe(p_t.len() as u32));
        unsync_fr.extend_from_slice(&[0, 0]);
        unsync_fr.extend_from_slice(p_t);
        let mut mp3_u = Vec::new();
        mp3_u.extend_from_slice(b"ID3");
        mp3_u.extend_from_slice(&[4, 0, 0x80]);
        mp3_u.extend_from_slice(&to_syncsafe(unsync_fr.len() as u32));
        mp3_u.extend_from_slice(&unsync_fr);
        mp3_u.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
        let lenu = mp3_u.len() as u64;
        let (fu, _) = parse_mp3_reader(&mut Cursor::new(mp3_u), lenu, false).unwrap();
        assert_eq!(fu.title.as_deref(), Some("After Unsync"));

        // Non-audio file masquerading as .mp3 must be rejected.
        let bogus = b"NOT_AN_MP3_FILE_AT_ALL_0123456789".to_vec();
        let blen = bogus.len() as u64;
        assert_eq!(
            parse_mp3_reader(&mut Cursor::new(bogus), blen, false).err(),
            Some(TagParseError::UnsupportedCodec)
        );
    }

    #[test]
    fn m4a_seeks_past_mdat_to_trailing_moov_and_rejects_alac() {
        fn atom(cc: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
            out.extend_from_slice(cc);
            out.extend_from_slice(body);
            out
        }
        fn ilst_str(cc: &[u8; 4], s: &str) -> Vec<u8> {
            let mut d = vec![0, 0, 0, 1, 0, 0, 0, 0];
            d.extend_from_slice(s.as_bytes());
            atom(cc, &atom(b"data", &d))
        }

        let mut mvhd = vec![0u8; 24];
        mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&123_456u32.to_be_bytes());

        let mut ilst_body = Vec::new();
        ilst_body.extend_from_slice(&ilst_str(b"\xa9nam", "Trailing Moov"));
        ilst_body.extend_from_slice(&ilst_str(b"\xa9ART", "Local Artist"));
        let mut meta_body = vec![0, 0, 0, 0];
        meta_body.extend_from_slice(&atom(b"ilst", &ilst_body));
        let udta = atom(b"udta", &atom(b"meta", &meta_body));

        let mut stsd_aac = vec![0u8; 8];
        stsd_aac[7] = 1;
        stsd_aac.extend_from_slice(&atom(b"mp4a", &[0u8; 16]));
        let trak_aac = atom(
            b"trak",
            &atom(
                b"mdia",
                &atom(b"minf", &atom(b"stbl", &atom(b"stsd", &stsd_aac))),
            ),
        );

        let mut moov_body = Vec::new();
        moov_body.extend_from_slice(&atom(b"mvhd", &mvhd));
        moov_body.extend_from_slice(&trak_aac);
        moov_body.extend_from_slice(&udta);

        let mut m4a = Vec::new();
        m4a.extend_from_slice(&atom(b"ftyp", b"M4A \0\0\0\0M4A "));
        // 64-bit largesize mdat before moov!
        let mdat_payload = vec![0u8; 64];
        m4a.extend_from_slice(&1u32.to_be_bytes());
        m4a.extend_from_slice(b"mdat");
        m4a.extend_from_slice(&((16 + mdat_payload.len()) as u64).to_be_bytes());
        m4a.extend_from_slice(&mdat_payload);
        m4a.extend_from_slice(&atom(b"moov", &moov_body));

        let len = m4a.len() as u64;
        let (f, _) = parse_m4a_reader(&mut Cursor::new(m4a), len, false).unwrap();
        assert_eq!(f.title.as_deref(), Some("Trailing Moov"));
        assert_eq!(f.artist.as_deref(), Some("Local Artist"));
        assert_eq!(f.duration_ms, 123_456);

        // ALAC-only M4A must be rejected
        let mut stsd_alac = vec![0u8; 8];
        stsd_alac[7] = 1;
        stsd_alac.extend_from_slice(&atom(b"alac", &[0u8; 16]));
        let trak_alac = atom(
            b"trak",
            &atom(
                b"mdia",
                &atom(b"minf", &atom(b"stbl", &atom(b"stsd", &stsd_alac))),
            ),
        );
        let mut alac_file = Vec::new();
        alac_file.extend_from_slice(&atom(b"ftyp", b"M4A \0\0\0\0M4A "));
        alac_file.extend_from_slice(&atom(b"moov", &trak_alac));
        let alen = alac_file.len() as u64;
        assert_eq!(
            parse_m4a_reader(&mut Cursor::new(alac_file), alen, false).err(),
            Some(TagParseError::UnsupportedCodec)
        );
    }

    #[test]
    fn flac_with_leading_id3v2_and_streaminfo_and_vorbis_comment() {
        let mut flac = Vec::new();
        // Leading empty ID3v2.3 tag
        flac.extend_from_slice(b"ID3\x03\x00\x00");
        flac.extend_from_slice(&to_syncsafe(4));
        flac.extend_from_slice(&[0; 4]);
        flac.extend_from_slice(b"fLaC");

        // STREAMINFO (non-last): 44100 Hz, 44100 * 10 = 441000 samples => 10_000 ms
        let mut si = [0u8; 34];
        let sr: u32 = 44_100;
        si[10] = (sr >> 12) as u8;
        si[11] = (sr >> 4) as u8;
        si[12] = ((sr & 0x0F) << 4) as u8;
        let samples: u64 = 441_000;
        si[13] = ((samples >> 32) & 0x0F) as u8;
        si[14] = ((samples >> 24) & 0xFF) as u8;
        si[15] = ((samples >> 16) & 0xFF) as u8;
        si[16] = ((samples >> 8) & 0xFF) as u8;
        si[17] = (samples & 0xFF) as u8;
        flac.extend_from_slice(&[0u8, 0, 0, 34]);
        flac.extend_from_slice(&si);

        // VORBIS_COMMENT (last=0x84)
        let mut vc = Vec::new();
        vc.extend_from_slice(&0u32.to_le_bytes()); // vendor
        vc.extend_from_slice(&2u32.to_le_bytes());
        let c1 = b"TITLE=Lossless Song";
        vc.extend_from_slice(&(c1.len() as u32).to_le_bytes());
        vc.extend_from_slice(c1);
        let c2 = b"ARTIST=FLAC Band";
        vc.extend_from_slice(&(c2.len() as u32).to_le_bytes());
        vc.extend_from_slice(c2);
        flac.push(0x84);
        flac.push(((vc.len() >> 16) & 0xFF) as u8);
        flac.push(((vc.len() >> 8) & 0xFF) as u8);
        flac.push((vc.len() & 0xFF) as u8);
        flac.extend_from_slice(&vc);

        let len = flac.len() as u64;
        let (f, _) = parse_flac_reader(&mut Cursor::new(flac), len, false).unwrap();
        assert_eq!(f.title.as_deref(), Some("Lossless Song"));
        assert_eq!(f.artist.as_deref(), Some("FLAC Band"));
        assert_eq!(f.duration_ms, 10_000);
    }

    #[test]
    fn wav_handles_odd_chunk_word_alignment_and_list_info() {
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF\0\0\0\0WAVE");
        // fmt chunk (16 bytes): PCM, 2ch, 44100 Hz, byte_rate = 176400
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&176_400u32.to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        // Odd-sized JUNK chunk (3 bytes + 1 pad byte)
        wav.extend_from_slice(b"JUNK");
        wav.extend_from_slice(&3u32.to_le_bytes());
        wav.extend_from_slice(&[1, 2, 3, 0]);
        // LIST/INFO with odd-sized INAM ("Hi!" = 3 bytes + 1 pad) followed by IART
        let mut info = b"INFO".to_vec();
        info.extend_from_slice(b"INAM");
        info.extend_from_slice(&3u32.to_le_bytes());
        info.extend_from_slice(b"Hi!\0");
        info.extend_from_slice(b"IART");
        info.extend_from_slice(&4u32.to_le_bytes());
        info.extend_from_slice(b"Wave");
        wav.extend_from_slice(b"LIST");
        wav.extend_from_slice(&(info.len() as u32).to_le_bytes());
        wav.extend_from_slice(&info);
        // data chunk: 176400 bytes => 1000 ms
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&176_400u32.to_le_bytes());
        wav.resize(wav.len() + 176_400, 0);

        let len = wav.len() as u64;
        let f = parse_wav_reader(&mut Cursor::new(wav), len).unwrap();
        assert_eq!(f.title.as_deref(), Some("Hi!"));
        assert_eq!(f.artist.as_deref(), Some("Wave"));
        assert_eq!(f.duration_ms, 1000);
    }

    #[test]
    fn ogg_rejects_vorbis_and_multichannel_opus() {
        fn ogg_page(serial: u32, granule: u64, body: &[u8]) -> Vec<u8> {
            let mut p = Vec::new();
            p.extend_from_slice(b"OggS");
            p.extend_from_slice(&[0, 2]);
            p.extend_from_slice(&granule.to_le_bytes());
            p.extend_from_slice(&serial.to_le_bytes());
            p.extend_from_slice(&0u32.to_le_bytes());
            p.extend_from_slice(&0u32.to_le_bytes());
            p.push(1);
            p.push(body.len() as u8);
            p.extend_from_slice(body);
            p
        }

        // Ogg Vorbis rejected
        let vorbis = ogg_page(1, 0, b"\x01vorbis0000000000000000");
        let vlen = vorbis.len() as u64;
        assert_eq!(
            parse_ogg_opus_reader(&mut Cursor::new(vorbis), vlen, false).err(),
            Some(TagParseError::UnsupportedCodec)
        );

        // 5.1 (6-channel) Opus rejected
        let mut opus_51 = b"OpusHead".to_vec();
        opus_51.extend_from_slice(&[1, 6, 0, 0, 0x80, 0xBB, 0, 0, 0, 0, 1]);
        let pg51 = ogg_page(2, 0, &opus_51);
        let len51 = pg51.len() as u64;
        assert_eq!(
            parse_ogg_opus_reader(&mut Cursor::new(pg51), len51, false).err(),
            Some(TagParseError::UnsupportedCodec)
        );
    }

    #[test]
    fn filename_stem_fallback_never_leaks_parent_directory() {
        let (a, t) = parse_filename_stem(Path::new("/home/alice/secret_dir/Artist - Track.mp3"));
        assert_eq!(a, "Artist");
        assert_eq!(t, "Track");
        let (a2, t2) = parse_filename_stem(Path::new("/home/alice/secret_dir/demo_mix.wav"));
        assert_eq!(a2, "");
        assert_eq!(t2, "demo_mix");
    }
}
