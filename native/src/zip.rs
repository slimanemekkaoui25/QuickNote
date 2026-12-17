//! The archives of the backups, written and read as the server's libraries did: each file
//! compressed as it is read, its sizes after it, and the list of them all at the end. An archive
//! that comes from elsewhere is read with care: only what its list says, never more than it says.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use miniz_oxide::deflate::core::CompressorOxide;
use miniz_oxide::inflate::stream::InflateState;
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

const LOCAL: u32 = 0x0403_4b50;
const AFTER: u32 = 0x0807_4b50;
const LISTED: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;
/// Sizes written after the data, and names in UTF-8.
const FLAGS: u16 = 0x0008 | 0x0800;
const DEFLATED: u16 = 8;
const STORED: u16 = 0;
const CHUNK: usize = 64 * 1024;

/// The check of each file, as the format wants it.
const TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut at = 0;
    while at < 256 {
        let mut value = at as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 { 0xEDB8_8320 ^ (value >> 1) } else { value >> 1 };
            bit += 1;
        }
        table[at] = value;
        at += 1;
    }
    table
};

fn crc(mut value: u32, bytes: &[u8]) -> u32 {
    value = !value;
    for byte in bytes {
        value = TABLE[((value ^ u32::from(*byte)) & 0xFF) as usize] ^ (value >> 8);
    }
    !value
}

