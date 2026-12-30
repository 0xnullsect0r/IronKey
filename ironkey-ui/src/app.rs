//! Main application state, message types, update logic, and top-level view.

use iced::widget::pane_grid::{self, Axis, Content as PaneContent, ResizeEvent};
use iced::widget::{button, column, container, row, text, PaneGrid, Space};
use iced::{Element, Length, Subscription, Task};
use ironkey_browser::listing::FileEntry;
use ironkey_drives::{DriveInfo, PartitionInfo, SmartData};
use ironkey_terminal::TerminalState;
use sysinfo::System;

use crate::disk_ops::{self, CloneTarget, DiskOpEvent};
use crate::io_stats::{format_rate, DiskStats};
use crate::theme;

// ──────────────────────────────────────────────────────────────────────────────
// Pane identity
// ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneKind {
    Drives,
    Browser,
    Terminal,
    Recovery,
}

// ──────────────────────────────────────────────────────────────────────────────
// Clipboard
// ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardOp {
    Copy,
    Cut,
}

// ──────────────────────────────────────────────────────────────────────────────
// Modal state
// ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum Modal {
    DeleteFile {
        path: std::path::PathBuf,
        message: String,
    },
    Format {
        device: String,
        confirm_text: String,
        fs_type: ironkey_drives::ops::FormatFsType,
    },
    Passphrase {
        device: String,
        passphrase: String,
        /// Mount writable instead of read-only.
        writable: bool,
        /// Why the previous attempt failed, or empty.
        error: String,
    },
    Confirm {
        title: String,
        message: String,
    },
    Progress {
        operation: String,
        progress: f32,
        speed_bps: u64,
        eta_secs: Option<u64>,
    },
    /// Partition info + SMART data
    Info {
        part: PartitionInfo,
        smart: Option<SmartData>,
    },
    /// File content viewer
    FileViewer {
        path: std::path::PathBuf,
        content: ironkey_browser::viewer::ViewedContent,
    },
    /// File properties
    Properties {
        entry: FileEntry,
    },
    /// Shutdown confirmation
    Shutdown,
    /// Reboot confirmation
    Reboot,
    /// New partition table confirmation
    NewTable {
        device: String,
        confirm_text: String,
    },
    /// Secure wipe confirmation (typed CONFIRM)
    Wipe {
        device: String,
        confirm_text: String,
    },
    /// Clone selected partition to a device or image file (typed CONFIRM)
    Clone {
        source: String,
        dest: String,
        confirm_text: String,
        error: Option<String>,
    },
    /// Password reset confirmation (typed CONFIRM)
    PasswordReset {
        action: PwResetAction,
        confirm_text: String,
    },
}

/// A pending password-reset action awaiting typed confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PwResetAction {
    ClearWindows {
        username: String,
    },
    ResetLinux {
        username: String,
        new_password: Option<String>,
    },
}

// ──────────────────────────────────────────────────────────────────────────────
// Message
// ──────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum Message {
    // Pane grid
    PaneResized(ResizeEvent),
    // Focus pane
    FocusPane(PaneKind),
    FocusNext,
    // System tick (2-second refresh)
    Tick,
    Refresh,
    // Drives panel
    DrivesLoaded(Vec<DriveInfo>),
    DriveToggled(usize),
    PartitionSelected(String),
    MountSelected,
    UnmountSelected,
    FormatSelected,
    CloneSelected,
    WipeSelected,
    InfoSelected,
    NewTableSelected,
    SmartLoaded(String, Option<SmartData>),
    /// Progress / completion of a background disk operation.
    DiskOp(DiskOpEvent),
    // Modal
    ModalConfirmTextChanged(String),
    ModalPassphraseChanged(String),
    ModalWritableToggled(bool),
    /// An encrypted volume was unlocked, or not.
    UnlockFinished {
        device: String,
        writable: bool,
        result: Result<ironkey_mount::Unlocked, String>,
    },
    ModalFsTypeChanged(ironkey_drives::ops::FormatFsType),
    ModalCloneDestChanged(String),
    ModalConfirm,
    ModalCancel,
    // Browser panel
    NavigateTo(std::path::PathBuf),
    FilesLoaded(Result<Vec<FileEntry>, String>),
    FileSelected(usize),
    FileActivated(usize),
    // File operations
    FileCopySelected,
    FileCutSelected,
    FilePasteSelected,
    FileDeleteSelected,
    FileRenameStart,
    FileRenameInputChanged(String),
    FileRenameCommit,
    FileCancelInlineEdit,
    FileNewFolderStart,
    FileNewFolderInputChanged(String),
    FileNewFolderCommit,
    FilePropertiesSelected,
    ViewFile(std::path::PathBuf),
    FileViewerLoaded(std::path::PathBuf, ironkey_browser::viewer::ViewedContent),
    // Terminal panel
    TerminalInputChanged(String),
    TerminalSubmit,
    TerminalOutput(Vec<u8>),
    // Search
    SearchToggle,
    SearchQueryChanged(String),
    SearchSubmit,
    // System
    ShutdownRequested,
    RebootRequested,
    // Recovery panel
    RecoveryMountChanged(String),
    RecoveryDestChanged(String),
    RecoveryUsernameChanged(String),
    RecoveryPasswordChanged(String),
    RecoveryDetectOs,
    RecoveryOsDetected(Vec<ironkey_recovery::DetectedOs>),
    RecoveryBootOs(usize),
    RecoveryListWinAccounts,
    RecoveryWinAccountsLoaded(Vec<ironkey_recovery::WindowsAccount>),
    RecoveryClearWinPassword(String),
    RecoveryResetLinuxPassword,
    RecoveryCarve(ironkey_recovery::CarveTool),
    RecoveryExtract,
    RecoveryExportAudit,
    /// Terminal status from a finished recovery op (busy=false, message).
    RecoveryOpFinished(String),
}

// ──────────────────────────────────────────────────────────────────────────────
// Application state
// ──────────────────────────────────────────────────────────────────────────────

pub struct IronKeyApp {
    // Layout
    panes: pane_grid::State<PaneKind>,
    focused_pane: PaneKind,

    // Drives panel
    drives: Vec<DriveInfo>,
    /// The first scan has finished, so an empty list means there are no drives.
    drives_scanned: bool,
    expanded_drives: std::collections::HashSet<usize>,
    selected_partition: Option<String>,

    // Browser panel
    current_path: std::path::PathBuf,
    /// Last failed browser operation, shown in the panel until the next one.
    browser_error: String,
    files: Vec<FileEntry>,
    selected_file: Option<usize>,
    search_open: bool,
    search_query: String,

    // File operations
    clipboard: Option<(std::path::PathBuf, ClipboardOp)>,
    rename_index: Option<usize>,
    rename_input: String,
    new_folder_active: bool,
    new_folder_input: String,

    // Terminal panel
    terminal_state: TerminalState,
    terminal_input: String,
    pty_session: Option<ironkey_terminal::PtySession>,

    // System stats
    /// `None` if sysinfo cannot read the system (the header then shows zeros).
    sys: Option<System>,
    cpu_usage: f32,
    ram_used: u64,
    ram_total: u64,

    // Disk I/O
    disk_read_bps: u64,
    disk_write_bps: u64,
    prev_diskstats: Option<DiskStats>,

    // Modal overlay
    modal: Option<Modal>,

    // Background disk operation (wipe/clone/format/new table)
    disk_busy: bool,
    disk_status: String,

    // Recovery panel
    recovery_mount: String,
    recovery_dest: String,
    recovery_username: String,
    recovery_password: String,
    recovery_os_list: Vec<ironkey_recovery::DetectedOs>,
    recovery_win_accounts: Vec<ironkey_recovery::WindowsAccount>,
    recovery_status: String,
    recovery_busy: bool,
}

