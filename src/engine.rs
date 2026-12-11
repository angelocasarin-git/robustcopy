use crate::classify::{FileClass, FileDecision, classify_file};
use crate::config::Config;
use crate::filter::{
    is_excluded_dir, is_excluded_file, matches_include_files, passes_file_filters,
    system_time_to_epoch_nanos,
};
use crate::fs_ops::{
    apply_dir_metadata, apply_file_metadata, apply_timestamps, copy_file_with_options,
    is_restart_temp_name, remove_extra_dir_all, remove_extra_file,
};
use crate::output::{Logger, log_directory, log_file, print_header, print_summary};
use crate::stats::RunStats;
use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
struct CopyTask {
    src_path: PathBuf,
    dst_path: PathBuf,
    display_path: PathBuf,
    src_meta: Metadata,
    class: FileClass,
    dst_same_size: bool,
    ensure_parent_dir: Option<(PathBuf, Metadata)>,
}

struct WalkContext<'a> {
    cfg: &'a Config,
    canonical_dst_root: Option<PathBuf>,
    logger: &'a Logger,
    stats: &'a RunStats,
    now_secs: i64,
    interrupted: &'a AtomicBool,
    ancestors: HashSet<(u64, u64)>,
    dir_timestamps: Vec<(usize, PathBuf, Metadata)>,
    created_dirs: HashSet<PathBuf>,
    move_candidate_dirs: Vec<(usize, PathBuf)>,
    pending_tasks: Vec<CopyTask>,
}

pub fn execute(cfg: &Config, interrupted: &AtomicBool) -> u8 {
    let logger = match Logger::new(cfg) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("ERROR : {e}");
            return 16;
        }
    };

    let src_root = match cfg.source {
        Some(ref s) => s.clone(),
        None => {
            logger.error_line("ERROR : Source directory not specified.");
            return 16;
        }
    };
    let dst_root = match cfg.destination {
        Some(ref d) => d.clone(),
        None => {
            logger.error_line("ERROR : Destination directory not specified.");
            return 16;
        }
    };

    let src_meta = match fs::metadata(&src_root) {
        Ok(m) if m.is_dir() => m,
        Ok(_) => {
            logger.error_line(&format!(
                "ERROR : Source is not a directory: \"{}\"",
                src_root.display()
            ));
            return 16;
        }
        Err(e) => {
            logger.error_line(&format!(
                "ERROR : Accessing Source Directory \"{}\": {e}",
                src_root.display()
            ));
            return 16;
        }
    };

    if let Ok(dst_meta) = fs::metadata(&dst_root)
        && !dst_meta.is_dir()
    {
        logger.error_line(&format!(
            "ERROR : Destination exists and is not a directory: \"{}\"",
            dst_root.display()
        ));
        return 16;
    }

    let mut exit_code = run_single_pass(cfg, &src_root, &dst_root, &src_meta, &logger, interrupted);

    if (cfg.mon_changes.is_some() || cfg.mot_minutes.is_some()) && !interrupted.load(Ordering::Relaxed)
    {
        let mut baseline = snapshot_tree(&src_root, cfg);
        let mut last_pass = Instant::now();

        while !interrupted.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(1));
            if interrupted.load(Ordering::Relaxed) {
                break;
            }
            let current = snapshot_tree(&src_root, cfg);
            let diffs = count_snapshot_diffs(&baseline, &current);

            let mon_triggered = cfg
                .mon_changes
                .map(|n| diffs >= n.max(1) as usize)
                .unwrap_or(false);
            let mot_triggered = cfg
                .mot_minutes
                .map(|m| last_pass.elapsed() >= Duration::from_secs(m.saturating_mul(60)) && diffs > 0)
                .unwrap_or(false);

            if mon_triggered || mot_triggered {
                if let Ok(m) = fs::metadata(&src_root) {
                    exit_code =
                        run_single_pass(cfg, &src_root, &dst_root, &m, &logger, interrupted);
                }
                baseline = snapshot_tree(&src_root, cfg);
                last_pass = Instant::now();
            }
        }
    }

    logger.flush();
    exit_code
}

