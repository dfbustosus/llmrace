//! Shared utility functions used across modules.

/// Escapes the HTML-significant characters in `s`.
///
/// Provider names, models and prompts are user input and are interpolated
/// into HTML reports; without escaping a model id like `<script>` would be
/// stored XSS in a shared report.
#[must_use]
pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Escapes XML-significant characters and strips characters illegal in XML 1.0.
///
/// XML 1.0 forbids control characters below `U+0020` other than `\t`, `\n`,
/// and `\r`, as well as the non-characters `U+FFFE` and `U+FFFF`.
#[must_use]
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if (c < '\u{20}' && !matches!(c, '\t' | '\n' | '\r'))
            || matches!(c, '\u{FFFE}' | '\u{FFFF}')
        {
            continue;
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Redacts userinfo, path, query string, and fragment from a URL for safe
/// logging and error messages.
///
/// Valid URLs with a host are formatted as `scheme://host[:port]/…`; unparseable
/// or hostless values return `"[redacted-url]"`.
#[must_use]
pub fn redact_url(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(parsed) => match parsed.host_str() {
            Some(host) => match parsed.port() {
                Some(port) => format!("{}://{host}:{port}/\u{2026}", parsed.scheme()),
                None => format!("{}://{host}/\u{2026}", parsed.scheme()),
            },
            None => "[redacted-url]".to_string(),
        },
        Err(_) => "[redacted-url]".to_string(),
    }
}

/// Escapes a value for safe interpolation into a Markdown table cell.
///
/// Replaces `\r`/`\n` with spaces, strips remaining control characters, and
/// escapes `\`, `|`, `` ` ``, `<`, and `>`. The backslash is escaped first so
/// an input such as `\|` cannot cancel the pipe escape and split the cell.
#[must_use]
pub fn md_escape_cell(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\r' | '\n' => out.push(' '),
            c if is_forbidden_display_char(c) => {}
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '`' => out.push_str("\\`"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Formats `s` as a CommonMark/GFM inline code span that cannot be broken out
/// of by embedded backticks (CommonMark §6.1).
///
/// Replaces `\r`/`\n`/`\t` with spaces, strips all other control characters,
/// escapes `|` as `\|` when `in_table` is `true`, and wraps the result in a
/// backtick fence strictly longer than the longest consecutive backtick run in
/// the sanitized text (with space padding when leading/trailing backticks or
/// spaces would otherwise be stripped).
#[must_use]
pub(crate) fn md_code_span(s: &str, in_table: bool) -> String {
    let mut inner = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\r' | '\n' | '\t' => inner.push(' '),
            c if c.is_control() => {}
            '|' if in_table => inner.push_str("\\|"),
            _ => inner.push(c),
        }
    }
    if inner.is_empty() {
        return String::new();
    }
    let mut max_run = 0usize;
    let mut cur_run = 0usize;
    for b in inner.bytes() {
        if b == b'`' {
            cur_run += 1;
            if cur_run > max_run {
                max_run = cur_run;
            }
        } else {
            cur_run = 0;
        }
    }
    let fence = "`".repeat(max_run + 1);
    let needs_pad = inner.starts_with('`')
        || inner.ends_with('`')
        || (inner.starts_with(' ') && inner.ends_with(' ') && inner.chars().any(|c| c != ' '));
    if needs_pad {
        format!("{fence} {inner} {fence}")
    } else {
        format!("{fence}{inner}{fence}")
    }
}

/// Sanitizes untrusted text for terminal display by replacing `\r`, `\n`, and
/// `\t` with spaces and dropping all other control characters (such as ANSI
/// escape sequences' `\x1b` and bell `\x07`) and Unicode BiDi formatting
/// controls that could reorder or spoof neighbouring columns.
#[must_use]
pub fn sanitize_control_chars(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\r' | '\n' | '\t' => out.push(' '),
            c if is_forbidden_display_char(c) => {}
            _ => out.push(c),
        }
    }
    out
}

