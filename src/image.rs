//! Validated multimodal image attachments and strict RFC 4648 base64 encoding.
//!
//! All image inputs are verified by magic bytes (PNG, JPEG, WebP, GIF with
//! positive pixel dimensions), bounded to [`MAX_IMAGE_BYTES`] (5 MiB) per
//! attachment and [`MAX_TOTAL_IMAGE_BYTES`] (20 MiB) across up to
//! [`MAX_IMAGES_PER_PROMPT`] (8) attachments per prompt, hashed over raw bytes
//! for deterministic `request_sha256` identity, and retained only as canonical
//! RFC 4648 base64 (`Arc<str>`) so raw buffers are dropped immediately and
//! cloning across concurrent lanes is `O(1)`.

use crate::error::{Error, Result};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// Maximum decoded raw byte size of a single image attachment (5 MiB).
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;

/// Maximum canonical RFC 4648 base64 string length for [`MAX_IMAGE_BYTES`].
pub const MAX_BASE64_BYTES: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4;

/// Maximum number of image attachments allowed on a single prompt.
pub const MAX_IMAGES_PER_PROMPT: usize = 8;

/// Maximum combined decoded raw byte size across all images on a single prompt (20 MiB).
pub const MAX_TOTAL_IMAGE_BYTES: usize = 20 * 1024 * 1024;

/// Maximum cumulative unique decoded image bytes across an entire workload file (64 MiB).
pub const MAX_WORKLOAD_IMAGE_BYTES: usize = 64 * 1024 * 1024;

const MAX_ERROR_PATH_CHARS: usize = 120;

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Supported raster image media types accepted across all multimodal wires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageMediaType {
    /// Portable Network Graphics (`image/png`).
    Png,
    /// JPEG (`image/jpeg`).
    Jpeg,
    /// WebP (`image/webp`).
    Webp,
    /// Graphics Interchange Format (`image/gif`).
    Gif,
}

impl ImageMediaType {
    /// Canonical IANA MIME type string (`"image/png"`, `"image/jpeg"`,
    /// `"image/webp"`, or `"image/gif"`).
    #[must_use]
    pub const fn as_mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }

    /// Format identifier expected by Amazon Bedrock Converse `ImageBlock.format`
    /// (`"png"`, `"jpeg"`, `"webp"`, or `"gif"`).
    #[must_use]
    pub const fn bedrock_format(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Webp => "webp",
            Self::Gif => "gif",
        }
    }

    /// Detects the image media type from raw file/payload magic bytes and
    /// header dimensions.
    ///
    /// Rejects empty buffers, payloads exceeding [`MAX_IMAGE_BYTES`], SVGs,
    /// non-WebP RIFF containers (`.wav`, `.avi`), `0x0` PNG/GIF headers, and
    /// arbitrary text or binary files.
    #[must_use]
    pub fn detect(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
            return None;
        }
        // PNG: 8-byte signature + 4-byte chunk len + "IHDR" + big-endian u32 width & height > 0
        if bytes.len() >= 24
            && bytes.get(0..8) == Some(b"\x89PNG\r\n\x1a\n".as_slice())
            && bytes.get(12..16) == Some(b"IHDR".as_slice())
        {
            if let Some(&[w0, w1, w2, w3, h0, h1, h2, h3]) = bytes.get(16..24) {
                let width = u32::from_be_bytes([w0, w1, w2, w3]);
                let height = u32::from_be_bytes([h0, h1, h2, h3]);
                if width > 0 && height > 0 {
                    return Some(Self::Png);
                }
            }
            return None;
        }
        // JPEG: SOI + marker prefix (FF D8 FF xx)
        if bytes.len() >= 4 && bytes.get(0..3) == Some(&[0xFF, 0xD8, 0xFF]) {
            return Some(Self::Jpeg);
        }
        // GIF: "GIF87a" or "GIF89a" + little-endian u16 width & height > 0 + trailer/header >= 13 bytes
        if bytes.len() >= 13 && matches!(bytes.get(0..6), Some(b"GIF87a" | b"GIF89a")) {
            if let Some(&[w0, w1, h0, h1]) = bytes.get(6..10) {
                let width = u16::from_le_bytes([w0, w1]);
                let height = u16::from_le_bytes([h0, h1]);
                if width > 0 && height > 0 {
                    return Some(Self::Gif);
                }
            }
            return None;
        }
        // WebP: "RIFF" + 4-byte size + "WEBP" + "VP8" ("VP8 ", "VP8L", or "VP8X")
        if bytes.len() >= 16
            && bytes.get(0..4) == Some(b"RIFF".as_slice())
            && bytes.get(8..12) == Some(b"WEBP".as_slice())
            && bytes.get(12..15) == Some(b"VP8".as_slice())
        {
            return Some(Self::Webp);
        }
        None
    }

    fn from_declared_mime(mime: &str) -> Option<Self> {
        if mime.eq_ignore_ascii_case("image/png") {
            Some(Self::Png)
        } else if mime.eq_ignore_ascii_case("image/jpeg") || mime.eq_ignore_ascii_case("image/jpg")
        {
            Some(Self::Jpeg)
        } else if mime.eq_ignore_ascii_case("image/webp") {
            Some(Self::Webp)
        } else if mime.eq_ignore_ascii_case("image/gif") {
            Some(Self::Gif)
        } else {
            None
        }
    }
}

