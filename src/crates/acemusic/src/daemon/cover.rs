//! The automatic SheetSage2 setup, run beside the service.
//!
//! The work is `acemusic sheetsage2 --install` in a process of its own, inside a Windows job:
//! when the service exits, the installer and the programs it started end with it, and the
//! next start continues. The state belongs to the process, not to `App`, so a service that
//! restarts itself to apply settings keeps following the same installer.
use acemusic::sheetsage;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
};

#[derive(Default)]
struct State {
    running: bool,
    step: String,
    detail: String,
    error: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    running: false,
    step: String::new(),
    detail: String::new(),
    error: None,
});

fn supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| sheetsage::supported(&acemusic::hardware::detect()))
}

pub(super) fn status() -> Value {
    let state = STATE.lock().unwrap();
    json!({
        "supported": supported(),
        "installed": sheetsage::installed(),
        "running": state.running,
        "step": state.step,
        "detail": state.detail,
        "error": state.error,
    })
}

/// "[step] detail" as the installer writes it.
fn parse(line: &str) -> Option<(&str, &str)> {
    let (step, detail) = line.strip_prefix('[')?.split_once(']')?;
    matches!(step, "ffmpeg" | "packages" | "models" | "check").then(|| (step, detail.trim()))
}

/// Start the installer unless it is running, and remember that it was asked for.
pub(super) fn start() -> Result<()> {
    if !supported() {
        bail!("Automatic SheetSage2 setup supports Windows x64 with an NVIDIA GPU");
    }
    let mut state = STATE.lock().unwrap();
    if state.running {
        return Ok(());
    }
    super::write_settings(&json!({sheetsage::WANTED: true}))?;
    *state = State {
        running: true,
        ..State::default()
    };
    drop(state);
    std::thread::spawn(|| {
        let result = install();
        let mut state = STATE.lock().unwrap();
        state.running = false;
        if let Err(error) = result {
            eprintln!("SheetSage2 setup: {error:#}");
            state.error = Some(format!("{error:#}"));
        }
    });
    Ok(())
}

/// Continue an installation that was asked for and has not finished.
pub(super) fn resume() {
    if acemusic::settings::read()[sheetsage::WANTED] == true
        && supported()
        && let Err(error) = start()
    {
        eprintln!("SheetSage2 setup: {error:#}");
    }
}

fn install() -> Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    acemusic::runtime::quiet_console(&mut command);
    let mut child = command
        .args(["sheetsage2", "--install"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("Could not start the SheetSage2 setup")?;
    #[cfg(windows)]
    let _job = match super::windows_job::JobObject::attach(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    let mut last = String::new();
    for line in BufReader::new(child.stderr.take().context("Missing setup output")?).lines() {
        let line = line?;
        match parse(&line) {
            Some((step, detail)) => {
                let mut state = STATE.lock().unwrap();
                if state.step != step {
                    eprintln!("SheetSage2 setup: {step}");
                }
                state.step = step.into();
                state.detail = detail.into();
            }
            None if !line.trim().is_empty() => last = line,
            None => {}
        }
    }
    if !child.wait()?.success() {
        // The detail is the failing program's last line, for example uv's reason.
        let detail = STATE.lock().unwrap().detail.clone();
        let last = last
            .trim_start_matches("Error: ")
            .trim_start_matches("error: ");
        bail!(
            "{}",
            [last, detail.as_str()]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join(" — ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn progress_lines_are_told_from_other_output() {
        assert_eq!(
            parse("[models] SheetSage2: 0.10 / 0.21 GiB"),
            Some(("models", "SheetSage2: 0.10 / 0.21 GiB"))
        );
        assert_eq!(parse("[check]"), Some(("check", "")));
        assert_eq!(parse("[other] x"), None);
        assert_eq!(parse("Error: no network"), None);
    }
}
