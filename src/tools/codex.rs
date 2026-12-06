//! Codex CLI, OpenAI (SPEC §7.2). Native updates normally use the official
//! `codex update` subcommand; Windows native updates rerun the same official
//! installer through our PowerShell compatibility wrapper because Codex's
//! own updater shells out to `install.ps1` without `-NoProfile` or the local
//! `Get-FileHash` fallback. The npm package must be the scoped @openai/codex
//! (the unscoped `codex` package is an unrelated 2012 project).

use std::path::PathBuf;

use crate::os::{Os, OsInfo};
use crate::runner::Command;
use crate::source::InstallSource;
use crate::tools::{Extract, LatestSource, Support, ToolSpec};

const INSTALL_SH_URL: &str = "https://chatgpt.com/codex/install.sh";
const INSTALL_PS1_URL: &str = "https://chatgpt.com/codex/install.ps1";

pub fn spec() -> ToolSpec {
    ToolSpec {
        id: "codex",
        display: "Codex CLI",
        bin: "codex",
        version_args: &["--version"],
        install_dir,
        self_updates: false,
        install,
        update,
        on_broken: Some(on_broken),
        latest_source,
        install_script,
    }
}

fn install_dir(os: &OsInfo) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CODEX_INSTALL_DIR") {
        return Some(PathBuf::from(dir));
    }

    match os.os {
        Os::MacOs | Os::Linux => dirs::home_dir().map(|home| home.join(".local").join("bin")),
        Os::Windows => windows_local_app_data().map(|base| {
            base.join("Programs")
                .join("OpenAI")
                .join("Codex")
                .join("bin")
        }),
    }
}

fn install(os: &OsInfo) -> Support<Vec<Command>> {
    Support::Supported(vec![match os.os {
        Os::MacOs | Os::Linux => Command::shell_installer(INSTALL_SH_URL, "sh"),
        Os::Windows => Command::powershell_installer(&format!("irm {INSTALL_PS1_URL} | iex")),
    }])
}

fn update(os: &OsInfo, source: InstallSource) -> Support<Vec<Command>> {
    match source {
        InstallSource::Native if os.os == Os::Windows => {
            Support::Supported(vec![Command::powershell_installer(&format!(
                "$env:CODEX_NON_INTERACTIVE=1; irm {INSTALL_PS1_URL} | iex"
            ))])
        }
        InstallSource::Native => Support::Supported(vec![Command::new("codex", &["update"])]),
        InstallSource::Brew => match os.os {
            Os::MacOs => {
                Support::Supported(vec![Command::new("brew", &["upgrade", "--cask", "codex"])])
            }
            _ => Support::Unsupported("Codex brew cask is macOS-only (SPEC §7.2)"),
        },
        InstallSource::Npm => Support::Supported(vec![Command::new(
            "npm",
            &["install", "-g", "@openai/codex@latest"],
        )]),
        InstallSource::Winget if os.os == Os::Windows => Support::Supported(vec![Command::new(
            "winget",
            &["upgrade", "--id", "OpenAI.Codex", "--exact"],
        )]),
        InstallSource::Winget => Support::Unsupported("winget is only available on Windows"),
        InstallSource::Scoop => {
            Support::Unsupported("no confirmed Scoop package for Codex (SPEC §7.2)")
        }
    }
}

fn windows_local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|home| home.join("AppData").join("Local")))
}

/// Inherited from the original script: broken binary → reinstall through the
/// channel it came from.
fn on_broken(os: &OsInfo, source: InstallSource) -> Vec<Command> {
    match source {
        InstallSource::Brew if os.os == Os::MacOs => {
            vec![Command::new("brew", &["reinstall", "--cask", "codex"])]
        }
        InstallSource::Npm => vec![Command::new(
            "npm",
            &["install", "-g", "@openai/codex@latest"],
        )],
        InstallSource::Winget if os.os == Os::Windows => vec![Command::new(
            "winget",
            &["install", "--id", "OpenAI.Codex", "--exact", "--force"],
        )],
        InstallSource::Native => install(os).supported().unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn latest_source(_os: &OsInfo) -> LatestSource {
    LatestSource::Probe {
        command: Command::new("npm", &["view", "@openai/codex", "version"]),
        extract: Extract::Raw,
    }
}

fn install_script(os: &OsInfo) -> Option<&'static str> {
    Some(match os.os {
        Os::MacOs | Os::Linux => INSTALL_SH_URL,
        Os::Windows => INSTALL_PS1_URL,
    })
}