fn run_single_pass(
    cfg: &Config,
    src_root: &Path,
    dst_root: &Path,
    src_root_meta: &Metadata,
    logger: &Logger,
    interrupted: &AtomicBool,
) -> u8 {
    let started_at = SystemTime::now();
    let pass_start = Instant::now();
    print_header(logger, cfg, started_at);

    if let Some((start_min, end_min)) = cfg.run_hours
        && !cfg.list_only
        && !wait_for_run_window(start_min, end_min, logger, interrupted)
    {
        return 16;
    }

    let stats = Arc::new(RunStats::default());

    if !cfg.list_only && !dst_root.exists()
        && let Err(e) = fs::create_dir_all(dst_root)
    {
        logger.error_line(&format!(
            "ERROR : Creating Destination Directory \"{}\": {e}",
            dst_root.display()
        ));
        return 16;
    }

    let canonical_dst_root = fs::canonicalize(dst_root).ok();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut ancestors = HashSet::new();
    ancestors.insert((src_root_meta.dev(), src_root_meta.ino()));

    let mut ctx = WalkContext {
        cfg,
        canonical_dst_root,
        logger,
        stats: &stats,
        now_secs,
        interrupted,
        ancestors,
        dir_timestamps: Vec::new(),
        created_dirs: HashSet::new(),
        move_candidate_dirs: Vec::new(),
        pending_tasks: Vec::new(),
    };

    if cfg.max_level != Some(0) {
        if dst_root.exists() && cfg.dcopy_flags.timestamps {
            ctx.dir_timestamps
                .push((1, dst_root.to_path_buf(), src_root_meta.clone()));
        }
        walk_dir(&mut ctx, src_root, dst_root, Path::new(""), 1);
    }

    // Execute queued tasks (either sequentially or in /MT:n pool)
    let tasks = std::mem::take(&mut ctx.pending_tasks);
    if !tasks.is_empty() && !interrupted.load(Ordering::Relaxed) {
        let threads = cfg.effective_threads();
        if threads <= 1 {
            for task in tasks {
                if interrupted.load(Ordering::Relaxed) {
                    break;
                }
                execute_copy_task(cfg, &task, logger, &stats, interrupted);
            }
        } else {
            execute_tasks_parallel(cfg, tasks, threads, logger, &stats, interrupted);
        }
    }

    // Apply directory metadata (/DCOPY:DAT) deepest-first so child writes don't clobber parent mtime.
    if !cfg.list_only && (cfg.dcopy_flags.timestamps || cfg.dcopy_flags.attributes) {
        ctx.dir_timestamps.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_depth, dst_dir, meta) in &ctx.dir_timestamps {
            if dst_dir.exists() {
                let _ = apply_dir_metadata(dst_dir, meta, cfg.dcopy_flags);
            }
        }
    }

    // Remove emptied source directories bottom-up when /MOVE is set.
    if cfg.remove_source_dirs() && !cfg.list_only && !interrupted.load(Ordering::Relaxed) {
        ctx.move_candidate_dirs.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_depth, src_dir) in &ctx.move_candidate_dirs {
            let _ = fs::remove_dir(src_dir);
        }
    }

    stats
        .total_ns
        .store(pass_start.elapsed().as_nanos() as u64, Ordering::Relaxed);
    let ended_at = SystemTime::now();
    print_summary(logger, cfg, &stats, ended_at);
    logger.flush();

    stats.exit_code()
}

