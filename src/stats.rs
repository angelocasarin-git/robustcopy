use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct RowCounters {
    pub total: AtomicU64,
    pub copied: AtomicU64,
    pub skipped: AtomicU64,
    pub mismatch: AtomicU64,
    pub failed: AtomicU64,
    pub extras: AtomicU64,
}

impl RowCounters {
    pub fn snapshot(&self) -> [u64; 6] {
        [
            self.total.load(Ordering::Relaxed),
            self.copied.load(Ordering::Relaxed),
            self.skipped.load(Ordering::Relaxed),
            self.mismatch.load(Ordering::Relaxed),
            self.failed.load(Ordering::Relaxed),
            self.extras.load(Ordering::Relaxed),
        ]
    }
}

#[derive(Debug, Default)]
pub struct RunStats {
    pub dirs: RowCounters,
    pub files: RowCounters,
    pub bytes: RowCounters,
    pub copy_ns: AtomicU64,
    pub retry_wait_ns: AtomicU64,
    pub total_ns: AtomicU64,
    pub extra_ns: AtomicU64,
}

impl RunStats {
    pub fn record_dir_total(&self) {
        self.dirs.total.fetch_add(1, Ordering::Relaxed);
    }
    pub fn record_dir_copied(&self) {
        self.dirs.copied.fetch_add(1, Ordering::Relaxed);
    }
    pub fn record_dir_skipped(&self) {
        self.dirs.skipped.fetch_add(1, Ordering::Relaxed);
    }
    pub fn record_dir_mismatch(&self) {
        self.dirs.mismatch.fetch_add(1, Ordering::Relaxed);
    }
    pub fn record_dir_failed(&self) {
        self.dirs.failed.fetch_add(1, Ordering::Relaxed);
    }
    pub fn record_dir_extra(&self) {
        self.dirs.extras.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_file_copied(&self, size: u64, elapsed_ns: u64) {
        self.files.total.fetch_add(1, Ordering::Relaxed);
        self.files.copied.fetch_add(1, Ordering::Relaxed);
        self.bytes.total.fetch_add(size, Ordering::Relaxed);
        self.bytes.copied.fetch_add(size, Ordering::Relaxed);
        self.copy_ns.fetch_add(elapsed_ns, Ordering::Relaxed);
    }

    pub fn record_file_skipped(&self, size: u64) {
        self.files.total.fetch_add(1, Ordering::Relaxed);
        self.files.skipped.fetch_add(1, Ordering::Relaxed);
        self.bytes.total.fetch_add(size, Ordering::Relaxed);
        self.bytes.skipped.fetch_add(size, Ordering::Relaxed);
    }

    pub fn record_file_mismatch(&self, size: u64) {
        self.files.total.fetch_add(1, Ordering::Relaxed);
        self.files.mismatch.fetch_add(1, Ordering::Relaxed);
        self.bytes.total.fetch_add(size, Ordering::Relaxed);
        self.bytes.mismatch.fetch_add(size, Ordering::Relaxed);
    }

    pub fn record_file_failed(&self, size: u64) {
        self.files.total.fetch_add(1, Ordering::Relaxed);
        self.files.failed.fetch_add(1, Ordering::Relaxed);
        self.bytes.total.fetch_add(size, Ordering::Relaxed);
        self.bytes.failed.fetch_add(size, Ordering::Relaxed);
    }

    pub fn record_file_extra(&self, size: u64) {
        self.files.extras.fetch_add(1, Ordering::Relaxed);
        self.bytes.extras.fetch_add(size, Ordering::Relaxed);
    }

    pub fn add_retry_wait_ns(&self, ns: u64) {
        self.retry_wait_ns.fetch_add(ns, Ordering::Relaxed);
    }

    /// Computes Robocopy's bitmapped exit code:
    /// 0 = No files copied, no errors
    /// 1 = One or more files copied (or dirs created/copied)
    /// 2 = Extra files or directories detected
    /// 4 = Mismatched files or directories detected
    /// 8 = Failed copies/deletes (retry limit exceeded)
    pub fn exit_code(&self) -> u8 {
        let mut code = 0u8;
        if self.files.copied.load(Ordering::Relaxed) > 0
            || self.dirs.copied.load(Ordering::Relaxed) > 0
        {
            code |= 1;
        }
        if self.files.extras.load(Ordering::Relaxed) > 0
            || self.dirs.extras.load(Ordering::Relaxed) > 0
        {
            code |= 2;
        }
        if self.files.mismatch.load(Ordering::Relaxed) > 0
            || self.dirs.mismatch.load(Ordering::Relaxed) > 0
        {
            code |= 4;
        }
        if self.files.failed.load(Ordering::Relaxed) > 0
            || self.dirs.failed.load(Ordering::Relaxed) > 0
        {
            code |= 8;
        }
        code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmapped_exit_codes() {
        let stats = RunStats::default();
        assert_eq!(stats.exit_code(), 0);

        stats.record_file_skipped(100);
        assert_eq!(stats.exit_code(), 0);

        stats.record_file_copied(50, 1000);
        assert_eq!(stats.exit_code(), 1);

        stats.record_file_extra(10);
        assert_eq!(stats.exit_code(), 3);

        stats.record_file_mismatch(20);
        assert_eq!(stats.exit_code(), 7);

        stats.record_file_failed(30);
        assert_eq!(stats.exit_code(), 15);
    }
}
