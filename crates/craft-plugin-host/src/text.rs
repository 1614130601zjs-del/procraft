//! What a plugin's words, ids, versions, paths and addresses must be to be taken: plain, short and
//! never able to pass for something else.

/// How deep a path inside a plugin goes, and how long it is.
const MOST_DEPTH: usize = 8;
const MOST_PATH: usize = 200;
/// What the note of a stopped plugin ends with, after its id, in the folder plugins are kept in.
pub const STOPPED_NOTE: &str = ".stopped";

/// Whether `text`, at most `most` characters, is fit to show: nothing that hides, reorders or
/// imitates what is around it (controls, bidi marks, zero-width and other invisible characters).
pub fn shows_plainly(text: &str, most: usize) -> bool {
    text.chars().count() <= most && !text.chars().any(|c| c.is_control() || invisible(c))
}

/// Characters drawn as nothing, or that move the text around them.
fn invisible(c: char) -> bool {
    matches!(
        u32::from(c),
        0xAD | 0x34F | 0x61C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180E
            | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164
            | 0xE000..=0xF8FF | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB
            | 0xE0000..=0xE0FFF | 0xF0000..=0x10FFFF
    )
}

/// A name Windows keeps for itself, with or without an extension.
fn windows_keeps(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    let numbered =
        |prefix: &str| stem.strip_prefix(prefix).is_some_and(|n| n.len() == 1 && n.bytes().all(|b| b.is_ascii_digit()));
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul") || numbered("com") || numbered("lpt")
}

/// An id: lowercase, dotted, each part plain, and at least two of them. It can't end as a stop's
/// note does, or one plugin's folder would be where another's stop is noted.
pub fn valid_id(id: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && !part.ends_with('-')
            && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    id.len() <= 100
        && id.split('.').count() >= 2
        && id.split('.').all(plain)
        && !windows_keeps(id)
        && !id.ends_with(STOPPED_NOTE)
}

/// `MAJOR.MINOR.PATCH` in numbers, also a folder's name.
pub fn valid_version(version: &str) -> bool {
    version_parts(version).is_some() && !version.contains('-') && version.len() <= 24
}

/// A version's numbers, what comes after a `-` left out.
pub fn version_parts(version: &str) -> Option<[u32; 3]> {
    let numbers = version.split('-').next()?;
    let mut parts = numbers
        .split('.')
        .map(|p| (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse::<u32>().ok()).flatten());
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

/// Whether `version` comes before `other` (neither being a version says nothing either way).
pub fn version_is_older(version: &str, other: &str) -> bool {
    version_parts(version).zip(version_parts(other)).is_some_and(|(a, b)| a < b)
}

/// A path inside a plugin: relative, plain at every step, never out of its folder.
pub fn safe_path(path: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with('.')
            && !windows_keeps(part)
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    path.len() <= MOST_PATH && path.split('/').count() <= MOST_DEPTH && path.split('/').all(plain)
}

/// A SHA-256 as the lists write it: 64 lowercase hex digits.
pub fn sha_digits(sha: &str) -> bool {
    sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A web address a manifest gives: http or https, plain, at most 200 characters.
pub fn web_address(url: &str) -> bool {
    let after = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    after.is_some_and(|rest| !rest.is_empty())
        && url.len() <= 200
        && shows_plainly(url, 200)
        && !url.chars().any(char::is_whitespace)
}

/// A GitHub repository as `owner/name`.
pub fn repository(repo: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty() && part.len() <= 100 && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let mut parts = repo.split('/');
    matches!((parts.next(), parts.next(), parts.next()), (Some(owner), Some(name), None) if plain(owner) && plain(name))
}

/// `names` as words: "a", "a and b", "a, b and c"; `none` for none.
pub fn listed_words(names: &[String], none: &str) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => none.to_owned(),
    }
}

/// The base64 digits, as plugins' files and bodies are handed in JSON.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` in base64, padded.
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let get = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (get(0) << 16) | (get(1) << 8) | get(2);
        for i in 0..4 {
            if i <= chunk.len() {
                let digit = ALPHABET.get(((n >> (18 - 6 * i)) & 63) as usize).copied().unwrap_or(b'A');
                out.push(char::from(digit));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The bytes base64 `text` holds (spaces and line ends passed over, padding or none); none if a
/// digit isn't one.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let digits = digits.strip_suffix(b"==").or_else(|| digits.strip_suffix(b"=")).unwrap_or(&digits);
    let mut out = Vec::with_capacity(digits.len() * 3 / 4);
    let (mut acc, mut bits) = (0_u32, 0_u32);
    for &d in digits {
        let v = ALPHABET.iter().position(|&a| a == d)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_plain_dotted_and_never_a_stop_s_note() {
        assert!(valid_id("jane.grid-tools") && valid_id("a.b.c1"));
        for id in ["nodots", "Jane.Grid", "a..b", "a.-b", "jane.grid.stopped", "con.x", "a.b c"] {
            assert!(!valid_id(id), "{id}");
        }
        assert!(!valid_id(&format!("a.{}", "b".repeat(100))));
    }

    #[test]
    fn versions_are_three_numbers() {
        assert!(valid_version("1.2.3") && !valid_version("1.2") && !valid_version("1.2.3-beta"));
        assert_eq!(version_parts("0.0.8-beta"), Some([0, 0, 8]));
        assert_eq!(version_parts("1.x.0"), None);
        assert!(version_is_older("0.0.8", "0.0.10") && !version_is_older("1.0.0", "soon"));
    }

    #[test]
    fn paths_stay_inside_and_words_show_plainly() {
        assert!(safe_path("assets/panel.html") && safe_path("a_b-c.d"));
        for path in ["../x", "/x", "a//b", ".hidden", "a/nul.txt", "a\\b", "x."] {
            assert!(!safe_path(path), "{path}");
        }
        assert!(safe_path(&format!("{}a", "a/".repeat(7))) && !safe_path(&format!("{}a", "a/".repeat(8))));
        assert!(!safe_path(&"a".repeat(201)));
        assert!(shows_plainly("Grid Tools", 60) && !shows_plainly("a\u{202e}b", 60) && !shows_plainly("ab", 1));
        assert!(sha_digits(&"0a".repeat(32)) && !sha_digits(&"0A".repeat(32)));
    }

    #[test]
    fn addresses_and_repositories_are_plain() {
        assert!(web_address("https://example.com") && web_address("http://a.b/c?d=e"));
        assert!(!web_address("ftp://example.com") && !web_address("https://exa mple.com") && !web_address("https://"));
        assert!(repository("jane/grid-tools") && repository("Jane_1/grid.tools"));
        assert!(!repository("/grid") && !repository("jane/") && !repository("jane/grid/x"));
    }

    #[test]
    fn names_are_listed_in_words() {
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(listed_words(&names(&["a", "b", "c"]), "none"), "a, b and c");
        assert_eq!(listed_words(&names(&["a"]), "none"), "a");
        assert_eq!(listed_words(&[], "some plugins"), "some plugins");
    }

    #[test]
    fn base64_goes_there_and_back() {
        let cases: [&[u8]; 6] = [b"", b"f", b"fo", b"foo", b"foob", &[0, 255, 128, 7]];
        for bytes in cases {
            assert_eq!(base64_decode(&base64_encode(bytes)).as_deref(), Some(bytes));
        }
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_decode("Zm9v\nYg=="), Some(b"foob".to_vec()));
        assert_eq!(base64_decode("Zm9v!"), None);
    }
}
