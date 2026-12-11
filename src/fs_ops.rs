use crate::config::{Config, CopyFlags, DirCopyFlags};
use crate::filter::system_time_to_epoch_nanos;
use std::alloc::{Layout, alloc, dealloc};
use std::ffi::CString;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub const PART_SUFFIX: &str = ".robustcopy.part";
pub const META_SUFFIX: &str = ".robustcopy.part.meta";

pub fn is_restart_temp_name(name: &str) -> bool {
    name.ends_with(PART_SUFFIX) || name.ends_with(META_SUFFIX)
}

pub fn part_paths_for(dst: &Path) -> (PathBuf, PathBuf) {
    let file_name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    let part = parent.join(format!(".{file_name}{PART_SUFFIX}"));
    let meta = parent.join(format!(".{file_name}{META_SUFFIX}"));
    (part, meta)
}

pub fn copy_file_with_options(
    src: &Path,
    dst: &Path,
    src_meta: &Metadata,
    cfg: &Config,
    interrupted: &AtomicBool,
) -> io::Result<()> {
    if cfg.create_zero_byte {
        File::create(dst)?;
        apply_file_metadata(dst, src_meta, cfg.copy_flags, false)?;
        return Ok(());
    }

    if cfg.copy_symlinks && fs::symlink_metadata(src)?.file_type().is_symlink() {
        let target = fs::read_link(src)?;
        if let Ok(existing) = fs::symlink_metadata(dst)
            && (existing.file_type().is_symlink() || existing.is_file())
        {
            fs::remove_file(dst)?;
        }
        symlink(&target, dst)?;
        apply_file_metadata(dst, src_meta, cfg.copy_flags, true)?;
        return Ok(());
    }

    if !cfg.copy_flags.data {
        if !dst.exists() {
            File::create(dst)?;
        }
        apply_file_metadata(dst, src_meta, cfg.copy_flags, false)?;
        return Ok(());
    }

    if cfg.restartable {
        copy_restartable(src, dst, src_meta, cfg, interrupted)?;
    } else {
        copy_streaming(src, dst, src_meta, cfg, interrupted)?;
    }

    apply_file_metadata(dst, src_meta, cfg.copy_flags, false)?;
    Ok(())
}

struct AlignedBuf {
    ptr: *mut u8,
    layout: Layout,
}

impl AlignedBuf {
    fn new(size: usize, align: usize) -> Self {
        let size = size.max(align);
        let layout = Layout::from_size_align(size, align).expect("valid aligned layout");
        let ptr = unsafe { alloc(layout) };
        if ptr.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Self { ptr, layout }
    }

    fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.layout.size()) }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        unsafe { dealloc(self.ptr, self.layout) };
    }
}

fn open_read_with_io_mode(path: &Path, unbuffered: bool) -> io::Result<(File, bool)> {
    if unbuffered
        && let Ok(f) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECT)
            .open(path)
    {
        return Ok((f, true));
    }
    Ok((File::open(path)?, false))
}

fn open_write_with_io_mode(
    path: &Path,
    append_resume: bool,
    unbuffered: bool,
) -> io::Result<(File, bool)> {
    if unbuffered {
        let mut opts = OpenOptions::new();
        opts.write(true).custom_flags(libc::O_DIRECT);
        if append_resume {
            opts.create(false);
        } else {
            opts.create(true).truncate(true);
        }
        if let Ok(f) = opts.open(path) {
            return Ok((f, true));
        }
    }
    let f = if append_resume {
        OpenOptions::new().write(true).open(path)?
    } else {
        File::create(path)?
    };
    Ok((f, false))
}

fn clear_o_direct(file: &File) {
    let fd = file.as_raw_fd();
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags >= 0 && (flags & libc::O_DIRECT) != 0 {
            let _ = libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_DIRECT);
        }
    }
}

fn effective_chunk_size(cfg: &Config, total_size: u64, direct: bool) -> usize {
    let threshold_ok = cfg.io_threshold.map(|t| total_size >= t).unwrap_or(true);
    let base = if threshold_ok {
        cfg.io_max_size
            .map(|sz| sz.clamp(512, 16 * 1024 * 1024) as usize)
            .unwrap_or(64 * 1024)
    } else {
        64 * 1024
    };
    if direct {
        // O_DIRECT requires 4 KiB-aligned buffer size.
        base.div_ceil(4096) * 4096
    } else {
        base
    }
}

fn sleep_interruptible(dur: Duration, interrupted: &AtomicBool) -> bool {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        if interrupted.load(Ordering::Relaxed) {
            return false;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        thread::sleep(rem.min(Duration::from_millis(50)));
    }
    true
}

struct CopyLoopState {
    total_size: u64,
    resume_offset: u64,
    direct_read: bool,
    direct_write: bool,
}

