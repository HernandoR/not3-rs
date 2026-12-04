//! Reads Chromium's Local Storage LevelDB without taking LevelDB's lock, so Electron Not3 can keep
//! its profile open. Ported from the fork's `chromiumLocalStorage.ts`.
//!
//! A file that fails to decode is skipped and the read reports itself incomplete. A database
//! that changes during the read is an error, so the caller tries again on the next launch.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::Path;

const LOG_BLOCK_SIZE: usize = 32 * 1024;
const LOG_HEADER_SIZE: usize = 7;
const TABLE_FOOTER_SIZE: usize = 48;
const BLOCK_TRAILER_SIZE: usize = 5;

#[derive(Debug)]
pub struct FormatError(String);

impl fmt::Display for FormatError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

type Result<T> = std::result::Result<T, FormatError>;

fn fail<T>(detail: impl Into<String>) -> Result<T> {
    Err(FormatError(detail.into()))
}

/// One origin's Local Storage items. `complete` is false when a table or log could not be read.
#[derive(Debug)]
pub struct LocalStorage {
    pub items: BTreeMap<String, String>,
    pub complete: bool,
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn done(&self) -> bool {
        self.offset >= self.bytes.len()
    }

    fn byte(&mut self) -> Result<u8> {
        let Some(byte) = self.bytes.get(self.offset) else {
            return fail("unexpected end of data");
        };
        self.offset += 1;
        Ok(*byte)
    }

    fn varint(&mut self) -> Result<u64> {
        let mut result = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            result |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(result);
            }
        }
        fail("varint too long")
    }

    fn length(&mut self) -> Result<usize> {
        usize::try_from(self.varint()?).or_else(|_| fail("length out of range"))
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8]> {
        let end = self.offset.checked_add(length);
        let Some(slice) = end.and_then(|end| self.bytes.get(self.offset..end)) else {
            return fail("length out of range");
        };
        self.offset += length;
        Ok(slice)
    }

    fn length_prefixed(&mut self) -> Result<&'a [u8]> {
        let length = self.length()?;
        self.take(length)
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32> {
    match bytes.get(offset..offset + 4) {
        Some(word) => Ok(u32::from_le_bytes(word.try_into().expect("four bytes"))),
        None => fail("length out of range"),
    }
}

fn read_u64(bytes: &[u8], offset: usize) -> Result<u64> {
    Ok(u64::from(read_u32(bytes, offset)?) | (u64::from(read_u32(bytes, offset + 4)?) << 32))
}

const CRC32C_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0x82f6_3b78
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};

fn crc32c(bytes: &[u8]) -> u32 {
    let crc = bytes.iter().fold(0xffff_ffff_u32, |crc, byte| {
        CRC32C_TABLE[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8)
    });
    crc ^ 0xffff_ffff
}

fn unmask_crc(masked: u32) -> u32 {
    masked.wrapping_sub(0xa282_ead8).rotate_right(17)
}

fn decompress_snappy(input: &[u8]) -> Result<Vec<u8>> {
    let mut reader = Reader::new(input);
    let length = reader.length()?;
    // A copy element expands at most 64 bytes out of 2 or more.
    if length > input.len().saturating_mul(32) {
        return fail("snappy length out of range");
    }
    let mut output = Vec::with_capacity(length);
    while !reader.done() {
        let tag = reader.byte()?;
        let (copy_length, offset) = match tag & 3 {
            0 => {
                let mut literal = usize::from(tag >> 2);
                if literal >= 60 {
                    let extra_bytes = literal - 59;
                    literal = 0;
                    for index in 0..extra_bytes {
                        literal |= usize::from(reader.byte()?) << (8 * index);
                    }
                }
                let literal = literal + 1;
                if output.len() + literal > length {
                    return fail("snappy literal overflows output");
                }
                output.extend_from_slice(reader.take(literal)?);
                continue;
            }
            1 => (
                4 + usize::from((tag >> 2) & 7),
                (usize::from(tag >> 5) << 8) | usize::from(reader.byte()?),
            ),
            2 => {
                let low = usize::from(reader.byte()?);
                (
                    usize::from(tag >> 2) + 1,
                    low | (usize::from(reader.byte()?) << 8),
                )
            }
            _ => (
                usize::from(tag >> 2) + 1,
                read_u32(reader.take(4)?, 0)? as usize,
            ),
        };
        if offset == 0 || offset > output.len() || output.len() + copy_length > length {
            return fail("snappy copy out of range");
        }
        // Copies may overlap their own output, so they go byte by byte.
        for _ in 0..copy_length {
            output.push(output[output.len() - offset]);
        }
    }
    if output.len() != length {
        return fail("snappy output length mismatch");
    }
    Ok(output)
}

struct LogRecords {
    records: Vec<Vec<u8>>,
    /// A block failed its checksum or held a record that overran it.
    corrupt: bool,
}

