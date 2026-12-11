use std::path::PathBuf;

/// Copy flags for files (`/COPY:<DATSOU>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyFlags {
    pub data: bool,
    pub attributes: bool,
    pub timestamps: bool,
    pub security: bool,
    pub owner: bool,
    pub auditing: bool,
}

impl Default for CopyFlags {
    fn default() -> Self {
        Self {
            data: true,
            attributes: true,
            timestamps: true,
            security: false,
            owner: false,
            auditing: false,
        }
    }
}

impl CopyFlags {
    pub fn all() -> Self {
        Self {
            data: true,
            attributes: true,
            timestamps: true,
            security: true,
            owner: true,
            auditing: true,
        }
    }

    pub fn none() -> Self {
        Self {
            data: false,
            attributes: false,
            timestamps: false,
            security: false,
            owner: false,
            auditing: false,
        }
    }

    pub fn from_str_flags(s: &str) -> Result<Self, String> {
        if s.is_empty() {
            return Err("Empty /COPY flags".to_string());
        }
        let mut flags = Self::none();
        for ch in s.chars() {
            match ch.to_ascii_uppercase() {
                'D' => flags.data = true,
                'A' => flags.attributes = true,
                'T' => flags.timestamps = true,
                'S' => flags.security = true,
                'O' => flags.owner = true,
                'U' => flags.auditing = true,
                other => return Err(format!("Invalid /COPY flag: '{other}'")),
            }
        }
        Ok(flags)
    }

    pub fn to_flag_string(&self) -> String {
        let mut out = String::new();
        if self.data {
            out.push('D');
        }
        if self.attributes {
            out.push('A');
        }
        if self.timestamps {
            out.push('T');
        }
        if self.security {
            out.push('S');
        }
        if self.owner {
            out.push('O');
        }
        if self.auditing {
            out.push('U');
        }
        if out.is_empty() {
            out.push_str("NONE");
        }
        out
    }

    pub fn checks_mode(&self) -> bool {
        self.attributes || self.security
    }
}

/// Directory copy flags (`/DCOPY:<DAT>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirCopyFlags {
    pub data: bool,
    pub attributes: bool,
    pub timestamps: bool,
}

impl Default for DirCopyFlags {
    fn default() -> Self {
        Self {
            data: true,
            attributes: true,
            timestamps: false,
        }
    }
}

impl DirCopyFlags {
    pub fn none() -> Self {
        Self {
            data: false,
            attributes: false,
            timestamps: false,
        }
    }

    pub fn from_str_flags(s: &str) -> Result<Self, String> {
        if s.is_empty() {
            return Err("Empty /DCOPY flags".to_string());
        }
        let mut flags = Self::none();
        for ch in s.chars() {
            match ch.to_ascii_uppercase() {
                'D' => flags.data = true,
                'A' => flags.attributes = true,
                'T' => flags.timestamps = true,
                other => return Err(format!("Invalid /DCOPY flag: '{other}'")),
            }
        }
        Ok(flags)
    }

    pub fn to_flag_string(&self) -> String {
        let mut out = String::new();
        if self.data {
            out.push('D');
        }
        if self.attributes {
            out.push('A');
        }
        if self.timestamps {
            out.push('T');
        }
        if out.is_empty() {
            out.push_str("NONE");
        }
        out
    }
}

/// POSIX-mapped attribute flags for `/IA` and `/XA`.
/// - `H`: hidden (dotfile)
/// - `R`: read-only (owner write bit 0o200 unset)
/// - `X`: executable (any execute bit 0o111 set)
/// - `S`, `A`, `N`, `C`, `T`, `E`, `O`: accepted for Robocopy compatibility (no-op on Linux unless mapped)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AttrFlags {
    pub hidden: bool,
    pub readonly: bool,
    pub executable: bool,
    pub raw_mask: u16,
}

impl AttrFlags {
    pub fn is_empty(&self) -> bool {
        !self.hidden && !self.readonly && !self.executable && self.raw_mask == 0
    }

