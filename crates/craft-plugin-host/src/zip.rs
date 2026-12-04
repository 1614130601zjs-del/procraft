//! Plugin files are zip archives: reading their entries (stored or deflated) from memory, with what
//! each claims for a reader that can't take an archive at its word, and writing one (for tests and
//! tools that pack plugins). Zip64's larger sizes are read; no encryption or multi-part archives.

/// An archive in memory: its entries by name.
pub struct ZipReader<'a> {
    bytes: &'a [u8],
    entries: Vec<Entry>,
    /// Where each name's (first) entry is.
    by_name: std::collections::HashMap<String, usize>,
}

#[derive(Clone)]
struct Entry {
    name: String,
    method: u16,
    flags: u16,
    compressed: u64,
    size: u64,
    crc: u32,
    local: u64,
    attributes: u32,
}

/// What the directory claims of an entry.
pub struct EntryFacts<'a> {
    pub name: &'a str,
    pub size: usize,
    pub compressed: usize,
    pub encrypted: bool,
    /// A plain file, by its attributes: not a link, a folder or a device.
    pub plain: bool,
}

/// The largest entry read: anything claiming more is refused.
const MAX_ENTRY: usize = 1 << 30;
/// The largest central directory read.
const MAX_DIRECTORY: u64 = 64 << 20;
/// The end record is in the last 64 KiB of an archive (its comment can be that long).
const TAIL: usize = 22 + 0xFFFF;

impl<'a> ZipReader<'a> {
    /// The archive in `bytes`, if it is one.
    pub fn new(bytes: &'a [u8]) -> Option<ZipReader<'a>> {
        let entries = directory(bytes)?;
        let mut by_name = std::collections::HashMap::with_capacity(entries.len());
        for (i, e) in entries.iter().enumerate() {
            by_name.entry(e.name.clone()).or_insert(i);
        }
        Some(ZipReader { bytes, entries, by_name })
    }

    fn entry(&self, name: &str) -> Option<&Entry> {
        self.by_name.get(name).and_then(|&i| self.entries.get(i))
    }

    fn get(&self, at: u64, len: usize) -> Option<&'a [u8]> {
        let at = usize::try_from(at).ok()?;
        self.bytes.get(at..at.checked_add(len)?)
    }

    /// Every entry's name, folders included.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.name.as_str())
    }

    /// What the directory claims of each entry, in order, those of a repeated name too.
    pub fn facts(&self) -> impl Iterator<Item = EntryFacts<'_>> {
        self.entries.iter().map(|e| {
            // the kind of file in a Unix mode, and a DOS folder's bit
            let kind = (e.attributes >> 16) & 0o170_000;
            let plain = (kind == 0 || kind == 0o100_000) && e.attributes & 0x10 == 0 && !e.name.ends_with('/');
            let size = usize::try_from(e.size).unwrap_or(usize::MAX);
            let compressed = usize::try_from(e.compressed).unwrap_or(usize::MAX);
            EntryFacts { name: &e.name, size, compressed, encrypted: e.flags & 1 != 0, plain }
        })
    }

    /// Whether each entry's own header names what the directory says it does: two readers of an
    /// archive that doesn't would see different files.
    pub fn names_agree(&self) -> bool {
        self.entries.iter().all(|e| {
            let named = || {
                let header = self.get(e.local, 30)?;
                (u32le(header, 0)? == 0x0403_4B50).then_some(())?;
                let len = usize::from(u16le(header, 26)?);
                self.get(e.local.checked_add(30)?, len)
            };
            named().is_some_and(|n| String::from_utf8_lossy(n) == e.name)
        })
    }

    /// The size entry `name` says it has once read (`read` gives no more).
    pub fn size(&self, name: &str) -> Option<usize> {
        self.entry(name).and_then(|e| usize::try_from(e.size).ok())
    }

    /// The contents of entry `name`; none if it is missing, damaged or of a kind not read.
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let e = self.entry(name)?;
        let size = usize::try_from(e.size).ok().filter(|&s| s <= MAX_ENTRY)?;
        let compressed = usize::try_from(e.compressed).ok().filter(|&c| c <= MAX_ENTRY)?;
        let header = self.get(e.local, 30)?;
        if u32le(header, 0)? != 0x0403_4B50 {
            return None;
        }
        let name_len = u64::from(u16le(header, 26)?);
        let extra = u64::from(u16le(header, 28)?);
        let raw = self.get(e.local.checked_add(30 + name_len + extra)?, compressed)?;
        let data = match e.method {
            0 => raw.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, size).ok()?,
            _ => return None,
        };
        (data.len() == size && crc32(&data) == e.crc).then_some(data)
    }
}