/// Corruption skips the rest of its block, and a truncated final record ends the log, as in
/// LevelDB's recovery.
fn read_log_records(bytes: &[u8]) -> Result<LogRecords> {
    let mut records = Vec::new();
    let mut corrupt = false;
    let mut pending: Option<Vec<u8>> = None;
    let mut offset = 0;
    while offset + LOG_HEADER_SIZE <= bytes.len() {
        let block_remaining = LOG_BLOCK_SIZE - offset % LOG_BLOCK_SIZE;
        if block_remaining < LOG_HEADER_SIZE {
            offset += block_remaining;
            continue;
        }
        let length = usize::from(u16::from_le_bytes([bytes[offset + 4], bytes[offset + 5]]));
        let kind = bytes[offset + 6];
        let end = offset + LOG_HEADER_SIZE + length;
        let fits_block = LOG_HEADER_SIZE + length <= block_remaining;
        if fits_block && end > bytes.len() {
            break;
        }
        // Type 0 is the zero padding of a preallocated file.
        let intact = kind != 0
            && fits_block
            && crc32c(&bytes[offset + 6..end]) == unmask_crc(read_u32(bytes, offset)?);
        if !intact {
            corrupt |= kind != 0;
            offset += block_remaining;
            pending = None;
            continue;
        }
        let payload = &bytes[offset + LOG_HEADER_SIZE..end];
        offset = end;
        match kind {
            1 => {
                records.push(payload.to_vec());
                pending = None;
            }
            2 => pending = Some(payload.to_vec()),
            3 => {
                if let Some(record) = pending.as_mut() {
                    record.extend_from_slice(payload);
                }
            }
            4 => {
                if let Some(mut record) = pending.take() {
                    record.extend_from_slice(payload);
                    records.push(record);
                }
            }
            _ => pending = None,
        }
    }
    Ok(LogRecords { records, corrupt })
}

struct LiveFiles {
    tables: BTreeSet<u64>,
    log_number: u64,
    previous_log_number: u64,
}

fn read_manifest(bytes: &[u8]) -> Result<LiveFiles> {
    let mut live = LiveFiles {
        tables: BTreeSet::new(),
        log_number: 0,
        previous_log_number: 0,
    };
    // LevelDB refuses to open a MANIFEST missing any of these, and so does this reader.
    let mut required: BTreeSet<u64> = [2, 3, 4].into();
    for record in read_log_records(bytes)?.records {
        let mut reader = Reader::new(&record);
        while !reader.done() {
            let tag = reader.varint()?;
            required.remove(&tag);
            match tag {
                1 => {
                    reader.length_prefixed()?;
                }
                2 => live.log_number = reader.varint()?,
                3 | 4 => {
                    reader.varint()?;
                }
                5 => {
                    reader.varint()?;
                    reader.length_prefixed()?;
                }
                6 => {
                    reader.varint()?;
                    live.tables.remove(&reader.varint()?);
                }
                7 => {
                    reader.varint()?;
                    live.tables.insert(reader.varint()?);
                    reader.varint()?;
                    reader.length_prefixed()?;
                    reader.length_prefixed()?;
                }
                9 => live.previous_log_number = reader.varint()?,
                _ => return fail(format!("unknown manifest tag {tag}")),
            }
        }
    }
    if !required.is_empty() {
        return fail("incomplete manifest");
    }
    Ok(live)
}

/// The newest version of each key; `None` marks a deletion.
#[derive(Default)]
struct Entries(HashMap<Vec<u8>, (u64, Option<Vec<u8>>)>);

impl Entries {
    fn record(&mut self, key: &[u8], sequence: u64, value: Option<&[u8]>) {
        let newer = self
            .0
            .get(key)
            .is_none_or(|(existing, _)| *existing < sequence);
        if newer {
            self.0
                .insert(key.to_vec(), (sequence, value.map(<[u8]>::to_vec)));
        }
    }

    fn read_write_batch(&mut self, batch: &[u8]) -> Result<()> {
        if batch.len() < 12 {
            return fail("write batch too short");
        }
        let sequence = read_u64(batch, 0)?;
        let count = read_u32(batch, 8)?;
        let mut reader = Reader::new(&batch[12..]);
        for index in 0..u64::from(count) {
            let kind = reader.byte()?;
            let key = reader.length_prefixed()?;
            match kind {
                1 => self.record(key, sequence + index, Some(reader.length_prefixed()?)),
                0 => self.record(key, sequence + index, None),
                _ => return fail(format!("unknown write batch record type {kind}")),
            }
        }
        Ok(())
    }

    fn read_table(&mut self, table: &[u8]) -> Result<()> {
        if table.len() < TABLE_FOOTER_SIZE {
            return fail("table too short");
        }
        let mut footer = Reader::new(&table[table.len() - TABLE_FOOTER_SIZE..]);
        footer.varint()?;
        footer.varint()?;
        let index = read_block(table, &mut footer)?;
        for (_, handle) in block_entries(&index)? {
            let block = read_block(table, &mut Reader::new(handle))?;
            for (internal_key, value) in block_entries(&block)? {
                let Some(trailer_offset) = internal_key.len().checked_sub(8) else {
                    return fail("internal key too short");
                };
                let trailer = read_u64(&internal_key, trailer_offset)?;
                let value = (trailer & 0xff == 1).then_some(value);
                self.record(&internal_key[..trailer_offset], trailer >> 8, value);
            }
        }
        Ok(())
    }
}

