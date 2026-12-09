use std::{
    io::{BufRead, BufReader, BufWriter, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::mpsc::{self, SyncSender},
    thread::spawn,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context, Result};
use druid::{ExtEventSink, Selector, Target};
use livesplit_core::{networking::server_protocol, SharedTimer, TimerPhase};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{checkpoint, MainState};

pub const CONTROL: Selector<ControlRequest> = Selector::new("mcp-attempt-control");
pub const CLOSE: Selector = Selector::new("mcp-close-timer");
const MAX_REQUEST_BYTES: u64 = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "camelCase", deny_unknown_fields)]
enum ControlCommand {
    GetAppStatus {},
    SaveAttempt { path: Option<PathBuf> },
    LoadAttempt { path: PathBuf },
    CloseTimer {},
}

pub struct ControlRequest {
    command: ControlCommand,
    expires: Instant,
    reply: SyncSender<(Value, bool)>,
}

impl ControlRequest {
    pub fn handle(&self, data: &mut MainState) {
        let result = (|| {
            ensure!(
                Instant::now() < self.expires,
                "Request expired; no action was taken"
            );
            execute(&self.command, data)
        })();
        let close = result.is_ok() && matches!(self.command, ControlCommand::CloseTimer {});
        let response = match result {
            Ok(state) => json!({"success": state}),
            Err(error) => json!({"error": {"message": format!("{error:#}")}}),
        };
        let _ = self.reply.send((response, close));
    }
}

fn execute(command: &ControlCommand, data: &mut MainState) -> Result<Value> {
    match command {
        ControlCommand::GetAppStatus {} => {}
        ControlCommand::SaveAttempt { path } => {
            let path = path
                .as_ref()
                .or(data.attempt_path.as_ref())
                .context("Provide an absolute .lsattempt path for the first save")?
                .clone();
            validate_path(&path)?;
            ensure!(
                !path.exists() || data.attempt_path.as_ref() == Some(&path),
                "This file already exists and is not the current attempt document; choose a new path"
            );
            checkpoint::save(data, &path)?;
        }
        ControlCommand::LoadAttempt { path } => {
            validate_path(path)?;
            ensure!(
                data.timer.read().unwrap().current_phase() == TimerPhase::NotRunning,
                "An attempt is already active. Load requires an idle timer"
            );
            checkpoint::load(data, path)?;
        }
        ControlCommand::CloseTimer {} => ensure_can_close(data)?,
    }
    let mut state = status(data)?;
    if matches!(command, ControlCommand::CloseTimer {}) {
        state["close_requested"] = json!(true);
    }
    Ok(state)
}

fn validate_path(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && path.extension().is_some_and(|s| s == "lsattempt"),
        "Use an absolute path ending in .lsattempt"
    );
    Ok(())
}

pub fn ensure_can_close(data: &MainState) -> Result<()> {
    ensure!(
        data.run_editor.is_none()
            && data.layout_editor.is_none()
            && data.window_settings_editor.is_none()
            && data.hotkeys_editor.is_none()
            && data.server_editor.is_none()
            && data.attempt_close_prompt.is_none(),
        "Close all editors and dialogs before closing through MCP"
    );
    #[cfg(feature = "auto-splitting")]
    ensure!(
        data.autosplitter_editor.is_none(),
        "Close the autosplitter settings editor first"
    );
    ensure!(
        !data.layout_data.borrow().is_modified,
        "Save your layout changes before closing"
    );
    let phase = data.timer.read().unwrap().current_phase();
    match phase {
        TimerPhase::Running => {
            bail!("The attempt is running; save_attempt first to pause and save it")
        }
        TimerPhase::Paused => ensure!(
            !checkpoint::has_unsaved_changes(data)?,
            "The attempt has unsaved changes; use save_attempt before closing"
        ),
        _ => ensure!(
            !data.timer.read().unwrap().run().has_been_modified(),
            "The splits have unsaved changes; save them in the app before closing"
        ),
    }
    Ok(())
}

fn status(data: &MainState) -> Result<Value> {
    let phase = data.timer.read().unwrap().current_phase();
    let attempt_unsaved = match phase {
        TimerPhase::Running => true,
        TimerPhase::Paused => checkpoint::has_unsaved_changes(data)?,
        _ => false,
    };
    let timer = data.timer.read().unwrap();
    let time = timer.snapshot().current_time();
    Ok(json!({
        "app": "livesplit-one-druid", "mcp_version": 1,
        "revision": env!("LIVESPLIT_REVISION"), "pid": std::process::id(),
        "phase": format!("{phase:?}"), "attempt_path": data.attempt_path,
        "attempt_unsaved": attempt_unsaved,
        "layout_unsaved": data.layout_data.borrow().is_modified,
        "splits_unsaved": timer.run().has_been_modified(),
        "current_time": {
            "real_time_ms": time.real_time.map(|t| t.total_milliseconds()),
            "game_time_ms": time.game_time.map(|t| t.total_milliseconds()),
        },
    }))
}

pub fn server_start(port: i64, timer: SharedTimer, sink: ExtEventSink) -> Result<()> {
    let port = u16::try_from(port).context("Invalid control server port")?;
    ensure!(port != 0, "The control server port must not be zero");
    let listener =
        TcpListener::bind(("127.0.0.1", port)).context("Could not bind timer control server")?;
    spawn(move || {
        for stream in listener.incoming().flatten() {
            let timer = timer.clone();
            let sink = sink.clone();
            spawn(move || {
                let _ = serve_stream(stream, timer, sink);
            });
        }
    });
    Ok(())
}

