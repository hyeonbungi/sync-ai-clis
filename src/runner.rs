//! Command construction and execution (SPEC §5.1). The engine composes
//! [`Command`]s as data and delegates execution to a [`CommandRunner`]:
//! `RealRunner` executes, `MockRunner` records and scripts outcomes for
//! tests, `DryRunRunner` only records what would run. This split is what
//! makes OS×state command selection testable anywhere and gives `--dry-run`
//! for free.

use std::fmt;
use std::io;

/// A command as data: program + argv. Built by ToolSpecs, executed only via
/// a [`CommandRunner`]. Execution uses the argv array directly (no shell
/// interpolation); [`fmt::Display`] rendering is for humans (dry-run output,
/// logs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
}

impl Command {
    pub fn new(program: &str, args: &[&str]) -> Command {
        Command {
            program: program.to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
        }
    }

    /// POSIX shell invocation for `curl … | bash` style installers:
    /// `sh -c "<script>"`.
    pub fn sh(script: &str) -> Command {
        Command::new("sh", &["-c", script])
    }

    /// Download an official installer completely before executing it.
    /// POSIX `curl | bash` otherwise reports bash's success when curl fails.
    pub fn shell_installer(url: &str, interpreter: &str) -> Command {
        let quote = |text: &str| format!("'{}'", text.replace('\'', "'\"'\"'"));
        Command::sh(&format!(
            "script=$(curl --proto '=https' --proto-redir '=https' --connect-timeout 15 --max-time 120 -fsSL {}) && test -n \"$script\" && printf '%s\\n' \"$script\" | {}",
            quote(url),
            quote(interpreter),
        ))
    }

    /// Windows PowerShell invocation wrapped per SPEC §5.5:
    /// `powershell -NoProfile -ExecutionPolicy Bypass -Command "<script>"`
    /// (Windows PowerShell 5 compatible).
    pub fn powershell(script: &str) -> Command {
        Command::new(
            "powershell",
            &[
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ],
        )
    }

    /// Windows remote installer invocation. Some official installer scripts
    /// rely on `Get-FileHash`, but user environments can launch Windows
    /// PowerShell without the Utility module available. Keep the official
    /// installer URL untouched and provide only a local SHA256 fallback in the
    /// same session before `irm ... | iex` runs. Prefer Windows system tools
    /// in this child session so Git Bash's tar does not misread C: paths as
    /// remote archive hosts.
    pub fn powershell_installer(script: &str) -> Command {
        let bootstrap = concat!(
            "$ErrorActionPreference='Stop'; ",
            "$syncAiClisSystemDir=[Environment]::GetFolderPath('System'); ",
            "if ($syncAiClisSystemDir -and [IO.File]::Exists([IO.Path]::Combine($syncAiClisSystemDir,'tar.exe'))) { ",
            "$env:PATH=$syncAiClisSystemDir+';'+$env:PATH ",
            "}; ",
            "if (-not (Get-Command Get-FileHash -ErrorAction SilentlyContinue)) { ",
            "function Get-FileHash { ",
            "param([Parameter(Mandatory=$true)][Alias('LiteralPath')][string]$Path,[string]$Algorithm='SHA256') ",
            "if ($Algorithm -ne 'SHA256') { throw ('Unsupported hash algorithm: ' + $Algorithm) } ",
            "$resolved=(Resolve-Path -LiteralPath $Path).Path; ",
            "$stream=[System.IO.File]::OpenRead($resolved); ",
            "$sha=$null; ",
            "try { ",
            "$sha=[System.Security.Cryptography.SHA256]::Create(); ",
            "$bytes=$sha.ComputeHash($stream); ",
            "$hex=-join ($bytes | ForEach-Object { $_.ToString('x2') }); ",
            "[pscustomobject]@{ Algorithm=$Algorithm; Hash=$hex; Path=$resolved } ",
            "} finally { ",
            "$stream.Dispose(); ",
            "if ($sha) { $sha.Dispose() } ",
            "} ",
            "} ",
            "}; "
        );
        Command::powershell(&format!("{bootstrap}{script}"))
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.program)?;
        for arg in &self.args {
            if arg.chars().any(char::is_whitespace) || arg.is_empty() {
                write!(f, " \"{arg}\"")?;
            } else {
                write!(f, " {arg}")?;
            }
        }
        Ok(())
    }
}