fn walk_dir(
    ctx: &mut WalkContext<'_>,
    src_dir: &Path,
    dst_dir: &Path,
    rel_dir: &Path,
    depth: usize,
) {
    if ctx.interrupted.load(Ordering::Relaxed) {
        return;
    }

    let entries = match fs::read_dir(src_dir) {
        Ok(rd) => rd,
        Err(e) => {
            ctx.stats.record_dir_failed();
            ctx.logger.error_line(&format!(
                "ERROR : Reading Source Directory \"{}\": {e}",
                src_dir.display()
            ));
            return;
        }
    };

    let mut items: Vec<fs::DirEntry> = Vec::new();
    for entry in entries {
        match entry {
            Ok(e) => items.push(e),
            Err(e) => {
                ctx.stats.record_dir_failed();
                ctx.logger.error_line(&format!(
                    "ERROR : Enumerating \"{}\": {e}",
                    src_dir.display()
                ));
            }
        }
    }
    items.sort_by_key(|a| a.file_name());

    let mut file_entries: Vec<(PathBuf, String, Metadata, bool)> = Vec::new();
    let mut subdirs: Vec<(PathBuf, String, Metadata, bool)> = Vec::new();
    let mut src_names_set: HashSet<String> = HashSet::new();

    for entry in items {
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy().into_owned();
        let path = entry.path();
        src_names_set.insert(name.clone());

        let sym_meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) => {
                ctx.stats.record_file_failed(0);
                ctx.logger
                    .error_line(&format!("ERROR : Stat \"{}\": {e}", path.display()));
                continue;
            }
        };

        let is_symlink = sym_meta.file_type().is_symlink();
        if is_symlink && ctx.cfg.exclude_junctions {
            continue;
        }

        let target_meta = if is_symlink && !ctx.cfg.copy_symlinks {
            match fs::metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    ctx.stats.record_file_failed(0);
                    ctx.logger.error_line(&format!(
                        "ERROR : Dangling symlink \"{}\": {e}",
                        path.display()
                    ));
                    continue;
                }
            }
        } else {
            sym_meta.clone()
        };

        if target_meta.is_dir() {
            if is_symlink && ctx.cfg.exclude_dir_junctions {
                continue;
            }
            subdirs.push((path, name, target_meta, is_symlink));
        } else {
            if is_symlink && ctx.cfg.exclude_file_junctions {
                continue;
            }
            file_entries.push((path, name, target_meta, is_symlink));
        }
    }

    // Count & filter matching files in this directory
    let mut selected_files: Vec<(PathBuf, String, Metadata, bool)> = Vec::new();
    for (fpath, fname, fmeta, is_sym) in file_entries {
        if !matches_include_files(ctx.cfg, &fname, &fpath) {
            continue;
        }
        if is_excluded_file(ctx.cfg, &fname, &fpath) {
            continue;
        }
        if !passes_file_filters(ctx.cfg, &fname, &fmeta, ctx.now_secs) {
            continue;
        }
        selected_files.push((fpath, fname, fmeta, is_sym));
    }

    ctx.stats.record_dir_total();
    log_directory(
        ctx.logger,
        ctx.cfg,
        if dst_dir.exists() { "Dir" } else { "New Dir" },
        Some(selected_files.len()),
        src_dir,
    );

    // Check destination directory existence / mismatch
    let dst_exists = dst_dir.exists();
    if dst_exists {
        if let Ok(dm) = fs::metadata(dst_dir)
            && !dm.is_dir()
        {
            ctx.stats.record_dir_mismatch();
            ctx.logger.line(&format!(
                "\t    Mismatch\t{}",
                dst_dir.display()
            ));
            return;
        }
        ctx.stats.record_dir_skipped();
    } else if depth > 1 {
        let should_create_now = ctx.cfg.include_empty_dirs();
        if should_create_now {
            ctx.stats.record_dir_copied();
            if !ctx.cfg.list_only {
                if let Err(e) = fs::create_dir_all(dst_dir) {
                    ctx.stats.record_dir_failed();
                    ctx.logger.error_line(&format!(
                        "ERROR : Creating Directory \"{}\": {e}",
                        dst_dir.display()
                    ));
                    return;
                }
                ctx.created_dirs.insert(dst_dir.to_path_buf());
            }
        }
    }

    // Check destination extras & /PURGE
    if dst_dir.is_dir() && !ctx.cfg.exclude_extra {
        handle_destination_extras(ctx, dst_dir, rel_dir, &src_names_set);
    }

    // Process files in this directory
    for (fpath, fname, fmeta, _is_sym) in selected_files {
        if ctx.interrupted.load(Ordering::Relaxed) {
            return;
        }
        let dst_file = dst_dir.join(&fname);
        let display_path = if ctx.cfg.full_path {
            fpath.clone()
        } else {
            PathBuf::from(&fname)
        };

        let dst_file_meta = fs::symlink_metadata(&dst_file).ok();
        let (class, decision) = classify_file(ctx.cfg, &fmeta, dst_file_meta.as_ref());

        let mtime = fmeta.modified().ok();
        let size = fmeta.len();

        match decision {
            FileDecision::Mismatch => {
                ctx.stats.record_file_mismatch(size);
                log_file(ctx.logger, ctx.cfg, class, size, mtime, &display_path);
            }
            FileDecision::Skip => {
                ctx.stats.record_file_skipped(size);
                if ctx.cfg.verbose {
                    log_file(ctx.logger, ctx.cfg, class, size, mtime, &display_path);
                }
            }
            FileDecision::Copy => {
                if ctx.cfg.list_only {
                    ctx.stats.record_file_copied(size, 0);
                    log_file(ctx.logger, ctx.cfg, class, size, mtime, &display_path);
                    continue;
                }

                // Ensure parent dir exists (lazy creation for /S so empty dirs aren't created)
                let parent_info = if !dst_dir.exists() && !ctx.created_dirs.contains(dst_dir) {
                    ctx.created_dirs.insert(dst_dir.to_path_buf());
                    ctx.stats.record_dir_copied();
                    let src_dmeta = fs::metadata(src_dir).ok();
                    src_dmeta.map(|m| (dst_dir.to_path_buf(), m))
                } else {
                    None
                };

                let dst_same_size = dst_file_meta
                    .as_ref()
                    .map(|dm| dm.len() == fmeta.len())
                    .unwrap_or(false);
                let task = CopyTask {
                    src_path: fpath,
                    dst_path: dst_file,
                    display_path,
                    src_meta: fmeta,
                    class,
                    dst_same_size,
                    ensure_parent_dir: parent_info,
                };
                ctx.pending_tasks.push(task);
            }
        }
    }

    // Recurse into subdirectories if allowed
    if !ctx.cfg.should_recurse() {
        return;
    }
    if let Some(max_lev) = ctx.cfg.max_level
        && depth >= max_lev
    {
        return;
    }

    for (sub_src, sub_name, sub_meta, is_sym) in subdirs {
        if ctx.interrupted.load(Ordering::Relaxed) {
            return;
        }
        let sub_rel = if rel_dir.as_os_str().is_empty() {
            PathBuf::from(&sub_name)
        } else {
            rel_dir.join(&sub_name)
        };

        if is_excluded_dir(ctx.cfg, &sub_name, &sub_src, &sub_rel) {
            continue;
        }

        // Self-copy protection: skip descending into destination if destination is inside source.
        if let Some(ref canon_dst) = ctx.canonical_dst_root
            && let Ok(canon_sub) = fs::canonicalize(&sub_src)
            && &canon_sub == canon_dst
        {
            continue;
        }

        let sub_dst = dst_dir.join(&sub_name);

        if is_sym && ctx.cfg.copy_symlinks {
            if !ctx.cfg.list_only
                && let Ok(target) = fs::read_link(&sub_src)
            {
                if let Ok(m) = fs::symlink_metadata(&sub_dst)
                    && m.file_type().is_symlink()
                {
                    let _ = fs::remove_file(&sub_dst);
                }
                let _ = symlink(&target, &sub_dst);
            }
            ctx.stats.record_dir_copied();
            continue;
        }

        let id = (sub_meta.dev(), sub_meta.ino());
        if ctx.ancestors.contains(&id) {
            ctx.logger.error_line(&format!(
                "WARNING : Symlink cycle detected, skipping \"{}\"",
                sub_src.display()
            ));
            continue;
        }

        if !ctx.cfg.list_only && ctx.cfg.dcopy_flags.timestamps {
            ctx.dir_timestamps
                .push((depth + 1, sub_dst.clone(), sub_meta.clone()));
        }
        if ctx.cfg.remove_source_dirs() {
            ctx.move_candidate_dirs.push((depth + 1, sub_src.clone()));
        }

        ctx.ancestors.insert(id);
        walk_dir(ctx, &sub_src, &sub_dst, &sub_rel, depth + 1);
        ctx.ancestors.remove(&id);
    }
}

