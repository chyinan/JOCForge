// pattern: Imperative Shell
//! Native provisional pair staging. Only a completed sync and exact readback release an owner.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    sync::atomic::{AtomicBool, Ordering},
};

use jocforge_domain::publication::{Flat7xAuOutputOwner, PendingFlat7xBatch};

/// The caller must abandon the attempt on any error. Partial files are never published.
pub fn commit_flat7x_batch(
    file: &mut File,
    pending: PendingFlat7xBatch,
    cancelled: &AtomicBool,
) -> io::Result<Flat7xAuOutputOwner> {
    let readback = write_batch(file, pending.offset(), pending.bytes(), cancelled, |file| {
        file.sync_all()
    })?;
    // SAFETY: write_batch checked the exact offset, flushed, synced and read back this file.
    #[allow(unsafe_code)]
    unsafe { pending.accept_durable_readback(&readback) }
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "batch ledger mismatch"))
}

fn write_batch<S: Read + Write + Seek>(
    file: &mut S,
    offset: u64,
    bytes: &[u8],
    cancelled: &AtomicBool,
    sync: impl FnOnce(&mut S) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let check = || {
        if cancelled.load(Ordering::Relaxed) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "batch cancelled",
            ))
        } else {
            Ok(())
        }
    };
    check()?;
    if file.seek(SeekFrom::End(0))? != offset {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "batch offset mismatch",
        ));
    }
    file.write_all(bytes)?;
    file.flush()?;
    check()?;
    sync(file)?;
    check()?;
    file.seek(SeekFrom::Start(offset))?;
    let mut readback = vec![0; bytes.len()];
    file.read_exact(&mut readback)?;
    if readback != bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "batch readback mismatch",
        ));
    }
    check()?;
    Ok(readback)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn verifies_complete_batches_and_short_tail_at_exact_offsets() {
        let mut file = Cursor::new(Vec::new());
        let cancelled = AtomicBool::new(false);
        let mut offset = 0;
        for count in [256, 256, 3] {
            let bytes = vec![0x61; count * 4096];
            let result = write_batch(&mut file, offset, &bytes, &cancelled, |_| Ok(())).unwrap();
            assert_eq!(result, bytes);
            offset += bytes.len() as u64;
        }
        assert_eq!(file.get_ref().len() as u64, offset);
        assert!(write_batch(&mut file, 0, &[1], &cancelled, |_| Ok(())).is_err());
    }

    #[test]
    fn changed_bytes_after_sync_cannot_commit_a_batch() {
        let mut file = Cursor::new(Vec::new());
        let error = write_batch(
            &mut file,
            0,
            &[1, 2, 3, 4],
            &AtomicBool::new(false),
            |file| {
                file.get_mut()[2] ^= 1;
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn short_write_stops_before_sync_or_readback() {
        use std::io::{Read, Seek, SeekFrom, Write};
        struct PartialFile(Cursor<Vec<u8>>);
        impl Read for PartialFile {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.0.read(buf)
            }
        }
        impl Seek for PartialFile {
            fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
                self.0.seek(position)
            }
        }
        impl Write for PartialFile {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.0.position() != 0 {
                    return Ok(0);
                }
                self.0.write(&bytes[..7])
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut file = PartialFile(Cursor::new(Vec::new()));
        let error = write_batch(&mut file, 0, &[0; 4096], &AtomicBool::new(false), |_| {
            panic!("partial writes must never be synced as a completed batch")
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        assert_eq!(file.0.get_ref().len(), 7);
    }

    #[test]
    fn failure_never_returns_verified_bytes() {
        let bytes = vec![0x23; 256 * 4096];
        let cancelled = AtomicBool::new(false);
        let mut file = Cursor::new(Vec::new());
        assert!(
            write_batch(&mut file, 0, &bytes, &cancelled, |_| Err(io::Error::other(
                "sync"
            )))
            .is_err()
        );
        let mut file = Cursor::new(Vec::new());
        assert!(
            write_batch(&mut file, 0, &bytes, &cancelled, |f| {
                f.get_mut()[4096] ^= 1;
                Ok(())
            })
            .is_err()
        );
        let mut file = Cursor::new(Vec::new());
        assert!(
            write_batch(&mut file, 0, &bytes, &cancelled, |f| {
                f.get_mut().truncate(4096);
                Ok(())
            })
            .is_err()
        );
        let mut file = Cursor::new(Vec::new());
        assert!(
            write_batch(&mut file, 0, &bytes, &cancelled, |_| {
                cancelled.store(true, Ordering::Relaxed);
                Ok(())
            })
            .is_err()
        );
        let mut file = Cursor::new(Vec::new());
        assert!(write_batch(&mut file, 0, &bytes, &cancelled, |_| Ok(())).is_err());
        assert!(file.get_ref().is_empty());
    }
}