impl std::fmt::Display for ImageMediaType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_mime())
    }
}

/// Encodes raw bytes as canonical padded RFC 4648 §4 base64.
fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk.first().copied().unwrap_or(0));
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((n >> 18) & 0x3F) as usize] as char);
        out.push(B64_ALPHABET[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_ALPHABET[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_ALPHABET[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

const fn decode_b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Strictly decodes canonical RFC 4648 §4 base64 without whitespace, URL-safe
/// characters, mid-stream padding, or non-zero trailing padding bits.
#[allow(clippy::manual_is_multiple_of)] // MSRV 1.88: usize::is_multiple_of stabilized in 1.89
fn base64_decode_strict(b64: &str) -> std::result::Result<Vec<u8>, &'static str> {
    if b64.is_empty() {
        return Err("base64 payload is empty");
    }
    if b64.len() > MAX_BASE64_BYTES {
        return Err("base64 payload exceeds maximum 5 MiB image limit");
    }
    if b64.len() % 4 != 0 {
        return Err("base64 length must be a multiple of 4");
    }
    let raw = b64.as_bytes();
    let (quads, _) = raw.as_chunks::<4>();
    let num_quads = quads.len();
    let pad = match quads.last() {
        Some(&[_, _, b'=', b'=']) => 2,
        Some(&[_, _, _, b'=']) => 1,
        _ => 0,
    };
    let decoded_len = num_quads * 3 - pad;
    if decoded_len > MAX_IMAGE_BYTES {
        return Err("decoded image exceeds maximum 5 MiB image limit");
    }
    let mut out = Vec::with_capacity(decoded_len);
    for (idx, &[c0, c1, c2, c3]) in quads.iter().enumerate() {
        let (Some(v0), Some(v1)) = (decode_b64_val(c0), decode_b64_val(c1)) else {
            return Err("invalid base64 character or padding");
        };
        let is_last = idx + 1 == num_quads;
        if is_last && c2 == b'=' && c3 == b'=' {
            if (v1 & 0x0F) != 0 {
                return Err("non-canonical base64 padding bits");
            }
            out.push((v0 << 2) | (v1 >> 4));
        } else if is_last && c3 == b'=' {
            let Some(v2) = decode_b64_val(c2) else {
                return Err("invalid base64 character or padding");
            };
            if (v2 & 0x03) != 0 {
                return Err("non-canonical base64 padding bits");
            }
            out.push((v0 << 2) | (v1 >> 4));
            out.push((v1 << 4) | (v2 >> 2));
        } else {
            let (Some(v2), Some(v3)) = (decode_b64_val(c2), decode_b64_val(c3)) else {
                return Err("invalid base64 character or padding");
            };
            out.push((v0 << 2) | (v1 >> 4));
            out.push((v1 << 4) | (v2 >> 2));
            out.push((v2 << 6) | v3);
        }
    }
    Ok(out)
}

fn safe_path_label(raw: &str) -> String {
    crate::util::truncate(
        &crate::util::sanitize_control_chars(raw),
        MAX_ERROR_PATH_CHARS,
    )
}

pub(crate) fn starts_with_data_scheme(s: &str) -> bool {
    s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:"))
}

fn has_rejected_uri_scheme(s: &str) -> bool {
    let trimmed = s.trim_start();
    if let Some((scheme, _)) = trimmed.split_once("://") {
        let mut bytes = scheme.bytes();
        if let Some(first) = bytes.next() {
            if first.is_ascii_alphabetic()
                && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
            {
                return true;
            }
        }
    }
    for prefix in [
        "http:",
        "https:",
        "file:",
        "s3:",
        "gs:",
        "ftp:",
        "ftps:",
        "smb:",
        "blob:",
        "javascript:",
        "vbscript:",
        "about:",
        "ws:",
        "wss:",
    ] {
        if trimmed
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        {
            return true;
        }
    }
    false
}

fn is_unc_or_network_path(raw: &str) -> bool {
    if raw.starts_with("\\\\") || raw.starts_with("//") {
        return true;
    }
    for comp in Path::new(raw).components() {
        if let Component::Prefix(prefix) = comp {
            if !matches!(
                prefix.kind(),
                std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
            ) {
                return true;
            }
        }
    }
    false
}

/// Validated, immutable multimodal image attachment ready for wire serialization.
///
/// Stores only the verified [`ImageMediaType`], canonical RFC 4648 base64
/// payload (`Arc<str>`), 64-character hex SHA-256 of the raw decoded bytes
/// (`Arc<str>`), and decoded byte length. Its [`std::fmt::Debug`] implementation
/// intentionally omits the base64 payload so logs and assertions never dump
/// multi-megabyte strings or inline data URIs.
#[derive(Clone, PartialEq, Eq)]
pub struct ImageAttachment {
    media_type: ImageMediaType,
    base64: Arc<str>,
    sha256: Arc<str>,
    byte_len: usize,
}

impl std::fmt::Debug for ImageAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageAttachment")
            .field("media_type", &self.media_type)
            .field("byte_len", &self.byte_len)
            .field("sha256", &self.sha256)
            .finish()
    }
}

impl ImageAttachment {
    /// Verified image media type (`Png`, `Jpeg`, `Webp`, or `Gif`).
    #[must_use]
    pub const fn media_type(&self) -> ImageMediaType {
        self.media_type
    }

    /// Canonical RFC 4648 base64 payload without a `data:` prefix.
    #[must_use]
    pub fn base64(&self) -> &str {
        &self.base64
    }

    /// Lowercase 64-character hex SHA-256 digest of the raw decoded image bytes.
    #[must_use]
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Raw decoded image size in bytes (`1..=`[`MAX_IMAGE_BYTES`]).
    #[must_use]
    pub const fn byte_len(&self) -> usize {
        self.byte_len
    }

    /// Formats this attachment as a canonical `data:<mime>;base64,<base64>` URI.
    #[must_use]
    pub fn to_data_uri(&self) -> String {
        let mime = self.media_type.as_mime();
        let mut out = String::with_capacity(5 + mime.len() + 8 + self.base64.len());
        out.push_str("data:");
        out.push_str(mime);
        out.push_str(";base64,");
        out.push_str(&self.base64);
        out
    }

    /// Constructs a validated [`ImageAttachment`] from raw image bytes.
    ///
    /// Enforces [`MAX_IMAGE_BYTES`], verifies PNG/JPEG/WebP/GIF magic bytes and
    /// dimensions, computes the raw SHA-256 digest, and encodes canonical base64.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() {
            return Err(Error::Config("image payload is empty".into()));
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(Error::Config(format!(
                "image exceeds maximum size of {}",
                crate::util::format_byte_limit(MAX_IMAGE_BYTES as u64)
            )));
        }
        let Some(media_type) = ImageMediaType::detect(bytes) else {
            return Err(Error::Config(
                "unsupported or corrupt image format (expected PNG, JPEG, WebP, or GIF with positive dimensions)"
                    .into(),
            ));
        };
        let sha256: Arc<str> = Arc::from(crate::provider::sha256_hex(bytes));
        let base64: Arc<str> = Arc::from(base64_encode(bytes));
        Ok(Self {
            media_type,
            base64,
            sha256,
            byte_len: bytes.len(),
        })
    }

    /// Parses and validates an inline `data:image/<png|jpeg|webp|gif>;base64,<b64>` URI.
    ///
    /// Performs zero filesystem or network I/O, requires strict canonical RFC 4648
    /// base64, requires the declared MIME type (`image/jpg` normalized to
    /// `image/jpeg`) to match the detected magic bytes, and never echoes the raw
    /// `uri` in error messages.
    pub fn from_data_uri(uri: &str) -> Result<Self> {
        let total_len = uri.len();
        let make_err =
            |reason: &str| Error::Config(format!("inline data URI ({total_len} bytes): {reason}"));

        let Some(rest) = uri.get(5..).filter(|_| starts_with_data_scheme(uri)) else {
            return Err(make_err(
                "must start with 'data:image/<png|jpeg|webp|gif>;base64,'",
            ));
        };
        let Some((header, b64)) = rest.split_once(',') else {
            return Err(make_err("missing ';base64,' separator"));
        };
        let Some(mime_raw) = header.len().checked_sub(7).and_then(|idx| {
            let (m, suffix) = header.split_at(idx);
            suffix.eq_ignore_ascii_case(";base64").then_some(m)
        }) else {
            return Err(make_err("must declare ';base64,' encoding"));
        };
        let Some(declared) = ImageMediaType::from_declared_mime(mime_raw) else {
            return Err(make_err(
                "unsupported media type (expected image/png, image/jpeg, image/webp, or image/gif)",
            ));
        };
        let decoded = base64_decode_strict(b64).map_err(make_err)?;
        let Some(detected) = ImageMediaType::detect(&decoded) else {
            return Err(make_err(
                "magic bytes do not match a valid PNG, JPEG, WebP, or GIF image",
            ));
        };
        if detected != declared {
            return Err(Error::Config(format!(
                "inline data URI ({total_len} bytes): declared media type '{}' does not match detected '{}' magic bytes",
                declared.as_mime(),
                detected.as_mime()
            )));
        }
        let byte_len = decoded.len();
        let sha256: Arc<str> = Arc::from(crate::provider::sha256_hex(&decoded));
        drop(decoded);
        let base64: Arc<str> = Arc::from(b64);
        Ok(Self {
            media_type: detected,
            base64,
            sha256,
            byte_len,
        })
    }

    /// Parses a CLI `--image` value: either an inline `data:` URI or a bounded
    /// local regular file path.
    ///
    /// Rejects remote/scheme URIs (`http://`, `https://`, `file://`, `s3://`,
    /// `gs://`, `ftp://`, `blob:`, `javascript:`) and Windows UNC/SMB network
    /// paths (`\\server\share`, `//server/share`).
    pub fn from_cli_arg(arg: &str) -> Result<Self> {
        if starts_with_data_scheme(arg) {
            return Self::from_data_uri(arg);
        }
        let label = safe_path_label(arg);
        if arg.trim().is_empty() || arg.contains('\0') {
            return Err(Error::Config("image path must not be empty".into()));
        }
        if has_rejected_uri_scheme(arg) {
            return Err(Error::Config(format!(
                "image '{label}': URI schemes are not supported (pass a local file path or a 'data:image/...;base64,...' URI)"
            )));
        }
        if is_unc_or_network_path(arg) {
            return Err(Error::Config(format!(
                "image '{label}': UNC and network share paths are not permitted"
            )));
        }
        let bytes =
            crate::util::read_regular_bytes_bounded(Path::new(arg), MAX_IMAGE_BYTES, "image")
                .map_err(|e| sanitize_file_read_error(e, &label))?;
        Self::from_bytes(&bytes)
            .map_err(|e| Error::Config(format!("image '{label}': {}", strip_config_prefix(&e))))
    }

    /// Loads an image referenced by a relative path inside a workload directory.
    ///
    /// Rejects `data:` URIs (use [`Self::from_data_uri`]), URI schemes, absolute
    /// paths, Windows drive/UNC prefixes, `..` traversal components, symlinks
    /// escaping `canonical_root`, non-regular files, and files exceeding
    /// [`MAX_IMAGE_BYTES`].
    pub fn from_workload_path(raw: &str, canonical_root: &Path) -> Result<Self> {
        let root = std::fs::canonicalize(canonical_root).map_err(|e| {
            Error::Config(format!(
                "resolving workload directory '{}': {}",
                safe_path_label(&canonical_root.to_string_lossy()),
                e.kind()
            ))
        })?;
        let target = resolve_workload_image_path(raw, &root)?;
        load_canonical_workload_image(&target, raw)
    }
}