fn copy_chunk_loop(
    reader: &mut File,
    writer: &mut File,
    state: CopyLoopState,
    cfg: &Config,
    interrupted: &AtomicBool,
) -> io::Result<()> {
    let chunk_size = effective_chunk_size(cfg, state.total_size, state.direct_read || state.direct_write);
    let mut aligned = AlignedBuf::new(chunk_size, 4096);
    let buf = &mut aligned.as_mut_slice()[..chunk_size];

    let threshold_ok = cfg.io_threshold.map(|t| state.total_size >= t).unwrap_or(true);
    let rate_bps = if threshold_ok { cfg.io_rate } else { None };
    let sparse_write = cfg.sparse == Some(true) && !state.direct_write;

    let started = Instant::now();
    let mut copied_now: u64 = 0;
    let mut last_was_hole = false;
    let mut last_eta_print = Instant::now();
    let show_eta = cfg.eta
        && !cfg.no_progress
        && !cfg.no_file_list
        && state.total_size > 0
        && std::io::IsTerminal::is_terminal(&std::io::stderr());

    loop {
        if interrupted.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Interrupted by user"));
        }
        let n = match reader.read(buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if state.direct_read && e.raw_os_error() == Some(libc::EINVAL) => {
                clear_o_direct(reader);
                reader.read(buf)?
            }
            Err(e) => return Err(e),
        };

        if sparse_write && buf[..n].iter().all(|&b| b == 0) {
            writer.seek(SeekFrom::Current(n as i64))?;
            last_was_hole = true;
        } else {
            last_was_hole = false;
            if state.direct_write && !n.is_multiple_of(4096) {
                clear_o_direct(writer);
            }
            match writer.write_all(&buf[..n]) {
                Ok(()) => {}
                Err(e) if state.direct_write && e.raw_os_error() == Some(libc::EINVAL) => {
                    clear_o_direct(writer);
                    writer.write_all(&buf[..n])?;
                }
                Err(e) => return Err(e),
            }
        }

        copied_now += n as u64;

        if show_eta && last_eta_print.elapsed() >= Duration::from_millis(250) {
            let done = state.resume_offset + copied_now;
            let pct = ((done.min(state.total_size) as f64 / state.total_size as f64) * 100.0).min(100.0);
            let elapsed_s = started.elapsed().as_secs_f64();
            let eta_s = if copied_now > 0 && elapsed_s > 0.0 && state.total_size > done {
                ((state.total_size - done) as f64 / (copied_now as f64 / elapsed_s)) as u64
            } else {
                0
            };
            eprint!(
                "\r  {pct:5.1}%  ETA {:02}:{:02}:{:02} ",
                eta_s / 3600,
                (eta_s % 3600) / 60,
                eta_s % 60
            );
            last_eta_print = Instant::now();
        }

        if let Some(bps) = rate_bps
            && bps > 0
        {
            let expected = Duration::from_secs_f64(copied_now as f64 / bps as f64);
            let elapsed = started.elapsed();
            if expected > elapsed && !sleep_interruptible(expected - elapsed, interrupted) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "Interrupted by user"));
            }
        }

        if let Some(ms) = cfg.ipg_ms
            && ms > 0
            && !sleep_interruptible(Duration::from_millis(ms), interrupted)
        {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Interrupted by user"));
        }
    }

    if last_was_hole {
        writer.set_len(state.resume_offset + copied_now)?;
    }
    if show_eta {
        eprint!("\r\x1b[K");
    }
    writer.flush()?;
    Ok(())
}

fn copy_streaming(
    src: &Path,
    dst: &Path,
    src_meta: &Metadata,
    cfg: &Config,
    interrupted: &AtomicBool,
) -> io::Result<()> {
    let use_direct = cfg.unbuffered && cfg.sparse != Some(true);
    let (mut reader, direct_r) = open_read_with_io_mode(src, use_direct)?;
    let (mut writer, direct_w) = open_write_with_io_mode(dst, false, use_direct)?;
    copy_chunk_loop(
        &mut reader,
        &mut writer,
        CopyLoopState {
            total_size: src_meta.len(),
            resume_offset: 0,
            direct_read: direct_r,
            direct_write: direct_w,
        },
        cfg,
        interrupted,
    )
}