/// Returns `true` for control characters, Unicode BiDi formatting controls,
/// line/paragraph separators, BOM, and non-characters that should never appear
/// inside identifiers or keys.
pub(crate) fn is_forbidden_display_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
                | '\u{FFFE}'
                | '\u{FFFF}'
        )
}

/// Formats a TOML parse error using only the parser message and optional
/// `(line, col)` position — never echoing raw source-line snippets that might
/// sit adjacent to static credentials or secrets in the input file.
pub(crate) fn format_toml_error(raw: &str, err: &toml::de::Error) -> String {
    let msg = sanitize_control_chars(err.message());
    if let Some(span) = err.span() {
        let mut end = span.start.min(raw.len());
        while end > 0 && !raw.is_char_boundary(end) {
            end -= 1;
        }
        let prefix = &raw[..end];
        let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
        let col = prefix
            .rsplit_once('\n')
            .map_or(prefix.chars().count(), |(_, tail)| tail.chars().count())
            + 1;
        format!("{msg} (line {line}, col {col})")
    } else {
        msg
    }
}

struct F64Visitor;

impl<'de> serde::de::Visitor<'de> for F64Visitor {
    type Value = f64;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a finite number")
    }

    fn visit_f64<E>(self, v: f64) -> std::result::Result<Self::Value, E> {
        Ok(v)
    }

    fn visit_i64<E>(self, v: i64) -> std::result::Result<Self::Value, E> {
        Ok(v as f64)
    }

    fn visit_u64<E>(self, v: u64) -> std::result::Result<Self::Value, E> {
        Ok(v as f64)
    }

    fn visit_str<E>(self, _v: &str) -> std::result::Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Err(E::custom("expected a number, got string"))
    }

    fn visit_bool<E>(self, _v: bool) -> std::result::Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Err(E::custom("expected a number, got boolean"))
    }

    fn visit_seq<A>(self, _seq: A) -> std::result::Result<Self::Value, A::Error>
    where
        A: serde::de::SeqAccess<'de>,
    {
        Err(serde::de::Error::custom("expected a number, got sequence"))
    }

    fn visit_map<A>(self, _map: A) -> std::result::Result<Self::Value, A::Error>
    where
        A: serde::de::MapAccess<'de>,
    {
        Err(serde::de::Error::custom("expected a number, got map"))
    }

    fn visit_bytes<E>(self, _v: &[u8]) -> std::result::Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Err(E::custom("expected a number, got bytes"))
    }
}

/// Deserializes a required `f64` from floating-point or integer tokens,
/// rejecting strings, booleans, and composite values without echoing their
/// raw payloads in error messages.
pub(crate) fn de_f64<'de, D>(deserializer: D) -> std::result::Result<f64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserializer.deserialize_any(F64Visitor)
}

/// Deserializes an optional `f64` from floating-point or integer tokens (and
/// `null` in formats such as JSON), rejecting strings and booleans without
/// echoing raw string payloads in error messages.
///
/// Accepts integer literals (e.g. `500` -> `500.0`) in both TOML and JSON so
/// config files and CLI/MCP JSON inputs do not require trailing `.0`.
/// Non-finite floats (`nan`/`inf` in TOML) are accepted as parsed so domain
/// validators can reject them with descriptive error messages.
pub(crate) fn de_opt_f64<'de, D>(deserializer: D) -> std::result::Result<Option<f64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct OptF64Visitor;

    impl<'de> serde::de::Visitor<'de> for OptF64Visitor {
        type Value = Option<f64>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a number or null")
        }

        fn visit_f64<E>(self, v: f64) -> std::result::Result<Self::Value, E> {
            Ok(Some(v))
        }

        fn visit_i64<E>(self, v: i64) -> std::result::Result<Self::Value, E> {
            Ok(Some(v as f64))
        }

        fn visit_u64<E>(self, v: u64) -> std::result::Result<Self::Value, E> {
            Ok(Some(v as f64))
        }

        fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D>(self, deserializer: D) -> std::result::Result<Self::Value, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            deserializer.deserialize_any(F64Visitor).map(Some)
        }

        fn visit_str<E>(self, _v: &str) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Err(E::custom("expected a number or null, got string"))
        }

        fn visit_bool<E>(self, _v: bool) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Err(E::custom("expected a number or null, got boolean"))
        }

        fn visit_seq<A>(self, _seq: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: serde::de::SeqAccess<'de>,
        {
            Err(serde::de::Error::custom(
                "expected a number or null, got sequence",
            ))
        }

        fn visit_map<A>(self, _map: A) -> std::result::Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            Err(serde::de::Error::custom(
                "expected a number or null, got map",
            ))
        }

        fn visit_bytes<E>(self, _v: &[u8]) -> std::result::Result<Self::Value, E>
        where
            E: serde::de::Error,
        {
            Err(E::custom("expected a number or null, got bytes"))
        }
    }

    deserializer.deserialize_option(OptF64Visitor)
}

