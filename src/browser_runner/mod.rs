//! Owner-supervised, single-session editor pre-fill.
mod draft;
#[cfg(unix)]
mod runtime;

pub use draft::{Draft, approval_hash};
#[cfg(unix)]
pub use runtime::{CommandSpec, Prefill, Runner};

use crate::credentials::{self, Provider};
use serde::{Deserialize, Serialize};

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("V2EX is manual-only")]
    ManualOnly,
    #[error("Unsupported browser platform")]
    UnsupportedPlatform,
    #[error("Invalid browser draft or image")]
    InvalidDraft,
    #[error("Browser approval hash does not match the draft")]
    ApprovalMismatch,
    #[error("Another browser session is active")]
    Busy,
    #[error("Browser runner lock is unavailable")]
    Lock,
    #[error("Thermal gate blocked the browser (exit 75)")]
    ThermalBlocked,
    #[error("Thermal gate did not complete successfully")]
    ThermalGate,
    #[error("Private browser run files could not be prepared or erased")]
    RuntimeFiles,
    #[error("Visible browser runner failed")]
    RunnerFailed,
    #[error(
        "Browser prefill script was not found. Set KIRZNER_BROWSER_PREFILL_SCRIPT or place scripts/browser-prefill.mjs beside the executable or in the current directory. Checked: {0}"
    )]
    ScriptMissing(String),
    #[error("Browser run interrupted")]
    Interrupted,
    #[error(transparent)]
    Credential(#[from] credentials::Error),
}

pub fn script_path() -> Result<std::path::PathBuf> {
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    resolve_script_path(
        std::env::var_os("KIRZNER_BROWSER_PREFILL_SCRIPT").map(Into::into),
        exe.as_deref(),
        &cwd,
    )
}

fn resolve_script_path(
    env: Option<std::path::PathBuf>,
    exe: Option<&std::path::Path>,
    cwd: &std::path::Path,
) -> Result<std::path::PathBuf> {
    let mut checked = Vec::new();
    if let Some(path) = env {
        checked.push(path);
    }
    if let Some(parent) = exe.and_then(std::path::Path::parent) {
        checked.push(parent.join("scripts/browser-prefill.mjs"));
        if parent.file_name().is_some_and(|name| name == "bin") {
            if let Some(grandparent) = parent.parent() {
                checked.push(grandparent.join("scripts/browser-prefill.mjs"));
            }
        }
    }
    checked.push(cwd.join("scripts/browser-prefill.mjs"));
    checked
        .iter()
        .find(|path| path.is_file())
        .cloned()
        .ok_or_else(|| {
            Error::ScriptMissing(
                checked
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        })
}

#[cfg(test)]
mod script_path_tests {
    use super::*;
    #[test]
    fn script_resolution_prefers_env_then_executable_then_cwd() {
        let root = std::env::temp_dir().join(format!("kirzner-script-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let env = root.join("env.mjs");
        let exe_dir = root.join("bin");
        let cwd = root.join("cwd");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let exe_script = exe_dir.join("scripts/browser-prefill.mjs");
        std::fs::create_dir_all(exe_script.parent().unwrap()).unwrap();
        std::fs::write(&exe_script, "").unwrap();
        let cwd_script = cwd.join("scripts/browser-prefill.mjs");
        std::fs::create_dir_all(cwd_script.parent().unwrap()).unwrap();
        std::fs::write(&cwd_script, "").unwrap();
        std::fs::write(&env, "").unwrap();
        assert_eq!(
            resolve_script_path(Some(env.clone()), Some(&exe_dir.join("kirzner")), &cwd).unwrap(),
            env
        );
        assert_eq!(
            resolve_script_path(None, Some(&exe_dir.join("kirzner")), &cwd).unwrap(),
            exe_script
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

pub fn platform(name: &str) -> Result<Provider> {
    match name {
        "v2ex" => Err(Error::ManualOnly),
        "wechat" => Ok(Provider::WechatOa),
        name => Provider::parse(name)
            .ok()
            .filter(|provider| provider.is_browser_session())
            .ok_or(Error::UnsupportedPlatform),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    ReadyForOwnerConfirm,
    NeedsHumanVerification,
    NeedsOwnerInput,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub status: Status,
    pub platform: Provider,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps_remaining: Option<u8>,
}

fn editor_url(provider: Provider) -> Result<&'static str> {
    match provider {
        Provider::Juejin => Ok("https://juejin.cn/editor/drafts/new"),
        Provider::Zhihu => Ok("https://zhuanlan.zhihu.com/write"),
        Provider::Xiaohongshu => Ok("https://creator.xiaohongshu.com/publish/publish"),
        Provider::WechatOa => Ok("https://mp.weixin.qq.com/"),
        _ => Err(Error::UnsupportedPlatform),
    }
}