fn read_block(table: &[u8], handle: &mut Reader<'_>) -> Result<Vec<u8>> {
    let offset = handle.length()?;
    let size = handle.length()?;
    let Some(contents) = table.get(offset..offset + size + BLOCK_TRAILER_SIZE) else {
        return fail("block handle out of range");
    };
    let checksum = unmask_crc(read_u32(contents, size + 1)?);
    if crc32c(&contents[..=size]) != checksum {
        return fail("block checksum");
    }
    match contents[size] {
        0 => Ok(contents[..size].to_vec()),
        1 => decompress_snappy(&contents[..size]),
        compression => fail(format!("unsupported block compression {compression}")),
    }
}

fn block_entries(block: &[u8]) -> Result<Vec<(Vec<u8>, &[u8])>> {
    if block.len() < 4 {
        return fail("block too short");
    }
    let restart_count = read_u32(block, block.len() - 4)? as usize;
    let Some(limit) = restart_count
        .checked_mul(4)
        .and_then(|restarts| (block.len() - 4).checked_sub(restarts))
    else {
        return fail("restart array out of range");
    };
    let mut reader = Reader::new(&block[..limit]);
    let mut entries = Vec::new();
    let mut key: Vec<u8> = Vec::new();
    while !reader.done() {
        let shared = reader.length()?;
        let unshared = reader.length()?;
        let value_length = reader.length()?;
        if shared > key.len() {
            return fail("block key prefix out of range");
        }
        key.truncate(shared);
        key.extend_from_slice(reader.take(unshared)?);
        entries.push((key.clone(), reader.take(value_length)?));
    }
    Ok(entries)
}

/// Chromium prefixes each stored string with 0 (UTF-16LE) or 1 (Latin-1).
fn decode_chromium_string(bytes: &[u8]) -> Option<String> {
    let (kind, body) = bytes.split_first()?;
    match kind {
        1 => Some(body.iter().map(|byte| char::from(*byte)).collect()),
        0 if body.len() % 2 == 0 => {
            let units: Vec<u16> = body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            Some(String::from_utf16_lossy(&units))
        }
        _ => None,
    }
}

fn read_file(directory: &Path, name: &str) -> Result<Vec<u8>> {
    std::fs::read(directory.join(name)).or_else(|error| fail(format!("read {name}: {error}")))
}

fn read_current(directory: &Path) -> Result<String> {
    let current = String::from_utf8_lossy(&read_file(directory, "CURRENT")?)
        .trim()
        .to_string();
    let valid = current
        .strip_prefix("MANIFEST-")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
    if !valid {
        return fail("bad CURRENT");
    }
    Ok(current)
}

/// The Local Storage items of `origin` (such as `not3code://app`).
pub fn read_local_storage(directory: &Path, origin: &str) -> Result<LocalStorage> {
    let current = read_current(directory)?;
    let manifest = read_file(directory, &current)?;
    let live = read_manifest(&manifest)?;
    let mut logs: Vec<(u64, String)> = std::fs::read_dir(directory)
        .or_else(|error| fail(format!("list {}: {error}", directory.display())))?
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            let number: u64 = name.strip_suffix(".log")?.parse().ok()?;
            let live_log = number >= live.log_number || number == live.previous_log_number;
            live_log.then_some((number, name))
        })
        .collect();
    logs.sort();

    let mut entries = Entries::default();
    let mut complete = true;
    for number in &live.tables {
        // Newer LevelDB names tables .ldb; older databases may still hold .sst files.
        let name = format!("{number:06}");
        let table = read_file(directory, &format!("{name}.ldb"))
            .or_else(|_| read_file(directory, &format!("{name}.sst")))?;
        if let Err(error) = entries.read_table(&table) {
            log::warn!("Skipped table {name} of {}: {error}", directory.display());
            complete = false;
        }
    }
    for (_, name) in &logs {
        let read = read_log_records(&read_file(directory, name)?).and_then(|log| {
            for batch in &log.records {
                entries.read_write_batch(batch)?;
            }
            Ok(log.corrupt)
        });
        match read {
            Ok(false) => {}
            Ok(true) => {
                log::warn!(
                    "Skipped corrupt records in {name} of {}",
                    directory.display()
                );
                complete = false;
            }
            Err(error) => {
                log::warn!("Skipped log {name} of {}: {error}", directory.display());
                complete = false;
            }
        }
    }

    // A flush during the read can move entries past this MANIFEST, so a change means retry.
    let manifest_after = std::fs::metadata(directory.join(&current))
        .or_else(|error| fail(format!("stat {current}: {error}")))?;
    if read_current(directory)? != current || manifest_after.len() != manifest.len() as u64 {
        return fail("database changed while reading");
    }

    let mut prefix = format!("_{origin}").into_bytes();
    prefix.push(0);
    let items = entries
        .0
        .into_iter()
        .filter_map(|(key, (_, value))| {
            let key = decode_chromium_string(key.strip_prefix(prefix.as_slice())?)?;
            Some((key, decode_chromium_string(&value?)?))
        })
        .collect();
    Ok(LocalStorage { items, complete })
}