/// Returns the longest UTF-8 prefix of `s` whose byte length is at most
/// `max_bytes`.
pub(crate) fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn append_capped(buf: &mut Vec<u8>, chunk: &[u8], max_bytes: usize) -> bool {
    let remaining = max_bytes.saturating_sub(buf.len());
    let take = chunk.len().min(remaining);
    if let Some(slice) = chunk.get(..take) {
        buf.extend_from_slice(slice);
    }
    chunk.len() >= remaining
}

/// Streams an HTTP response body up to `max_bytes`, stopping early so
/// unbounded or hostile responses cannot exhaust memory.
pub(crate) async fn read_body_capped(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> std::result::Result<String, reqwest::Error> {
    let mut buf = Vec::with_capacity(max_bytes.min(8 * 1024));
    while buf.len() < max_bytes {
        let Some(chunk) = resp.chunk().await? else {
            break;
        };
        if append_capped(&mut buf, &chunk, max_bytes) {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[allow(clippy::manual_is_multiple_of)]
pub(crate) fn format_byte_limit(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    const KIB: u64 = 1024;
    if bytes >= MIB && bytes % MIB == 0 {
        format!("{} MiB ({bytes} bytes)", bytes / MIB)
    } else if bytes >= KIB && bytes % KIB == 0 {
        format!("{} KiB ({bytes} bytes)", bytes / KIB)
    } else {
        format!("{bytes} bytes")
    }
}

/// Reads UTF-8 text from `reader`, failing if the stream exceeds `max_bytes`
/// or contains invalid UTF-8.
///
/// Pre-allocates at most 64 KiB so a large `max_bytes` cap never causes an
/// upfront memory spike, and reads at most `max_bytes + 1` bytes so unbounded
/// streams (such as stdin pipes) cannot exhaust memory.
pub fn read_utf8_bounded<R: std::io::Read>(
    reader: R,
    max_bytes: u64,
    label: &str,
) -> crate::error::Result<String> {
    use std::io::Read as _;

    let initial_cap = usize::try_from(max_bytes)
        .unwrap_or(usize::MAX)
        .min(64 * 1024);
    let mut buf = Vec::with_capacity(initial_cap);
    reader
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)?;
    if (buf.len() as u64) > max_bytes {
        return Err(crate::error::Error::Config(format!(
            "{label} exceeds maximum size of {}",
            format_byte_limit(max_bytes)
        )));
    }
    String::from_utf8(buf)
        .map_err(|e| crate::error::Error::Config(format!("{label} is not valid UTF-8: {e}")))
}

/// Reads raw bytes from a regular file on disk with a hard `max_bytes` cap.
///
/// On Unix, opens the path with `O_NONBLOCK` before checking `fstat`
/// (`File::metadata`) so POSIX FIFOs, devices, sockets, and directories are
/// rejected without blocking or TOCTOU races while symlinks to regular files
/// remain supported. Missing files return [`crate::error::Error::Io`] with
/// [`std::io::ErrorKind::NotFound`].
pub fn read_regular_bytes_bounded(
    path: &std::path::Path,
    max_bytes: usize,
    label: &str,
) -> crate::error::Result<Vec<u8>> {
    use std::io::Read as _;

    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?
    };
    #[cfg(not(unix))]
    let file = {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            return Err(crate::error::Error::Config(format!(
                "{label} '{}' must be a regular file",
                path.display()
            )));
        }
        std::fs::File::open(path)?
    };

    let fmeta = file.metadata()?;
    if !fmeta.is_file() {
        return Err(crate::error::Error::Config(format!(
            "{label} '{}' must be a regular file",
            path.display()
        )));
    }
    let limit = max_bytes as u64;
    if fmeta.len() > limit {
        return Err(crate::error::Error::Config(format!(
            "{label} '{}' exceeds maximum size of {}",
            path.display(),
            format_byte_limit(limit)
        )));
    }
    let initial_cap = usize::try_from(fmeta.len())
        .unwrap_or(0)
        .min(max_bytes)
        .min(64 * 1024);
    let mut buf = Vec::with_capacity(initial_cap);
    file.take(limit.saturating_add(1)).read_to_end(&mut buf)?;
    if (buf.len() as u64) > limit {
        return Err(crate::error::Error::Config(format!(
            "{label} '{}' exceeds maximum size of {}",
            path.display(),
            format_byte_limit(limit)
        )));
    }
    Ok(buf)
}

/// Reads a regular UTF-8 file from disk with a hard `max_bytes` cap.
///
/// On Unix, opens the path with `O_NONBLOCK` before checking `fstat`
/// (`File::metadata`) so POSIX FIFOs, devices, sockets, and directories are
/// rejected without blocking or TOCTOU races while symlinks to regular files
/// remain supported. Missing files return [`crate::error::Error::Io`] with
/// [`std::io::ErrorKind::NotFound`].
pub fn read_regular_file_bounded(
    path: &std::path::Path,
    max_bytes: usize,
    label: &str,
) -> crate::error::Result<String> {
    let bytes = read_regular_bytes_bounded(path, max_bytes, label)?;
    String::from_utf8(bytes).map_err(|e| {
        crate::error::Error::Config(format!(
            "{label} '{}' is not valid UTF-8: {e}",
            path.display()
        ))
    })
}

/// Quotes a CSV field when it contains a comma, quote or newline
/// (RFC 4180).
#[must_use]
pub fn csv_field(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Truncates a string to at most `max` characters, appending an ellipsis
/// when the original was longer.
#[must_use]
pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

/// Converts a Unix timestamp (seconds) to a `YYYY-MM-DD` UTC date string.
#[must_use]
pub fn unix_to_date(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Current UTC date as `YYYY-MM-DD`.
#[must_use]
pub fn today_utc() -> String {
    unix_to_date(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    )
}

/// Howard Hinnant's `civil_from_days` algorithm for date conversion.
#[must_use]
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn xml_escape_escapes_entities_and_strips_illegal_xml10_chars() {
        let input = "a&b<c>d\"e'f\t\n\r\u{0000}\u{0007}\u{001B}\u{FFFE}\u{FFFF}ok";
        assert_eq!(xml_escape(input), "a&amp;b&lt;c&gt;d&quot;e&apos;f\t\n\rok");
    }

    #[test]
    fn redact_url_strips_userinfo_path_query_and_fragment() {
        assert_eq!(
            redact_url("https://user:secret@hooks.slack.com/services/T0/B0/XYZ?token=1#frag"),
            "https://hooks.slack.com/\u{2026}"
        );
        assert_eq!(
            redact_url("http://127.0.0.1:8080/v1/chat?key=abc"),
            "http://127.0.0.1:8080/\u{2026}"
        );
        assert_eq!(redact_url("not a url"), "[redacted-url]");
        assert_eq!(redact_url("file:///etc/passwd"), "[redacted-url]");
    }

    #[test]
    fn md_escape_cell_neutralizes_table_and_html_delimiters() {
        let input = "foo|bar `baz`\r\n<script>\x1b[31m\x07</script>";
        assert_eq!(
            md_escape_cell(input),
            "foo\\|bar \\`baz\\`  &lt;script&gt;[31m&lt;/script&gt;"
        );
    }

    #[test]
    fn untrusted_text_helpers_drop_bidi_controls() {
        let spoof = "a\u{202e}b\u{2066}c\u{200f}d";
        assert_eq!(sanitize_control_chars(spoof), "abcd");
        assert_eq!(md_escape_cell(spoof), "abcd");
    }

    #[test]
    fn md_escape_cell_escapes_backslash_so_a_pipe_cannot_split_the_cell() {
        // `\|` must not collapse into an escaped backslash followed by a live pipe.
        assert_eq!(md_escape_cell("a\\|b"), "a\\\\\\|b");
        assert_eq!(md_escape_cell("C:\\dir"), "C:\\\\dir");
    }

    #[test]
    fn sanitize_control_chars_replaces_whitespace_controls_and_drops_others() {
        let input = "hi\r\n\t\x1b[31mred\x07\x00end";
        assert_eq!(sanitize_control_chars(input), "hi   [31mredend");
    }

    #[test]
    fn append_capped_stops_at_limit_and_handles_zero_cap() {
        let mut buf = Vec::new();
        assert!(!append_capped(&mut buf, b"hello ", 10));
        assert_eq!(buf, b"hello ");
        assert!(append_capped(&mut buf, b"world-extra", 10));
        assert_eq!(buf, b"hello worl");

        // Zero cap immediately signals full without buffering anything.
        let mut zero = Vec::new();
        assert!(append_capped(&mut zero, b"abc", 0));
        assert!(zero.is_empty());

        // Invalid UTF-8 bytes truncated at cap convert lossily without panicking.
        let mut utf8 = Vec::new();
        assert!(append_capped(&mut utf8, "€€".as_bytes(), 2));
        let lossy = String::from_utf8_lossy(&utf8);
        assert_eq!(lossy, "\u{FFFD}");
    }

    #[test]
    fn read_utf8_bounded_enforces_limit_and_validates_utf8() {
        let ok = read_utf8_bounded(&b"hello"[..], 5, "stdin").unwrap();
        assert_eq!(ok, "hello");

        let exact_zero = read_utf8_bounded(&b""[..], 0, "stdin").unwrap();
        assert_eq!(exact_zero, "");

        let over = read_utf8_bounded(&b"hello!"[..], 5, "stdin").unwrap_err();
        assert!(
            over.to_string().contains("exceeds maximum size of 5 bytes"),
            "{over}"
        );

        let kib =
            read_utf8_bounded(&vec![b'a'; 256 * 1024 + 1][..], 256 * 1024, "schema").unwrap_err();
        assert!(kib.to_string().contains("256 KiB (262144 bytes)"), "{kib}");

        let invalid = read_utf8_bounded(&[0xff, 0xfe][..], 16, "stdin").unwrap_err();
        assert!(invalid.to_string().contains("not valid UTF-8"), "{invalid}");
    }

    #[test]
    fn read_regular_file_bounded_validates_type_size_and_utf8() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "llmrace-util-bounded-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Missing file returns Error::Io(NotFound).
        let missing = dir.join("missing.txt");
        let missing_err = read_regular_file_bounded(&missing, 64, "config").unwrap_err();
        assert!(
            matches!(
                missing_err,
                crate::error::Error::Io(ref e) if e.kind() == std::io::ErrorKind::NotFound
            ),
            "{missing_err:?}"
        );

        // Directory is rejected as non-regular file.
        let dir_err = read_regular_file_bounded(&dir, 64, "config").unwrap_err();
        assert!(
            dir_err.to_string().contains("must be a regular file"),
            "{dir_err}"
        );

        // Regular UTF-8 file within limit succeeds.
        let ok_file = dir.join("ok.txt");
        std::fs::write(&ok_file, "hello world").unwrap();
        assert_eq!(
            read_regular_file_bounded(&ok_file, 11, "config").unwrap(),
            "hello world"
        );

        // Regular file over limit is rejected.
        let big_err = read_regular_file_bounded(&ok_file, 10, "config").unwrap_err();
        assert!(
            big_err
                .to_string()
                .contains("exceeds maximum size of 10 bytes"),
            "{big_err}"
        );

        // Invalid UTF-8 file is rejected by read_regular_file_bounded, but
        // read_regular_bytes_bounded reads arbitrary binary bytes cleanly.
        let bad_utf8 = dir.join("bad.bin");
        std::fs::write(&bad_utf8, [0xff, 0xfe, 0xfd]).unwrap();
        assert_eq!(
            read_regular_bytes_bounded(&bad_utf8, 3, "binary").unwrap(),
            vec![0xff, 0xfe, 0xfd]
        );
        assert!(read_regular_bytes_bounded(&bad_utf8, 2, "binary").is_err());
        let utf8_err = read_regular_file_bounded(&bad_utf8, 64, "config").unwrap_err();
        assert!(
            utf8_err.to_string().contains("not valid UTF-8"),
            "{utf8_err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn read_regular_file_bounded_rejects_fifo_without_blocking() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "llmrace-util-fifo-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let fifo = dir.join("pipe");
        let status = std::process::Command::new("mkfifo").arg(&fifo).status();
        if status.is_ok_and(|s| s.success()) {
            let err = read_regular_file_bounded(&fifo, 1024, "config").unwrap_err();
            assert!(
                err.to_string().contains("must be a regular file"),
                "expected non-blocking regular-file error, got: {err}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn de_opt_f64_handles_integers_floats_null_and_rejects_bad_types() {
        #[derive(Debug, serde::Deserialize)]
        struct Wrapper {
            #[serde(default, deserialize_with = "de_opt_f64")]
            v: Option<f64>,
        }

        // JSON: integer, negative integer, float, null, omitted
        assert_eq!(
            serde_json::from_str::<Wrapper>(r#"{"v": 500}"#).unwrap().v,
            Some(500.0)
        );
        assert_eq!(
            serde_json::from_str::<Wrapper>(r#"{"v": -12}"#).unwrap().v,
            Some(-12.0)
        );
        assert_eq!(
            serde_json::from_str::<Wrapper>(r#"{"v": 0.25}"#).unwrap().v,
            Some(0.25)
        );
        assert_eq!(
            serde_json::from_str::<Wrapper>(r#"{"v": null}"#).unwrap().v,
            None
        );
        assert_eq!(serde_json::from_str::<Wrapper>(r#"{}"#).unwrap().v, None);
        assert!(serde_json::from_str::<Wrapper>(r#"{"v": "500"}"#).is_err());
        assert!(serde_json::from_str::<Wrapper>(r#"{"v": true}"#).is_err());

        // TOML: integer, negative integer, float, omitted, nan/inf, bad types
        assert_eq!(toml::from_str::<Wrapper>("v = 500").unwrap().v, Some(500.0));
        assert_eq!(toml::from_str::<Wrapper>("v = -5").unwrap().v, Some(-5.0));
        assert_eq!(toml::from_str::<Wrapper>("v = 12.5").unwrap().v, Some(12.5));
        assert_eq!(toml::from_str::<Wrapper>("").unwrap().v, None);
        assert!(toml::from_str::<Wrapper>("v = nan")
            .unwrap()
            .v
            .unwrap()
            .is_nan());
        assert!(toml::from_str::<Wrapper>("v = inf")
            .unwrap()
            .v
            .unwrap()
            .is_infinite());
        assert!(toml::from_str::<Wrapper>(r#"v = "500""#).is_err());
        assert!(toml::from_str::<Wrapper>("v = false").is_err());
    }

    #[test]
    fn md_code_span_prevents_backtick_breakout_and_escapes_table_pipes() {
        assert_eq!(md_code_span("gpt-4o-mini", false), "`gpt-4o-mini`");
        assert_eq!(
            md_code_span("a` [phish](https://evil.test) `b", false),
            "``a` [phish](https://evil.test) `b``"
        );
        assert_eq!(md_code_span("`edge`", false), "`` `edge` ``");
        assert_eq!(md_code_span("a|b\nc\x1b", true), "`a\\|b c`");
        assert_eq!(md_code_span("", false), "");
    }
}
