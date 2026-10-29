//! Minimal zip reader for the client jar: central directory index, stored and DEFLATE entries.
//! Reads entries on demand from the file, so the 24 MB jar is never held in memory.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug)]
struct Entry {
    method: u16,
    compressed: u64,
    size: u64,
    local_header: u64,
}

pub struct Zip {
    file: Mutex<File>,
    entries: HashMap<String, Entry>,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_owned())
}

fn u16le(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

impl Zip {
    pub fn open(path: &Path) -> io::Result<Zip> {
        let mut file = File::open(path)?;
        let len = file.seek(SeekFrom::End(0))?;
        // End of central directory: 22 bytes plus up to 64 KiB of comment.
        let tail_len = len.min(22 + 65535);
        file.seek(SeekFrom::Start(len - tail_len))?;
        let mut tail = vec![0u8; tail_len as usize];
        file.read_exact(&mut tail)?;
        let eocd = (0..=tail.len() - 22)
            .rev()
            .find(|&i| u32le(&tail, i) == 0x0605_4b50)
            .ok_or_else(|| bad("not a zip file (no end of central directory)"))?;
        let count = u16le(&tail, eocd + 10) as usize;
        let cd_size = u32le(&tail, eocd + 12) as u64;
        let cd_offset = u32le(&tail, eocd + 16) as u64;
        if cd_offset == 0xFFFF_FFFF || count == 0xFFFF {
            return Err(bad("zip64 archives are not supported"));
        }
        file.seek(SeekFrom::Start(cd_offset))?;
        let mut cd = vec![0u8; cd_size as usize];
        file.read_exact(&mut cd)?;

        let mut entries = HashMap::with_capacity(count);
        let mut p = 0;
        for _ in 0..count {
            if p + 46 > cd.len() || u32le(&cd, p) != 0x0201_4b50 {
                return Err(bad("corrupt central directory"));
            }
            let method = u16le(&cd, p + 10);
            let compressed = u32le(&cd, p + 20) as u64;
            let size = u32le(&cd, p + 24) as u64;
            let name_len = u16le(&cd, p + 28) as usize;
            let extra_len = u16le(&cd, p + 30) as usize;
            let comment_len = u16le(&cd, p + 32) as usize;
            let local_header = u32le(&cd, p + 42) as u64;
            let name = String::from_utf8_lossy(&cd[p + 46..p + 46 + name_len]).into_owned();
            entries.insert(
                name,
                Entry {
                    method,
                    compressed,
                    size,
                    local_header,
                },
            );
            p += 46 + name_len + extra_len + comment_len;
        }
        Ok(Zip {
            file: Mutex::new(file),
            entries,
        })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    pub fn read(&self, name: &str) -> io::Result<Vec<u8>> {
        let e = *self
            .entries
            .get(name)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, name.to_owned()))?;
        if e.size > 64 << 20 {
            return Err(bad("entry too large"));
        }
        let mut f = self.file.lock().unwrap();
        f.seek(SeekFrom::Start(e.local_header))?;
        let mut hdr = [0u8; 30];
        f.read_exact(&mut hdr)?;
        if u32le(&hdr, 0) != 0x0403_4b50 {
            return Err(bad("corrupt local header"));
        }
        let skip = u16le(&hdr, 26) as i64 + u16le(&hdr, 28) as i64;
        f.seek(SeekFrom::Current(skip))?;
        let mut data = vec![0u8; e.compressed as usize];
        f.read_exact(&mut data)?;
        drop(f);
        match e.method {
            0 => Ok(data),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(&data, e.size as usize)
                .map_err(|err| bad(&format!("inflate {name}: {:?}", err.status))),
            m => Err(bad(&format!("unsupported zip method {m} for {name}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a two-entry zip (one stored, one deflated) by hand.
    fn make_zip() -> Vec<u8> {
        let files: [(&str, &[u8], bool); 2] = [
            ("a.txt", b"hello", false),
            ("dir/b.txt", b"deflate me deflate me deflate me", true),
        ];
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data, deflate) in files {
            let body = if deflate {
                miniz_oxide::deflate::compress_to_vec(data, 6)
            } else {
                data.to_vec()
            };
            let offset = out.len() as u32;
            let method: u16 = if deflate { 8 } else { 0 };
            out.extend(0x0403_4b50u32.to_le_bytes());
            out.extend([20, 0, 0, 0]);
            out.extend(method.to_le_bytes());
            out.extend([0; 8]); // time, date, crc (not checked)
            out.extend((body.len() as u32).to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
            out.extend(0u16.to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(&body);
            cd.extend(0x0201_4b50u32.to_le_bytes());
            cd.extend([20, 0, 20, 0, 0, 0]);
            cd.extend(method.to_le_bytes());
            cd.extend([0; 8]);
            cd.extend((body.len() as u32).to_le_bytes());
            cd.extend((data.len() as u32).to_le_bytes());
            cd.extend((name.len() as u16).to_le_bytes());
            cd.extend([0; 12]); // extra, comment, disk, attrs
            cd.extend(offset.to_le_bytes());
            cd.extend(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        out.extend(&cd);
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0; 4]);
        out.extend(2u16.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend((cd.len() as u32).to_le_bytes());
        out.extend(cd_offset.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    #[test]
    fn reads_stored_and_deflated() {
        let dir = std::env::temp_dir().join(format!("mcrs-zip-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.zip");
        std::fs::write(&path, make_zip()).unwrap();
        let z = Zip::open(&path).unwrap();
        assert_eq!(z.len(), 2);
        assert_eq!(z.read("a.txt").unwrap(), b"hello");
        assert_eq!(
            z.read("dir/b.txt").unwrap(),
            b"deflate me deflate me deflate me"
        );
        assert!(z.read("missing").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