impl IronKeyApp {
    /// Boot function: create initial state and kick off the first drive scan.
    pub fn new() -> (Self, Task<Message>) {
        // Build the four-pane grid. Default widths ≈ drives 25 %, browser 30 %,
        // terminal 20 %, recovery 25 % so the recovery buttons are not clipped
        // at 1280 px (each split defaults to 50/50 otherwise).
        let (mut panes, drives_pane) = pane_grid::State::new(PaneKind::Drives);
        if let Some((browser_pane, s1)) =
            panes.split(Axis::Vertical, drives_pane, PaneKind::Browser)
        {
            panes.resize(s1, 0.25);
            if let Some((terminal_pane, s2)) =
                panes.split(Axis::Vertical, browser_pane, PaneKind::Terminal)
            {
                panes.resize(s2, 0.40);
                if let Some((_, s3)) =
                    panes.split(Axis::Vertical, terminal_pane, PaneKind::Recovery)
                {
                    panes.resize(s3, 0.44);
                }
            }
        }

        let mut sys = System::new_all()
            .map_err(|e| log::warn!("System info unavailable: {e}"))
            .ok();
        let (cpu_usage, ram_used, ram_total) = match sys.as_mut() {
            Some(s) => {
                s.refresh_all();
                (s.global_cpu_usage(), s.used_memory(), s.total_memory())
            }
            None => (0.0, 0, 0),
        };

        // Try to spawn PTY session (zsh/bash on Linux)
        let pty_session =
            ironkey_terminal::PtySession::spawn(ironkey_terminal::pty::PtyOptions::default())
                .map_err(|e| log::warn!("Could not spawn PTY: {}", e))
                .ok();

        let app = Self {
            panes,
            focused_pane: PaneKind::Drives,
            drives: Vec::new(),
            drives_scanned: false,
            expanded_drives: std::collections::HashSet::new(),
            selected_partition: None,
            current_path: std::path::PathBuf::from("/"),
            files: Vec::new(),
            browser_error: String::new(),
            selected_file: None,
            search_open: false,
            search_query: String::new(),
            clipboard: None,
            rename_index: None,
            rename_input: String::new(),
            new_folder_active: false,
            new_folder_input: String::new(),
            terminal_state: TerminalState::new(10_000),
            terminal_input: String::new(),
            pty_session,
            sys,
            cpu_usage,
            ram_used,
            ram_total,
            disk_read_bps: 0,
            disk_write_bps: 0,
            prev_diskstats: Some(DiskStats::read()),
            modal: None,
            disk_busy: false,
            disk_status: String::new(),
            recovery_mount: String::new(),
            recovery_dest: "/mnt/ironkey/recovered".to_string(),
            recovery_username: String::new(),
            recovery_password: String::new(),
            recovery_os_list: Vec::new(),
            recovery_win_accounts: Vec::new(),
            recovery_status: String::new(),
            recovery_busy: false,
        };

        // Load initial drives
        let drives_task = Task::perform(
            async { ironkey_drives::enumerate_drives().unwrap_or_default() },
            Message::DrivesLoaded,
        );

        let files_task = load_directory(app.current_path.clone());
        (app, Task::batch([drives_task, files_task]))
    }

    /// Update function: handle messages and produce tasks.
    pub fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::PaneResized(event) => {
                self.panes.resize(event.split, event.ratio);
                Task::none()
            }

            Message::FocusPane(kind) => {
                self.focused_pane = kind;
                Task::none()
            }

            Message::FocusNext => {
                self.focused_pane = match self.focused_pane {
                    PaneKind::Drives => PaneKind::Browser,
                    PaneKind::Browser => PaneKind::Terminal,
                    PaneKind::Terminal => PaneKind::Recovery,
                    PaneKind::Recovery => PaneKind::Drives,
                };
                Task::none()
            }

            Message::Refresh => {
                let path = self.current_path.clone();
                let files_task = load_directory(path);
                let drives_task = Task::perform(
                    async { ironkey_drives::enumerate_drives().unwrap_or_default() },
                    Message::DrivesLoaded,
                );
                Task::batch([drives_task, files_task])
            }

            Message::Tick => {
                if let Some(sys) = self.sys.as_mut() {
                    sys.refresh_cpu_usage();
                    sys.refresh_memory();
                    self.cpu_usage = sys.global_cpu_usage();
                    self.ram_used = sys.used_memory();
                    self.ram_total = sys.total_memory();
                }

                // Update disk I/O rate
                let current = DiskStats::read();
                if let Some(ref prev) = self.prev_diskstats {
                    let (rd, wr) = current.rate_since(prev);
                    self.disk_read_bps = rd;
                    self.disk_write_bps = wr;
                }
                self.prev_diskstats = Some(current);

                // Poll PTY output
                if let Some(ref mut pty) = self.pty_session {
                    let data = pty.read_output();
                    if !data.is_empty() {
                        self.terminal_state.feed(&data);
                    }
                }

                Task::perform(
                    async { ironkey_drives::enumerate_drives().unwrap_or_default() },
                    Message::DrivesLoaded,
                )
            }

            Message::DrivesLoaded(drives) => {
                self.drives = drives;
                self.drives_scanned = true;
                Task::none()
            }

            Message::DriveToggled(idx) => {
                if self.expanded_drives.contains(&idx) {
                    self.expanded_drives.remove(&idx);
                } else {
                    self.expanded_drives.insert(idx);
                }
                Task::none()
            }

            Message::PartitionSelected(dev) => {
                self.selected_partition = Some(dev);
                self.focused_pane = PaneKind::Drives;
                Task::none()
            }

            Message::MountSelected => {
                if let Some(ref dev) = self.selected_partition.clone() {
                    if let Some(part) = self.find_partition(dev) {
                        if part.status == ironkey_drives::PartitionStatus::Encrypted {
                            if !self.disk_busy {
                                self.modal = Some(Modal::Passphrase {
                                    device: dev.clone(),
                                    passphrase: String::new(),
                                    writable: false,
                                    error: String::new(),
                                });
                            }
                            return Task::none();
                        }
                    }
                    let device_path = std::path::PathBuf::from(format!("/dev/{}", dev));
                    match ironkey_mount::mount(
                        &device_path,
                        ironkey_mount::FsType::Auto,
                        ironkey_mount::MountOptions::default(),
                    ) {
                        // Point the Recovery panel and the file browser at
                        // what was just mounted.
                        Ok(h) => {
                            self.recovery_mount = h.mount_point.display().to_string();
                            return self.update(Message::NavigateTo(h.mount_point));
                        }
                        Err(e) => self.recovery_status = format!("Mount failed: {}", e),
                    }
                }
                Task::none()
            }

            Message::UnmountSelected => {
                let Some(dev) = self.selected_partition.clone() else {
                    return Task::none();
                };
                let Some(ironkey_drives::PartitionStatus::Mounted(mp)) =
                    self.find_partition(&dev).map(|p| p.status.clone())
                else {
                    return Task::none();
                };
                if let Err(e) = ironkey_mount::unmount(&mp) {
                    self.disk_status = format!("Error: could not unmount {}: {e:#}", mp.display());
                    return Task::none();
                }
                self.disk_status = format!("Unmounted /dev/{dev}");
                // The mount folder is empty now: extracting it would "succeed"
                // with 0 files.
                if std::path::Path::new(self.recovery_mount.trim()) == mp {
                    self.recovery_mount.clear();
                }
                // Don't leave the browser inside a folder that is gone.
                if self.current_path.starts_with(&mp) {
                    return self.update(Message::NavigateTo("/".into()));
                }
                Task::none()
            }

            Message::FormatSelected => {
                if let Some(ref dev) = self.selected_partition.clone() {
                    self.modal = Some(Modal::Format {
                        device: dev.clone(),
                        confirm_text: String::new(),
                        fs_type: ironkey_drives::ops::FormatFsType::Ext4,
                    });
                }
                Task::none()
            }

            Message::CloneSelected => {
                if let Some(dev) = self.selected_partition.clone() {
                    if self.disk_busy {
                        self.disk_status = "Another disk operation is running".to_string();
                        return Task::none();
                    }
                    self.modal = Some(Modal::Clone {
                        source: dev,
                        dest: String::new(),
                        confirm_text: String::new(),
                        error: None,
                    });
                }
                Task::none()
            }

            Message::WipeSelected => {
                if let Some(dev) = self.selected_partition.clone() {
                    if self.disk_busy {
                        self.disk_status = "Another disk operation is running".to_string();
                        return Task::none();
                    }
                    if let Some(mp) = self.mount_of(&dev) {
                        self.disk_status =
                            format!("Refusing to wipe /dev/{}: mounted at {}", dev, mp);
                        return Task::none();
                    }
                    self.modal = Some(Modal::Wipe {
                        device: dev,
                        confirm_text: String::new(),
                    });
                }
                Task::none()
            }

            Message::DiskOp(event) => {
                match event {
                    DiskOpEvent::Progress {
                        fraction,
                        rate_bps,
                        eta_secs,
                    } => {
                        if let Some(Modal::Progress {
                            ref mut progress,
                            ref mut speed_bps,
                            eta_secs: ref mut eta,
                            ..
                        }) = self.modal
                        {
                            *progress = fraction;
                            *speed_bps = rate_bps;
                            *eta = eta_secs;
                        }
                    }
                    DiskOpEvent::Finished(result) => {
                        self.disk_busy = false;
                        self.disk_status = match result {
                            Ok(msg) => {
                                log::info!("{}", msg);
                                msg
                            }
                            Err(e) => {
                                log::error!("Disk operation failed: {}", e);
                                format!("Error: {}", e)
                            }
                        };
                        if matches!(self.modal, Some(Modal::Progress { .. })) {
                            self.modal = None;
                        }
                        return Task::perform(
                            async { ironkey_drives::enumerate_drives().unwrap_or_default() },
                            Message::DrivesLoaded,
                        );
                    }
                }
                Task::none()
            }