fn strip_config_prefix(err: &Error) -> String {
    match err {
        Error::Config(msg) => msg.clone(),
        other => other.to_string(),
    }
}

fn sanitize_file_read_error(err: Error, label: &str) -> Error {
    match err {
        Error::Io(io) => Error::Config(format!("reading image '{label}': {io}")),
        Error::Config(msg) => {
            if msg.contains("must be a regular file") {
                Error::Config(format!("image '{label}' must be a regular file"))
            } else if msg.contains("exceeds maximum size") {
                Error::Config(format!(
                    "image '{label}' exceeds maximum size of {}",
                    crate::util::format_byte_limit(MAX_IMAGE_BYTES as u64)
                ))
            } else {
                Error::Config(format!(
                    "image '{label}': {}",
                    crate::util::truncate(&crate::util::sanitize_control_chars(&msg), 200)
                ))
            }
        }
        other => other,
    }
}

/// Validates a relative workload image path against `canonical_root` (which MUST
/// already be canonicalized via [`std::fs::canonicalize`]) and returns the
/// canonicalized target [`PathBuf`] guaranteed to reside within `canonical_root`.
pub(crate) fn resolve_workload_image_path(raw: &str, canonical_root: &Path) -> Result<PathBuf> {
    if starts_with_data_scheme(raw) {
        return Err(Error::Config(format!(
            "inline data URI ({} bytes) must be parsed via ImageAttachment::from_data_uri",
            raw.len()
        )));
    }
    let label = safe_path_label(raw);
    if raw.trim().is_empty() || raw.contains('\0') {
        return Err(Error::Config(
            "workload image path must not be empty".into(),
        ));
    }
    if has_rejected_uri_scheme(raw) {
        return Err(Error::Config(format!(
            "workload image '{label}': URI schemes are not supported"
        )));
    }
    if is_unc_or_network_path(raw) || raw.starts_with('/') || raw.starts_with('\\') {
        return Err(Error::Config(format!(
            "workload image '{label}': absolute and UNC paths are not permitted"
        )));
    }
    for seg in raw.split(['/', '\\']) {
        if seg == ".." || (seg.len() >= 2 && seg.as_bytes().get(1) == Some(&b':')) {
            return Err(Error::Config(format!(
                "workload image '{label}': parent-directory ('..') and drive prefixes are not permitted"
            )));
        }
    }
    let rel = Path::new(raw);
    if rel.is_absolute() {
        return Err(Error::Config(format!(
            "workload image '{label}': absolute paths are not permitted"
        )));
    }
    let mut saw_normal = false;
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => saw_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(Error::Config(format!(
                    "workload image '{label}': path must be relative to the workload directory without '..'"
                )));
            }
        }
    }
    if !saw_normal {
        return Err(Error::Config(format!(
            "workload image '{label}': path must name a file"
        )));
    }

    let joined = canonical_root.join(rel);
    let target = std::fs::canonicalize(&joined).map_err(|e| {
        Error::Config(format!(
            "reading workload image '{label}': {}",
            io_error_summary(&e)
        ))
    })?;
    if !target.starts_with(canonical_root) {
        return Err(Error::Config(format!(
            "workload image '{label}' escapes the workload directory"
        )));
    }
    Ok(target)
}

