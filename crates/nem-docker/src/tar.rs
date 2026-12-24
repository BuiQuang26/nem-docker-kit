//! The part of the tar format the container archive API needs: reading an
//! archive as it streams in, and writing the header of a single file.

use std::ops::ControlFlow;

use nem_core::FileKind;

pub(crate) const BLOCK: usize = 512;

/// Longest name or attribute record accepted (a path is at most 4 KiB).
const MAX_META: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TarEntry {
    /// As stored; directories may end in `/`.
    pub path: String,
    pub kind: FileKind,
    pub size: u64,
    pub mode: u32,
    pub mtime: i64,
    pub uid: u64,
    pub gid: u64,
    pub link: Option<String>,
}

pub(crate) enum TarEvent<'a> {
    Entry(TarEntry),
    /// Content of the last entry.
    Data(&'a [u8]),
}

enum State {
    Header,
    /// Content of an entry; `keep` when it is a name or attribute record.
    Content {
        left: u64,
        keep: Option<u8>,
    },
    Padding(usize),
}

/// Values that long-name and PAX records set for the entry after them.
#[derive(Default)]
struct Overrides {
    path: Option<String>,
    link: Option<String>,
    size: Option<u64>,
    uid: Option<u64>,
    gid: Option<u64>,
}

pub(crate) struct TarReader {
    state: State,
    buf: Vec<u8>,
    size: u64,
    next: Overrides,
}

impl TarReader {
    pub fn new() -> Self {
        Self {
            state: State::Header,
            buf: Vec::with_capacity(BLOCK),
            size: 0,
            next: Overrides::default(),
        }
    }

