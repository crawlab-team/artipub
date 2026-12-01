use super::{Draft, Error, Receipt, Result, Status, draft, editor_url};
use crate::{
    credentials::{Actor, BrowserUse, Payload, Provider, Store, crypto},
    image,
};
use std::{
    ffi::OsString,
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::{self, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::{Child, Command},
    signal::unix::{Signal, SignalKind, signal},
    time::timeout,
};

pub struct CommandSpec {
    program: OsString,
    args: Vec<OsString>,
}

impl CommandSpec {
    pub fn new(
        program: impl Into<OsString>,
        args: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.args).env_clear().kill_on_drop(true);
        command
    }
}

pub struct Runner {
    thermal_gate: CommandSpec,
    browser: Option<CommandSpec>,
}

pub struct Prefill<'a> {
    pub data_dir: &'a Path,
    pub provider: Provider,
    pub credential_id: &'a str,
    pub post_path: &'a Path,
    pub approval_hash: &'a str,
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            thermal_gate: CommandSpec::new(
                "agent-workbench",
                ["ops", "thermal", "gate", "--", "true"],
            ),
            browser: None,
        }
    }
}

impl Runner {
    /// Both executable specs are trusted local programs. The runner receives a short-lived state file.
    pub fn new(thermal_gate: CommandSpec, browser: CommandSpec) -> Self {
        Self {
            thermal_gate,
            browser: Some(browser),
        }
    }

    /// Reports when the editor is ready and holds the lock until the window closes.
    pub async fn run(
        &self,
        store: &Store,
        actor: &Actor,
        request: Prefill<'_>,
        report: impl FnOnce(&Receipt) -> io::Result<()>,
    ) -> Result<Receipt> {
        let attempt = store
            .start_browser_use(actor, request.credential_id)
            .await?;
        let mut version = None;
        let result = self
            .run_attempt(store, &attempt, request, &mut version, report)
            .await;
        let (outcome, code) = match &result {
            Ok(receipt) => match receipt.status {
                Status::ReadyForOwnerConfirm => ("ok", None),
                Status::NeedsHumanVerification => ("denied", Some("needs_human_verification")),
                Status::NeedsOwnerInput => ("denied", Some("needs_owner_input")),
            },
            Err(error) => error.audit(),
        };
        store
            .finish_browser_use(actor, &attempt, version, outcome, code)
            .await?;
        result
    }