    pub fn from_str_flags(s: &str) -> Result<Self, String> {
        if s.is_empty() {
            return Err("Empty attribute flags".to_string());
        }
        let mut flags = Self::default();
        for ch in s.chars() {
            match ch.to_ascii_uppercase() {
                'H' => flags.hidden = true,
                'R' => flags.readonly = true,
                'X' => flags.executable = true,
                'A' => flags.raw_mask |= 1 << 0,
                'S' => flags.raw_mask |= 1 << 1,
                'N' => flags.raw_mask |= 1 << 2,
                'C' => flags.raw_mask |= 1 << 3,
                'T' => flags.raw_mask |= 1 << 4,
                'E' => flags.raw_mask |= 1 << 5,
                'O' => flags.raw_mask |= 1 << 6,
                other => return Err(format!("Invalid attribute flag: '{other}'")),
            }
        }
        Ok(flags)
    }

    pub fn to_flag_string(&self) -> String {
        let mut out = String::new();
        if self.hidden {
            out.push('H');
        }
        if self.readonly {
            out.push('R');
        }
        if self.executable {
            out.push('X');
        }
        if self.raw_mask & (1 << 0) != 0 {
            out.push('A');
        }
        if self.raw_mask & (1 << 1) != 0 {
            out.push('S');
        }
        if self.raw_mask & (1 << 2) != 0 {
            out.push('N');
        }
        if self.raw_mask & (1 << 3) != 0 {
            out.push('C');
        }
        if self.raw_mask & (1 << 4) != 0 {
            out.push('T');
        }
        if self.raw_mask & (1 << 5) != 0 {
            out.push('E');
        }
        if self.raw_mask & (1 << 6) != 0 {
            out.push('O');
        }
        out
    }
}

/// Age limit specified as days (< 1900) or calendar date YYYYMMDD (>= 19000101).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgeLimit {
    Days(u64),
    DateEpochSecs(i64),
    Raw(u64),
}

/// Log destination configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTarget {
    pub path: PathBuf,
    pub append: bool,
    pub unicode: bool,
}

