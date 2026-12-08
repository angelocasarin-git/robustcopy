use crate::classify::FileClass;
use crate::config::Config;
use crate::stats::RunStats;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Logger {
    inner: Mutex<LoggerInner>,
}

struct LoggerInner {
    write_stdout: bool,
    file: Option<BufWriter<File>>,
}

impl Logger {
    pub fn new(cfg: &Config) -> Result<Self, String> {
        let mut write_stdout = true;
        let mut file = None;

        if let Some(ref target) = cfg.log_target {
            let f = if target.append {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&target.path)
            } else {
                OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&target.path)
            }
            .map_err(|e| format!("Failed to open log file \"{}\": {e}", target.path.display()))?;

            file = Some(BufWriter::new(f));
            write_stdout = cfg.tee;
        }

        Ok(Self {
            inner: Mutex::new(LoggerInner { write_stdout, file }),
        })
    }

    pub fn line(&self, msg: &str) {
        let mut guard = self.inner.lock().unwrap();
        if guard.write_stdout {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{msg}");
        }
        if let Some(ref mut f) = guard.file {
            let _ = writeln!(f, "{msg}");
        }
    }

    pub fn error_line(&self, msg: &str) {
        let mut guard = self.inner.lock().unwrap();
        if guard.write_stdout || guard.file.is_none() {
            let mut err = io::stderr().lock();
            let _ = writeln!(err, "{msg}");
        }
        if let Some(ref mut f) = guard.file {
            let _ = writeln!(f, "{msg}");
        }
    }

    pub fn flush(&self) {
        let mut guard = self.inner.lock().unwrap();
        if guard.write_stdout {
            let _ = io::stdout().flush();
        }
        if let Some(ref mut f) = guard.file {
            let _ = f.flush();
        }
    }
}