/// Where the end record is in `tail`, the archive's last [`TAIL`] bytes (or all of it).
fn end_record(tail: &[u8]) -> Option<usize> {
    (0..tail.len().checked_sub(21)?).rev().find(|&i| tail.get(i..i + 4) == Some(&[0x50, 0x4B, 0x05, 0x06]))
}

/// The entries the central directory of the archive in `bytes` lists.
fn directory(bytes: &[u8]) -> Option<Vec<Entry>> {
    let tail_from = bytes.len().saturating_sub(TAIL);
    let tail = bytes.get(tail_from..)?;
    let end = end_record(tail)?;
    let mut end_at = (tail_from + end) as u64;
    let mut count = u64::from(u16le(tail, end + 10)?);
    let mut at = u64::from(u32le(tail, end + 16)?);
    // one too big for these fields has Zip64's
    if (count == 0xFFFF || at == 0xFFFF_FFFF)
        && let Some((wide_count, wide_at, record_at)) = zip64_end(bytes, end_at)
    {
        (count, at, end_at) = (wide_count, wide_at, record_at);
    }
    // the directory runs from where it starts to the end record
    let size = end_at.checked_sub(at).filter(|&s| s <= MAX_DIRECTORY)?;
    let start = usize::try_from(at).ok()?;
    let listed = bytes.get(start..start.checked_add(usize::try_from(size).ok()?)?)?;
    central_entries(listed, usize::try_from(count).ok()?)
}

/// Zip64's end record, from its locator just before the end record at `end_at`.
fn zip64_end(bytes: &[u8], end_at: u64) -> Option<(u64, u64, u64)> {
    let from = usize::try_from(end_at.checked_sub(20)?).ok()?;
    let locator = bytes.get(from..from + 20)?;
    (u32le(locator, 0)? == 0x0706_4B50).then_some(())?;
    let record_at = u64le(locator, 8)?;
    let at = usize::try_from(record_at).ok()?;
    let record = bytes.get(at..at.checked_add(56)?)?;
    (u32le(record, 0)? == 0x0606_4B50).then_some(())?;
    Some((u64le(record, 32)?, u64le(record, 48)?, record_at))
}

/// The `count` entries of the central directory `bytes`.
fn central_entries(bytes: &[u8], count: usize) -> Option<Vec<Entry>> {
    let mut entries = Vec::with_capacity(count.min(65_536));
    let mut at = 0;
    for _ in 0..count {
        if u32le(bytes, at)? != 0x0201_4B50 {
            return None;
        }
        let flags = u16le(bytes, at + 8)?;
        let method = u16le(bytes, at + 10)?;
        let crc = u32le(bytes, at + 16)?;
        let mut compressed = u64::from(u32le(bytes, at + 20)?);
        let mut size = u64::from(u32le(bytes, at + 24)?);
        let name_len = usize::from(u16le(bytes, at + 28)?);
        let extra = usize::from(u16le(bytes, at + 30)?);
        let comment = usize::from(u16le(bytes, at + 32)?);
        let attributes = u32le(bytes, at + 38)?;
        let mut local = u64::from(u32le(bytes, at + 42)?);
        let name = String::from_utf8_lossy(bytes.get(at + 46..at + 46 + name_len)?).into_owned();
        // sizes and places too big for their fields are in a Zip64 extra field, in this order
        let full = [size, compressed, local].map(|v| v == 0xFFFF_FFFF);
        if full.contains(&true) {
            let wide = zip64_field(bytes.get(at + 46 + name_len..at + 46 + name_len + extra)?)?;
            let mut values = wide.as_chunks::<8>().0.iter().map(|c| u64::from_le_bytes(*c));
            for (is_full, value) in full.iter().zip([&mut size, &mut compressed, &mut local]) {
                if *is_full {
                    *value = values.next()?;
                }
            }
        }
        entries.push(Entry { name, method, flags, compressed, size, crc, local, attributes });
        at += 46 + name_len + extra + comment;
    }
    Some(entries)
}

/// The data of the Zip64 field among an entry's `extra` fields.
fn zip64_field(mut extra: &[u8]) -> Option<&[u8]> {
    while extra.len() >= 4 {
        let (id, len) = (u16le(extra, 0)?, usize::from(u16le(extra, 2)?));
        let data = extra.get(4..4 + len)?;
        if id == 0x0001 {
            return Some(data);
        }
        extra = extra.get(4 + len..)?;
    }
    None
}