    async fn run_attempt(
        &self,
        store: &Store,
        attempt: &BrowserUse,
        request: Prefill<'_>,
        version: &mut Option<i32>,
        report: impl FnOnce(&Receipt) -> io::Result<()>,
    ) -> Result<Receipt> {
        let editor = editor_url(request.provider)?;
        let lock = lock(request.data_dir)?;
        let mut stop = Stop::new()?;
        let post = Draft::read(request.post_path)?;
        let base = request.post_path.parent().ok_or(Error::InvalidDraft)?;
        let images = post.inspect(base)?;
        if draft::hash_inspected(request.provider, request.credential_id, &post, &images)?
            != request.approval_hash
        {
            return Err(Error::ApprovalMismatch);
        }

        let mut browser = match &self.browser {
            Some(spec) => spec.command(),
            None => {
                let script = resolve_browser_script(
                    std::env::var_os("KIRZNER_BROWSER_PREFILL_SCRIPT"),
                    std::env::current_exe().ok().as_deref(),
                    Path::is_file,
                )?;
                CommandSpec::new("node", [OsString::from("--"), script.into_os_string()]).command()
            }
        };
        let mut gate = self.thermal_gate.command();
        copy_env(
            &mut gate,
            &[
                "PATH",
                "HOME",
                "XDG_CONFIG_HOME",
                "XDG_STATE_HOME",
                "XDG_RUNTIME_DIR",
            ],
        );
        gate.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let status = tokio::select! {
            biased;
            () = stop.recv() => return Err(Error::Interrupted),
            status = gate.status() => status.map_err(|_| Error::ThermalGate)?,
        };
        if status.code() == Some(75) {
            return Err(Error::ThermalBlocked);
        }
        if !status.success() {
            return Err(Error::ThermalGate);
        }

        let runtime = Runtime::new()?;
        let draft_path = stage_draft(&runtime, &post, &images)?;
        let (current, session) = store
            .load_browser_session(attempt, request.provider)
            .await?;
        let Payload::BrowserSession {
            storage_state_json, ..
        } = &session
        else {
            return Err(Error::Credential(crate::credentials::Error::Target));
        };
        let mut state = SecretFile::write(
            runtime.0.join("storage-state.json"),
            storage_state_json.as_bytes(),
        )?;
        *version = Some(current);
        drop(session);

        copy_env(
            &mut browser,
            &[
                "PATH",
                "HOME",
                "DISPLAY",
                "WAYLAND_DISPLAY",
                "XAUTHORITY",
                "XDG_RUNTIME_DIR",
                "DBUS_SESSION_BUS_ADDRESS",
                "LANG",
                "LC_ALL",
                "CHROMIUM_PATH",
                "PLAYWRIGHT_BROWSERS_PATH",
                "KIRZNER_PLAYWRIGHT_CORE_PATH",
            ],
        );
        browser
            .env("TMPDIR", &runtime.0)
            .args([state.path.as_os_str(), draft_path.as_os_str()])
            .arg(request.provider.as_str())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let lock_fd = lock.as_raw_fd();
        // Keep the same open-file-description lock in the child. If the CLI
        // dies, the child closes the browser on stdin EOF before releasing it.
        // This callback runs after fork and calls only async-signal-safe fcntl.
        unsafe {
            browser.pre_exec(move || {
                if libc::fcntl(lock_fd, libc::F_SETFD, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = BrowserChild(browser.spawn().map_err(|_| Error::RunnerFailed)?);
        let input = child.0.stdin.take().ok_or(Error::RunnerFailed)?;
        let output = child.0.stdout.take().ok_or(Error::RunnerFailed)?;
        let mut line = Vec::new();
        let mut output = BufReader::new(output.take(4096));
        let read = tokio::select! {
            biased;
            () = stop.recv() => Err(Error::Interrupted),
            result = timeout(Duration::from_secs(300), output.read_until(b'\n', &mut line)) =>
                result.map_err(|_| Error::RunnerFailed)
                    .and_then(|read| read.map_err(|_| Error::RunnerFailed)),
        };
        // The child has loaded the state before any receipt. Erase it while the
        // owner still has the browser open, and also on every failure path below.
        let receipt = state.erase().and_then(|()| {
            read?;
            let receipt: Receipt =
                serde_json::from_slice(&line).map_err(|_| Error::RunnerFailed)?;
            let steps = (receipt.status == Status::ReadyForOwnerConfirm).then_some(1);
            if receipt.platform != request.provider
                || receipt.url != editor
                || receipt.steps_remaining != steps
            {
                return Err(Error::RunnerFailed);
            }
            report(&receipt).map_err(|_| Error::RunnerFailed)?;
            Ok(receipt)
        });
        if receipt.is_err() {
            drop(input);
            child.stop().await;
            return receipt;
        }
        let status = tokio::select! {
            status = child.0.wait() => status.map_err(|_| Error::RunnerFailed),
            () = stop.recv() => {
                drop(input);
                child.stop().await;
                return Err(Error::Interrupted);
            }
        }?;
        if !status.success() {
            return Err(Error::RunnerFailed);
        }
        receipt
    }
}

impl Error {
    fn audit(&self) -> (&'static str, Option<&'static str>) {
        let (outcome, code) = match self {
            Self::ManualOnly | Self::UnsupportedPlatform => ("denied", "unsupported_platform"),
            Self::InvalidDraft => ("denied", "invalid_draft"),
            Self::ApprovalMismatch => ("denied", "approval_mismatch"),
            Self::Busy => ("denied", "browser_busy"),
            Self::ThermalBlocked => ("denied", "thermal_blocked"),
            Self::Lock => ("error", "lock_unavailable"),
            Self::ThermalGate => ("error", "thermal_gate_error"),
            Self::RuntimeFiles => ("error", "runtime_files_error"),
            Self::ScriptMissing(_) | Self::RunnerFailed => ("error", "runner_failed"),
            Self::Interrupted => ("error", "runner_interrupted"),
            Self::Credential(error) => {
                use crate::credentials::Error as CredentialError;
                let outcome = match error {
                    CredentialError::Invalid
                    | CredentialError::NotFound
                    | CredentialError::Unavailable
                    | CredentialError::Target => "denied",
                    _ => "error",
                };
                (outcome, error.code())
            }
        };
        (outcome, Some(code))
    }
}

struct Stop {
    interrupt: Signal,
    terminate: Signal,
}

impl Stop {
    fn new() -> Result<Self> {
        Ok(Self {
            interrupt: signal(SignalKind::interrupt()).map_err(|_| Error::RunnerFailed)?,
            terminate: signal(SignalKind::terminate()).map_err(|_| Error::RunnerFailed)?,
        })
    }

    async fn recv(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.terminate.recv() => {}
        }
    }
}

struct BrowserChild(Child);

impl BrowserChild {
    async fn stop(&mut self) {
        if !matches!(
            timeout(Duration::from_secs(5), self.0.wait()).await,
            Ok(Ok(_))
        ) {
            self.kill_group();
            let _ = self.0.wait().await;
        }
    }

    fn kill_group(&self) {
        if let Some(pid) = self.0.id().and_then(|id| libc::pid_t::try_from(id).ok())
            && pid > 0
        {
            // process_group(0) makes this unreaped child's PID the group ID.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

impl Drop for BrowserChild {
    fn drop(&mut self) {
        self.kill_group();
    }
}

fn copy_env(command: &mut Command, names: &[&str]) {
    for name in names {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
}

fn resolve_browser_script(
    override_path: Option<OsString>,
    executable: Option<&Path>,
    mut is_file: impl FnMut(&Path) -> bool,
) -> Result<PathBuf> {
    let script = "scripts/browser-prefill.mjs";
    let mut paths = Vec::new();
    if let Some(path) = override_path.filter(|path| !path.is_empty()) {
        paths.push(PathBuf::from(path));
    }
    if let Some(dir) = executable.and_then(Path::parent) {
        paths.push(dir.join(script));
        if dir.file_name().is_some_and(|name| name == "bin")
            && let Some(prefix) = dir.parent()
        {
            paths.push(prefix.join(script));
        }
    }
    paths.push(PathBuf::from(script));

    if let Some(path) = paths.iter().find(|path| is_file(path)) {
        return Ok(path.clone());
    }
    Err(Error::ScriptMissing(format!(
        "Cannot find the browser prefill script. Checked {paths:?} (relative paths are from the current directory). Set KIRZNER_BROWSER_PREFILL_SCRIPT to the path of browser-prefill.mjs."
    )))
}

fn lock(data_dir: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(data_dir.join("browser-runner.lock"))
        .map_err(|_| Error::Lock)?;
    // Keep the inode linked so another process cannot lock a replacement.
    file.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => Error::Busy,
        TryLockError::Error(_) => Error::Lock,
    })?;
    Ok(file)
}

struct Runtime(PathBuf);

impl Runtime {
    fn new() -> Result<Self> {
        for root in std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .into_iter()
            .chain([PathBuf::from("/dev/shm"), std::env::temp_dir()])
        {
            if !root.is_absolute() {
                continue;
            }
            let random = crypto::random::<16>()?;
            let path = root.join(format!(
                "kirzner-browser-{:032x}",
                u128::from_be_bytes(random)
            ));
            if DirBuilder::new().mode(0o700).create(&path).is_ok() {
                return Ok(Self(path));
            }
        }
        Err(Error::RuntimeFiles)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stage_draft(runtime: &Runtime, draft: &Draft, images: &[image::Image]) -> Result<PathBuf> {
    let mut paths = Vec::with_capacity(images.len());
    for (index, image) in images.iter().enumerate() {
        let extension = match image.mime {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            _ => return Err(Error::InvalidDraft),
        };
        let path = runtime.0.join(format!("image-{index}.{extension}"));
        fs::write(&path, &image.bytes).map_err(|_| Error::RuntimeFiles)?;
        paths.push(path);
    }
    let path = runtime.0.join("draft.json");
    let bytes = serde_json::to_vec(&draft::StagedDraft {
        title: &draft.title,
        body: &draft.body,
        tags: &draft.tags,
        images: &paths,
    })
    .map_err(|_| Error::RuntimeFiles)?;
    fs::write(&path, bytes).map_err(|_| Error::RuntimeFiles)?;
    Ok(path)
}

struct SecretFile {
    path: PathBuf,
    file: Option<File>,
    len: usize,
}

impl SecretFile {
    fn write(path: PathBuf, data: &[u8]) -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|_| Error::RuntimeFiles)?;
        let mut guard = Self {
            path,
            file: Some(file),
            len: data.len(),
        };
        if let Some(file) = guard.file.as_mut() {
            file.write_all(data).map_err(|_| Error::RuntimeFiles)?;
        }
        Ok(guard)
    }

    fn erase(&mut self) -> Result<()> {
        let Some(mut file) = self.file.take() else {
            return Ok(());
        };
        let overwrite = (|| -> io::Result<()> {
            file.rewind()?;
            let zeros = [0; 8192];
            let mut remaining = self.len;
            while remaining > 0 {
                let count = remaining.min(zeros.len());
                file.write_all(&zeros[..count])?;
                remaining -= count;
            }
            file.sync_data()
        })();
        let unlink = fs::remove_file(&self.path);
        overwrite.and(unlink).map_err(|_| Error::RuntimeFiles)
    }
}

impl Drop for SecretFile {
    fn drop(&mut self) {
        let _ = self.erase();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefill_script_search_uses_first_available_path() {
        let executable = Path::new("/install/bin/kirzner");
        let paths = [
            Path::new("/custom/prefill.mjs"),
            Path::new("/install/bin/scripts/browser-prefill.mjs"),
            Path::new("/install/scripts/browser-prefill.mjs"),
            Path::new("scripts/browser-prefill.mjs"),
        ];
        for (index, expected) in paths.iter().enumerate() {
            let found = resolve_browser_script(Some(paths[0].into()), Some(executable), |path| {
                paths[index..].contains(&path)
            })
            .unwrap();
            assert_eq!(found.as_path(), *expected);
        }
    }

    #[test]
    fn prefill_script_error_lists_checked_paths_and_override() {
        let mut checked = Vec::new();
        let error = resolve_browser_script(
            Some(OsString::new()),
            Some(Path::new("/build/debug/kirzner")),
            |path| {
                checked.push(path.to_owned());
                false
            },
        )
        .unwrap_err();
        assert_eq!(
            checked,
            [
                PathBuf::from("/build/debug/scripts/browser-prefill.mjs"),
                PathBuf::from("scripts/browser-prefill.mjs"),
            ]
        );
        let message = error.to_string();
        for path in &checked {
            assert!(message.contains(path.to_str().unwrap()));
        }
        assert!(message.contains("KIRZNER_BROWSER_PREFILL_SCRIPT"));
    }
}