pub fn format_local_datetime(st: SystemTime) -> String {
    let secs = match st.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as libc::time_t,
        Err(_) => 0,
    };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&secs, &mut tm);
    }
    format!(
        "{:04}/{:02}/{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

pub fn format_human_bytes(bytes: u64) -> String {
    const K: f64 = 1024.0;
    const M: f64 = K * 1024.0;
    const G: f64 = M * 1024.0;
    const T: f64 = G * 1024.0;
    let b = bytes as f64;
    if b >= T {
        format!("{:.2} t", b / T)
    } else if b >= G {
        format!("{:.2} g", b / G)
    } else if b >= M {
        format!("{:.2} m", b / M)
    } else if b >= K {
        format!("{:.2} k", b / K)
    } else {
        format!("{bytes}")
    }
}

pub fn format_hms(ns: u64) -> String {
    let total_secs = ns / 1_000_000_000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    format!("{hours}:{mins:02}:{secs:02}")
}

pub fn print_header(logger: &Logger, cfg: &Config, started_at: SystemTime) {
    if cfg.no_job_header {
        return;
    }
    let sep = "-------------------------------------------------------------------------------";
    logger.line("");
    logger.line(sep);
    logger.line(&format!(
        "   ROBORUSTCOPY :: Robust File Copy for Linux  v{}",
        env!("CARGO_PKG_VERSION")
    ));
    logger.line(sep);
    logger.line("");
    logger.line(&format!("  Started : {}", format_local_datetime(started_at)));
    if let Some(ref src) = cfg.source {
        logger.line(&format!("   Source : {}", src.display()));
    }
    if let Some(ref dst) = cfg.destination {
        logger.line(&format!("     Dest : {}", dst.display()));
    }
    logger.line("");
    logger.line(&format!("    Files : {}", cfg.effective_files_spec().join(" ")));
    if !cfg.exclude_files.is_empty() {
        logger.line(&format!("Exc Files : {}", cfg.exclude_files.join(" ")));
    }
    if !cfg.exclude_dirs.is_empty() {
        logger.line(&format!(" Exc Dirs : {}", cfg.exclude_dirs.join(" ")));
    }
    logger.line("");

    let mut opts = cfg.raw_options_summary.clone();
    opts.push(format!("/DCOPY:{}", cfg.dcopy_flags.to_flag_string()));
    opts.push(format!("/COPY:{}", cfg.copy_flags.to_flag_string()));
    opts.push(format!("/R:{}", cfg.retries));
    opts.push(format!("/W:{}", cfg.wait_secs));
    logger.line(&format!("  Options : {}", opts.join(" ")));
    logger.line("");
    logger.line(sep);
    logger.line("");
}

pub fn log_directory(
    logger: &Logger,
    cfg: &Config,
    label: &str,
    count: Option<usize>,
    dir_path: &Path,
) {
    if cfg.no_dir_list {
        return;
    }
    let count_str = count
        .map(|c| format!("{c:>8}"))
        .unwrap_or_else(|| "        ".to_string());
    let cls = if cfg.no_class {
        String::new()
    } else {
        format!("{label:<13} ")
    };
    logger.line(&format!("\t{cls}{count_str}\t{}", dir_path.display()));
}

pub fn log_file(
    logger: &Logger,
    cfg: &Config,
    class: FileClass,
    size: u64,
    mtime: Option<SystemTime>,
    display_path: &Path,
) {
    if cfg.no_file_list {
        return;
    }
    let class_col = if cfg.no_class {
        String::new()
    } else {
        format!("{:>12}  ", class.label())
    };
    let size_col = if cfg.no_size {
        String::new()
    } else if cfg.bytes {
        format!("{size:>14}  ")
    } else {
        format!("{:>10}  ", format_human_bytes(size))
    };
    let ts_col = if cfg.timestamps {
        match mtime {
            Some(t) => format!("{}  ", format_local_datetime(t)),
            None => "                     ".to_string(),
        }
    } else {
        String::new()
    };

    logger.line(&format!(
        "\t  {class_col}{size_col}{ts_col}{}",
        display_path.display()
    ));
}

pub fn print_summary(logger: &Logger, cfg: &Config, stats: &RunStats, ended_at: SystemTime) {
    if cfg.no_job_summary {
        return;
    }
    let sep = "------------------------------------------------------------------------------";
    logger.line("");
    logger.line(sep);
    logger.line("               Total    Copied   Skipped  Mismatch    FAILED    Extras");

    let d = stats.dirs.snapshot();
    logger.line(&format!(
        "    Dirs : {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}",
        d[0], d[1], d[2], d[3], d[4], d[5]
    ));

    let f = stats.files.snapshot();
    logger.line(&format!(
        "   Files : {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}",
        f[0], f[1], f[2], f[3], f[4], f[5]
    ));

    let b = stats.bytes.snapshot();
    let fmt_b = |v: u64| {
        if cfg.bytes {
            format!("{v}")
        } else {
            format_human_bytes(v)
        }
    };
    logger.line(&format!(
        "   Bytes : {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}",
        fmt_b(b[0]),
        fmt_b(b[1]),
        fmt_b(b[2]),
        fmt_b(b[3]),
        fmt_b(b[4]),
        fmt_b(b[5])
    ));

    let total_ns = stats.total_ns.load(Ordering::Relaxed);
    let copy_ns = stats.copy_ns.load(Ordering::Relaxed);
    let fail_ns = stats.retry_wait_ns.load(Ordering::Relaxed);
    let extra_ns = total_ns.saturating_sub(copy_ns.saturating_add(fail_ns));

    logger.line(&format!(
        "   Times : {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}",
        format_hms(total_ns),
        format_hms(copy_ns),
        "0:00:00",
        "0:00:00",
        format_hms(fail_ns),
        format_hms(extra_ns)
    ));
    logger.line("");

    let copied_bytes = b[1];
    if copied_bytes > 0 && copy_ns > 0 {
        let secs = (copy_ns as f64) / 1_000_000_000.0;
        let bytes_per_sec = (copied_bytes as f64) / secs;
        let mb_per_min = (copied_bytes as f64 / (1024.0 * 1024.0)) / (secs / 60.0);
        logger.line(&format!("   Speed : {:>20} Bytes/sec.", format!("{bytes_per_sec:.0}")));
        logger.line(&format!("   Speed : {:>20} MegaBytes/min.", format!("{mb_per_min:.3}")));
    }

    logger.line(&format!("   Ended : {}", format_local_datetime(ended_at)));
    logger.line("");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_and_hms() {
        assert_eq!(format_human_bytes(512), "512");
        assert_eq!(format_human_bytes(2048), "2.00 k");
        assert_eq!(format_human_bytes(5 * 1024 * 1024), "5.00 m");
        assert_eq!(format_hms(3_661_000_000_000), "1:01:01");
    }
}