fn read_message(reader: &mut impl BufRead) -> Result<Option<String>> {
    let mut message = String::new();
    let n = reader.take(MAX_REQUEST_BYTES + 1).read_line(&mut message)?;
    if n == 0 {
        return Ok(None);
    }
    ensure!(
        n as u64 <= MAX_REQUEST_BYTES && message.ends_with('\n'),
        "Incomplete or oversized request"
    );
    // Do not interpret browser HTTP request bodies as timer commands.
    ensure!(
        !message
            .split_whitespace()
            .last()
            .is_some_and(|s| s.starts_with("HTTP/")),
        "HTTP is not supported"
    );
    Ok(Some(message))
}

fn serve_stream(stream: TcpStream, timer: SharedTimer, sink: ExtEventSink) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(&stream);
    let mut writer = BufWriter::new(&stream);
    while let Some(message) = read_message(&mut reader)? {
        let (response, close) = match serde_json::from_str::<ControlCommand>(&message) {
            Ok(command) => {
                let (reply, receive) = mpsc::sync_channel(1);
                let request = ControlRequest {
                    command,
                    expires: Instant::now() + REQUEST_TIMEOUT,
                    reply,
                };
                sink.submit_command(CONTROL, request, Target::Global)
                    .map_err(|_| anyhow::anyhow!("Timer window is closed"))?;
                match receive.recv_timeout(REQUEST_TIMEOUT + Duration::from_secs(1)) {
                    Ok(response) => (response.0.to_string(), response.1),
                    Err(_) => (json!({"error":{"message":"Timer did not reply; check its state before retrying"}}).to_string(), false),
                }
            }
            Err(_) => (
                futures::executor::block_on(server_protocol::handle_command(&message, &timer)),
                false,
            ),
        };
        if !response.is_empty() {
            writeln!(writer, "{response}")?;
            writer.flush()?;
        }
        if close {
            // Deliver the acknowledgement before requesting exit; the UI rechecks for new changes.
            sink.submit_command(CLOSE, (), Target::Global)
                .map_err(|_| anyhow::anyhow!("Timer window is closed"))?;
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_saves_loads_and_refuses_unsaved_close() {
        let mut data = checkpoint::tests::state();
        data.timer.write().unwrap().mark_as_unmodified();
        assert!(ensure_can_close(&data).is_ok());
        data.timer.write().unwrap().start().unwrap();
        assert!(ensure_can_close(&data).is_err());
        assert_eq!(
            data.timer.read().unwrap().current_phase(),
            TimerPhase::Running
        );
        let dir = std::env::temp_dir().join(format!("livesplit-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("attempt.lsattempt");
        assert!(execute(&ControlCommand::SaveAttempt { path: None }, &mut data).is_err());
        let saved = execute(
            &ControlCommand::SaveAttempt {
                path: Some(path.clone()),
            },
            &mut data,
        )
        .unwrap();
        assert_eq!(saved["phase"], "Paused");
        assert_eq!(saved["attempt_unsaved"], false);
        assert!(ensure_can_close(&data).is_ok());
        data.layout_data.borrow_mut().is_modified = true;
        assert!(ensure_can_close(&data).is_err());
        data.layout_data.borrow_mut().is_modified = false;
        assert!(execute(
            &ControlCommand::LoadAttempt { path: path.clone() },
            &mut data
        )
        .is_err());
        let mut loaded = checkpoint::tests::state();
        execute(&ControlCommand::LoadAttempt { path }, &mut loaded).unwrap();
        assert!(ensure_can_close(&loaded).is_ok());
        loaded.timer.write().unwrap().skip_split().unwrap();
        assert!(ensure_can_close(&loaded).is_err());
        execute(&ControlCommand::SaveAttempt { path: None }, &mut loaded).unwrap();
        assert!(ensure_can_close(&loaded).is_ok());
        let occupied = dir.join("other.lsattempt");
        std::fs::write(&occupied, b"preserve").unwrap();
        assert!(execute(
            &ControlCommand::SaveAttempt {
                path: Some(occupied.clone())
            },
            &mut loaded
        )
        .is_err());
        assert_eq!(std::fs::read(&occupied).unwrap(), b"preserve");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn expired_request_does_not_save_or_pause() {
        let mut data = checkpoint::tests::state();
        data.timer.write().unwrap().start().unwrap();
        let (reply, receive) = mpsc::sync_channel(1);
        ControlRequest {
            command: ControlCommand::SaveAttempt { path: None },
            expires: Instant::now() - Duration::from_secs(1),
            reply,
        }
        .handle(&mut data);
        let (response, close) = receive.recv().unwrap();
        assert!(response.get("error").is_some());
        assert!(!close);
        assert_eq!(
            data.timer.read().unwrap().current_phase(),
            TimerPhase::Running
        );
    }

    #[test]
    fn rejects_invalid_paths_http_and_large_messages() {
        assert!(validate_path(Path::new("relative.lsattempt")).is_err());
        assert!(validate_path(Path::new("/tmp/splits.lss")).is_err());
        assert!(
            serde_json::from_str::<ControlCommand>(r#"{"command":"closeTimer","force":true}"#)
                .is_err()
        );
        assert!(read_message(&mut &b"POST / HTTP/1.1\r\n"[..]).is_err());
        assert!(read_message(&mut &vec![b'x'; MAX_REQUEST_BYTES as usize + 1][..]).is_err());
        assert!(read_message(&mut &b""[..]).unwrap().is_none());
    }
}
