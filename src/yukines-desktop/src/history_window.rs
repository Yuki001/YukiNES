use super::*;
use yukines_desktop::ui::history_dialog as viewer;
use yukines_desktop::ui::movie_dialog;

impl Desktop {
    pub(super) fn open_history(&mut self) -> Result<(), String> {
        if self.window_of_kind("History").is_some() {
            return Ok(());
        }
        self.clear_input();
        // Freeze the end of the timeline before querying it. The dialog owns
        // the pause bit after opening and releases it on every close path.
        self.worker.pause.set_bits(pause_bits::MODAL);
        let result = self
            .worker
            .call(|engine| {
                if engine.history.is_empty() {
                    return Err(t("history.empty"));
                }
                Ok(viewer::Viewer::new(
                    engine.history.len(),
                    engine.app.host.target_fps(),
                    engine.history.bytes(),
                ))
            })
            .and_then(|state| self.open_window(BusinessWindow::History(state), None, false));
        let id = match result {
            Ok(id) => id,
            Err(e) => {
                self.worker.pause.clear_bits(pause_bits::MODAL);
                return Err(e);
            }
        };
        self.show_history_frame(id)
    }

    pub(super) fn show_history_frame(&mut self, id: u32) -> Result<(), String> {
        let Some(window) = self.dialogs.iter_mut().find(|window| window.id == id) else {
            return Ok(());
        };
        let BusinessWindow::History(state) = &mut window.window else {
            return Ok(());
        };
        let Some(native) = &window.native else {
            return Ok(());
        };
        let at = state.position();
        let frame = state.preview_frame(|position, count| {
            self.worker.request(move |engine| {
                engine.history.preview_frames(&mut engine.app.host, position, count)
            })
        })?;
        native.set_frame_preview(viewer::PREVIEW, frame.size, &frame.pixels);
        native.set_control_text(viewer::SUMMARY, &state.summary());
        native.set_control_text(viewer::RANGE, &state.range());
        native.set_control_text(viewer::PLAY, &state.play_text());
        native.set_control_enabled(viewer::PREVIOUS, at > 1);
        native.set_control_enabled(viewer::NEXT, at < state.total);
        native.write_values(&state.model);
        Ok(())
    }

    pub(super) fn history_playback_delay(&self) -> Option<Duration> {
        match &self.dialogs.last()?.window {
            BusinessWindow::History(state) => state.playback_delay(Instant::now()),
            _ => None,
        }
    }

    pub(super) fn tick_history(&mut self) -> Result<(), String> {
        if let Some(OpenWindow {
            id,
            window: BusinessWindow::History(state),
            ..
        }) = self.dialogs.last_mut()
        {
            if state.tick() {
                let id = *id;
                self.show_history_frame(id)?;
            }
        }
        Ok(())
    }

    pub(super) fn history_button(&mut self, id: u32, control: u16) -> Result<(), String> {
        let Some(OpenWindow {
            window: BusinessWindow::History(state),
            ..
        }) = self.window_mut(id)
        else {
            return Ok(());
        };
        state.button(control);
        let (start, end) = (state.first - 1, state.last);
        self.show_history_frame(id)?;
        if control == viewer::EXPORT {
            let owner = self.dialog_window(id).ok_or_else(|| t("history.empty"))?;
            if let Some(path) = choose_file_with_all_label(
                owner,
                &t("history.export"),
                &t("movie.native"),
                "*.ymv",
                &t("common.all_files"),
                true,
            )? {
                self.worker.call(move |engine| {
                    engine
                        .history
                        .clip(&mut engine.app.host, start, end)?
                        .save(&path)
                })?;
                self.status = t("history.exported");
            }
        }
        Ok(())
    }

