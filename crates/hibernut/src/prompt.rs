//! Getting the backup passphrase on the command line: piped in, from the
//! environment, or typed without showing it. Never as an argument, which other
//! programs could see and the shell would write into its history.

use crate::i18n::s;
use anyhow::{bail, Context, Result};
use std::io::{IsTerminal, Write};

const ENV: &str = "HIBERNUT_PASSPHRASE";

/// Somebody is there to answer.
pub fn interactive() -> bool {
    std::io::stdin().is_terminal()
}

/// The passphrase that came with the command, if any: a line on stdin with
/// `--passphrase-stdin`, or `HIBERNUT_PASSPHRASE`.
pub fn given_passphrase(from_stdin: bool) -> Result<Option<String>> {
    if from_stdin {
        // Somebody will type it: ask when it's needed, and twice for a new one.
        if interactive() {
            return Ok(None);
        }
        let p = stdin_line()?;
        anyhow::ensure!(!p.is_empty(), "{}", s("标准输入里没有备份密码", "No backup passphrase on stdin"));
        return Ok(Some(p));
    }
    match std::env::var(ENV) {
        Ok(p) if !p.is_empty() => Ok(Some(p)),
        Ok(_) | Err(std::env::VarError::NotPresent) => Ok(None),
        // The error itself would show it.
        Err(std::env::VarError::NotUnicode(_)) => bail!("{}", crate::t!("环境变量 {ENV} 不是有效的 UTF-8 文本", "{ENV} isn't valid UTF-8 text")),
    }
}

/// Ask for a new one, twice.
pub fn new_passphrase() -> Result<String> {
    for _ in 0..3 {
        let p = hidden(s("设置备份密码（不会显示）：", "New backup passphrase (not shown): "))?;
        if let Err(e) = crate::crypto::check_length(&p) {
            eprintln!("{e}");
            continue;
        }
        if p == hidden(s("再输入一次：", "Enter it again: "))? {
            return Ok(p);
        }
        eprintln!("{}", s("两次输入不一致，请重新设置。", "They don't match. Start over."));
    }
    bail!("{}", s("没有设置备份密码", "No backup passphrase was set"))
}

/// What to add to an error when there is nobody to ask.
pub fn how_to_give() -> &'static str {
    s(
        "非交互运行时，用 --passphrase-stdin 从标准输入传入，或设置环境变量 HIBERNUT_PASSPHRASE",
        "Without a terminal, pipe it in with --passphrase-stdin, or set HIBERNUT_PASSPHRASE",
    )
}

fn stdin_line() -> Result<String> {
    let mut buf = String::new();
    std::io::stdin().read_line(&mut buf)?;
    Ok(buf.trim_end_matches(['\r', '\n']).to_string())
}

/// Ask on the terminal without showing what is typed. Empty if it's cancelled (Ctrl-D).
pub fn hidden(question: &str) -> Result<String> {
    let quiet = NoEcho::new().context(s("这个终端没法隐藏输入", "This terminal can't hide what is typed")).context(how_to_give())?;
    eprint!("{question}");
    let _ = std::io::stderr().flush();
    let line = stdin_line();
    drop(quiet);
    // The Enter wasn't shown either.
    eprintln!();
    line
}

/// The terminal shows typing again when this is dropped.
#[cfg(unix)]
struct NoEcho(libc::termios);

#[cfg(unix)]
impl NoEcho {
    fn new() -> std::io::Result<NoEcho> {
        // SAFETY: tcgetattr fills the struct we pass, tcsetattr only reads it.
        let mut was: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut was) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut quiet = was;
        quiet.c_lflag &= !libc::ECHO;
        if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &quiet) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(NoEcho(was))
    }
}

#[cfg(unix)]
impl Drop for NoEcho {
    fn drop(&mut self) {
        // SAFETY: see above.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0) };
    }
}

#[cfg(windows)]
struct NoEcho(u32);

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(which: u32) -> *mut std::ffi::c_void;
    fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
    fn SetConsoleMode(handle: *mut std::ffi::c_void, mode: u32) -> i32;
}

#[cfg(windows)]
const STD_INPUT_HANDLE: u32 = -10i32 as u32;

#[cfg(windows)]
impl NoEcho {
    fn new() -> std::io::Result<NoEcho> {
        const ENABLE_ECHO_INPUT: u32 = 0x0004;
        let mut was = 0;
        // SAFETY: plain calls on this process's own input; `was` outlives them.
        let ok = unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            GetConsoleMode(h, &mut was) != 0 && SetConsoleMode(h, was & !ENABLE_ECHO_INPUT) != 0
        };
        if ok {
            Ok(NoEcho(was))
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
}

#[cfg(windows)]
impl Drop for NoEcho {
    fn drop(&mut self) {
        // SAFETY: see above.
        unsafe { SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), self.0) };
    }
}