fn handle_destination_extras(
    ctx: &mut WalkContext<'_>,
    dst_dir: &Path,
    rel_dir: &Path,
    src_names_set: &HashSet<String>,
) {
    let entries = match fs::read_dir(dst_dir) {
        Ok(rd) => rd,
        Err(_) => return,
    };

    let mut dst_items: Vec<fs::DirEntry> = entries.filter_map(Result::ok).collect();
    dst_items.sort_by_key(|a| a.file_name());

    for entry in dst_items {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_restart_temp_name(&name) || src_names_set.contains(&name) {
            continue;
        }
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };

        if meta.is_dir() {
            let sub_rel = if rel_dir.as_os_str().is_empty() {
                PathBuf::from(&name)
            } else {
                rel_dir.join(&name)
            };
            if is_excluded_dir(ctx.cfg, &name, &path, &sub_rel) {
                continue;
            }
            ctx.stats.record_dir_extra();
            if ctx.cfg.report_extra || ctx.cfg.should_purge() || ctx.cfg.verbose || ctx.cfg.list_only
            {
                log_directory(ctx.logger, ctx.cfg, "*EXTRA Dir", None, &path);
            }
            if ctx.cfg.should_purge() && !ctx.cfg.list_only
                && let Err(e) = remove_extra_dir_all(&path)
            {
                ctx.stats.record_dir_failed();
                ctx.logger.error_line(&format!(
                    "ERROR : Deleting Extra Directory \"{}\": {e}",
                    path.display()
                ));
            }
        } else {
            if is_excluded_file(ctx.cfg, &name, &path) {
                continue;
            }
            let size = meta.len();
            ctx.stats.record_file_extra(size);
            if ctx.cfg.report_extra || ctx.cfg.should_purge() || ctx.cfg.verbose || ctx.cfg.list_only
            {
                log_file(
                    ctx.logger,
                    ctx.cfg,
                    FileClass::ExtraFile,
                    size,
                    meta.modified().ok(),
                    &path,
                );
            }
            if ctx.cfg.should_purge() && !ctx.cfg.list_only
                && let Err(e) = remove_extra_file(&path)
            {
                ctx.stats.record_file_failed(size);
                ctx.logger.error_line(&format!(
                    "ERROR : Deleting Extra File \"{}\": {e}",
                    path.display()
                ));
            }
        }
    }
}