/// What goes into an archive: some bytes, or a file read as it is written.
pub enum Source<'a> {
    Bytes(&'a [u8]),
    File(&'a Path),
}

/// The hour and the day as the format writes them.
fn dos() -> (u16, u16) {
    let now = jiff::Zoned::now();
    let time = ((now.hour() as u16) << 11) | ((now.minute() as u16) << 5) | ((now.second() as u16) / 2);
    let date = (((now.year() - 1980).max(0) as u16) << 9) | ((now.month() as u16) << 5) | now.day() as u16;
    (time, date)
}

struct Counted<W: Write> {
    inner: W,
    written: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(bytes)?;
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn size32(value: u64) -> io::Result<u32> {
    u32::try_from(value).map_err(|_| io::Error::other("fichier trop grand pour une sauvegarde"))
}

/// Writes these entries into a new archive. A file already there is not replaced.
pub fn write(to: &Path, entries: &[(&str, Source<'_>)]) -> io::Result<()> {
    let file = File::options().write(true).create_new(true).open(to)?;
    let mut out = Counted { inner: io::BufWriter::new(file), written: 0 };
    let (time, date) = dos();
    let mut listed = Vec::new();
    for (name, source) in entries {
        let offset = out.written;
        let name = name.as_bytes();
        out.write_all(&LOCAL.to_le_bytes())?;
        for half in [20, FLAGS, DEFLATED, time, date] {
            out.write_all(&half.to_le_bytes())?;
        }
        out.write_all(&[0; 12])?;
        out.write_all(&(name.len() as u16).to_le_bytes())?;
        out.write_all(&0u16.to_le_bytes())?;
        out.write_all(name)?;
        let begun = out.written;
        let (check, size) = match source {
            Source::Bytes(bytes) => deflate(&mut &bytes[..], &mut out)?,
            Source::File(path) => deflate(&mut BufReader::new(File::open(path)?), &mut out)?,
        };
        let packed = out.written - begun;
        out.write_all(&AFTER.to_le_bytes())?;
        for word in [check, size32(packed)?, size32(size)?] {
            out.write_all(&word.to_le_bytes())?;
        }
        listed.push((name, check, packed, size, offset));
    }
    let start = out.written;
    for (name, check, packed, size, offset) in &listed {
        out.write_all(&LISTED.to_le_bytes())?;
        for half in [20, 20, FLAGS, DEFLATED, time, date] {
            out.write_all(&half.to_le_bytes())?;
        }
        for word in [*check, size32(*packed)?, size32(*size)?] {
            out.write_all(&word.to_le_bytes())?;
        }
        for half in [name.len() as u16, 0, 0, 0, 0] {
            out.write_all(&half.to_le_bytes())?;
        }
        out.write_all(&0u32.to_le_bytes())?;
        out.write_all(&size32(*offset)?.to_le_bytes())?;
        out.write_all(name)?;
    }
    let length = out.written - start;
    out.write_all(&END.to_le_bytes())?;
    let count = u16::try_from(listed.len()).map_err(|_| io::Error::other("trop de fichiers"))?;
    for half in [0, 0, count, count] {
        out.write_all(&half.to_le_bytes())?;
    }
    for word in [size32(length)?, size32(start)?] {
        out.write_all(&word.to_le_bytes())?;
    }
    out.write_all(&0u16.to_le_bytes())?;
    let file = out.inner.into_inner().map_err(io::IntoInnerError::into_error)?;
    file.sync_all()
}

/// Compresses what is read into what is written. Gives its check and its size.
fn deflate(from: &mut dyn Read, to: &mut dyn Write) -> io::Result<(u32, u64)> {
    let mut compressor = CompressorOxide::default();
    compressor.set_format_and_level(DataFormat::Raw, 6);
    let (mut input, mut output) = (vec![0; CHUNK], vec![0; CHUNK]);
    let (mut check, mut size) = (0, 0u64);
    loop {
        let read = from.read(&mut input)?;
        check = crc(check, &input[..read]);
        size += read as u64;
        let flush = if read == 0 { MZFlush::Finish } else { MZFlush::None };
        let mut rest = &input[..read];
        loop {
            let done = miniz_oxide::deflate::stream::deflate(&mut compressor, rest, &mut output, flush);
            to.write_all(&output[..done.bytes_written])?;
            rest = &rest[done.bytes_consumed..];
            match done.status {
                Ok(MZStatus::StreamEnd) => return Ok((check, size)),
                Ok(_) if rest.is_empty() && flush == MZFlush::None => break,
                Ok(_) => {}
                // Nothing more to write until more is read.
                Err(MZError::Buf) if flush == MZFlush::None => break,
                Err(_) => return Err(io::Error::other("compression impossible")),
            }
        }
    }
}

/// Why an archive cannot be read: a code the server knew, and what it said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub code: &'static str,
    pub text: &'static str,
}

const BROKEN: Fault =
    Fault { code: "ZIP_ARCHIVE_INVALID", text: "Ce fichier n'est pas une archive lisible." };

/// A file of an archive, as its list says it is.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub packed: u64,
    /// Its kind and rights, when it was put in on Unix.
    pub unix: Option<u32>,
    method: u16,
    offset: u64,
}

impl Entry {
    pub fn directory(&self) -> bool {
        self.name.ends_with('/')
    }
}

pub struct Archive {
    file: File,
    pub entries: Vec<Entry>,
}

fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// A name written in the old encoding of DOS: only its plain letters are kept as they are.
fn named(bytes: &[u8], utf8: bool) -> Result<String, Fault> {
    if utf8 {
        return String::from_utf8(bytes.to_vec()).map_err(|_| BROKEN);
    }
    Ok(bytes
        .iter()
        .map(|byte| if byte.is_ascii() { char::from(*byte) } else { char::REPLACEMENT_CHARACTER })
        .collect())
}

impl Archive {
    /// Reads the list of an archive, at most `most` entries of it.
    pub fn open(path: &Path, most: usize) -> Result<Archive, Fault> {
        let mut file = File::open(path).map_err(|_| BROKEN)?;
        let length = file.metadata().map_err(|_| BROKEN)?.len();
        let tail = length.min(22 + 0xFFFF);
        let mut end = vec![0; tail as usize];
        file.seek(SeekFrom::Start(length - tail)).map_err(|_| BROKEN)?;
        file.read_exact(&mut end).map_err(|_| BROKEN)?;
        let at = (0..end.len().saturating_sub(21)).rev().find(|at| word(&end, *at) == END).ok_or(BROKEN)?;
        let (disk, first, here, count) =
            (half(&end, at + 4), half(&end, at + 6), half(&end, at + 8), half(&end, at + 10));
        let (listed, start) = (u64::from(word(&end, at + 12)), u64::from(word(&end, at + 16)));
        let found = length - tail + at as u64;
        if disk != 0 || first != 0 || here != count || count == 0xFFFF || start + listed > found {
            return Err(BROKEN);
        }
        let mut list = vec![0; listed as usize];
        file.seek(SeekFrom::Start(start)).map_err(|_| BROKEN)?;
        file.read_exact(&mut list).map_err(|_| BROKEN)?;
        let (mut entries, mut at) = (Vec::new(), 0);
        while entries.len() < usize::from(count) {
            if at + 46 > list.len() || word(&list, at) != LISTED {
                return Err(BROKEN);
            }
            let flags = half(&list, at + 8);
            let method = half(&list, at + 10);
            let (packed, size) = (u64::from(word(&list, at + 20)), u64::from(word(&list, at + 24)));
            let (name, extra, note) = (
                usize::from(half(&list, at + 28)),
                usize::from(half(&list, at + 30)),
                usize::from(half(&list, at + 32)),
            );
            let offset = u64::from(word(&list, at + 42));
            let unix = (half(&list, at + 4) >> 8 == 3).then(|| word(&list, at + 38) >> 16);
            let next = at + 46 + name + extra + note;
            if next > list.len() || flags & 1 == 1 || ![STORED, DEFLATED].contains(&method) {
                return Err(BROKEN);
            }
            let name = named(&list[at + 46..at + 46 + name], flags & 0x0800 != 0)?;
            if offset + packed > start {
                return Err(BROKEN);
            }
            entries.push(Entry { name, size, packed, unix, method, offset });
            if entries.len() > most {
                return Err(Fault {
                    code: "ZIP_TOO_MANY_ENTRIES",
                    text: "Archive contains too many entries.",
                });
            }
            at = next;
        }
        Ok(Archive { file, entries })
    }

    /// What an entry holds, never more nor less than its list says.
    pub fn read(&self, entry: &Entry) -> Result<impl Read + '_, Fault> {
        let mut file = &self.file;
        let mut local = [0; 30];
        file.seek(SeekFrom::Start(entry.offset)).map_err(|_| BROKEN)?;
        file.read_exact(&mut local).map_err(|_| BROKEN)?;
        if word(&local, 0) != LOCAL {
            return Err(BROKEN);
        }
        let skip = u64::from(half(&local, 26)) + u64::from(half(&local, 28));
        let begin = entry.offset + 30 + skip;
        file.seek(SeekFrom::Start(begin)).map_err(|_| BROKEN)?;
        let packed = BufReader::new(file).take(entry.packed);
        Ok(Bounded {
            inner: match entry.method {
                DEFLATED => Inner::Deflated(Inflating::new(packed)),
                _ => Inner::Stored(packed),
            },
            left: entry.size,
        })
    }
}

enum Inner<R: Read> {
    Stored(R),
    Deflated(Inflating<R>),
}

/// Exactly the size the list announced, or an error.
struct Bounded<R: Read> {
    inner: Inner<R>,
    left: u64,
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let read = match &mut self.inner {
            Inner::Stored(inner) => inner.read(buffer)?,
            Inner::Deflated(inner) => inner.read(buffer)?,
        };
        match read as u64 {
            0 if self.left > 0 => Err(io::Error::other("not enough bytes in the stream")),
            more if more > self.left => Err(io::Error::other("too many bytes in the stream")),
            more => {
                self.left -= more;
                Ok(read)
            }
        }
    }
}