/// Result of a capturing run (e.g. `claude --version`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureResult {
    pub success: bool,
    /// Unmodified stdout; version consumers trim their own text, while
    /// script audits need to detect every whitespace and newline change.
    pub stdout: String,
}

pub trait CommandRunner {
    /// Runs interactively (stdio inherited) — installers and updaters may
    /// prompt or stream progress. Ok(true) on exit code 0, or a documented
    /// package-manager no-op result such as WinGet's already-current code.
    fn run(&mut self, cmd: &Command) -> io::Result<bool>;

    /// Runs capturing stdout (read-only probes like `--version`).
    fn capture(&mut self, cmd: &Command) -> io::Result<CaptureResult>;
}

/// Executes commands for real. `interactive()` streams child stdio to the
/// terminal (installers may prompt or show progress); `quiet()` redirects
/// child output to stderr so the process's own stdout stays
/// machine-pure — required by --json mode (SPEC §6.3).
pub struct RealRunner {
    quiet: bool,
}

impl RealRunner {
    pub fn interactive() -> RealRunner {
        RealRunner { quiet: false }
    }

    pub fn quiet() -> RealRunner {
        RealRunner { quiet: true }
    }

    fn process(cmd: &Command) -> std::process::Command {
        // CreateProcess does not resolve bare npm/scoop names to .cmd
        // shims. Resolve those using the same PATH search as detection.
        #[cfg(windows)]
        let program = crate::source::find_in_path(&cmd.program)
            .unwrap_or_else(|| std::path::PathBuf::from(&cmd.program));
        #[cfg(not(windows))]
        let program = &cmd.program;
        let mut process = std::process::Command::new(program);
        process.args(&cmd.args);
        process
    }
}

impl CommandRunner for RealRunner {
    fn run(&mut self, cmd: &Command) -> io::Result<bool> {
        if self.quiet {
            // Stream output immediately, without buffering installer logs
            // or closing stdin while an installer is asking a question.
            let status = Self::process(cmd).stdout(io::stderr()).status()?;
            return Ok(run_succeeded(cmd, status.code()));
        }
        let status = Self::process(cmd).status()?;
        Ok(run_succeeded(cmd, status.code()))
    }

    fn capture(&mut self, cmd: &Command) -> io::Result<CaptureResult> {
        let out = Self::process(cmd).output()?;
        Ok(CaptureResult {
            success: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        })
    }
}

fn run_succeeded(cmd: &Command, code: Option<i32>) -> bool {
    // WinGet returns this HRESULT when upgrade finds no applicable update.
    // Keep the exception limited to that program and subcommand: install,
    // version probes and every other nonzero status must still fail.
    // https://github.com/microsoft/winget-cli/blob/master/doc/windows/package-manager/winget/returnCodes.md
    const WINGET_UPDATE_NOT_APPLICABLE: i32 = 0x8A15_002B_u32 as i32;
    code == Some(0)
        || (code == Some(WINGET_UPDATE_NOT_APPLICABLE)
            && cmd.args.first().is_some_and(|arg| arg == "upgrade")
            && cmd.program.rsplit(['/', '\\']).next().is_some_and(|name| {
                name.eq_ignore_ascii_case("winget") || name.eq_ignore_ascii_case("winget.exe")
            }))
}

/// Records every call and replays scripted outcomes FIFO per matching
/// command (so before/after `--version` sequences are scriptable);
/// unscripted or drained commands succeed (run → true, capture → success
/// with empty stdout).
#[derive(Default)]
pub struct MockRunner {
    /// Every command passed to run() or capture(), in order, rendered.
    pub calls: Vec<String>,
    scripted_runs: Vec<(String, bool)>,
    scripted_captures: Vec<(String, CaptureResult)>,
}

impl MockRunner {
    pub fn new() -> MockRunner {
        MockRunner::default()
    }

    /// Scripts the result of run() for the command rendering exactly `rendered`.
    pub fn script_run(&mut self, rendered: &str, success: bool) {
        self.scripted_runs.push((rendered.to_string(), success));
    }