            Message::InfoSelected => {
                if let Some(ref dev) = self.selected_partition.clone() {
                    if let Some(part) = self.find_partition(dev) {
                        let part = part.clone();
                        // SMART is read from the parent drive, not the partition
                        let drive_name = drive_name_from_partition(dev);
                        let drive_path = std::path::PathBuf::from(format!("/dev/{}", drive_name));
                        self.modal = Some(Modal::Info {
                            part: part.clone(),
                            smart: None,
                        });
                        let dev = dev.clone();
                        return Task::perform(
                            async move {
                                let smart =
                                    ironkey_drives::smart::read_smart(&drive_path).unwrap_or(None);
                                (dev, smart)
                            },
                            |(dev, smart)| Message::SmartLoaded(dev, smart),
                        );
                    }
                }
                Task::none()
            }

            Message::SmartLoaded(dev, smart) => {
                let _ = dev;
                if let Some(Modal::Info {
                    smart: ref mut modal_smart,
                    ..
                }) = self.modal
                {
                    *modal_smart = smart;
                }
                Task::none()
            }

            Message::NewTableSelected => {
                if let Some(ref dev) = self.selected_partition.clone() {
                    // dev might be a partition; get the parent drive
                    let drive_name = drive_name_from_partition(dev);
                    self.modal = Some(Modal::NewTable {
                        device: drive_name,
                        confirm_text: String::new(),
                    });
                }
                Task::none()
            }

            Message::ModalConfirmTextChanged(s) => {
                match &mut self.modal {
                    Some(Modal::Format {
                        ref mut confirm_text,
                        ..
                    }) => *confirm_text = s,
                    Some(Modal::NewTable {
                        ref mut confirm_text,
                        ..
                    }) => *confirm_text = s,
                    Some(Modal::Wipe {
                        ref mut confirm_text,
                        ..
                    }) => *confirm_text = s,
                    Some(Modal::Clone {
                        ref mut confirm_text,
                        ..
                    }) => *confirm_text = s,
                    Some(Modal::PasswordReset {
                        ref mut confirm_text,
                        ..
                    }) => *confirm_text = s,
                    _ => {}
                }
                Task::none()
            }

            Message::ModalPassphraseChanged(s) => {
                if let Some(Modal::Passphrase {
                    ref mut passphrase, ..
                }) = self.modal
                {
                    *passphrase = s;
                }
                Task::none()
            }

            Message::ModalWritableToggled(on) => {
                if let Some(Modal::Passphrase {
                    ref mut writable, ..
                }) = self.modal
                {
                    *writable = on;
                }
                Task::none()
            }

            Message::UnlockFinished {
                device,
                writable,
                result,
            } => {
                self.disk_busy = false;
                match result {
                    Ok(ironkey_mount::Unlocked::Mounted(h)) => {
                        self.disk_status = format!("Unlocked /dev/{device}");
                        self.recovery_mount = h.mount_point.display().to_string();
                        self.update(Message::NavigateTo(h.mount_point))
                    }
                    Ok(ironkey_mount::Unlocked::Lvm) => {
                        self.disk_status =
                            format!("Unlocked /dev/{device}. Its LVM volumes are now in the list.");
                        Task::none()
                    }
                    Err(error) => {
                        self.disk_status = format!("Error: /dev/{device} was not unlocked");
                        self.modal = Some(Modal::Passphrase {
                            device,
                            passphrase: String::new(),
                            writable,
                            error,
                        });
                        Task::none()
                    }
                }
            }

            Message::ModalFsTypeChanged(fs) => {
                if let Some(Modal::Format {
                    ref mut fs_type, ..
                }) = self.modal
                {
                    *fs_type = fs;
                }
                Task::none()
            }

            Message::ModalCloneDestChanged(s) => {
                if let Some(Modal::Clone {
                    ref mut dest,
                    ref mut error,
                    ..
                }) = self.modal
                {
                    *dest = s;
                    *error = None;
                }
                Task::none()
            }

            Message::ModalConfirm => {
                if let Some(modal) = self.modal.take() {
                    match modal {
                        Modal::Format {
                            device,
                            confirm_text,
                            fs_type,
                        } => {
                            if !disk_ops::is_confirmed(&confirm_text) {
                                self.modal = Some(Modal::Format {
                                    device,
                                    confirm_text,
                                    fs_type,
                                });
                                return Task::none();
                            }
                            if let Some(mp) = self.mount_of(&device) {
                                self.disk_status = format!(
                                    "Refusing to format /dev/{}: mounted at {}",
                                    device, mp
                                );
                                return Task::none();
                            }
                            let path = std::path::PathBuf::from(format!("/dev/{}", device));
                            let label = format!(
                                "Formatting {} as {}",
                                path.display(),
                                fs_type.display_name()
                            );
                            return self.start_disk_op(label, false, move |_| {
                                let opts = ironkey_drives::ops::FormatOpts {
                                    fs_type,
                                    label: None,
                                };
                                ironkey_drives::ops::format_partition(&path, &opts)?;
                                Ok(format!(
                                    "Formatted {} as {}",
                                    path.display(),
                                    opts.fs_type.display_name()
                                ))
                            });
                        }
                        Modal::NewTable {
                            device,
                            confirm_text,
                        } => {
                            if !disk_ops::is_confirmed(&confirm_text) {
                                self.modal = Some(Modal::NewTable {
                                    device,
                                    confirm_text,
                                });
                                return Task::none();
                            }
                            if let Some(mounted) = self.drive_mounted_partition(&device) {
                                self.disk_status = format!(
                                    "Refusing to repartition /dev/{}: {} is mounted",
                                    device, mounted
                                );
                                return Task::none();
                            }
                            let label = format!("Creating GPT table on /dev/{}", device);
                            return self.start_disk_op(label, false, move |_| {
                                disk_ops::run_new_table(&device)
                            });
                        }
                        Modal::Wipe {
                            device,
                            confirm_text,
                        } => {
                            if !disk_ops::is_confirmed(&confirm_text) {
                                self.modal = Some(Modal::Wipe {
                                    device,
                                    confirm_text,
                                });
                                return Task::none();
                            }
                            if let Some(mp) = self.mount_of(&device) {
                                self.disk_status =
                                    format!("Refusing to wipe /dev/{}: mounted at {}", device, mp);
                                return Task::none();
                            }
                            let path = std::path::PathBuf::from(format!("/dev/{}", device));
                            let label = format!("Wiping {}", path.display());
                            return self.start_disk_op(label, true, move |sink| {
                                disk_ops::run_wipe(&path, sink)
                            });
                        }
                        Modal::Clone {
                            source,
                            dest,
                            confirm_text,
                            ..
                        } => {
                            if !disk_ops::is_confirmed(&confirm_text) {
                                self.modal = Some(Modal::Clone {
                                    source,
                                    dest,
                                    confirm_text,
                                    error: None,
                                });
                                return Task::none();
                            }
                            let src_mp =
                                self.find_partition(&source).and_then(|p| match &p.status {
                                    ironkey_drives::PartitionStatus::Mounted(mp) => {
                                        Some(mp.clone())
                                    }
                                    _ => None,
                                });
                            let target = match disk_ops::validate_clone_target(
                                &source,
                                &dest,
                                src_mp.as_deref(),
                            ) {
                                Ok(t) => t,
                                Err(e) => {
                                    self.modal = Some(Modal::Clone {
                                        source,
                                        dest,
                                        confirm_text,
                                        error: Some(e),
                                    });
                                    return Task::none();
                                }
                            };
                            if let CloneTarget::Device(ref p) = target {
                                let name = p
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("")
                                    .to_string();
                                let in_use = self
                                    .mount_of(&name)
                                    .map(|mp| format!("/dev/{} is mounted at {}", name, mp))
                                    .or_else(|| {
                                        self.drive_mounted_partition(&name).map(|part| {
                                            format!("{} on /dev/{} is mounted", part, name)
                                        })
                                    });
                                if let Some(why) = in_use {
                                    self.modal = Some(Modal::Clone {
                                        source,
                                        dest,
                                        confirm_text,
                                        error: Some(format!("Refusing: {}", why)),
                                    });
                                    return Task::none();
                                }
                            }
                            let size = self.find_partition(&source).map_or(0, |p| p.size_bytes);
                            let label =
                                format!("Cloning /dev/{} → {}", source, target.path().display());
                            return self.start_disk_op(label, true, move |sink| {
                                disk_ops::run_clone(&source, size, &target, sink)
                            });
                        }
                        Modal::PasswordReset {
                            action,
                            confirm_text,
                        } => {
                            if !disk_ops::is_confirmed(&confirm_text) {
                                self.modal = Some(Modal::PasswordReset {
                                    action,
                                    confirm_text,
                                });
                                return Task::none();
                            }
                            return self.run_password_reset(action);
                        }
                        Modal::Passphrase {
                            device,
                            passphrase,
                            writable,
                            ..
                        } => {
                            self.disk_busy = true;
                            self.disk_status = format!("Unlocking /dev/{device}…");
                            // Checking the key takes seconds by design.
                            return Task::perform(
                                async move {
                                    let result = ironkey_mount::unlock(
                                        &std::path::Path::new("/dev").join(&device),
                                        &passphrase,
                                        &ironkey_mount::MountOptions {
                                            read_only: !writable,
                                            ..Default::default()
                                        },
                                    )
                                    .map_err(|e| format!("{e:#}"));
                                    (device, result)
                                },
                                move |(device, result)| Message::UnlockFinished {
                                    device,
                                    writable,
                                    result,
                                },
                            );
                        }
                        Modal::DeleteFile { path, .. } => {
                            self.browser_error.clear();
                            if let Err(e) = ironkey_browser::ops::delete_file(&path) {
                                self.browser_error = format!("Delete failed: {e:#}");
                            }
                            return load_directory(self.current_path.clone());
                        }
                        Modal::Shutdown => {
                            log::info!("Shutting down…");
                            let _ = std::process::Command::new("poweroff").status();
                        }
                        Modal::Reboot => {
                            log::info!("Rebooting…");
                            let _ = std::process::Command::new("reboot").status();
                        }
                        _ => {}
                    }
                }
                Task::none()
            }

