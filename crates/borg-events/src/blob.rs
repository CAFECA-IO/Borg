//! Info: (20261219 - Luphia) 內容定址的 blob 儲存：`<dir>/<前 2 碼>/<雜湊>`。寫入先寫暫存檔再改名，讀取時驗證雜湊。

use borg_types::{sha256, Hash32};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub struct BlobStore {
    dir: Option<PathBuf>,
    mem: HashMap<Hash32, Vec<u8>>,
}

impl BlobStore {
    pub fn in_memory() -> BlobStore {
        BlobStore {
            dir: None,
            mem: HashMap::new(),
        }
    }

    pub fn open(dir: impl AsRef<Path>) -> io::Result<BlobStore> {
        fs::create_dir_all(dir.as_ref())?;
        Ok(BlobStore {
            dir: Some(dir.as_ref().to_path_buf()),
            mem: HashMap::new(),
        })
    }

    fn path(&self, h: &Hash32) -> Option<PathBuf> {
        let hex = h.to_hex();
        self.dir.as_ref().map(|d| d.join(&hex[..2]).join(hex))
    }

    pub fn put(&mut self, data: &[u8]) -> io::Result<Hash32> {
        let h = sha256(data);
        match self.path(&h) {
            Some(p) => {
                if !p.exists() {
                    let parent = p.parent().expect("has parent");
                    fs::create_dir_all(parent)?;
                    let tmp = parent.join(format!(".{}.tmp", h.to_hex()));
                    let mut f = fs::File::create(&tmp)?;
                    f.write_all(data)?;
                    f.sync_data()?;
                    fs::rename(&tmp, &p)?;
                }
            }
            None => {
                self.mem.insert(h, data.to_vec());
            }
        }
        Ok(h)
    }

    /// Info: (20261219 - Luphia) 讀取並驗證雜湊；內容被改過就回傳錯誤。
    pub fn get(&self, h: &Hash32) -> io::Result<Vec<u8>> {
        let data = match self.path(h) {
            Some(p) => fs::read(p)?,
            None => self.mem.get(h).cloned().ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("blob {h} missing"))
            })?,
        };
        if sha256(&data) != *h {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("blob {h} corrupted"),
            ));
        }
        Ok(data)
    }

    /// Info: (20261219 - Luphia) 測試用：直接改寫記憶體中的內容。
    #[doc(hidden)]
    pub fn tamper(&mut self, h: &Hash32, data: &[u8]) {
        if let Some(p) = self.path(h) {
            let _ = fs::write(p, data);
        } else {
            self.mem.insert(*h, data.to_vec());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_integrity() {
        let dir = std::env::temp_dir().join(format!("borg-blob-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for mut b in [BlobStore::in_memory(), BlobStore::open(&dir).unwrap()] {
            let h = b.put(b"hello").unwrap();
            assert_eq!(b.put(b"hello").unwrap(), h);
            assert_eq!(b.get(&h).unwrap(), b"hello");
            b.tamper(&h, b"jello");
            assert_eq!(b.get(&h).unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(
                b.get(&sha256(b"nope")).unwrap_err().kind(),
                io::ErrorKind::NotFound
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