fn execute_tasks_parallel(
    cfg: &Config,
    tasks: Vec<CopyTask>,
    num_threads: usize,
    logger: &Logger,
    stats: &Arc<RunStats>,
    interrupted: &AtomicBool,
) {
    let (tx, rx) = mpsc::channel::<CopyTask>();
    for t in tasks {
        let _ = tx.send(t);
    }
    drop(tx);

    let rx = Arc::new(Mutex::new(rx));
    let worker_count = num_threads.max(1);

    thread::scope(|s| {
        for _ in 0..worker_count {
            let rx_ref = Arc::clone(&rx);
            let stats_ref = Arc::clone(stats);
            s.spawn(move || loop {
                if interrupted.load(Ordering::Relaxed) {
                    break;
                }
                let next_task = {
                    let guard = rx_ref.lock().unwrap();
                    guard.recv().ok()
                };
                let Some(task) = next_task else {
                    break;
                };
                execute_copy_task(cfg, &task, logger, &stats_ref, interrupted);
            });
        }
    });
}

fn execute_copy_task(
    cfg: &Config,
    task: &CopyTask,
    logger: &Logger,
    stats: &RunStats,
    interrupted: &AtomicBool,
) {
    if let Some((ref parent, ref parent_meta)) = task.ensure_parent_dir
        && !parent.exists()
    {
        if let Err(e) = fs::create_dir_all(parent) {
            stats.record_file_failed(task.src_meta.len());
            logger.error_line(&format!(
                "ERROR : Creating Directory \"{}\": {e}",
                parent.display()
            ));
            return;
        }
        let _ = apply_dir_metadata(parent, parent_meta, cfg.dcopy_flags);
    }

    let size = task.src_meta.len();
    let mtime = task.src_meta.modified().ok();
    let mut attempt = 0u64;

    loop {
        if interrupted.load(Ordering::Relaxed) {
            stats.record_file_failed(size);
            return;
        }
        if cfg.per_file
            && let Some((start_min, end_min)) = cfg.run_hours
            && !wait_for_run_window(start_min, end_min, logger, interrupted)
        {
            stats.record_file_failed(size);
            return;
        }

        let t0 = Instant::now();
        let res = match task.class {
            FileClass::Tweaked if !cfg.include_same => {
                // Only attributes/timestamps differ on Tweaked unless /IS is also requested.
                apply_file_metadata(&task.dst_path, &task.src_meta, cfg.copy_flags, false)
            }
            FileClass::Newer | FileClass::Older
                if cfg.timfix && task.dst_same_size && !cfg.include_same =>
            {
                apply_timestamps(&task.dst_path, &task.src_meta, false)
            }
            _ => copy_file_with_options(
                &task.src_path,
                &task.dst_path,
                &task.src_meta,
                cfg,
                interrupted,
            ),
        };

        match res {
            Ok(()) => {
                let elapsed_ns = t0.elapsed().as_nanos() as u64;
                if cfg.remove_source_files()
                    && let Err(e) = fs::remove_file(&task.src_path)
                {
                    stats.record_file_failed(size);
                    logger.error_line(&format!(
                        "ERROR : Deleting Source File \"{}\": {e}",
                        task.src_path.display()
                    ));
                    return;
                }
                stats.record_file_copied(size, elapsed_ns);
                log_file(logger, cfg, task.class, size, mtime, &task.display_path);
                return;
            }
            Err(e) => {
                logger.error_line(&format!(
                    "ERROR : Copying File \"{}\": {e}",
                    task.src_path.display()
                ));
                if attempt >= cfg.retries || interrupted.load(Ordering::Relaxed) {
                    stats.record_file_failed(size);
                    return;
                }
                attempt += 1;
                logger.line(&format!(
                    "Waiting {} seconds... Retrying ({attempt}/{})...",
                    cfg.wait_secs, cfg.retries
                ));
                let wait_start = Instant::now();
                sleep_interruptible(cfg.wait_secs, interrupted);
                stats.add_retry_wait_ns(wait_start.elapsed().as_nanos() as u64);
            }
        }
    }
}