            Message::ModalCancel => {
                self.modal = None;
                Task::none()
            }

            Message::NavigateTo(path) => {
                self.cancel_inline_edits();
                self.browser_error.clear();
                self.current_path = path.clone();
                load_directory(path)
            }

            Message::FilesLoaded(result) => {
                self.files = match result {
                    Ok(files) => files,
                    Err(e) => {
                        self.browser_error = e;
                        Vec::new()
                    }
                };
                self.selected_file = None;
                Task::none()
            }

            Message::FileSelected(idx) => {
                self.selected_file = Some(idx);
                self.focused_pane = PaneKind::Browser;
                self.cancel_inline_edits();
                Task::none()
            }

            // First click selects, a click on the selected entry opens it.
            Message::FileActivated(idx) => {
                if self.selected_file != Some(idx) {
                    return self.update(Message::FileSelected(idx));
                }
                if let Some(entry) = self.files.get(idx) {
                    if entry.is_dir() {
                        return self.update(Message::NavigateTo(entry.path.clone()));
                    } else {
                        // Open file viewer
                        return self.update(Message::ViewFile(entry.path.clone()));
                    }
                }
                Task::none()
            }

            // ── File operations ────────────────────────────────────────────
            Message::FileCopySelected => {
                if let Some(idx) = self.selected_file {
                    if let Some(entry) = self.files.get(idx) {
                        self.clipboard = Some((entry.path.clone(), ClipboardOp::Copy));
                    }
                }
                Task::none()
            }

            Message::FileCutSelected => {
                if let Some(idx) = self.selected_file {
                    if let Some(entry) = self.files.get(idx) {
                        self.clipboard = Some((entry.path.clone(), ClipboardOp::Cut));
                    }
                }
                Task::none()
            }

            Message::FilePasteSelected => {
                if let Some((src, op)) = self.clipboard.clone() {
                    let dst = self.current_path.join(
                        src.file_name()
                            .unwrap_or_else(|| std::ffi::OsStr::new("file")),
                    );
                    self.browser_error.clear();
                    match op {
                        ClipboardOp::Copy => {
                            if let Err(e) = ironkey_browser::ops::copy_file(&src, &dst) {
                                self.browser_error = format!("Copy failed: {e:#}");
                            }
                        }
                        ClipboardOp::Cut => {
                            if let Err(e) = ironkey_browser::ops::move_file(&src, &dst) {
                                self.browser_error = format!("Move failed: {e:#}");
                            }
                            self.clipboard = None;
                        }
                    }
                    let path = self.current_path.clone();
                    return load_directory(path);
                }
                Task::none()
            }

            Message::FileDeleteSelected => {
                // Not while another dialog is open: the Delete key gets here too.
                if self.modal.is_none() {
                    if let Some(entry) = self.selected_file.and_then(|i| self.files.get(i)) {
                        self.modal = Some(Modal::DeleteFile {
                            message: format!(
                                "Delete {}?\nThis cannot be undone.",
                                entry.path.display()
                            ),
                            path: entry.path.clone(),
                        });
                    }
                }
                Task::none()
            }

            Message::FileRenameStart => {
                if let Some(idx) = self.selected_file {
                    if let Some(entry) = self.files.get(idx) {
                        self.rename_index = Some(idx);
                        self.rename_input = entry.name.clone();
                    }
                }
                Task::none()
            }

            Message::FileRenameInputChanged(s) => {
                self.rename_input = s;
                Task::none()
            }

            Message::FileRenameCommit => {
                if let Some(idx) = self.rename_index {
                    self.browser_error.clear();
                    let new_name = self.rename_input.trim().to_string();
                    if !new_name.is_empty() {
                        if let Some(entry) = self.files.get(idx) {
                            if let Err(e) =
                                ironkey_browser::ops::rename_file(&entry.path, &new_name)
                            {
                                self.browser_error = format!("Rename failed: {e:#}");
                            }
                        }
                    }
                    self.rename_index = None;
                    self.rename_input.clear();
                    let path = self.current_path.clone();
                    return load_directory(path);
                }
                Task::none()
            }

            Message::FileCancelInlineEdit => {
                self.cancel_inline_edits();
                Task::none()
            }

            Message::FileNewFolderStart => {
                self.new_folder_active = true;
                self.new_folder_input = String::from("New Folder");
                Task::none()
            }

            Message::FileNewFolderInputChanged(s) => {
                self.new_folder_input = s;
                Task::none()
            }

            Message::FileNewFolderCommit => {
                self.browser_error.clear();
                let name = self.new_folder_input.trim().to_string();
                if !name.is_empty() {
                    let dir_path = self.current_path.join(&name);
                    if let Err(e) = ironkey_browser::ops::create_directory(&dir_path) {
                        self.browser_error = format!("New folder failed: {e:#}");
                    }
                }
                self.new_folder_active = false;
                self.new_folder_input.clear();
                let path = self.current_path.clone();
                load_directory(path)
            }

            Message::FilePropertiesSelected => {
                if let Some(idx) = self.selected_file {
                    if let Some(entry) = self.files.get(idx).cloned() {
                        self.modal = Some(Modal::Properties { entry });
                    }
                }
                Task::none()
            }

            Message::ViewFile(path) => {
                let p = path.clone();
                Task::perform(
                    async move {
                        match ironkey_browser::viewer::view_file(&p) {
                            Ok(content) => (path, content),
                            Err(_) => (
                                path.clone(),
                                ironkey_browser::viewer::ViewedContent {
                                    mode: ironkey_browser::viewer::ViewMode::Text,
                                    text: Some("(Could not read file)".to_string()),
                                    hex_lines: Vec::new(),
                                    file_size: 0,
                                    bytes_read: 0,
                                    truncated: false,
                                },
                            ),
                        }
                    },
                    |(path, content)| Message::FileViewerLoaded(path, content),
                )
            }

            Message::FileViewerLoaded(path, content) => {
                self.modal = Some(Modal::FileViewer { path, content });
                Task::none()
            }

            // ── Terminal ───────────────────────────────────────────────────
            Message::TerminalInputChanged(s) => {
                self.terminal_input = s;
                Task::none()
            }

            Message::TerminalSubmit => {
                let input = std::mem::take(&mut self.terminal_input);
                if !input.is_empty() {
                    if let Some(ref mut pty) = self.pty_session {
                        let _ = pty.write_input(format!("{}\n", input).as_bytes());
                    } else {
                        // No PTY: echo to display
                        let line = format!("$ {}\n", input);
                        self.terminal_state.feed(line.as_bytes());
                    }
                }
                Task::none()
            }

            Message::TerminalOutput(data) => {
                self.terminal_state.feed(&data);
                Task::none()
            }

            // ── Search ─────────────────────────────────────────────────────
            Message::SearchToggle => {
                self.search_open = !self.search_open;
                self.search_query.clear();
                self.focused_pane = PaneKind::Browser;
                // Closing the search brings the folder back.
                if self.search_open {
                    Task::none()
                } else {
                    load_directory(self.current_path.clone())
                }
            }

            Message::SearchQueryChanged(q) => {
                self.search_query = q;
                Task::none()
            }

            Message::SearchSubmit => {
                self.browser_error.clear();
                let opts = ironkey_browser::search::SearchOpts {
                    name_glob: Some(self.search_query.clone()),
                    max_depth: Some(3),
                    ..Default::default()
                };
                let root = self.current_path.clone();
                Task::perform(
                    async move {
                        let results = ironkey_browser::search::search_directory(&root, &opts)
                            .map_err(|e| format!("Search failed: {e:#}"))?;
                        Ok(results
                            .into_iter()
                            .map(|r| ironkey_browser::listing::entry_for_path(&r.path))
                            .collect())
                    },
                    Message::FilesLoaded,
                )
            }