fn copy_restartable(
    src: &Path,
    dst: &Path,
    src_meta: &Metadata,
    cfg: &Config,
    interrupted: &AtomicBool,
) -> io::Result<()> {
    let (part_path, meta_path) = part_paths_for(dst);
    let src_size = src_meta.len();
    let (src_s, src_ns) = src_meta
        .modified()
        .map(system_time_to_epoch_nanos)
        .unwrap_or((0, 0));
    let expected_sig = format!("{src_size} {src_s} {src_ns}");

    let mut resume_offset = 0u64;
    if part_path.exists()
        && meta_path.exists()
        && let Ok(sig) = fs::read_to_string(&meta_path)
        && sig.trim() == expected_sig
        && let Ok(part_meta) = fs::metadata(&part_path)
        && part_meta.len() <= src_size
    {
        resume_offset = part_meta.len();
    }

    let use_direct = cfg.unbuffered && cfg.sparse != Some(true) && resume_offset.is_multiple_of(4096);
    let (mut reader, direct_r) = open_read_with_io_mode(src, use_direct)?;
    let (mut writer, direct_w) = if resume_offset > 0 {
        let (mut f, dw) = open_write_with_io_mode(&part_path, true, use_direct)?;
        reader.seek(SeekFrom::Start(resume_offset))?;
        f.seek(SeekFrom::Start(resume_offset))?;
        (f, dw)
    } else {
        fs::write(&meta_path, format!("{expected_sig}\n"))?;
        open_write_with_io_mode(&part_path, false, use_direct)?
    };

    if let Err(e) = copy_chunk_loop(
        &mut reader,
        &mut writer,
        CopyLoopState {
            total_size: src_size,
            resume_offset,
            direct_read: direct_r,
            direct_write: direct_w,
        },
        cfg,
        interrupted,
    ) {
        let _ = writer.flush();
        return Err(e);
    }

    drop(writer);

    fs::rename(&part_path, dst)?;
    let _ = fs::remove_file(&meta_path);
    Ok(())
}

pub fn apply_file_metadata(
    dst: &Path,
    src_meta: &Metadata,
    flags: CopyFlags,
    is_symlink: bool,
) -> io::Result<()> {
    if !is_symlink && (flags.attributes || flags.security) {
        let mode = src_meta.permissions().mode() & 0o7777;
        let perms = fs::Permissions::from_mode(mode);
        fs::set_permissions(dst, perms)?;
    }

    if flags.owner {
        apply_owner(dst, src_meta.uid(), src_meta.gid(), is_symlink)?;
    }

    if flags.timestamps {
        apply_timestamps(dst, src_meta, is_symlink)?;
    }

    Ok(())
}

pub fn apply_dir_metadata(dst_dir: &Path, src_meta: &Metadata, flags: DirCopyFlags) -> io::Result<()> {
    if flags.attributes {
        let mode = src_meta.permissions().mode() & 0o7777;
        let perms = fs::Permissions::from_mode(mode);
        fs::set_permissions(dst_dir, perms)?;
    }
    if flags.timestamps {
        apply_timestamps(dst_dir, src_meta, false)?;
    }
    Ok(())
}

pub fn apply_timestamps(path: &Path, src_meta: &Metadata, is_symlink: bool) -> io::Result<()> {
    let (a_s, a_ns) = src_meta
        .accessed()
        .map(system_time_to_epoch_nanos)
        .unwrap_or((0, 0));
    let (m_s, m_ns) = src_meta
        .modified()
        .map(system_time_to_epoch_nanos)
        .unwrap_or((0, 0));

    let cpath = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in path"))?;
    let times = [
        libc::timespec {
            tv_sec: a_s as libc::time_t,
            tv_nsec: a_ns as libc::c_long,
        },
        libc::timespec {
            tv_sec: m_s as libc::time_t,
            tv_nsec: m_ns as libc::c_long,
        },
    ];
    let flags = if is_symlink { libc::AT_SYMLINK_NOFOLLOW } else { 0 };
    let rc = unsafe { libc::utimensat(libc::AT_FDCWD, cpath.as_ptr(), times.as_ptr(), flags) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn apply_owner(path: &Path, uid: u32, gid: u32, is_symlink: bool) -> io::Result<()> {
    let cpath = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in path"))?;
    let rc = unsafe {
        if is_symlink {
            libc::lchown(cpath.as_ptr(), uid, gid)
        } else {
            libc::chown(cpath.as_ptr(), uid, gid)
        }
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn remove_extra_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

pub fn remove_extra_dir_all(path: &Path) -> io::Result<()> {
    fs::remove_dir_all(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restartable_copy_resumes_from_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("big.bin");
        let dst = dir.path().join("big_out.bin");

        let data: Vec<u8> = (0..200_000).map(|i| (i % 251) as u8).collect();
        fs::write(&src, &data).unwrap();
        let src_meta = fs::metadata(&src).unwrap();
        let (s, ns) = system_time_to_epoch_nanos(src_meta.modified().unwrap());

        let (part, meta) = part_paths_for(&dst);
        fs::write(&part, &data[..75_000]).unwrap();
        fs::write(&meta, format!("{} {} {}\n", data.len(), s, ns)).unwrap();

        let cfg = Config {
            restartable: true,
            ..Default::default()
        };
        let interrupted = AtomicBool::new(false);
        copy_file_with_options(&src, &dst, &src_meta, &cfg, &interrupted).unwrap();

        assert!(!part.exists());
        assert!(!meta.exists());
        assert_eq!(fs::read(&dst).unwrap(), data);
    }
}