struct Inflating<R: Read> {
    from: R,
    state: Box<InflateState>,
    input: Vec<u8>,
    start: usize,
    end: usize,
    over: bool,
}

impl<R: Read> Inflating<R> {
    fn new(from: R) -> Inflating<R> {
        let state = InflateState::new_boxed(DataFormat::Raw);
        Inflating { from, state, input: vec![0; CHUNK], start: 0, end: 0, over: false }
    }
}

impl<R: Read> Read for Inflating<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.over {
                return Ok(0);
            }
            let mut exhausted = false;
            if self.start == self.end {
                self.start = 0;
                self.end = self.from.read(&mut self.input)?;
                exhausted = self.end == 0;
            }
            let given = &self.input[self.start..self.end];
            let done = miniz_oxide::inflate::stream::inflate(&mut self.state, given, buffer, MZFlush::None);
            self.start += done.bytes_consumed;
            match done.status {
                Ok(MZStatus::StreamEnd) => self.over = true,
                Ok(_) | Err(MZError::Buf) if done.bytes_written == 0 && exhausted => {
                    return Err(io::Error::other("archive cut short"));
                }
                Ok(_) | Err(MZError::Buf) => {}
                Err(_) => return Err(io::Error::other("invalid compressed data")),
            }
            if done.bytes_written > 0 {
                return Ok(done.bytes_written);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_back() {
        let folder = std::env::temp_dir().join(format!("quicknote-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let big: Vec<u8> = (0..300_000u32).map(|at| (at * 7 % 251) as u8).collect();
        std::fs::write(folder.join("big.bin"), &big).unwrap();
        let archive = folder.join("a.zip");
        write(
            &archive,
            &[
                ("manifest.json", Source::Bytes(b"{}")),
                ("uploads/big.bin", Source::File(&folder.join("big.bin"))),
                ("vide", Source::Bytes(b"")),
            ],
        )
        .unwrap();
        assert!(write(&archive, &[]).is_err(), "never over a former one");
        let read = Archive::open(&archive, 10).unwrap();
        let names: Vec<&str> = read.entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["manifest.json", "uploads/big.bin", "vide"]);
        let mut back = Vec::new();
        read.read(&read.entries[1]).unwrap().read_to_end(&mut back).unwrap();
        assert_eq!(back, big);
        assert_eq!(crc(0, b"123456789"), 0xCBF4_3926);
        assert_eq!(Archive::open(&archive, 2).err().unwrap().code, "ZIP_TOO_MANY_ENTRIES");

        // A list that lies about a size is caught as it is read.
        let mut bytes = std::fs::read(&archive).unwrap();
        let listed = bytes.windows(4).rposition(|four| four == LISTED.to_le_bytes()).unwrap();
        bytes[listed + 24] = 1;
        std::fs::write(folder.join("b.zip"), &bytes).unwrap();
        let lying = Archive::open(&folder.join("b.zip"), 10).unwrap();
        let mut back = Vec::new();
        assert!(lying.read(&lying.entries[2]).unwrap().read_to_end(&mut back).is_err());
        std::fs::write(folder.join("c.zip"), b"PK pas une archive").unwrap();
        assert_eq!(Archive::open(&folder.join("c.zip"), 10).err().unwrap(), BROKEN);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
