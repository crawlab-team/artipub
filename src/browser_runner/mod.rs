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
    #[error("{0}")]
    ScriptMissing(String),
    #[error("Visible browser runner failed")]
    RunnerFailed,
    #[error("Browser run interrupted")]
    Interrupted,
    #[error(transparent)]
    Credential(#[from] credentials::Error),
}

pub fn platform(name: &str) -> Result<Provider> {
    match name {
        "v2ex" => Err(Error::ManualOnly),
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