fn io_error_summary(err: &std::io::Error) -> &'static str {
    match err.kind() {
        std::io::ErrorKind::NotFound => "file not found",
        std::io::ErrorKind::PermissionDenied => "permission denied",
        _ => "I/O error",
    }
}

/// Reads and validates a pre-canonicalized workload image path, using
/// `O_NONBLOCK | O_NOFOLLOW` on Unix to block TOCTOU symlink swaps and FIFOs.
pub(crate) fn load_canonical_workload_image(
    canonical_target: &Path,
    raw_label: &str,
) -> Result<ImageAttachment> {
    use std::io::Read as _;

    let label = safe_path_label(raw_label);
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(canonical_target)
            .map_err(|e| {
                Error::Config(format!(
                    "reading workload image '{label}': {}",
                    io_error_summary(&e)
                ))
            })?
    };
    #[cfg(not(unix))]
    let file = {
        let sym_meta = std::fs::symlink_metadata(canonical_target).map_err(|e| {
            Error::Config(format!(
                "reading workload image '{label}': {}",
                io_error_summary(&e)
            ))
        })?;
        if sym_meta.file_type().is_symlink() || !sym_meta.is_file() {
            return Err(Error::Config(format!(
                "workload image '{label}' must be a regular file"
            )));
        }
        std::fs::File::open(canonical_target).map_err(|e| {
            Error::Config(format!(
                "reading workload image '{label}': {}",
                io_error_summary(&e)
            ))
        })?
    };

    let fmeta = file.metadata().map_err(|e| {
        Error::Config(format!(
            "reading workload image '{label}': {}",
            io_error_summary(&e)
        ))
    })?;
    if !fmeta.is_file() {
        return Err(Error::Config(format!(
            "workload image '{label}' must be a regular file"
        )));
    }
    let limit = MAX_IMAGE_BYTES as u64;
    if fmeta.len() > limit {
        return Err(Error::Config(format!(
            "workload image '{label}' exceeds maximum size of {}",
            crate::util::format_byte_limit(limit)
        )));
    }
    let initial_cap = usize::try_from(fmeta.len())
        .unwrap_or(0)
        .min(MAX_IMAGE_BYTES)
        .min(64 * 1024);
    let mut buf = Vec::with_capacity(initial_cap);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| {
            Error::Config(format!(
                "reading workload image '{label}': {}",
                io_error_summary(&e)
            ))
        })?;
    if (buf.len() as u64) > limit {
        return Err(Error::Config(format!(
            "workload image '{label}' exceeds maximum size of {}",
            crate::util::format_byte_limit(limit)
        )));
    }
    ImageAttachment::from_bytes(&buf).map_err(|e| {
        Error::Config(format!(
            "workload image '{label}': {}",
            strip_config_prefix(&e)
        ))
    })
}