            // ── System ─────────────────────────────────────────────────────
            Message::ShutdownRequested => {
                self.modal = Some(Modal::Shutdown);
                Task::none()
            }

            Message::RebootRequested => {
                self.modal = Some(Modal::Reboot);
                Task::none()
            }

            // ── Recovery panel ───────────────────────────────────────────────
            Message::RecoveryMountChanged(s) => {
                self.recovery_mount = s;
                Task::none()
            }
            Message::RecoveryDestChanged(s) => {
                self.recovery_dest = s;
                Task::none()
            }
            Message::RecoveryUsernameChanged(s) => {
                self.recovery_username = s;
                Task::none()
            }
            Message::RecoveryPasswordChanged(s) => {
                self.recovery_password = s;
                Task::none()
            }

            Message::RecoveryDetectOs => {
                self.recovery_busy = true;
                self.recovery_status = "Detecting installed operating systems…".to_string();
                Task::perform(
                    async { ironkey_recovery::detect_installed_oses() },
                    |r| match r {
                        Ok(found) => Message::RecoveryOsDetected(found),
                        Err(e) => Message::RecoveryOpFinished(format!("Error: {e:#}")),
                    },
                )
            }
            Message::RecoveryOsDetected(list) => {
                self.recovery_busy = false;
                self.recovery_status = format!("Detected {} installed OS(es)", list.len());
                self.recovery_os_list = list;
                Task::none()
            }

            Message::RecoveryBootOs(idx) => {
                if let Some(os) = self.recovery_os_list.get(idx).cloned() {
                    self.recovery_busy = true;
                    self.recovery_status = format!("Attempting kexec boot of {}…", os.name);
                    return Task::perform(
                        async move { boot_os_blocking(os) },
                        Message::RecoveryOpFinished,
                    );
                }
                Task::none()
            }

            Message::RecoveryListWinAccounts => {
                let mount = std::path::PathBuf::from(self.recovery_mount.clone());
                self.recovery_busy = true;
                self.recovery_status = "Listing Windows accounts…".to_string();
                Task::perform(
                    async move { ironkey_recovery::list_windows_accounts(&mount) },
                    |r| match r {
                        Ok(found) => Message::RecoveryWinAccountsLoaded(found),
                        Err(e) => Message::RecoveryOpFinished(format!("Error: {e:#}")),
                    },
                )
            }
            Message::RecoveryWinAccountsLoaded(accounts) => {
                self.recovery_busy = false;
                self.recovery_status = format!("Found {} Windows account(s)", accounts.len());
                self.recovery_win_accounts = accounts;
                Task::none()
            }

            Message::RecoveryClearWinPassword(username) => {
                if self.recovery_mount.trim().is_empty() {
                    self.recovery_status =
                        "Enter the mounted Windows volume path first".to_string();
                    return Task::none();
                }
                self.modal = Some(Modal::PasswordReset {
                    action: PwResetAction::ClearWindows { username },
                    confirm_text: String::new(),
                });
                Task::none()
            }

            Message::RecoveryResetLinuxPassword => {
                let username = self.recovery_username.trim().to_string();
                if username.is_empty() || self.recovery_mount.trim().is_empty() {
                    self.recovery_status =
                        "Enter the mounted Linux root path and a username first".to_string();
                    return Task::none();
                }
                let new_password = if self.recovery_password.is_empty() {
                    None
                } else {
                    Some(self.recovery_password.clone())
                };
                self.modal = Some(Modal::PasswordReset {
                    action: PwResetAction::ResetLinux {
                        username,
                        new_password,
                    },
                    confirm_text: String::new(),
                });
                Task::none()
            }

            Message::RecoveryCarve(tool) => {
                if let Some(dev) = self.selected_partition.clone() {
                    // TestDisk looks for lost partitions, so it gets the whole
                    // disk; the other tools read the selected volume.
                    let source = if tool == ironkey_recovery::CarveTool::Testdisk {
                        self.drives
                            .iter()
                            .find(|d| d.partitions.iter().any(|p| p.device == dev))
                            .map(|d| d.device_path.clone())
                    } else {
                        None
                    }
                    .unwrap_or_else(|| std::path::PathBuf::from(format!("/dev/{}", dev)));
                    if self.recovery_dest.trim().is_empty() {
                        self.recovery_status = "Enter a destination directory first".to_string();
                        return Task::none();
                    }
                    let dest = std::path::PathBuf::from(self.recovery_dest.clone());
                    self.recovery_busy = true;
                    self.recovery_status = format!("Running {}…", tool.display_name());
                    self.modal = Some(Modal::Progress {
                        operation: format!("{} → {}", tool.display_name(), dest.display()),
                        progress: 0.0,
                        speed_bps: 0,
                        eta_secs: None,
                    });
                    return Task::perform(
                        async move {
                            match ironkey_recovery::recover::run_carve_verified(
                                tool,
                                &source,
                                // The trailing slash says "folder": ddrescue would
                                // take a missing one for the image's file name.
                                &dest.join(""),
                                0,
                                true,
                                |_| {},
                            ) {
                                Ok(r) if r.unread_bytes > 0 => format!(
                                    "Error: {} bytes of the disk could not be read. \
                                     The rest is in {}",
                                    r.unread_bytes,
                                    r.image.unwrap_or(dest).display()
                                ),
                                Ok(_) => format!(
                                    "{} finished. Results are in {}",
                                    tool.display_name(),
                                    dest.display()
                                ),
                                Err(e) => format!("Error: {e:#}"),
                            }
                        },
                        Message::RecoveryOpFinished,
                    );
                }
                self.recovery_status = "Select a partition first".to_string();
                Task::none()
            }

            Message::RecoveryExtract => {
                if self.recovery_mount.trim().is_empty() || self.recovery_dest.trim().is_empty() {
                    self.recovery_status =
                        "Enter the mounted volume and a destination directory first".to_string();
                    return Task::none();
                }
                let source = std::path::PathBuf::from(self.recovery_mount.clone());
                let dest = std::path::PathBuf::from(self.recovery_dest.clone());
                self.recovery_busy = true;
                self.recovery_status = "Extracting all files…".to_string();
                self.modal = Some(Modal::Progress {
                    operation: format!("Extract {} → {}", source.display(), dest.display()),
                    progress: 0.0,
                    speed_bps: 0,
                    eta_secs: None,
                });
                Task::perform(
                    async move {
                        match ironkey_recovery::extract::extract_all_verified(
                            &source,
                            &dest,
                            |_| {},
                        ) {
                            Ok(r) => describe_extract(&r),
                            Err(e) => format!("Error: {e:#}"),
                        }
                    },
                    Message::RecoveryOpFinished,
                )
            }

            Message::RecoveryExportAudit => {
                let dest = self.recovery_dest.trim().to_string();
                if dest.is_empty() {
                    self.recovery_status = "Enter a destination directory first".to_string();
                    return Task::none();
                }
                self.recovery_busy = true;
                self.recovery_status = "Exporting audit log…".to_string();
                Task::perform(
                    async move {
                        let dest = std::path::PathBuf::from(dest);
                        match ironkey_recovery::AuditLog::open_default()
                            .and_then(|log| log.export_to(&dest))
                        {
                            Ok(p) => format!("Audit log exported to {}", p.display()),
                            Err(e) => format!("Error: {}", e),
                        }
                    },
                    Message::RecoveryOpFinished,
                )
            }