/// Full configuration parsed from CLI and `.rcj` job files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub source: Option<PathBuf>,
    pub destination: Option<PathBuf>,
    pub include_files: Vec<String>,

    // Copy options
    pub subdirs: bool,
    pub empty_subdirs: bool,
    pub max_level: Option<usize>,
    pub restartable: bool,
    pub purge: bool,
    pub mirror: bool,
    pub mov_files: bool,
    pub move_all: bool,
    pub create_zero_byte: bool,
    pub copy_symlinks: bool,
    pub copy_flags: CopyFlags,
    pub dcopy_flags: DirCopyFlags,
    pub fat_times: bool,
    pub dst_adjust: bool,
    pub exclude_junctions: bool,
    pub exclude_dir_junctions: bool,
    pub exclude_file_junctions: bool,
    pub mt_threads: Option<usize>,
    pub ipg_ms: Option<u64>,
    pub unbuffered: bool,
    pub sparse: Option<bool>,
    pub timfix: bool,
    pub io_max_size: Option<u64>,
    pub io_rate: Option<u64>,
    pub io_threshold: Option<u64>,

    // Selection options
    pub exclude_files: Vec<String>,
    pub exclude_dirs: Vec<String>,
    pub exclude_changed: bool,
    pub exclude_newer: bool,
    pub exclude_older: bool,
    pub exclude_lonely: bool,
    pub exclude_extra: bool,
    pub include_same: bool,
    pub include_tweaked: bool,
    pub max_size: Option<u64>,
    pub min_size: Option<u64>,
    pub max_age: Option<AgeLimit>,
    pub min_age: Option<AgeLimit>,
    pub max_lad: Option<AgeLimit>,
    pub min_lad: Option<AgeLimit>,
    pub include_attrs: Option<AttrFlags>,
    pub exclude_attrs: Option<AttrFlags>,

    // Retry & schedule options
    pub retries: u64,
    pub wait_secs: u64,
    pub run_hours: Option<(u16, u16)>,
    pub per_file: bool,

    // Monitor options
    pub mon_changes: Option<u64>,
    pub mot_minutes: Option<u64>,

    // Logging options
    pub list_only: bool,
    pub verbose: bool,
    pub report_extra: bool,
    pub timestamps: bool,
    pub full_path: bool,
    pub bytes: bool,
    pub no_size: bool,
    pub no_class: bool,
    pub no_file_list: bool,
    pub no_dir_list: bool,
    pub no_progress: bool,
    pub no_job_header: bool,
    pub no_job_summary: bool,
    pub eta: bool,
    pub tee: bool,
    pub log_target: Option<LogTarget>,

    // Job options
    pub nosd: bool,
    pub nodd: bool,
    pub save_job: Option<PathBuf>,
    pub quit_after_parse: bool,
    pub loaded_jobs: Vec<PathBuf>,
    pub raw_options_summary: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            source: None,
            destination: None,
            include_files: Vec::new(),

            subdirs: false,
            empty_subdirs: false,
            max_level: None,
            restartable: false,
            purge: false,
            mirror: false,
            mov_files: false,
            move_all: false,
            create_zero_byte: false,
            copy_symlinks: false,
            copy_flags: CopyFlags::default(),
            dcopy_flags: DirCopyFlags::default(),
            fat_times: false,
            dst_adjust: false,
            exclude_junctions: false,
            exclude_dir_junctions: false,
            exclude_file_junctions: false,
            mt_threads: None,
            ipg_ms: None,
            unbuffered: false,
            sparse: None,
            timfix: false,
            io_max_size: None,
            io_rate: None,
            io_threshold: None,

            exclude_files: Vec::new(),
            exclude_dirs: Vec::new(),
            exclude_changed: false,
            exclude_newer: false,
            exclude_older: false,
            exclude_lonely: false,
            exclude_extra: false,
            include_same: false,
            include_tweaked: false,
            max_size: None,
            min_size: None,
            max_age: None,
            min_age: None,
            max_lad: None,
            min_lad: None,
            include_attrs: None,
            exclude_attrs: None,

            retries: 1_000_000,
            wait_secs: 30,
            run_hours: None,
            per_file: false,

            mon_changes: None,
            mot_minutes: None,

            list_only: false,
            verbose: false,
            report_extra: false,
            timestamps: false,
            full_path: false,
            bytes: false,
            no_size: false,
            no_class: false,
            no_file_list: false,
            no_dir_list: false,
            no_progress: false,
            no_job_header: false,
            no_job_summary: false,
            eta: false,
            tee: false,
            log_target: None,

            nosd: false,
            nodd: false,
            save_job: None,
            quit_after_parse: false,
            loaded_jobs: Vec::new(),
            raw_options_summary: Vec::new(),
        }
    }
}

impl Config {
    pub fn should_recurse(&self) -> bool {
        self.subdirs || self.empty_subdirs || self.mirror
    }

    pub fn include_empty_dirs(&self) -> bool {
        self.empty_subdirs || self.mirror
    }

    pub fn should_purge(&self) -> bool {
        self.purge || self.mirror
    }

    pub fn remove_source_files(&self) -> bool {
        self.mov_files || self.move_all
    }

    pub fn remove_source_dirs(&self) -> bool {
        self.move_all
    }

    pub fn effective_threads(&self) -> usize {
        self.mt_threads.unwrap_or(1)
    }

    pub fn effective_files_spec(&self) -> Vec<String> {
        if self.include_files.is_empty() {
            vec!["*".to_string()]
        } else {
            self.include_files.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_flags_parsing_and_formatting() {
        let f = CopyFlags::from_str_flags("datso").unwrap();
        assert!(f.data && f.attributes && f.timestamps && f.security && f.owner && !f.auditing);
        assert_eq!(f.to_flag_string(), "DATSO");
        assert!(CopyFlags::from_str_flags("Z").is_err());
    }

    #[test]
    fn dcopy_flags_parsing() {
        let d = DirCopyFlags::from_str_flags("dat").unwrap();
        assert!(d.data && d.attributes && d.timestamps);
        assert_eq!(d.to_flag_string(), "DAT");
        assert!(DirCopyFlags::from_str_flags("O").is_err());
    }

    #[test]
    fn attr_flags_parsing() {
        let a = AttrFlags::from_str_flags("hrx").unwrap();
        assert!(a.hidden && a.readonly && a.executable);
        assert_eq!(a.to_flag_string(), "HRX");
        assert!(AttrFlags::from_str_flags("Z").is_err());
    }
}