/// Validates per-prompt image attachment limits ([`MAX_IMAGES_PER_PROMPT`] and
/// [`MAX_TOTAL_IMAGE_BYTES`]).
pub fn validate_prompt_images(images: &[ImageAttachment]) -> Result<()> {
    if images.len() > MAX_IMAGES_PER_PROMPT {
        return Err(Error::Config(format!(
            "prompt attaches {} images (maximum {MAX_IMAGES_PER_PROMPT})",
            images.len()
        )));
    }
    let mut total_bytes: usize = 0;
    for img in images {
        if img.byte_len() > MAX_IMAGE_BYTES {
            return Err(Error::Config(format!(
                "image exceeds maximum size of {}",
                crate::util::format_byte_limit(MAX_IMAGE_BYTES as u64)
            )));
        }
        total_bytes = total_bytes.saturating_add(img.byte_len());
    }
    if total_bytes > MAX_TOTAL_IMAGE_BYTES {
        return Err(Error::Config(format!(
            "prompt images total {total_bytes} bytes, exceeding maximum of {}",
            crate::util::format_byte_limit(MAX_TOTAL_IMAGE_BYTES as u64)
        )));
    }
    Ok(())
}

impl serde::Serialize for ImageAttachment {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_data_uri())
    }
}

impl<'de> serde::Deserialize<'de> for ImageAttachment {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct DataUriVisitor;