fn sleep_interruptible(secs: u64, interrupted: &AtomicBool) {
    let total_ms = secs.saturating_mul(1000);
    let mut elapsed_ms = 0u64;
    while elapsed_ms < total_ms {
        if interrupted.load(Ordering::Relaxed) {
            break;
        }
        let step = (total_ms - elapsed_ms).min(100);
        thread::sleep(Duration::from_millis(step));
        elapsed_ms += step;
    }
}

fn snapshot_tree(root: &Path, cfg: &Config) -> HashMap<PathBuf, (u64, i64, i64)> {
    let mut map = HashMap::new();
    let mut visited = HashSet::new();
    snapshot_walk(root, root, cfg, 1, &mut visited, &mut map);
    map
}

fn snapshot_walk(
    root: &Path,
    dir: &Path,
    cfg: &Config,
    depth: usize,
    visited: &mut HashSet<(u64, u64)>,
    map: &mut HashMap<PathBuf, (u64, i64, i64)>,
) {
    if cfg.max_level == Some(0) {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.filter_map(Result::ok) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            if !cfg.should_recurse() {
                continue;
            }
            if let Some(max_lev) = cfg.max_level
                && depth >= max_lev
            {
                continue;
            }
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            if is_excluded_dir(cfg, &name, &path, &rel) {
                continue;
            }
            let id = (meta.dev(), meta.ino());
            if visited.insert(id) {
                snapshot_walk(root, &path, cfg, depth + 1, visited, map);
                visited.remove(&id);
            }
        } else {
            if !matches_include_files(cfg, &name, &path) || is_excluded_file(cfg, &name, &path) {
                continue;
            }
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let (s, ns) = meta
                .modified()
                .map(system_time_to_epoch_nanos)
                .unwrap_or((0, 0));
            map.insert(rel, (meta.len(), s, ns));
        }
    }
}

fn count_snapshot_diffs(
    a: &HashMap<PathBuf, (u64, i64, i64)>,
    b: &HashMap<PathBuf, (u64, i64, i64)>,
) -> usize {
    let mut diffs = 0usize;
    for (k, v) in b {
        if a.get(k) != Some(v) {
            diffs += 1;
        }
    }
    for k in a.keys() {
        if !b.contains_key(k) {
            diffs += 1;
        }
    }
    diffs
}

fn local_minutes_of_day() -> u16 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&now, &mut tm);
    }
    ((tm.tm_hour as u16) * 60) + (tm.tm_min as u16)
}

fn in_run_window(now_min: u16, start_min: u16, end_min: u16) -> bool {
    if start_min < end_min {
        now_min >= start_min && now_min < end_min
    } else {
        // Overnight window (e.g. 22:00-06:00)
        now_min >= start_min || now_min < end_min
    }
}

fn wait_for_run_window(
    start_min: u16,
    end_min: u16,
    logger: &Logger,
    interrupted: &AtomicBool,
) -> bool {
    if in_run_window(local_minutes_of_day(), start_min, end_min) {
        return true;
    }
    logger.line(&format!(
        "Waiting for run hours window ({:02}:{:02}-{:02}:{:02})...",
        start_min / 60,
        start_min % 60,
        end_min / 60,
        end_min % 60
    ));
    while !in_run_window(local_minutes_of_day(), start_min, end_min) {
        if interrupted.load(Ordering::Relaxed) {
            return false;
        }
        thread::sleep(Duration::from_secs(1));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_window_daytime_and_overnight() {
        assert!(in_run_window(9 * 60, 8 * 60, 17 * 60));
        assert!(!in_run_window(17 * 60, 8 * 60, 17 * 60));
        assert!(in_run_window(23 * 60, 22 * 60, 6 * 60));
        assert!(in_run_window(2 * 60, 22 * 60, 6 * 60));
        assert!(!in_run_window(12 * 60, 22 * 60, 6 * 60));
    }
}
