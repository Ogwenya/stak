//! Error reports and the panic hook.
//!
//! Errors and panics are written to the log file as well as the terminal. The
//! panic hook puts the terminal back first, so a crash never leaves the shell in
//! raw mode or on the alternate screen.

use std::io::stdout;

use color_eyre::Result;
use ratatui::crossterm::{
    cursor,
    event::{DisableBracketedPaste, DisableMouseCapture},
    terminal::{self, LeaveAlternateScreen},
};

use crate::logging::log_path;

pub fn init() -> Result<()> {
    let (panic_hook, eyre_hook) = color_eyre::config::HookBuilder::default()
        .panic_section(format!(
            "This is a bug in stak. Please report it and attach the log file:\n{}",
            log_path().display()
        ))
        .capture_span_trace_by_default(false)
        .display_location_section(false)
        .display_env_section(false)
        .into_hooks();
    eyre_hook.install()?;

    std::panic::set_hook(Box::new(move |panic_info| {
        if let Err(err) = restore_terminal() {
            tracing::error!("could not restore the terminal: {err}");
        }
        tracing::error!(
            location = ?panic_info.location(),
            "panic: {}",
            panic_message(panic_info.payload())
        );
        eprintln!("{}", panic_hook.panic_report(panic_info));
        std::process::exit(1);
    }));
    Ok(())
}

/// Leaves raw mode and the alternate screen if the UI had entered them.
pub fn restore_terminal() -> std::io::Result<()> {
    if terminal::is_raw_mode_enabled()? {
        ratatui::crossterm::execute!(
            stdout(),
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen,
            cursor::Show
        )?;
        terminal::disable_raw_mode()?;
    }
    Ok(())
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s
    } else {
        "<non-string panic payload>"
    }
}