            Message::RecoveryOpFinished(status) => {
                self.recovery_busy = false;
                self.recovery_status = status;
                // Close any progress modal that was showing.
                if matches!(self.modal, Some(Modal::Progress { .. })) {
                    self.modal = None;
                }
                Task::none()
            }
        }
    }

    /// Subscription: tick every 2 seconds + keyboard events.
    pub fn subscription(&self) -> Subscription<Message> {
        use iced::keyboard::{self, key};

        let tick = iced::time::every(std::time::Duration::from_secs(2)).map(|_| Message::Tick);

        let keys = keyboard::listen()
            .map(|event| {
                use keyboard::Event;
                match event {
                    Event::KeyPressed { key, modifiers, .. } => {
                        use key::Named;
                        match key.as_ref() {
                            // Tab cycles panels
                            keyboard::Key::Named(Named::Tab) => {
                                if modifiers.shift() {
                                    // Shift+Tab: reverse cycle (same behaviour for 3 panels)
                                    return Some(Message::FocusNext);
                                }
                                return Some(Message::FocusNext);
                            }
                            // F5 — refresh
                            keyboard::Key::Named(Named::F5) => return Some(Message::Refresh),
                            // F2 — rename
                            keyboard::Key::Named(Named::F2) => {
                                return Some(Message::FileRenameStart)
                            }
                            // Delete — delete file
                            keyboard::Key::Named(Named::Delete) => {
                                return Some(Message::FileDeleteSelected)
                            }
                            // Escape — cancel modal / inline edit
                            keyboard::Key::Named(Named::Escape) => {
                                return Some(Message::ModalCancel)
                            }
                            // Character shortcuts with modifiers
                            keyboard::Key::Character(c) if modifiers.control() => {
                                if c == "1" {
                                    return Some(Message::FocusPane(PaneKind::Drives));
                                }
                                if c == "2" {
                                    return Some(Message::FocusPane(PaneKind::Browser));
                                }
                                if c == "3" {
                                    return Some(Message::FocusPane(PaneKind::Terminal));
                                }
                                if c == "4" {
                                    return Some(Message::FocusPane(PaneKind::Recovery));
                                }
                                if c == "q" || c == "Q" {
                                    return Some(Message::ShutdownRequested);
                                }
                                // Ctrl+R: reboot (lowercase only — shift+r produces 'R' but with
                                // shift modifier; we intentionally treat both uniformly)
                                if c == "r" || c == "R" {
                                    return Some(Message::RebootRequested);
                                }
                                if c == "f" || c == "F" {
                                    return Some(Message::SearchToggle);
                                }
                                if c == "d" || c == "D" {
                                    return Some(Message::UnmountSelected);
                                }
                                if c == "c" || c == "C" {
                                    return Some(Message::FileCopySelected);
                                }
                                if c == "x" || c == "X" {
                                    return Some(Message::FileCutSelected);
                                }
                                if c == "v" || c == "V" {
                                    return Some(Message::FilePasteSelected);
                                }
                            }
                            _ => {}
                        }
                        None
                    }
                    _ => None,
                }
            })
            .filter_map(|x| x);

        Subscription::batch([tick, keys])
    }

    /// View function: render the full UI.
    pub fn view(&self) -> Element<'_, Message> {
        let header = self.view_header();
        let main = self.view_main();
        let status_bar = self.view_status_bar();

        let base: Element<Message> = column![header, main, status_bar]
            .spacing(0)
            .height(Length::Fill)
            .into();

        if let Some(ref modal) = self.modal {
            crate::modals::overlay(base, self.view_modal(modal))
        } else {
            base
        }
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Header
    // ──────────────────────────────────────────────────────────────────────────

    fn view_header(&self) -> Element<'_, Message> {
        let logo = text(concat!("◈ IRONKEY  v", env!("CARGO_PKG_VERSION")))
            .size(18)
            .color(theme::ACCENT_PRIMARY);

        let cpu = text(format!("CPU {:.0}%", self.cpu_usage))
            .size(13)
            .color(theme::TEXT_SECONDARY);

        let ram_mb_used = self.ram_used / 1024 / 1024;
        let ram_mb_total = self.ram_total / 1024 / 1024;
        let ram = text(format!("RAM {} / {} MB", ram_mb_used, ram_mb_total))
            .size(13)
            .color(theme::TEXT_SECONDARY);

        let time_str = chrono::Local::now().format("%H:%M:%S").to_string();
        let clock = text(time_str).size(13).color(theme::TEXT_SECONDARY);

        let right = row![
            cpu,
            Space::new().width(16),
            ram,
            Space::new().width(16),
            clock,
        ]
        .spacing(0)
        .align_y(iced::Center);

        container(
            row![logo, Space::new().width(Length::Fill), right,]
                .align_y(iced::Center)
                .padding(8),
        )
        .style(theme::header_style)
        .width(Length::Fill)
        .into()
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Main pane grid
    // ──────────────────────────────────────────────────────────────────────────

    fn view_main(&self) -> Element<'_, Message> {
        PaneGrid::new(&self.panes, |_pane, kind, _is_maximized| {
            let content: Element<Message> = match kind {
                PaneKind::Drives => crate::panels::drives::view(self),
                PaneKind::Browser => crate::panels::browser::view(self),
                PaneKind::Terminal => crate::panels::terminal::view(self),
                PaneKind::Recovery => crate::panels::recovery::view(self),
            };
            PaneContent::new(content)
        })
        .on_resize(10, Message::PaneResized)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Status bar
    // ──────────────────────────────────────────────────────────────────────────

    fn view_status_bar(&self) -> Element<'_, Message> {
        let partition_info = if let Some(ref dev) = self.selected_partition {
            if let Some(part) = self.find_partition(dev) {
                let fs = part.filesystem.as_deref().unwrap_or("?");
                let size = ironkey_drives::format_size(part.size_bytes);
                let mp = match &part.status {
                    ironkey_drives::PartitionStatus::Mounted(p) => {
                        format!(" │ MOUNTED at {}", p.display())
                    }
                    _ => String::new(),
                };
                format!("/dev/{}  │  {}  │  {}{}", dev, fs, size, mp)
            } else {
                format!("/dev/{}", dev)
            }
        } else {
            "No partition selected".to_string()
        };

        let actions = self.view_status_actions();

        let disk_status = text(self.disk_status.clone())
            .size(11)
            .color(if self.disk_busy {
                theme::ACCENT_WARNING
            } else if self.disk_status.starts_with("Error")
                || self.disk_status.starts_with("Refusing")
            {
                theme::ACCENT_DANGER
            } else {
                theme::ACCENT_SUCCESS
            })
            .width(Length::Fill);

        // Disk I/O
        let io_info = text(format!(
            "↑ {}  ↓ {}",
            format_rate(self.disk_write_bps),
            format_rate(self.disk_read_bps),
        ))
        .size(11)
        .color(theme::TEXT_SECONDARY);

        // Equal side columns and a fixed height keep the buttons in one place.
        // They used to slide with the status text, which put WIPE where FORMAT
        // had just been.
        container(
            row![
                text(partition_info)
                    .size(12)
                    .color(theme::TEXT_SECONDARY)
                    .width(Length::FillPortion(1)),
                actions,
                row![disk_status, io_info]
                    .spacing(8)
                    .align_y(iced::Center)
                    .width(Length::FillPortion(1)),
            ]
            .spacing(8)
            .align_y(iced::Center)
            .padding(6),
        )
        .style(theme::header_style)
        .width(Length::Fill)
        .height(46)
        .align_y(iced::Center)
        .clip(true)
        .into()
    }

    fn view_status_actions(&self) -> Element<'_, Message> {
        let has_selection = self.selected_partition.is_some();
        let idle = has_selection && !self.disk_busy;
        let is_mounted = self
            .selected_partition
            .as_ref()
            .and_then(|d| self.find_partition(d))
            .is_some_and(|p| matches!(p.status, ironkey_drives::PartitionStatus::Mounted(_)));

        fn btn<'a>(label: &'static str, msg: Message, enabled: bool) -> Element<'a, Message> {
            let b = button(text(label).size(12));
            if enabled { b.on_press(msg) } else { b }
                .padding([3, 8])
                .into()
        }

        row![
            btn(
                "MOUNT",
                Message::MountSelected,
                has_selection && !is_mounted
            ),
            btn(
                "UNMOUNT",
                Message::UnmountSelected,
                has_selection && is_mounted
            ),
            btn("FORMAT", Message::FormatSelected, idle && !is_mounted),
            btn("CLONE", Message::CloneSelected, idle),
            btn("WIPE", Message::WipeSelected, idle && !is_mounted),
            btn("NEW TABLE", Message::NewTableSelected, idle),
            btn("INFO", Message::InfoSelected, has_selection),
        ]
        .spacing(4)
        .into()
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Modal view
    // ──────────────────────────────────────────────────────────────────────────

    fn view_modal<'a>(&'a self, modal: &'a Modal) -> Element<'a, Message> {
        match modal {
            Modal::Format {
                device,
                confirm_text,
                fs_type,
            } => crate::modals::format::view(device, confirm_text, fs_type),
            Modal::Passphrase {
                device,
                passphrase,
                writable,
                error,
            } => crate::modals::passphrase::view(device, passphrase, *writable, error),
            Modal::DeleteFile { message, .. } => crate::modals::confirm::view("DELETE", message),
            Modal::Confirm { title, message } => crate::modals::confirm::view(title, message),
            Modal::Progress {
                operation,
                progress,
                speed_bps,
                eta_secs,
            } => {
                crate::widgets::progress_overlay::view(operation, *progress, *speed_bps, *eta_secs)
            }
            Modal::Info { part, smart } => crate::modals::info::view(part, smart),
            Modal::FileViewer { path, content } => crate::modals::file_viewer::view(path, content),
            Modal::Properties { entry } => crate::modals::properties::view(entry),
            Modal::Shutdown => crate::modals::confirm::view(
                "⏻ Shutdown",
                "Power off the system? All unsaved data will be lost.",
            ),
            Modal::Reboot => crate::modals::confirm::view("↺ Reboot", "Reboot the system?"),
            Modal::NewTable {
                device,
                confirm_text,
            } => new_table_modal_view(device, confirm_text),
            Modal::Wipe {
                device,
                confirm_text,
            } => crate::modals::wipe::view(device, confirm_text),
            Modal::Clone {
                source,
                dest,
                confirm_text,
                error,
            } => crate::modals::clone::view(source, dest, confirm_text, error.as_deref()),
            Modal::PasswordReset {
                action,
                confirm_text,
            } => crate::modals::pwreset::view(action, &self.recovery_mount, confirm_text),
        }
    }

    // ──────────────────────────────────────────────────────────────────────────
    // Helpers
    // ──────────────────────────────────────────────────────────────────────────

    /// Look up a partition by its short device name (e.g. "sda1").
    pub fn find_partition(&self, dev_name: &str) -> Option<&PartitionInfo> {
        for drive in &self.drives {
            for part in &drive.partitions {
                if part.device == dev_name {
                    return Some(part);
                }
            }
        }
        None
    }

    /// Mountpoint of partition `dev_name`, if it is currently mounted.
    fn mount_of(&self, dev_name: &str) -> Option<String> {
        match self.find_partition(dev_name).map(|p| &p.status) {
            Some(ironkey_drives::PartitionStatus::Mounted(mp)) => Some(mp.display().to_string()),
            _ => None,
        }
    }

    /// If `drive` is a whole disk with any mounted partition, return that
    /// partition's /dev path.
    fn drive_mounted_partition(&self, drive: &str) -> Option<String> {
        self.drives
            .iter()
            .filter(|d| d.device == drive)
            .flat_map(|d| d.partitions.iter())
            .find(|p| matches!(p.status, ironkey_drives::PartitionStatus::Mounted(_)))
            .map(|p| format!("/dev/{}", p.device))
    }

    /// Start a background disk operation, optionally showing the progress modal.
    fn start_disk_op<F>(&mut self, label: String, show_progress: bool, work: F) -> Task<Message>
    where
        F: FnOnce(&disk_ops::ProgressSink) -> anyhow::Result<String> + Send + 'static,
    {
        self.disk_busy = true;
        self.disk_status = format!("{}…", label);
        log::info!("{}", label);
        let operation = label.clone();
        if show_progress {
            self.modal = Some(Modal::Progress {
                operation: label,
                progress: 0.0,
                speed_bps: 0,
                eta_secs: None,
            });
        }
        disk_ops::spawn_disk_op(move |sink| {
            ironkey_recovery::audit::record_default(
                "disk_op_start",
                serde_json::json!({ "operation": operation }),
            );
            let result = work(sink);
            let (event, detail) = match &result {
                Ok(message) => ("disk_op_complete", message.clone()),
                Err(e) => ("disk_op_failed", format!("{e:#}")),
            };
            ironkey_recovery::audit::record_default(
                event,
                serde_json::json!({ "operation": operation, "result": detail }),
            );
            result
        })
    }

    /// Execute a confirmed password-reset action in the background.
    fn run_password_reset(&mut self, action: PwResetAction) -> Task<Message> {
        let mount = std::path::PathBuf::from(self.recovery_mount.trim());
        self.recovery_busy = true;
        match action {
            PwResetAction::ClearWindows { username } => {
                self.recovery_status = format!("Clearing Windows password for {}…", username);
                Task::perform(
                    async move {
                        match with_writable_mount(&mount, || {
                            ironkey_recovery::clear_windows_password_with_backup(&mount, &username)
                        }) {
                            Ok(o) => format!(
                                "Cleared Windows password for {}{}",
                                username,
                                describe_backups(&o)
                            ),
                            Err(e) => format!("Error: {}", e),
                        }
                    },
                    Message::RecoveryOpFinished,
                )
            }
            PwResetAction::ResetLinux {
                username,
                new_password,
            } => {
                self.recovery_status = format!("Resetting Linux password for {}…", username);
                Task::perform(
                    async move {
                        match with_writable_mount(&mount, || {
                            ironkey_recovery::reset_linux_password_with_backup(
                                &mount,
                                &username,
                                new_password.as_deref(),
                            )
                        }) {
                            Ok(o) => format!(
                                "Reset Linux password for {}{}",
                                username,
                                describe_backups(&o)
                            ),
                            Err(e) => format!("Error: {}", e),
                        }
                    },
                    Message::RecoveryOpFinished,
                )
            }
        }
    }

    /// Cancel any active inline edit (rename / new folder).
    fn cancel_inline_edits(&mut self) {
        self.rename_index = None;
        self.rename_input.clear();
        self.new_folder_active = false;
        self.new_folder_input.clear();
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// New-table modal
// ──────────────────────────────────────────────────────────────────────────────

fn new_table_modal_view<'a>(device: &'a str, confirm_text: &'a str) -> Element<'a, Message> {
    use iced::widget::{button, column, container, row, text, text_input, Space};
    let title = text(format!("NEW PARTITION TABLE: /dev/{}", device))
        .size(18)
        .color(theme::ACCENT_DANGER);
    let warning = text(
        "⚠ THIS WILL ERASE THE PARTITION TABLE AND ALL DATA ON THIS DISK ⚠\n\
         A new GPT partition table will be created.\n\
         Type CONFIRM below to proceed.",
    )
    .size(13)
    .color(theme::ACCENT_WARNING);
    let input = text_input("Type CONFIRM to proceed…", confirm_text)
        .on_input(Message::ModalConfirmTextChanged)
        .on_submit(Message::ModalConfirm)
        .size(14)
        .width(Length::Fill);
    let can = confirm_text == "CONFIRM";
    let ok = if can {
        button(
            text("CREATE GPT TABLE")
                .size(14)
                .color(theme::ACCENT_DANGER),
        )
        .on_press(Message::ModalConfirm)
        .padding([8, 16])
    } else {
        button(
            text("CREATE GPT TABLE")
                .size(14)
                .color(theme::TEXT_SECONDARY),
        )
        .padding([8, 16])
    };
    let cancel = button(text("CANCEL").size(14))
        .on_press(Message::ModalCancel)
        .padding([8, 16]);
    let inner = column![
        title,
        Space::new().height(12),
        warning,
        Space::new().height(12),
        input,
        Space::new().height(12),
        row![cancel, Space::new().width(8), ok],
    ]
    .spacing(4)
    .padding(32)
    .width(560);
    container(inner)
        .style(|_| iced::widget::container::Style {
            background: Some(theme::BG_ELEVATED.into()),
            border: iced::Border {
                color: theme::ACCENT_DANGER,
                width: 2.0,
                radius: 8.0.into(),
            },
            ..Default::default()
        })
        .into()
}

// ──────────────────────────────────────────────────────────────────────────────
// Expose these fields for panel rendering
// ──────────────────────────────────────────────────────────────────────────────

impl IronKeyApp {
    pub fn drives(&self) -> &[DriveInfo] {
        &self.drives
    }
    pub fn drives_scanned(&self) -> bool {
        self.drives_scanned
    }
    pub fn expanded_drives(&self) -> &std::collections::HashSet<usize> {
        &self.expanded_drives
    }
    pub fn selected_partition(&self) -> Option<&str> {
        self.selected_partition.as_deref()
    }
    pub fn current_path(&self) -> &std::path::Path {
        &self.current_path
    }
    pub fn browser_error(&self) -> &str {
        &self.browser_error
    }
    pub fn files(&self) -> &[FileEntry] {
        &self.files
    }
    pub fn selected_file(&self) -> Option<usize> {
        self.selected_file
    }
    pub fn search_open(&self) -> bool {
        self.search_open
    }
    pub fn search_query(&self) -> &str {
        &self.search_query
    }
    pub fn terminal_state(&self) -> &TerminalState {
        &self.terminal_state
    }
    pub fn terminal_input(&self) -> &str {
        &self.terminal_input
    }
    pub fn clipboard(&self) -> Option<&(std::path::PathBuf, ClipboardOp)> {
        self.clipboard.as_ref()
    }
    pub fn rename_index(&self) -> Option<usize> {
        self.rename_index
    }
    pub fn rename_input(&self) -> &str {
        &self.rename_input
    }
    pub fn new_folder_active(&self) -> bool {
        self.new_folder_active
    }
    pub fn new_folder_input(&self) -> &str {
        &self.new_folder_input
    }
    pub fn focused_pane(&self) -> PaneKind {
        self.focused_pane
    }

    // Recovery panel accessors
    pub fn recovery_mount(&self) -> &str {
        &self.recovery_mount
    }
    pub fn recovery_dest(&self) -> &str {
        &self.recovery_dest
    }
    pub fn recovery_username(&self) -> &str {
        &self.recovery_username
    }
    pub fn recovery_password(&self) -> &str {
        &self.recovery_password
    }
    pub fn recovery_status(&self) -> &str {
        &self.recovery_status
    }
    pub fn recovery_busy(&self) -> bool {
        self.recovery_busy
    }
    pub fn recovery_os_list(&self) -> &[ironkey_recovery::DetectedOs] {
        &self.recovery_os_list
    }
    pub fn recovery_win_accounts(&self) -> &[ironkey_recovery::WindowsAccount] {
        &self.recovery_win_accounts
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Utility
// ──────────────────────────────────────────────────────────────────────────────

/// List `path` in the background. A failure is reported, not shown as an empty
/// folder, which on a damaged disk would look like lost files.
fn load_directory(path: std::path::PathBuf) -> Task<Message> {
    Task::perform(
        async move { ironkey_browser::listing::list_directory(&path).map_err(|e| format!("{e:#}")) },
        Message::FilesLoaded,
    )
}

/// Attempt to boot a detected OS via kexec (Linux only).
///
/// The OS's own partition is used to find the kernel, initrd and boot config:
/// its existing mount point if it is mounted, otherwise it is mounted
/// read-only first. Returns a human-readable status string.
fn boot_os_blocking(mut os: ironkey_recovery::DetectedOs) -> String {
    let mount = match mount_point_of(&os.device) {
        Some(mp) => mp,
        None => match ironkey_mount::mount(
            std::path::Path::new(&os.device),
            ironkey_mount::FsType::Auto,
            ironkey_mount::MountOptions::default(),
        ) {
            Ok(h) => h.mount_point.display().to_string(),
            Err(e) => return format!("Boot error: could not mount {}: {}", os.device, e),
        },
    };
    let root_dir = std::path::PathBuf::from(&mount);
    let mut boot_dir = root_dir.join("boot");
    if os.kernel.is_none() {
        let mut found = ironkey_recovery::bootos::find_kernel_initrd(&root_dir);
        if found.is_none() {
            // Separate /boot partition: find it through the system's fstab.
            if let Some(dir) = mount_separate_boot(&root_dir) {
                found = ironkey_recovery::bootos::find_kernel_initrd(&dir);
                boot_dir = dir;
            }
        }
        if let Some((kernel, initrd)) = found {
            os.kernel = Some(kernel);
            os.initrd = Some(initrd);
        }
    }
    let root = uuid_of(&os.device)
        .map(|u| format!("UUID={u}"))
        .unwrap_or_else(|| os.device.clone());
    let cmdline = ironkey_recovery::bootos::derive_kernel_cmdline_in(&root_dir, &boot_dir, &root);
    log::info!("kexec command line: {cmdline}");
    match ironkey_recovery::bootos::kexec_boot(&os, &cmdline) {
        Ok(_) => format!("kexec boot of {} initiated", os.name),
        Err(e) => format!("Boot error: {}", e),
    }
}

/// Mount (read-only, unless already mounted) the separate `/boot` partition
/// named in the installed system's /etc/fstab; returns its mount point.
fn mount_separate_boot(root_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let fstab = std::fs::read_to_string(root_dir.join("etc/fstab")).ok()?;
    let spec = ironkey_recovery::bootos::fstab_boot_spec(&fstab)?;
    let dev = ironkey_recovery::bootos::resolve_fstab_spec(&spec)?;
    let dev_str = dev.display().to_string();
    if let Some(mp) = mount_point_of(&dev_str) {
        return Some(mp.into());
    }
    ironkey_mount::mount(
        &dev,
        ironkey_mount::FsType::Auto,
        ironkey_mount::MountOptions::default(),
    )
    .map(|h| h.mount_point)
    .map_err(|e| log::warn!("Could not mount /boot ({dev_str}): {e}"))
    .ok()
}

/// Current mount point of `device`, from /proc/mounts.
fn mount_point_of(device: &str) -> Option<String> {
    let target = std::fs::canonicalize(device).ok()?;
    let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
    mounts.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (dev, mp) = (it.next()?, it.next()?);
        (std::fs::canonicalize(dev).ok()? == target).then(|| mp.replace("\\040", " "))
    })
}

/// Filesystem UUID of `device` (e.g. `/dev/sda2`), from `/dev/disk/by-uuid`.
fn uuid_of(device: &str) -> Option<String> {
    let target = std::fs::canonicalize(device).ok()?;
    std::fs::read_dir("/dev/disk/by-uuid")
        .ok()?
        .filter_map(|e| e.ok())
        .find(|e| std::fs::canonicalize(e.path()).ok().as_ref() == Some(&target))
        .map(|e| e.file_name().to_string_lossy().into_owned())
}

/// Status line for a finished extraction, leading with anything that is missing.
fn describe_extract(r: &ironkey_recovery::extract::ExtractReport) -> String {
    let done = format!(
        "Extracted {} files ({} bytes) to {}",
        r.summary.total_files,
        r.summary.total_bytes,
        r.dest.display()
    );
    let list = ironkey_recovery::extract::NOT_COPIED;
    match (r.summary.failed, r.summary.links) {
        (0, 0) => done,
        (0, links) => format!("{done}. {links} symbolic links not copied, see {list}"),
        (failed, _) => format!("Error: {failed} items could not be read, see {list}. {done}"),
    }
}

/// Human-readable suffix listing backups made by a password reset.
fn describe_backups(o: &ironkey_recovery::PasswordResetOutcome) -> String {
    if o.backups.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = o.backups.iter().map(|p| p.display().to_string()).collect();
        format!(" (backup: {})", list.join(", "))
    }
}