fn u16le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64le(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// An archive of `entries` (each name and its bytes, in order), each deflated where that makes it
/// smaller. Entries past what the format's 32-bit fields hold aren't written.
pub fn pack(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    let mut count = 0_u16;
    for (name, data) in entries {
        let deflated = miniz_oxide::deflate::compress_to_vec(data, 6);
        let (method, body): (u16, &[u8]) = if deflated.len() < data.len() { (8, &deflated) } else { (0, data) };
        let (Ok(local), Ok(size), Ok(compressed), Ok(name_len)) =
            (u32::try_from(out.len()), u32::try_from(data.len()), u32::try_from(body.len()), u16::try_from(name.len()))
        else {
            continue;
        };
        let crc = crc32(data);
        let mut header = Vec::with_capacity(30 + name.len());
        header.extend_from_slice(&0x0403_4B50_u32.to_le_bytes());
        header.extend_from_slice(&[20, 0, 0, 0]);
        header.extend_from_slice(&method.to_le_bytes());
        header.extend_from_slice(&[0, 0, 0x21, 0]);
        header.extend_from_slice(&crc.to_le_bytes());
        header.extend_from_slice(&compressed.to_le_bytes());
        header.extend_from_slice(&size.to_le_bytes());
        header.extend_from_slice(&name_len.to_le_bytes());
        header.extend_from_slice(&0_u16.to_le_bytes());
        header.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(body);
        directory.extend_from_slice(&0x0201_4B50_u32.to_le_bytes());
        directory.extend_from_slice(&[20, 3, 20, 0, 0, 0]);
        directory.extend_from_slice(&method.to_le_bytes());
        directory.extend_from_slice(&[0, 0, 0x21, 0]);
        directory.extend_from_slice(&crc.to_le_bytes());
        directory.extend_from_slice(&compressed.to_le_bytes());
        directory.extend_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&name_len.to_le_bytes());
        directory.extend_from_slice(&[0; 8]);
        // a plain file, readable by all
        directory.extend_from_slice(&(0o100_644_u32 << 16).to_le_bytes());
        directory.extend_from_slice(&local.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
        count = count.saturating_add(1);
    }
    let start = u32::try_from(out.len()).unwrap_or(u32::MAX);
    let size = u32::try_from(directory.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&directory);
    out.extend_from_slice(&0x0605_4B50_u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out
}

/// The CRC-32 zip uses.
pub fn crc32(data: &[u8]) -> u32 {
    const fn table() -> [u32; 256] {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                k += 1;
            }
            #[allow(clippy::indexing_slicing)] // const evaluation: i is below 256
            {
                t[i] = c;
            }
            i += 1;
        }
        t
    }
    const TABLE: [u32; 256] = table();
    !data.iter().fold(!0u32, |c, &b| TABLE.get(usize::from((c as u8) ^ b)).copied().unwrap_or(0) ^ (c >> 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_packed_reads_back_with_its_facts() {
        let text = b"hello hello hello hello hello hello hello".to_vec();
        let packed = pack(&[("a.txt", &text), ("dir/b.bin", &[1, 2, 3])]);
        let zip = ZipReader::new(&packed).unwrap();
        assert_eq!(zip.names().collect::<Vec<_>>(), ["a.txt", "dir/b.bin"]);
        assert_eq!(zip.read("a.txt").unwrap(), text);
        assert_eq!(zip.read("dir/b.bin").unwrap(), [1, 2, 3]);
        assert_eq!(zip.size("a.txt"), Some(text.len()));
        assert!(zip.names_agree());
        let facts: Vec<_> = zip.facts().map(|f| (f.plain, f.encrypted, f.size)).collect();
        assert_eq!(facts, [(true, false, text.len()), (true, false, 3)]);
        // the first, deflated, is smaller
        assert!(zip.facts().next().unwrap().compressed < text.len());
        assert!(zip.read("missing").is_none());
    }

    #[test]
    fn damage_is_never_read() {
        let mut packed = pack(&[("a.txt", b"abcdef")]);
        assert!(ZipReader::new(&packed[..packed.len() - 10]).is_none());
        // a byte of the data changed: its CRC no longer holds
        let at = 30 + "a.txt".len();
        packed[at] ^= 1;
        assert!(ZipReader::new(&packed).unwrap().read("a.txt").is_none());
        assert!(ZipReader::new(b"not a zip").is_none());
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
