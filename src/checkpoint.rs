use crate::MainState;
use anyhow::{bail, Context, Result};
use livesplit_core::{Timer, TimerPhase};
use std::{fs, io::Write, path::Path};

pub fn pause(timer: &mut Timer) -> Result<()> {
    match timer.current_phase() {
        TimerPhase::Running => {
            timer.pause().context("Could not pause the attempt")?;
        }
        TimerPhase::Paused => {}
        _ => bail!("There is no unfinished attempt to save"),
    }
    Ok(())
}

pub fn write_checkpoint(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let temporary = parent.join(format!(
        ".livesplit-attempt-{}-{unique}.tmp",
        std::process::id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .context("Could not create the checkpoint temporary file")?;
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        Ok::<_, std::io::Error>(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.context("Could not save the attempt; the timer is still paused")?;
    #[cfg(unix)]
    if let Err(error) = fs::File::open(parent).and_then(|directory| directory.sync_all()) {
        if error.kind() != std::io::ErrorKind::PermissionDenied {
            return Err(error).context(
                "The attempt file was written, but its directory could not be synchronized",
            );
        }
        // macOS can grant the selected file without granting access to its parent directory.
        eprintln!("Attempt saved; directory synchronization unavailable: {error}");
    }
    Ok(())
}

pub fn save(data: &mut MainState, path: &Path) -> Result<()> {
    ensure_editors_closed(data)?;
    let saved = {
        let mut timer = data.timer.write().unwrap();
        pause(&mut timer)?;
        #[cfg(feature = "auto-splitting")]
        crate::config::store_auto_splitter_settings(&mut timer, &data.auto_splitter);
        timer.save_checkpoint().map_err(anyhow::Error::msg)?
    };
    let snapshot = attempt_snapshot(&saved)?;
    write_checkpoint(path, saved.as_bytes())?;
    data.saved_attempt = Some(std::rc::Rc::new(snapshot));
    data.attempt_path = Some(path.to_owned());
    Ok(())
}

pub fn load(data: &mut MainState, path: &Path) -> Result<()> {
    ensure_editors_closed(data)?;
    let mut restored = data.timer.read().unwrap().clone();
    // Bound input before allocating or parsing an entire checkpoint.
    let mut file = fs::File::open(path).context("Could not open the saved attempt")?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(&mut file, 64 * 1024 * 1024 + 1),
        &mut bytes,
    )?;
    if bytes.len() > 64 * 1024 * 1024 {
        bail!("The saved attempt exceeds 64 MiB");
    }
    restored
        .restore_checkpoint(&bytes)
        .map_err(anyhow::Error::msg)?;
    let snapshot = attempt_snapshot(&restored.save_checkpoint().map_err(anyhow::Error::msg)?)?;
    #[cfg(feature = "auto-splitting")]
    let runtime = {
        let runtime = livesplit_core::auto_splitting::Runtime::new_suspended();
        runtime
            .load_for_run(data.timer.clone(), restored.run())
            .context("Could not load the saved autosplitter; the current timer was not replaced")?;
        runtime
    };
    #[cfg(feature = "auto-splitting")]
    data.auto_splitter.unload_and_wait()?;
    {
        let mut timer = data.timer.write().unwrap();
        if timer.current_phase() != TimerPhase::NotRunning {
            bail!("An attempt is already active. Load requires an idle timer");
        }
        *timer = restored;
    }
    #[cfg(feature = "auto-splitting")]
    {
        data.auto_splitter = std::rc::Rc::new(runtime);
        data.resume_autosplitter = true;
    }
    data.saved_attempt = Some(std::rc::Rc::new(snapshot));
    data.config.borrow_mut().detach_splits();
    data.attempt_path = Some(path.to_owned());
    Ok(())
}

#[cfg(feature = "auto-splitting")]
pub fn start_updates_after_resume(data: &mut MainState) {
    if data.resume_autosplitter && data.timer.read().unwrap().current_phase() == TimerPhase::Running
    {
        data.auto_splitter.start_updates();
        data.resume_autosplitter = false;
    }
}

fn attempt_snapshot(saved: &str) -> Result<serde_json::Value> {
    let mut snapshot: serde_json::Value = serde_json::from_str(saved)?;
    // Wall-clock duration and accumulated pause time advance even while safely saved and paused.
    let fields = snapshot
        .as_object_mut()
        .context("Invalid attempt snapshot")?;
    fields.remove("duration_ns");
    fields.remove("paused_ns");
    Ok(snapshot)
}

pub fn has_unsaved_changes(data: &MainState) -> Result<bool> {
    let Some(saved) = &data.saved_attempt else {
        return Ok(true);
    };
    let mut timer = data.timer.write().unwrap();
    #[cfg(feature = "auto-splitting")]
    crate::config::store_auto_splitter_settings(&mut timer, &data.auto_splitter);
    let current = timer.save_checkpoint().map_err(anyhow::Error::msg)?;
    Ok(&attempt_snapshot(&current)? != saved.as_ref())
}

fn ensure_editors_closed(data: &MainState) -> Result<()> {
    #[cfg(feature = "auto-splitting")]
    if data.autosplitter_editor.is_some() {
        bail!("Close the autosplitter settings editor first");
    }
    if data.run_editor.is_some() || data.layout_editor.is_some() {
        bail!("Close the splits and layout editors first");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    #[test]
    fn atomic_save_preserves_previous_file_when_publish_fails() {
        let dir =
            std::env::temp_dir().join(format!("livesplit-document-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("attempt.lsattempt");
        write_checkpoint(&path, b"first").unwrap();
        write_checkpoint(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let occupied = dir.join("directory");
        fs::create_dir_all(&occupied).unwrap();
        assert!(write_checkpoint(&occupied, b"invalid").is_err());
        assert!(occupied.is_dir());
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            2,
            "failed saves clean up their temporary file"
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn saved_checkpoint_survives_denied_directory_read() {
        const CHILD_PATH: &str = "LIVESPLIT_DIRECTORY_SYNC_TEST_PATH";
        if let Some(path) = std::env::var_os(CHILD_PATH) {
            write_checkpoint(Path::new(&path), b"saved checkpoint").unwrap();
            return;
        }
        let dir = test_dir("restricted-directory").canonicalize().unwrap();
        let path = dir.join("attempt.lsattempt");
        let profile = format!(
            "(version 1)(allow default)(deny file-read* (literal {:?}))",
            dir.to_str().unwrap()
        );
        let output = std::process::Command::new("/usr/bin/sandbox-exec")
            .args(["-p", &profile])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "checkpoint::tests::saved_checkpoint_survives_denied_directory_read",
                "--nocapture",
            ])
            .env(CHILD_PATH, &path)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("Attempt saved; directory synchronization unavailable"),
            "{:?}",
            output
        );
        assert_eq!(fs::read(&path).unwrap(), b"saved checkpoint");
        fs::remove_dir_all(dir).unwrap();
    }

    pub(crate) fn state() -> MainState {
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
        };
        let mut run = livesplit_core::Run::new();
        run.set_game_name("Checkpoint test");
        for name in ["First", "Skipped", "Current"] {
            run.push_segment(livesplit_core::Segment::new(name));
        }
        MainState {
            timer: Timer::new(run).unwrap().into_shared(),
            layout_data: Rc::new(RefCell::new(crate::LayoutData {
                layout: livesplit_core::Layout::default_layout(livesplit_core::Lang::English),
                layout_state: Default::default(),
                is_modified: false,
            })),
            #[cfg(feature = "auto-splitting")]
            auto_splitter: Rc::new(livesplit_core::auto_splitting::Runtime::new_suspended()),
            config: Rc::new(RefCell::new(crate::config::Config::default())),
            run_editor: None,
            layout_editor: None,
            window_settings_editor: None,
            hotkeys_editor: None,
            server_editor: None,
            #[cfg(feature = "auto-splitting")]
            autosplitter_editor: None,
            image_cache: Rc::new(RefCell::new(livesplit_core::settings::ImageCache::new())),
            render_size: Rc::new(Cell::new((300, 500))),
            mouse_pass_through: false,
            attempt_path: None,
            saved_attempt: None,
            attempt_close_prompt: None,
            timer_window: None,
            quit_approved: false,
            #[cfg(feature = "auto-splitting")]
            resume_autosplitter: false,
        }
    }

    fn test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("livesplit-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn document_save_as_remembers_only_successful_path_and_loads_paused() {
        let dir = test_dir("save-as");
        let mut data = state();
        {
            let mut timer = data.timer.write().unwrap();
            timer.start().unwrap();
            timer
                .set_game_time(livesplit_core::TimeSpan::from_seconds(30.0))
                .unwrap();
            timer.split().unwrap();
            timer.skip_split().unwrap();
        }
        let first = dir.join("first.lsattempt");
        save(&mut data, &first).unwrap();
        let first_bytes = fs::read(&first).unwrap();
        let second = dir.join("second.lsattempt");
        save(&mut data, &second).unwrap();
        assert_eq!(data.attempt_path.as_deref(), Some(second.as_path()));
        assert_eq!(fs::read(&first).unwrap(), first_bytes);
        assert!(save(&mut data, &dir).is_err());
        assert_eq!(data.attempt_path.as_deref(), Some(second.as_path()));
        let expected = data.timer.read().unwrap().snapshot().current_time();
        let mut loaded = state();
        let shared = loaded.timer.clone();
        load(&mut loaded, &second).unwrap();
        assert!(
            std::sync::Arc::ptr_eq(&shared, &loaded.timer),
            "hotkeys and server keep the same shared timer"
        );
        assert_eq!(
            loaded.timer.read().unwrap().current_phase(),
            TimerPhase::Paused
        );
        assert_eq!(loaded.timer.read().unwrap().current_split_index(), Some(2));
        assert_eq!(
            loaded.timer.read().unwrap().snapshot().current_time(),
            expected
        );
        assert!(!has_unsaved_changes(&loaded).unwrap());
        let current_path = loaded.attempt_path.clone();
        assert!(load(&mut loaded, &first).is_err());
        assert_eq!(loaded.attempt_path, current_path);
        assert_eq!(
            loaded.timer.read().unwrap().snapshot().current_time(),
            expected
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn loaded_attempt_with_an_undone_split_needs_saving() {
        let dir = test_dir("undo-after-load");
        let path = dir.join("attempt.lsattempt");
        let mut original = state();
        original.timer.write().unwrap().start().unwrap();
        original.timer.write().unwrap().split().unwrap();
        save(&mut original, &path).unwrap();
        let mut restored = state();
        load(&mut restored, &path).unwrap();
        assert!(!has_unsaved_changes(&restored).unwrap());
        restored.timer.write().unwrap().undo_split().unwrap();
        assert_eq!(
            restored.timer.read().unwrap().current_split_index(),
            Some(0)
        );
        assert!(has_unsaved_changes(&restored).unwrap());
        save(&mut restored, &path).unwrap();
        assert!(!has_unsaved_changes(&restored).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn closing_prompts_only_for_unsaved_attempt_changes() {
        let dir = test_dir("unsaved-changes");
        let path = dir.join("saved.lsattempt");
        let mut data = state();
        data.timer.write().unwrap().start().unwrap();
        pause(&mut data.timer.write().unwrap()).unwrap();
        assert!(has_unsaved_changes(&data).unwrap());
        save(&mut data, &path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        assert!(!has_unsaved_changes(&data).unwrap());

        data.timer.write().unwrap().skip_split().unwrap();
        assert!(has_unsaved_changes(&data).unwrap());
        assert!(save(&mut data, &dir).is_err());
        assert!(has_unsaved_changes(&data).unwrap());
        save(&mut data, &path).unwrap();
        assert!(!has_unsaved_changes(&data).unwrap());

        let mut loaded = state();
        load(&mut loaded, &path).unwrap();
        assert!(!has_unsaved_changes(&loaded).unwrap());
        loaded.timer.write().unwrap().resume().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(10));
        pause(&mut loaded.timer.write().unwrap()).unwrap();
        assert!(has_unsaved_changes(&loaded).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "auto-splitting")]
    #[test]
    fn loading_equivalent_autosplitter_xml_does_not_create_unsaved_changes() {
        use livesplit_core::auto_splitting::settings;
        let dir = test_dir("equivalent-settings");
        let path = dir.join("attempt.lsattempt");
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/set_game_time.wasm");
        let mut selected = livesplit_core::StoredAutoSplitterSettings::new();
        selected.set_script_path(Some(script.to_string_lossy().into_owned()));
        let mut map = settings::Map::new();
        map.insert("choice".into(), settings::Value::String("Dash".into()));
        selected.set_settings_map(map);
        let mut run = state().timer.read().unwrap().run().clone();
        *run.auto_splitter_settings_mut() = selected
            .to_xml_string()
            .replace("value=\"Dash\"/>", "value=\"Dash\"></Setting>");
        let mut timer = Timer::new(run).unwrap();
        timer.start().unwrap();
        pause(&mut timer).unwrap();
        fs::write(&path, timer.save_checkpoint().unwrap()).unwrap();
        let mut loaded = state();
        load(&mut loaded, &path).unwrap();
        assert!(!has_unsaved_changes(&loaded).unwrap());
        let mut changed = settings::Map::new();
        changed.insert(
            "choice".into(),
            settings::Value::String("Silk Spear".into()),
        );
        loaded.auto_splitter.set_settings_map(changed).unwrap();
        assert!(has_unsaved_changes(&loaded).unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "auto-splitting")]
    #[test]
    fn selected_events_survive_without_restoring_autosplitter_memory() {
        use livesplit_core::auto_splitting::settings;
        let dir = test_dir("settings");
        let path = dir.join("selected.lsattempt");
        let mut data = state();
        let mut map = settings::Map::new();
        let mut events = settings::List::new();
        events.push(settings::Value::String("Dash".into()));
        events.push(settings::Value::String("Bell Beast".into()));
        map.insert("splits".into(), settings::Value::List(events));
        let mut selected = livesplit_core::StoredAutoSplitterSettings::new();
        selected.set_settings_map(map);
        {
            let mut timer = data.timer.write().unwrap();
            timer.set_stored_auto_splitter_settings(&selected);
            timer.start().unwrap();
        }
        save(&mut data, &path).unwrap();
        let mut restored = state();
        load(&mut restored, &path).unwrap();
        assert_eq!(
            restored
                .timer
                .read()
                .unwrap()
                .run()
                .stored_auto_splitter_settings()
                .unwrap(),
            selected
        );
        assert!(
            restored.resume_autosplitter,
            "updates wait until explicit resume"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "auto-splitting")]
    #[test]
    fn missing_autosplitter_does_not_replace_idle_timer() {
        let dir = test_dir("missing-wasm");
        let path = dir.join("missing.lsattempt");
        let mut source = state();
        {
            let mut timer = source.timer.write().unwrap();
            let mut config = livesplit_core::StoredAutoSplitterSettings::new();
            config.set_script_path(Some(
                dir.join("missing.wasm").to_string_lossy().into_owned(),
            ));
            timer.set_stored_auto_splitter_settings(&config);
            timer.start().unwrap();
        }
        save(&mut source, &path).unwrap();
        let mut restored = state();
        assert!(load(&mut restored, &path).is_err());
        assert_eq!(
            restored.timer.read().unwrap().current_phase(),
            TimerPhase::NotRunning
        );
        assert!(restored.attempt_path.is_none());
        fs::remove_dir_all(dir).unwrap();
    }
    #[cfg(feature = "auto-splitting")]
    #[test]
    fn valid_module_waits_for_resume_and_old_updates_are_drained() {
        let dir = test_dir("module");
        let path = dir.join("module.lsattempt");
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/set_game_time.wasm");
        let mut source = state();
        {
            let mut timer = source.timer.write().unwrap();
            let mut config = livesplit_core::StoredAutoSplitterSettings::new();
            config.set_script_path(Some(script.to_string_lossy().into_owned()));
            timer.set_stored_auto_splitter_settings(&config);
            timer.start().unwrap();
        }
        save(&mut source, &path).unwrap();
        let mut loaded = state();
        // Keep an old module active to exercise its shutdown before publication.
        loaded.auto_splitter.start_updates();
        loaded
            .auto_splitter
            .load_from_path(loaded.timer.clone(), script.clone())
            .unwrap();
        loaded.auto_splitter.unload_and_wait().unwrap();
        loaded.timer.write().unwrap().reset(false).ok();
        let before = source.timer.read().unwrap().snapshot().current_time();
        load(&mut loaded, &path).unwrap();
        assert_eq!(
            loaded.timer.read().unwrap().snapshot().current_time(),
            before
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(
            loaded.timer.read().unwrap().current_phase(),
            TimerPhase::Paused
        );
        assert_eq!(
            loaded.timer.read().unwrap().snapshot().current_time(),
            before
        );
        assert_eq!(loaded.auto_splitter.loaded_path(), Some(script));
        assert!(loaded.resume_autosplitter);
        assert!(!has_unsaved_changes(&loaded).unwrap());
        // Druid retains cloned state; runtime startup must not require exclusive Rc ownership.
        let old_ui_state = loaded.clone();
        assert!(std::rc::Rc::strong_count(&loaded.auto_splitter) > 1);
        start_updates_after_resume(&mut loaded);
        assert!(loaded.resume_autosplitter);
        loaded.timer.write().unwrap().resume().unwrap();
        start_updates_after_resume(&mut loaded);
        assert!(!loaded.resume_autosplitter);
        start_updates_after_resume(&mut loaded);
        drop(old_ui_state);
        let expected = livesplit_core::TimeSpan::from_seconds(999.0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while loaded
            .timer
            .read()
            .unwrap()
            .snapshot()
            .current_time()
            .game_time
            .is_none_or(|time| time < expected)
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            loaded.timer.read().unwrap().current_phase(),
            TimerPhase::Running
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