/// Strip trailing partition digit(s) to get the parent drive name.
/// e.g. "sda1" → "sda", "nvme0n1p2" → "nvme0n1", "mmcblk0p1" → "mmcblk0"
pub(crate) fn drive_name_from_partition(dev: &str) -> String {
    // NVMe / MMC: strip trailing "p<digits>"
    if dev.contains('p') {
        let without = dev.trim_end_matches(|c: char| c.is_ascii_digit());
        if without.ends_with('p') && without.len() > 1 {
            return without.trim_end_matches('p').to_string();
        }
    }
    // SATA/IDE: strip trailing digits
    dev.trim_end_matches(|c: char| c.is_ascii_digit())
        .to_string()
}

/// Run `f` with the filesystem at `mount` writable.
///
/// Volumes are mounted read-only by default (forensic safety), but a password
/// reset has to write the SAM hive or /etc/shadow. If the mount is read-only,
/// remount it read-write for the duration of `f`, then back to read-only.
fn with_writable_mount<T>(
    mount: &std::path::Path,
    f: impl FnOnce() -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let target = mount.to_string_lossy().into_owned();
    let Some(entry) = mount_entry(&target) else {
        return f(); // not a mount point we know about; let `f` report errors
    };
    if !entry.read_only {
        return f();
    }
    // FUSE filesystems (ntfs-3g mounts NTFS as "fuseblk") ignore
    // `mount -o remount,rw`: unmount and mount again read-write instead.
    let fuse = entry.fstype.starts_with("fuse");
    let run = |cmd: &str, args: &[&str]| -> anyhow::Result<()> {
        let out = std::process::Command::new(cmd).args(args).output()?;
        anyhow::ensure!(
            out.status.success(),
            "{} {}: {}",
            cmd,
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    };
    let set_mode = |mode: &str| -> anyhow::Result<()> {
        if fuse {
            run("umount", &[&target])?;
            run("ntfs-3g", &["-o", mode, &entry.device, &target])
        } else {
            run("mount", &["-o", &format!("remount,{mode}"), &target])
        }
    };
    set_mode("rw").map_err(|e| {
        anyhow::anyhow!(
            "could not make {} writable ({e}). If Windows was hibernated or \
             shut down with Fast Startup, boot Windows and shut it down fully first. An \
             encrypted volume has to be unlocked with \"Allow changes\".",
            target
        )
    })?;
    let rw_now = mount_entry(&target).is_some_and(|e| !e.read_only);
    let result = if rw_now {
        f()
    } else {
        Err(anyhow::anyhow!(
            "{} is still read-only after remount",
            target
        ))
    };
    let _ = std::process::Command::new("sync").status();
    if let Err(e) = set_mode("ro") {
        log::warn!("Could not return {} to read-only: {}", target, e);
    }
    result
}

/// One /proc/mounts entry.
struct MountEntry {
    device: String,
    fstype: String,
    read_only: bool,
}

/// The /proc/mounts entry for mount point `target`, if any.
fn mount_entry(target: &str) -> Option<MountEntry> {
    let mounts = std::fs::read_to_string("/proc/mounts").ok()?;
    mounts.lines().rev().find_map(|l| {
        let mut it = l.split_whitespace();
        let (dev, mp, fstype, opts) = (it.next()?, it.next()?, it.next()?, it.next()?);
        (mp == target).then(|| MountEntry {
            device: dev.to_string(),
            fstype: fstype.to_string(),
            read_only: opts.split(',').any(|o| o == "ro"),
        })
    })
}