    /// Opens the FCEUX-style Record input dialog. `zip` preselects a
    /// ZIP-compressed FM2 destination; otherwise YMV/FM2 is inferred.
    pub(super) fn open_record_dialog(&mut self, zip: bool) -> Result<(), String> {
        self.close_movie_window()?;
        let media_path = self.media().path.clone();
        let base_dir = self.dir.clone();
        let suggested = self.worker.call(move |engine| {
            let ext = if zip {
                "zip"
            } else if engine.movie_fm2_supported() {
                "fm2"
            } else {
                "ymv"
            };
            Ok(movie_dialog::default_record_path(
                media_path.as_deref(),
                &base_dir,
                ext,
            ))
        })?;
        self.open_window(
            BusinessWindow::Movie(movie_dialog::MovieWindow::record(suggested)),
            None,
            false,
        )?;
        Ok(())
    }

    pub(super) fn open_play_dialog(&mut self) -> Result<(), String> {
        self.close_movie_window()?;
        let id = self.open_window(
            BusinessWindow::Movie(movie_dialog::MovieWindow::play()),
            None,
            false,
        )?;
        self.sync_movie_dialog(id)
    }

    pub(super) fn close_movie_window(&mut self) -> Result<(), String> {
        let ids: Vec<u32> = self
            .dialogs
            .iter()
            .filter(|window| matches!(window.window, BusinessWindow::Movie(_)))
            .map(|window| window.id)
            .collect();
        for id in ids {
            self.close_dialog(id, false)?;
        }
        Ok(())
    }

    /// Pushes the full model + derived native state of a movie dialog.
    pub(super) fn sync_movie_dialog(&mut self, dialog_id: u32) -> Result<(), String> {
        self.sync_native(dialog_id)
    }

    /// Pushes only derived text/enabled state, leaving text edits untouched.
    pub(super) fn sync_movie_native(&mut self, dialog_id: u32) {
        let Some(index) = self.window_index(dialog_id) else {
            return;
        };
        let window = &self.dialogs[index];
        if let (Some(native), BusinessWindow::Movie(state)) =
            (window.native.as_ref(), &window.window)
        {
            movie_dialog::push_native(native, state);
        }
    }