    /// Reads the next piece of the archive. Stops early when `on` breaks;
    /// the reader is not usable after that.
    pub fn feed(
        &mut self,
        mut input: &[u8],
        on: &mut (dyn FnMut(TarEvent<'_>) -> ControlFlow<()> + Send),
    ) -> Result<ControlFlow<()>, String> {
        while !input.is_empty() {
            match &mut self.state {
                State::Header => {
                    let take = input.len().min(BLOCK - self.buf.len());
                    self.buf.extend_from_slice(&input[..take]);
                    input = &input[take..];
                    if self.buf.len() < BLOCK {
                        break;
                    }
                    let block = std::mem::take(&mut self.buf);
                    // Zero blocks end the archive.
                    if block.iter().any(|b| *b != 0) && self.header(&block, on)?.is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                }
                State::Content { left, keep } => {
                    let take = usize::try_from(*left)
                        .unwrap_or(usize::MAX)
                        .min(input.len());
                    let (data, rest) = input.split_at(take);
                    input = rest;
                    *left -= take as u64;
                    let (done, keep) = (*left == 0, *keep);
                    if keep.is_some() {
                        self.buf.extend_from_slice(data);
                    } else if on(TarEvent::Data(data)).is_break() {
                        return Ok(ControlFlow::Break(()));
                    }
                    if done {
                        if let Some(kind) = keep {
                            let record = std::mem::take(&mut self.buf);
                            self.record(kind, &record);
                        }
                        self.after_content();
                    }
                }
                State::Padding(left) => {
                    let take = input.len().min(*left);
                    *left -= take;
                    input = &input[take..];
                    if *left == 0 {
                        self.state = State::Header;
                    }
                }
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn after_content(&mut self) {
        let over = (self.size % BLOCK as u64) as usize;
        self.state = if over == 0 {
            State::Header
        } else {
            State::Padding(BLOCK - over)
        };
    }

    fn header(
        &mut self,
        block: &[u8],
        on: &mut (dyn FnMut(TarEvent<'_>) -> ControlFlow<()> + Send),
    ) -> Result<ControlFlow<()>, String> {
        let stored = number(&block[148..156]).ok_or("bad tar header")?;
        if stored != checksum(block) {
            return Err("bad tar header checksum".into());
        }
        let kind = block[156];
        let size = number(&block[124..136]).ok_or("bad tar entry size")?;

        if matches!(kind, b'x' | b'g' | b'L' | b'K') {
            if size > MAX_META {
                return Err("tar attribute record is too long".into());
            }
            self.size = size;
            self.state = State::Content {
                left: size,
                keep: Some(kind),
            };
            if size == 0 {
                self.after_content();
            }
            return Ok(ControlFlow::Continue(()));
        }

        let next = std::mem::take(&mut self.next);
        let mut path = text(&block[..100]);
        // The prefix field is only a prefix in the ustar format.
        if &block[257..263] == b"ustar\0" && block[345] != 0 {
            path = format!("{}/{path}", text(&block[345..500]));
        }
        let link = next.link.unwrap_or_else(|| text(&block[157..257]));
        let kind = match kind {
            // A hard link shares the content of a file seen earlier.
            0 | b'0' | b'1' | b'7' => FileKind::File,
            b'2' => FileKind::Symlink,
            b'5' => FileKind::Dir,
            _ => FileKind::Other,
        };
        self.size = next.size.unwrap_or(size);
        self.state = State::Content {
            left: self.size,
            keep: None,
        };
        let entry = TarEntry {
            path: next.path.unwrap_or(path),
            kind,
            size: self.size,
            mode: number(&block[100..108]).unwrap_or(0) as u32 & 0o7777,
            mtime: number(&block[136..148]).unwrap_or(0) as i64,
            uid: next
                .uid
                .or_else(|| number(&block[108..116]))
                .unwrap_or_default(),
            gid: next
                .gid
                .or_else(|| number(&block[116..124]))
                .unwrap_or_default(),
            link: (kind == FileKind::Symlink).then_some(link),
        };
        if self.size == 0 {
            self.state = State::Header;
        }
        Ok(on(TarEvent::Entry(entry)))
    }

    fn record(&mut self, kind: u8, data: &[u8]) {
        match kind {
            b'L' => self.next.path = Some(text(data)),
            b'K' => self.next.link = Some(text(data)),
            b'x' => {
                for (key, value) in pax_records(data) {
                    let value = String::from_utf8_lossy(value).into_owned();
                    match key {
                        b"path" => self.next.path = Some(value),
                        b"linkpath" => self.next.link = Some(value),
                        b"size" => self.next.size = value.parse().ok(),
                        b"uid" => self.next.uid = value.parse().ok(),
                        b"gid" => self.next.gid = value.parse().ok(),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// `"<length> <key>=<value>\n"`, repeated.
fn pax_records(mut data: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    while let Some(space) = data.iter().position(|b| *b == b' ') {
        let len = std::str::from_utf8(&data[..space])
            .ok()
            .and_then(|s| s.parse::<usize>().ok());
        let Some(len) = len.filter(|n| *n > space + 1 && *n <= data.len()) else {
            break;
        };
        let record = &data[space + 1..len - 1];
        if let Some(eq) = record.iter().position(|b| *b == b'=') {
            out.push((&record[..eq], &record[eq + 1..]));
        }
        data = &data[len..];
    }
    out
}

/// Text up to the first NUL.
fn text(field: &[u8]) -> String {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// Octal digits, or the GNU base-256 form for large values.
fn number(field: &[u8]) -> Option<u64> {
    if field[0] & 0x80 != 0 {
        // Negative values (first byte 0xff) are not used by any field here.
        let first = u64::from(field[0] & 0x7f);
        return field[1..]
            .iter()
            .try_fold(first, |n, b| Some(n.checked_mul(256)? + u64::from(*b)));
    }
    let digits = text(field);
    let digits = digits.trim();
    if digits.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(digits, 8).ok()
}

/// Sum of the header's bytes, its own checksum field read as spaces.
fn checksum(block: &[u8]) -> u64 {
    block
        .iter()
        .enumerate()
        .map(|(i, b)| u64::from(if (148..156).contains(&i) { b' ' } else { *b }))
        .sum()
}

/// Header block(s) of a regular file; its content and padding follow.
pub(crate) fn file_header(
    name: &str,
    size: u64,
    mode: u32,
    (uid, gid): (u64, u64),
    mtime: i64,
) -> Vec<u8> {
    let mut pax = Vec::new();
    if name.len() > 100 || !name.is_ascii() {
        pax_record(&mut pax, "path", name);
    }
    for (key, value, digits) in [("size", size, 11), ("uid", uid, 7), ("gid", gid, 7)] {
        if value >> (3 * digits) != 0 {
            pax_record(&mut pax, key, &value.to_string());
        }
    }
    let mut out = Vec::new();
    if !pax.is_empty() {
        out.extend(block(
            b"PaxHeader",
            pax.len() as u64,
            0o644,
            (0, 0),
            0,
            b'x',
        ));
        out.extend(&pax);
        out.resize(out.len().next_multiple_of(BLOCK), 0);
    }
    let short: Vec<u8> = name.bytes().take(100).collect();
    out.extend(block(&short, size, mode, (uid, gid), mtime, b'0'));
    out
}

fn pax_record(out: &mut Vec<u8>, key: &str, value: &str) {
    // The length counts its own digits.
    let rest = key.len() + value.len() + 3;
    let mut len = rest + 1;
    while rest + len.to_string().len() != len {
        len = rest + len.to_string().len();
    }
    out.extend(format!("{len} {key}={value}\n").bytes());
}

fn block(
    name: &[u8],
    size: u64,
    mode: u32,
    (uid, gid): (u64, u64),
    mtime: i64,
    kind: u8,
) -> [u8; BLOCK] {
    let mut b = [0u8; BLOCK];
    b[..name.len()].copy_from_slice(name);
    let mut octal = |at: usize, digits: usize, value: u64| {
        // Too large values are in the PAX record; keep the field valid.
        let value = if value >> (3 * digits) == 0 { value } else { 0 };
        b[at..at + digits].copy_from_slice(format!("{value:0digits$o}").as_bytes());
    };
    octal(100, 7, u64::from(mode));
    octal(108, 7, uid);
    octal(116, 7, gid);
    octal(124, 11, size);
    octal(136, 11, mtime.max(0) as u64);
    b[156] = kind;
    b[257..265].copy_from_slice(b"ustar\x0000");
    let sum = checksum(&b);
    b[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    b
}

/// Zeros after `size` bytes of content: padding, then the archive's end.
pub(crate) fn file_trailer(size: u64) -> Vec<u8> {
    let over = (size % BLOCK as u64) as usize;
    vec![0; (BLOCK - over) % BLOCK + 2 * BLOCK]
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An archive entry with content, as the daemon would send it.
    pub fn entry(name: &str, kind: u8, link: &str, content: &[u8]) -> Vec<u8> {
        let mut out = file_header(name, content.len() as u64, 0o644, (0, 0), 1_700_000_000);
        let at = out.len() - BLOCK;
        out[at + 156] = kind;
        out[at + 157..at + 157 + link.len()].copy_from_slice(link.as_bytes());
        let sum = checksum(&out[at..]);
        out[at + 148..at + 156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend(content);
        out.resize(out.len().next_multiple_of(BLOCK), 0);
        out
    }

    fn read(archive: &[u8], step: usize) -> Vec<(TarEntry, Vec<u8>)> {
        let mut reader = TarReader::new();
        let mut out: Vec<(TarEntry, Vec<u8>)> = Vec::new();
        for piece in archive.chunks(step) {
            let flow = reader
                .feed(piece, &mut |event| {
                    match event {
                        TarEvent::Entry(e) => out.push((e, Vec::new())),
                        TarEvent::Data(d) => out.last_mut().unwrap().1.extend(d),
                    }
                    ControlFlow::Continue(())
                })
                .unwrap();
            assert!(flow.is_continue());
        }
        out
    }

    #[test]
    fn reads_back_what_it_writes_in_any_pieces() {
        let long = format!("{}/báo cáo.txt", "d".repeat(120));
        let mut archive = entry("etc/", b'5', "", b"");
        archive.extend(entry("etc/hosts", b'0', "", &[7; 513]));
        archive.extend(entry("etc/link", b'2', "../run", b""));
        archive.extend(entry(&long, b'0', "", b"xin"));
        archive.extend([0; 1024]);
        for step in [1, 100, 512, 100_000] {
            let all = read(&archive, step);
            assert_eq!(all.len(), 4);
            assert_eq!(all[0].0.kind, FileKind::Dir);
            assert_eq!((all[1].0.size, all[1].1.len()), (513, 513));
            assert_eq!(all[2].0.link.as_deref(), Some("../run"));
            assert_eq!(
                (all[3].0.path.as_str(), &all[3].1[..]),
                (&long[..], &b"xin"[..])
            );
        }
    }

    #[test]
    fn keeps_values_too_large_for_the_old_fields() {
        let header = file_header("big", 20 << 30, 0o600, (3_000_000, 5), 1);
        let mut seen = None;
        let _ = TarReader::new()
            .feed(&header, &mut |event| {
                if let TarEvent::Entry(e) = event {
                    seen = Some(e);
                }
                ControlFlow::Break(())
            })
            .unwrap();
        let e = seen.unwrap();
        assert_eq!(
            (e.size, e.uid, e.gid, e.mode),
            (20 << 30, 3_000_000, 5, 0o600)
        );
        assert_eq!(
            number(&[0x80, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0]),
            Some(5 << 32)
        );
    }

    #[test]
    fn refuses_what_is_not_tar() {
        let junk = [b'x'; BLOCK];
        assert!(
            TarReader::new()
                .feed(&junk, &mut |_| ControlFlow::Continue(()))
                .is_err()
        );
    }

    #[test]
    fn pads_to_whole_blocks() {
        assert_eq!(file_trailer(0).len(), 1024);
        assert_eq!(file_trailer(1).len(), 1024 + 511);
        assert_eq!(file_trailer(512).len(), 1024);
    }
}