    /// Scripts the result of capture() for the command rendering exactly `rendered`.
    pub fn script_capture(&mut self, rendered: &str, success: bool, stdout: &str) {
        self.scripted_captures.push((
            rendered.to_string(),
            CaptureResult {
                success,
                stdout: stdout.to_string(),
            },
        ));
    }

    /// True if a command rendering exactly `rendered` was run or captured.
    pub fn saw(&self, rendered: &str) -> bool {
        self.calls.iter().any(|c| c == rendered)
    }
}

impl CommandRunner for MockRunner {
    fn run(&mut self, cmd: &Command) -> io::Result<bool> {
        let rendered = cmd.to_string();
        self.calls.push(rendered.clone());
        let success = match self.scripted_runs.iter().position(|(r, _)| *r == rendered) {
            Some(index) => self.scripted_runs.remove(index).1,
            None => true,
        };
        Ok(success)
    }

    fn capture(&mut self, cmd: &Command) -> io::Result<CaptureResult> {
        let rendered = cmd.to_string();
        self.calls.push(rendered.clone());
        let result = match self
            .scripted_captures
            .iter()
            .position(|(r, _)| *r == rendered)
        {
            Some(index) => self.scripted_captures.remove(index).1,
            None => CaptureResult {
                success: true,
                stdout: String::new(),
            },
        };
        Ok(result)
    }
}

/// Records what would run, executes nothing (SPEC §6.1 --dry-run: print the
/// exact commands, run nothing).
#[derive(Default)]
pub struct DryRunRunner {
    /// Rendered commands that would have been executed, in order.
    pub printed: Vec<String>,
}

impl DryRunRunner {
    pub fn new() -> DryRunRunner {
        DryRunRunner::default()
    }
}

impl CommandRunner for DryRunRunner {
    /// Records the command and pretends success so the plan continues.
    fn run(&mut self, cmd: &Command) -> io::Result<bool> {
        self.printed.push(cmd.to_string());
        Ok(true)
    }