    /// Browse button handler for both movie dialogs.
    pub(super) fn browse_movie_dialog(&mut self, dialog_id: u32) -> Result<(), String> {
        let Some((kind, current)) = self.window_of(dialog_id).and_then(|window| match &window.window {
            BusinessWindow::Movie(state) => Some((state.kind, state.path_text().to_string())),
            _ => None,
        }) else {
            return Ok(());
        };
        let dir = {
            let path = PathBuf::from(&current);
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty() && parent.is_dir())
                .map(Path::to_path_buf)
        };
        let owner = self.dialog_window(dialog_id).unwrap_or_else(|| self.owner());
        let (title, patterns, save) = match kind {
            movie_dialog::MovieKind::Record => {
                (t("movie.record.title"), "*.fm2;*.ymv;*.zip", true)
            }
            movie_dialog::MovieKind::Play => {
                (t("movie.play.title"), "*.ymv;*.fm2;*.zip", false)
            }
        };
        self.clear_input();
        let already_modal = self.worker.pause.load() & pause_bits::MODAL != 0;
        self.worker.pause.set_bits(pause_bits::MODAL);
        let picked = choose_file_in(
            owner,
            &title,
            &t("movie.files"),
            patterns,
            &t("common.all_files"),
            save,
            dir.as_deref(),
        );
        if !already_modal {
            self.worker.pause.clear_bits(pause_bits::MODAL);
        }
        let Some(path) = picked? else {
            return Ok(());
        };
        self.apply_movie_path(dialog_id, path)
    }

    fn apply_movie_path(&mut self, dialog_id: u32, path: PathBuf) -> Result<(), String> {
        let is_play = self.window_of(dialog_id).is_some_and(|window| {
            matches!(
                &window.window,
                BusinessWindow::Movie(state) if state.is_play()
            )
        });
        if is_play {
            let inspect_path = path.clone();
            let result = self
                .worker
                .call(move |engine| engine.inspect_movie(&inspect_path));
            if let Some(BusinessWindow::Movie(state)) =
                self.window_mut(dialog_id).map(|window| &mut window.window)
            {
                state.set_play_result(&path, result);
            }
        } else if let Some(BusinessWindow::Movie(state)) =
            self.window_mut(dialog_id).map(|window| &mut window.window)
        {
            state.set_record_path(&path);
        }
        self.sync_movie_dialog(dialog_id)
    }

    /// Shows the detailed metadata notice from the `Metadata...` button.
    pub(super) fn show_movie_metadata(&mut self, dialog_id: u32) -> Result<(), String> {
        let details = self.window_of(dialog_id).and_then(|window| match &window.window {
            BusinessWindow::Movie(state) => Some(state.details_text()),
            _ => None,
        });
        let owner = self.dialog_window(dialog_id).unwrap_or_else(|| self.owner());
        match details.flatten() {
            Some(text) => show_notice(owner, &t("movie.play.metadata_title"), &text),
            None => show_notice(
                owner,
                &t("movie.play.metadata_title"),
                &t("movie.play.metadata_empty"),
            ),
        }
        Ok(())
    }

    /// Starts the movie described by the dialog that the user confirmed.
    /// `Ok(false)` means the user declined an overwrite and the dialog stays.
    pub(super) fn submit_movie_dialog(&mut self, dialog_id: u32) -> Result<bool, String> {
        let Some(plan) = self.window_of(dialog_id).and_then(|window| match &window.window {
            BusinessWindow::Movie(state) => Some(state.plan()),
            _ => None,
        }) else {
            return Ok(true);
        };
        let plan = plan?;
        if plan.record {
            if let Some(parent) = plan
                .path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("{}: {error}", parent.display()))?;
            }
            if plan.path.exists() {
                let owner = self.dialog_window(dialog_id).unwrap_or_else(|| self.owner());
                let message = movie_dialog::overwrite_message(&plan.path);
                if !confirm(owner, &t("movie.record.overwrite_title"), &message) {
                    return Ok(false);
                }
            }
        }
        let pause = self.worker.pause.clone();
        let record = plan.record;
        let path = plan.path;
        let options = plan.options;
        let warning = self.worker.call(move |engine| {
            let warning = engine.start_movie_with(path, options)?;
            if !record {
                pause.clear_bits(pause_bits::USER);
            }
            Ok(warning)
        })?;
        let message = t(if record {
            "movie.recording"
        } else {
            "movie.playing"
        });
        self.status = warning.unwrap_or_else(|| message.to_string());
        self.tips.show(message);
        self.overlay_key = None;
        self.menu_dirty = true;
        Ok(true)
    }

    pub(super) fn toggle_movie_read_only(&mut self) -> Result<(), String> {
        let result = self.worker.call(Engine::toggle_movie_read_only)?;
        let (message, error) = match result {
            Some(true) => (t("movie.read_only_on"), false),
            Some(false) => (t("movie.read_write_on"), false),
            None => (t("movie.no_movie"), true),
        };
        self.status = message.clone();
        if error {
            self.tips.error(message);
        } else {
            self.tips.show(message);
        }
        self.menu_dirty = true;
        self.overlay_key = None;
        Ok(())
    }

    pub(super) fn movie_command(&mut self, id: u16) -> Result<(), String> {
        if id == ids::MOVIE_STOP {
            self.close_movie_window()?;
            self.worker.call(Engine::stop_movie)?;
            self.status = t("movie.stopped");
            self.tips.show(self.status.clone());
            self.overlay_key = None;
            self.menu_dirty = true;
            return Ok(());
        }
        match id {
            ids::MOVIE_RECORD | ids::MOVIE_FM2 => self.open_record_dialog(false)?,
            ids::MOVIE_FM2_ZIP => self.open_record_dialog(true)?,
            ids::MOVIE_PLAY => self.open_play_dialog()?,
            _ => {}
        }
        Ok(())
    }
}