        impl serde::de::Visitor<'_> for DataUriVisitor {
            type Value = ImageAttachment;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a canonical data:image/<png|jpeg|webp|gif>;base64,... string")
            }

            fn visit_str<E>(self, v: &str) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                ImageAttachment::from_data_uri(v).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(DataUriVisitor)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn tiny_png() -> Vec<u8> {
        // Minimal 1x1 RGB PNG header + IHDR + IEND (37 bytes, valid header & dimensions > 0)
        vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, // signature
            0x00, 0x00, 0x00, 0x0D, // IHDR length = 13
            b'I', b'H', b'D', b'R', // "IHDR"
            0x00, 0x00, 0x00, 0x01, // width = 1
            0x00, 0x00, 0x00, 0x01, // height = 1
            0x08, 0x02, 0x00, 0x00, 0x00, // bit depth, color type, etc.
            0x90, 0x77, 0x53, 0xDE, // CRC
            0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D',
        ]
    }

    fn tiny_jpeg() -> Vec<u8> {
        vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0xFF, 0xD9,
        ]
    }

    fn tiny_gif() -> Vec<u8> {
        // GIF89a 2x3 + trailer (>= 13 bytes)
        vec![
            b'G', b'I', b'F', b'8', b'9', b'a', // magic
            0x02, 0x00, // width = 2 (LE)
            0x03, 0x00, // height = 3 (LE)
            0x00, 0x00, 0x00, // flags, bg, aspect
            0x3B, // trailer
        ]
    }

    fn tiny_webp() -> Vec<u8> {
        vec![
            b'R', b'I', b'F', b'F', // RIFF
            0x14, 0x00, 0x00, 0x00, // size
            b'W', b'E', b'B', b'P', // WEBP
            b'V', b'P', b'8', b'L', // VP8L lossless chunk
            0x00, 0x00, 0x00, 0x00,
        ]
    }

    #[test]
    fn detect_accepts_valid_formats_and_rejects_svg_riff_zero_dims_and_text() {
        assert_eq!(
            ImageMediaType::detect(&tiny_png()),
            Some(ImageMediaType::Png)
        );
        assert_eq!(
            ImageMediaType::detect(&tiny_jpeg()),
            Some(ImageMediaType::Jpeg)
        );
        assert_eq!(
            ImageMediaType::detect(&tiny_gif()),
            Some(ImageMediaType::Gif)
        );
        assert_eq!(
            ImageMediaType::detect(&tiny_webp()),
            Some(ImageMediaType::Webp)
        );

        // GIF87a also accepted
        let mut gif87 = tiny_gif();
        gif87[4] = b'7';
        assert_eq!(ImageMediaType::detect(&gif87), Some(ImageMediaType::Gif));

        // 0x0 PNG and Wx0 PNG rejected
        let mut zero_w_png = tiny_png();
        zero_w_png[16..20].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(ImageMediaType::detect(&zero_w_png), None);

        let mut zero_h_png = tiny_png();
        zero_h_png[20..24].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(ImageMediaType::detect(&zero_h_png), None);

        // 0x0 GIF rejected
        let mut zero_gif = tiny_gif();
        zero_gif[6..8].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(ImageMediaType::detect(&zero_gif), None);

        // SVG, WAV RIFF, AVI RIFF, text, empty, truncated, oversized rejected
        assert_eq!(ImageMediaType::detect(b""), None);
        assert_eq!(
            ImageMediaType::detect(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"),
            None
        );
        assert_eq!(
            ImageMediaType::detect(b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00"),
            None
        );
        assert_eq!(
            ImageMediaType::detect(b"RIFF\x24\x00\x00\x00AVI LIST\x10\x00\x00\x00"),
            None
        );
        assert_eq!(
            ImageMediaType::detect(b"MOCK_ENV_TOKEN=llmrace-sentinel-value"),
            None
        );
        assert_eq!(ImageMediaType::detect(&tiny_png()[..23]), None);
        assert_eq!(ImageMediaType::detect(&[0xFF, 0xD8, 0xFF]), None);

        let mut oversized = vec![0u8; MAX_IMAGE_BYTES + 1];
        oversized[..24].copy_from_slice(&tiny_png()[..24]);
        assert_eq!(ImageMediaType::detect(&oversized), None);
        assert!(ImageAttachment::from_bytes(&oversized).is_err());
    }

    #[test]
    fn strict_base64_roundtrips_and_rejects_non_canonical_padding_and_whitespace() {
        for len in 1..=32 {
            let sample: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let encoded = base64_encode(&sample);
            let decoded = base64_decode_strict(&encoded).unwrap();
            assert_eq!(decoded, sample);
        }

        // Empty and bad lengths rejected
        assert!(base64_decode_strict("").is_err());
        assert!(base64_decode_strict("A").is_err());
        assert!(base64_decode_strict("AB").is_err());
        assert!(base64_decode_strict("ABC").is_err());

        // Whitespace, URL-safe, mid-string '=', '===', '====', 'XX=Y' rejected
        assert!(base64_decode_strict("QUJD\n").is_err());
        assert!(base64_decode_strict("QU JD").is_err());
        assert!(base64_decode_strict("ab-d").is_err());
        assert!(base64_decode_strict("ab_d").is_err());
        assert!(base64_decode_strict("QQ==QUJD").is_err());
        assert!(base64_decode_strict("Q===").is_err());
        assert!(base64_decode_strict("====").is_err());
        assert!(base64_decode_strict("QQ=A").is_err());

        // Non-canonical non-zero padding bits rejected:
        // For 1 byte 0x00 -> canonical is "AA==" (v0=0, v1=0). "AB==" has v1=1 (low 4 bits != 0)!
        assert_eq!(base64_decode_strict("AA==").unwrap(), vec![0x00]);
        assert!(
            base64_decode_strict("AB==").is_err(),
            "XX== with non-zero low 4 bits in v1 must fail"
        );
        // For 2 bytes [0x00, 0x00] -> canonical is "AAA=" (v2=0). "AAB=" has v2=1 (low 2 bits != 0)!
        assert_eq!(base64_decode_strict("AAA=").unwrap(), vec![0x00, 0x00]);
        assert!(
            base64_decode_strict("AAB=").is_err(),
            "XXX= with non-zero low 2 bits in v2 must fail"
        );
    }

    #[test]
    fn data_uri_verifies_mime_match_normalizes_jpg_and_redacts_debug_and_errors() {
        let png = ImageAttachment::from_bytes(&tiny_png()).unwrap();
        let sentinel_b64 = png.base64().to_string();

        // Debug MUST NOT contain raw base64
        let dbg = format!("{png:?}");
        assert!(!dbg.contains(&sentinel_b64), "Debug leaked base64: {dbg}");
        assert!(dbg.contains("Png"), "{dbg}");
        assert!(dbg.contains(png.sha256()), "{dbg}");

        // Roundtrip through data URI & serde
        let uri = png.to_data_uri();
        let parsed = ImageAttachment::from_data_uri(&uri).unwrap();
        assert_eq!(parsed, png);
        let json = serde_json::to_string(&png).unwrap();
        let deser: ImageAttachment = serde_json::from_str(&json).unwrap();
        assert_eq!(deser, png);

        // Mixed-case DATA:IMAGE/JPG;BASE64,... normalizes to image/jpeg
        let jpg_b64 = base64_encode(&tiny_jpeg());
        let mixed_uri = format!("DATA:IMAGE/JPG;BASE64,{jpg_b64}");
        let jpg = ImageAttachment::from_data_uri(&mixed_uri).unwrap();
        assert_eq!(jpg.media_type(), ImageMediaType::Jpeg);
        assert!(jpg.to_data_uri().starts_with("data:image/jpeg;base64,"));

        // Declared MIME != magic bytes rejected
        let mismatch_uri = format!("data:image/jpeg;base64,{sentinel_b64}");
        let mismatch_err = ImageAttachment::from_data_uri(&mismatch_uri)
            .unwrap_err()
            .to_string();
        assert!(
            mismatch_err.contains("does not match detected"),
            "{mismatch_err}"
        );
        assert!(!mismatch_err.contains(&sentinel_b64), "{mismatch_err}");

        // Sentinel string fed to from_data_uri or serde Deserialize NEVER echoes sentinel
        let sentinel = "llmrace-test-sentinel-value-99887766";
        let err1 = ImageAttachment::from_data_uri(sentinel)
            .unwrap_err()
            .to_string();
        assert!(!err1.contains(sentinel), "{err1}");
        let bad_data_sentinel = format!("data:image/png;base64,{sentinel}");
        let err2 = ImageAttachment::from_data_uri(&bad_data_sentinel)
            .unwrap_err()
            .to_string();
        assert!(!err2.contains(sentinel), "{err2}");
        let serde_err = serde_json::from_str::<ImageAttachment>(&format!("\"{sentinel}\""))
            .unwrap_err()
            .to_string();
        assert!(!serde_err.contains(sentinel), "{serde_err}");
    }

    #[test]
    fn cli_and_workload_paths_enforce_schemes_unc_traversal_symlinks_and_caps() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir().join(format!(
            "llmrace-image-unit-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&base);
        let work_dir = base.join("work");
        let outside_dir = base.join("outside");
        std::fs::create_dir_all(&work_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        let inside_png = work_dir.join("ok.png");
        std::fs::write(&inside_png, tiny_png()).unwrap();
        let outside_png = outside_dir.join("outside.png");
        std::fs::write(&outside_png, tiny_png()).unwrap();

        // Valid CLI file & valid workload relative path produce identical sha256
        let a = ImageAttachment::from_cli_arg(inside_png.to_str().unwrap()).unwrap();
        let b = ImageAttachment::from_workload_path("ok.png", &work_dir).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.sha256(), b.sha256());

        // Reject URI schemes & UNC paths on CLI and workload
        for bad in [
            "http://example.com/a.png",
            "HTTPS://example.com/a.png",
            "file:///etc/passwd",
            "FILE:/etc/passwd",
            "s3://bucket/a.png",
            "gs://bucket/a.png",
            "ftp://host/a.png",
            "blob:https://example.com/123",
            "javascript:alert(1)",
            "\\\\evil-smb\\share\\a.png",
            "//evil-smb/share/a.png",
        ] {
            assert!(
                ImageAttachment::from_cli_arg(bad).is_err(),
                "CLI must reject '{bad}'"
            );
            assert!(
                ImageAttachment::from_workload_path(bad, &work_dir).is_err(),
                "workload must reject '{bad}'"
            );
        }

        // Overlong path in CLI error is truncated to <= 120 chars
        let huge_segment = "x".repeat(250);
        let err_msg = ImageAttachment::from_cli_arg(&huge_segment)
            .unwrap_err()
            .to_string();
        assert!(!err_msg.contains(&huge_segment), "{err_msg}");

        // Workload path rejects absolute paths, '..', backslash '..', and data:
        assert!(
            ImageAttachment::from_workload_path(inside_png.to_str().unwrap(), &work_dir).is_err()
        );
        assert!(ImageAttachment::from_workload_path("../outside/outside.png", &work_dir).is_err());
        assert!(
            ImageAttachment::from_workload_path("sub/../../outside/outside.png", &work_dir)
                .is_err()
        );
        assert!(
            ImageAttachment::from_workload_path("..\\outside\\outside.png", &work_dir).is_err()
        );
        assert!(ImageAttachment::from_workload_path(&a.to_data_uri(), &work_dir).is_err());

        // Unix symlink escape outside work_dir is blocked!
        #[cfg(unix)]
        {
            let link = work_dir.join("escape.png");
            std::os::unix::fs::symlink(&outside_png, &link).unwrap();
            let sym_err = ImageAttachment::from_workload_path("escape.png", &work_dir)
                .unwrap_err()
                .to_string();
            assert!(
                sym_err.contains("escapes the workload directory"),
                "{sym_err}"
            );
            assert!(
                !sym_err.contains("outside"),
                "must not leak resolved external target path: {sym_err}"
            );
        }

        // Prompt count & byte limits
        let eight: Vec<ImageAttachment> = (0..MAX_IMAGES_PER_PROMPT).map(|_| a.clone()).collect();
        assert!(validate_prompt_images(&eight).is_ok());
        let nine: Vec<ImageAttachment> = (0..=MAX_IMAGES_PER_PROMPT).map(|_| a.clone()).collect();
        assert!(validate_prompt_images(&nine).is_err());

        // 5 images * (4 MiB + 100 bytes) > 20 MiB total cap
        let mut four_mib = vec![0u8; 4 * 1024 * 1024 + 100];
        four_mib[..4].copy_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0]);
        let big = ImageAttachment::from_bytes(&four_mib).unwrap();
        let five_big = vec![big; 5];
        assert!(validate_prompt_images(&five_big).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }
}