    /// Never claims state: the engine probes read-only detection with a real
    /// runner even under --dry-run, so this conservative fallback reports
    /// failure and records nothing.
    fn capture(&mut self, cmd: &Command) -> io::Result<CaptureResult> {
        let _ = cmd;
        Ok(CaptureResult {
            success: false,
            stdout: String::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_args_and_quotes_whitespace() {
        let plain = Command::new("brew", &["upgrade", "--cask", "codex"]);
        assert_eq!(plain.to_string(), "brew upgrade --cask codex");

        let piped = Command::sh("curl -fsSL https://claude.ai/install.sh | bash");
        assert_eq!(
            piped.to_string(),
            r#"sh -c "curl -fsSL https://claude.ai/install.sh | bash""#
        );
    }

    #[test]
    fn sh_wraps_script_in_dash_c() {
        let cmd = Command::sh("echo hi");
        assert_eq!(cmd.program, "sh");
        assert_eq!(cmd.args, vec!["-c", "echo hi"]);
    }

    #[test]
    fn winget_already_current_is_success_only_for_upgrade() {
        let current = Some(-1978335189);
        for program in ["winget", "winget.exe", r"C:\WindowsApps\WinGet.exe"] {
            assert!(run_succeeded(
                &Command::new(program, &["upgrade", "--id", "OpenAI.Codex"]),
                current
            ));
            assert!(!run_succeeded(
                &Command::new(program, &["install", "--id", "OpenAI.Codex"]),
                current
            ));
            assert!(!run_succeeded(
                &Command::new(program, &["--version"]),
                current
            ));
            assert!(!run_succeeded(
                &Command::new(program, &["upgrade"]),
                Some(1)
            ));
            assert!(!run_succeeded(&Command::new(program, &["upgrade"]), None));
        }
        assert!(!run_succeeded(&Command::new("npm", &["upgrade"]), current));
        assert!(run_succeeded(&Command::new("npm", &["install"]), Some(0)));
    }

    #[cfg(unix)]
    #[test]
    fn installer_download_failure_never_runs_the_interpreter() {
        let installer = Command::shell_installer("https://example.invalid/install.sh", "bash");
        let command = Command::sh(&format!(
            "curl() {{ return 22; }}; bash() {{ printf executed; }}; {}",
            installer.args[1]
        ));
        let result = RealRunner::interactive().capture(&command).unwrap();
        assert!(!result.success);
        assert!(result.stdout.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn successful_installer_download_runs_the_complete_script() {
        let installer = Command::shell_installer("https://example.invalid/install.sh", "sh");
        let command = Command::sh(&format!(
            "curl() {{ printf 'printf installed'; }}; {}",
            installer.args[1]
        ));
        let result = RealRunner::interactive().capture(&command).unwrap();
        assert!(result.success);
        assert_eq!(result.stdout, "installed");
    }

    #[test]
    fn powershell_wraps_script_per_spec_5_5() {
        let cmd = Command::powershell("irm https://claude.ai/install.ps1 | iex");
        assert_eq!(cmd.program, "powershell");
        assert_eq!(
            cmd.args,
            vec![
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                "irm https://claude.ai/install.ps1 | iex",
            ]
        );
    }

    #[test]
    fn powershell_installer_bootstraps_get_file_hash_fallback() {
        let cmd = Command::powershell_installer("irm https://claude.ai/install.ps1 | iex");
        assert_eq!(cmd.program, "powershell");
        assert_eq!(&cmd.args[..3], ["-NoProfile", "-ExecutionPolicy", "Bypass"]);
        let script = cmd.args.last().expect("script arg");
        assert!(script.starts_with("$ErrorActionPreference='Stop'; "));
        assert!(script.contains("Get-Command Get-FileHash"), "{script}");
        assert!(script.contains("function Get-FileHash"), "{script}");
        assert!(script.contains("[Alias('LiteralPath')]"), "{script}");
        assert!(
            script.contains("[System.Security.Cryptography.SHA256]::Create()"),
            "{script}"
        );
        assert!(script.ends_with("irm https://claude.ai/install.ps1 | iex"));
    }

    #[cfg(windows)]
    #[test]
    fn powershell_installer_prefers_windows_tar_over_inherited_path() {
        let dir = std::env::temp_dir().join(format!("sync-shadow-tar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tar.cmd"), "@echo shadow-tar\r\n@exit /b 77\r\n").unwrap();
        let path = std::env::join_paths(std::iter::once(dir.clone()).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )))
        .unwrap();
        let cmd = Command::powershell_installer(
            "[Console]::Out.WriteLine((Get-Command tar -CommandType Application | Select-Object -First 1).Source); tar --version; exit $LASTEXITCODE",
        );
        let out = RealRunner::process(&cmd)
            .env("PATH", path)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            stdout
                .lines()
                .next()
                .unwrap()
                .to_ascii_lowercase()
                .replace('\\', "/")
                .ends_with("/system32/tar.exe"),
            "{stdout}"
        );
        assert!(!stdout.contains("shadow-tar"), "{stdout}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mock_records_calls_in_order() {
        let mut mock = MockRunner::new();
        mock.run(&Command::new("claude", &["update"])).unwrap();
        mock.capture(&Command::new("claude", &["--version"]))
            .unwrap();
        assert_eq!(mock.calls, vec!["claude update", "claude --version"]);
        assert!(mock.saw("claude update"));
        assert!(!mock.saw("gemini --version"));
    }

    #[test]
    fn mock_unscripted_commands_succeed() {
        let mut mock = MockRunner::new();
        assert!(mock.run(&Command::new("claude", &["update"])).unwrap());
        let cap = mock
            .capture(&Command::new("claude", &["--version"]))
            .unwrap();
        assert!(cap.success);
        assert_eq!(cap.stdout, "");
    }

    #[test]
    fn mock_scripted_run_outcome_is_replayed() {
        let mut mock = MockRunner::new();
        mock.script_run("brew upgrade gemini-cli", false);
        assert!(
            !mock
                .run(&Command::new("brew", &["upgrade", "gemini-cli"]))
                .unwrap()
        );
        assert!(mock.run(&Command::new("claude", &["update"])).unwrap());
    }

    #[test]
    fn mock_scripted_capture_is_replayed() {
        let mut mock = MockRunner::new();
        mock.script_capture("claude --version", true, "1.2.3 (Claude Code)");
        let cap = mock
            .capture(&Command::new("claude", &["--version"]))
            .unwrap();
        assert_eq!(
            cap,
            CaptureResult {
                success: true,
                stdout: "1.2.3 (Claude Code)".into()
            }
        );
    }

    #[test]
    fn dry_run_records_would_run_commands_and_executes_nothing() {
        let mut dry = DryRunRunner::new();
        assert!(
            dry.run(&Command::sh("curl -fsSL https://x | bash"))
                .unwrap()
        );
        assert_eq!(dry.printed, vec![r#"sh -c "curl -fsSL https://x | bash""#]);

        let cap = dry
            .capture(&Command::new("claude", &["--version"]))
            .unwrap();
        assert!(!cap.success); // never claims state
        assert_eq!(dry.printed.len(), 1); // capture not recorded as "would run"
    }

    #[test]
    fn capture_preserves_leading_and_trailing_script_whitespace() {
        #[cfg(unix)]
        let cmd = Command::sh("printf '  installer body\\n\\n'");
        #[cfg(windows)]
        let cmd = Command::powershell("[Console]::Out.Write(\"  installer body`n`n\")");
        let cap = RealRunner::interactive().capture(&cmd).unwrap();
        assert!(cap.success);
        assert_eq!(cap.stdout, "  installer body\n\n");
    }

    #[cfg(windows)]
    #[test]
    fn runner_executes_windows_cmd_shims_with_arguments() {
        let dir = std::env::temp_dir().join(format!("sync-runner-shim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shim = dir.join("fixture.cmd");
        std::fs::write(&shim, "@echo off\r\necho %~1\r\n").unwrap();
        let cmd = Command::new(&shim.to_string_lossy(), &["argument with spaces"]);
        let cap = RealRunner::interactive().capture(&cmd).unwrap();
        assert!(cap.success);
        assert_eq!(cap.stdout.trim(), "argument with spaces");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn real_runner_captures_stdout_and_exit_status() {
        let mut real = RealRunner::interactive();
        let cap = real.capture(&Command::new("echo", &["hi"])).unwrap();
        assert!(cap.success);
        assert_eq!(cap.stdout, "hi\n");

        assert!(real.run(&Command::sh("exit 0")).unwrap());
        assert!(!real.run(&Command::sh("exit 3")).unwrap());
    }
}

#[cfg(test)]
mod ordering_tests {
    use super::*;

    #[test]
    fn mock_scripted_results_are_consumed_in_order() {
        // The engine captures --version before and after an update; scripted
        // results must replay FIFO per matching command, then fall back to
        // the unscripted default.
        let mut mock = MockRunner::new();
        mock.script_capture("claude --version", true, "1.0.0");
        mock.script_capture("claude --version", true, "2.0.0");
        mock.script_run("claude update", false);
        mock.script_run("claude update", true);

        let version = Command::new("claude", &["--version"]);
        let update = Command::new("claude", &["update"]);
        assert_eq!(mock.capture(&version).unwrap().stdout, "1.0.0");
        assert_eq!(mock.capture(&version).unwrap().stdout, "2.0.0");
        assert_eq!(mock.capture(&version).unwrap().stdout, ""); // queue drained
        assert!(!mock.run(&update).unwrap());
        assert!(mock.run(&update).unwrap());
        assert!(mock.run(&update).unwrap()); // drained → default success
    }
}

#[cfg(test)]
#[cfg(unix)]
mod quiet_tests {
    use super::*;

    #[test]
    fn quiet_real_runner_reports_status_without_touching_stdout() {
        // --json mode (SPEC §6.3) needs machine-pure stdout: child output is
        // forwarded to stderr instead. Status reporting must be identical to
        // interactive mode.
        let mut quiet = RealRunner::quiet();
        assert!(quiet.run(&Command::sh("echo to-stderr; exit 0")).unwrap());
        assert!(!quiet.run(&Command::sh("exit 3")).unwrap());

        // capture() is unaffected by quiet (it already owns the streams).
        let cap = quiet.capture(&Command::new("echo", &["hi"])).unwrap();
        assert!(cap.success);
        assert_eq!(cap.stdout, "hi\n");
    }
}
